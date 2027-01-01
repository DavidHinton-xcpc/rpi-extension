import { expect, test, type Page } from "@playwright/test";

// A compaction settlement clears the pre-compaction message stats, and the
// clear used to run outside the "this response belongs to the attached session"
// guard. A get_state that resolves after the reader switched sessions therefore
// cleared the *newly selected* session's per-message stats fallback, so its
// context readout fell back to "—". The clear now lives inside the guard.

const A = "stats-a";
const B = "stats-b";
const usage = {
  input: 20_000,
  output: 5_000,
  cacheRead: 0,
  cacheWrite: 0,
  totalTokens: 25_000,
  cost: { total: 0.05 },
};
const zeroStats = {
  messageCount: 0,
  cachedTokens: 0,
  uncachedTokens: 0,
  totalTokens: 0,
  costTotal: 0,
};

async function mockHost(page: Page) {
  await page.addInitScript(() =>
    localStorage.setItem("rpi-web-language", "en"),
  );
  // The page aborts its own request on navigation; stub fetch so the stale
  // response still resolves after the switch, which is the race being covered.
  await page.addInitScript(() => {
    const original = window.fetch.bind(window);
    (window as unknown as { __releaseA?: () => void }).__releaseA = () => {};
    const gate = new Promise<void>((resolve) => {
      (window as unknown as { __releaseA?: () => void }).__releaseA = resolve;
    });
    window.fetch = async (input, init) => {
      const url = typeof input === "string" ? input : input.url;
      const body = init?.body ? String(init.body) : "";
      // Hold the first get_state for session A and resolve it after the user
      // has switched sessions, ignoring the abort signal the page passes.
      if (
        url.includes(`/sessions/${"stats-a"}/commands`) &&
        body.includes('"get_state"')
      ) {
        await gate;
        return new Response(
          JSON.stringify({
            type: "response",
            command: "get_state",
            success: true,
            data: {
              sessionId: "stats-a",
              modelId: "ctx-model",
              provider: "offline",
              stats: {
                messageCount: 0,
                cachedTokens: 0,
                uncachedTokens: 0,
                totalTokens: 0,
                costTotal: 0,
              },
              queue: { steeringCount: 0, followUpCount: 0 },
            },
          }),
          { headers: { "content-type": "application/json" } },
        );
      }
      return original(input, init);
    };
  });
  await page.route("**/api/v1/**", async (route) => {
    const request = route.request();
    const path = new URL(request.url()).pathname;
    const json = (data: unknown) => route.fulfill({ json: data });
    if (path === "/api/v1/auth")
      return json({ required: false, authenticated: true });
    if (path === "/api/v1/capabilities")
      return json({
        protocol: "rpi",
        version: "9.9.9",
        piCompatibilityTarget: "1.2.0",
        supportedCommands: [
          "get_state",
          "get_messages",
          "get_stats",
          "get_available_models",
          "get_available_thinking_levels",
        ],
        supportedActions: [],
        parityComplete: false,
      });
    if (path === "/api/v1/projects")
      return json({
        projects: [{ id: "project-a", name: "pi-rust", path: "/w/pi-rust" }],
        defaultProjectId: "project-a",
        projectsRoot: "/w",
      });
    if (path === "/api/v1/sessions" && request.method() === "GET")
      return json({
        sessions: [
          { sessionId: A, projectId: "project-a", title: "Session A", status: "ready", createdAt: 1, updatedAt: 2 },
          { sessionId: B, projectId: "project-a", title: "Session B", status: "ready", createdAt: 1, updatedAt: 3 },
        ],
      });
    if (/^\/api\/v1\/sessions\/[^/]+\/open$/.test(path)) {
      const id = path.split("/")[4];
      return json({ sessionId: id, projectId: "project-a", title: `Session ${id}`, status: "ready" });
    }
    if (/^\/api\/v1\/sessions\/[^/]+\/snapshot$/.test(path)) {
      const id = path.split("/")[4];
      return json({
        sessionId: id,
        status: "ready",
        supportedCommands: [],
        messages: [
          { role: "user", entryId: `${id}-q`, content: "Question" },
          ...(id === B
            ? [{ role: "assistant", entryId: `${id}-a`, content: "Answer", usage }]
            : []),
        ],
        events: [],
        total: 1,
        truncated: false,
        lastSeq: 1,
        firstId: `${id}-q`,
        lastId: `${id}-q`,
        leafId: `${id}-q`,
        pendingResume: false,
        pendingDialogs: [],
      });
    }
    if (/^\/api\/v1\/sessions\/[^/]+\/events$/.test(path)) {
      const id = path.split("/")[4];
      const body =
        id === A
          ? 'id: 2\nevent: agent_settled\ndata: {"type":"agent_settled","runId":"r1","outcome":"compacted","summary":"Compacted"}\n\n'
          : 'event: ready\ndata: {"type":"ready"}\n\n';
      return route.fulfill({ contentType: "text/event-stream", body });
    }
    if (/^\/api\/v1\/sessions\/[^/]+\/commands$/.test(path)) {
      const body = request.postDataJSON() as Record<string, unknown>;
      const command = String(body.type ?? "");
      if (command === "get_available_models")
        return json({
          type: "response",
          command,
          success: true,
          data: { models: [{ id: "ctx-model", name: "Ctx", provider: "offline", contextWindow: 128_000 }] },
        });
      if (command === "get_stats")
        return json({ type: "response", command, success: true, data: zeroStats });
      if (command === "get_state")
        return json({
          type: "response",
          command,
          success: true,
          data: {
            sessionId: B,
            modelId: "ctx-model",
            provider: "offline",
            stats: zeroStats,
            queue: { steeringCount: 0, followUpCount: 0 },
          },
        });
      return json({ type: "response", command, success: true, data: {} });
    }
    return json({});
  });
}

test("a late compaction stats clear cannot wipe the newly selected session's fallback", async ({
  page,
}) => {
  await mockHost(page);
  await page.goto(`/?session=${A}`);
  await expect(page.locator(".message.user")).toContainText("Question");
  // The compaction settlement for A triggers a get_state that the fetch stub
  // holds; it resolves only after the switch.
  await page.waitForTimeout(600);
  const entry = page
    .locator(".project-session-link, .recent-session-link")
    .filter({ hasText: "Session B" })
    .first();
  if (!(await entry.isVisible()))
    await page.getByRole("button", { name: "Toggle sidebar", exact: true }).click();
  await entry.click();
  await expect(page.locator(".toolbar h1")).toHaveText("Session B");
  // B's snapshot carries per-message usage, so the fallback reads 25k / 128k.
  const contextMetric = page
    .locator(".composer-metrics")
    .getByRole("strong")
    .filter({ hasText: /k$/ });
  await expect(contextMetric.first()).toHaveText("25k / 128k");
  // Now let A's stale response land. It must not clear B's fallback.
  await page.evaluate(() =>
    (window as unknown as { __releaseA?: () => void }).__releaseA?.(),
  );
  await page.waitForTimeout(400);
  await expect(contextMetric.first()).toHaveText("25k / 128k");
});
