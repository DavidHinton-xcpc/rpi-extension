import { expect, test, type Page } from "@playwright/test";

// A ready-looking send button must explain itself when the session is still
// hydrating: the old silent return made a click feel dead until a refresh.

const sessionId = "session-send-feedback";
const capabilities = {
  protocol: "rpi",
  version: "9.9.9",
  piCompatibilityTarget: "1.2.0",
  supportedCommands: ["get_state", "get_messages", "get_stats", "get_queue"],
  supportedActions: [],
  parityComplete: false,
};
const session = {
  sessionId,
  projectId: "project-a",
  title: "Send feedback fixture",
  status: "ready",
  createdAt: 1_800_000_000_000,
  updatedAt: 1_800_000_000_000,
};

async function mockHost(page: Page) {
  await page.addInitScript(() =>
    localStorage.setItem("rpi-web-language", "en"),
  );
  await page.route("**/api/v1/**", (route) => {
    const request = route.request();
    const { pathname } = new URL(request.url());
    const json = (data: unknown) => route.fulfill({ json: data });
    if (pathname === "/api/v1/auth")
      return json({ required: false, authenticated: true });
    if (pathname === "/api/v1/capabilities") return json(capabilities);
    if (pathname === "/api/v1/projects")
      return json({
        projects: [{ id: "project-a", name: "pi-rust", path: "/w/pi-rust" }],
        defaultProjectId: "project-a",
        projectsRoot: "/w",
      });
    if (pathname === "/api/v1/sessions" && request.method() === "GET")
      return json({ sessions: [session] });
    if (pathname === `/api/v1/sessions/${sessionId}/open`) return json(session);
    if (pathname === `/api/v1/sessions/${sessionId}/snapshot`)
      return json({
        sessionId,
        status: "ready",
        messages: [],
        events: [],
        lastSeq: 0,
        leafId: null,
        pendingResume: false,
      });
    if (pathname === `/api/v1/sessions/${sessionId}/events`)
      return route.fulfill({
        status: 200,
        contentType: "text/event-stream",
        body: 'event: ready\ndata: {"type":"ready"}\n\n',
      });
    if (pathname === `/api/v1/sessions/${sessionId}/commands`) {
      const body = request.postDataJSON() as { type?: string };
      if (body.type === "get_state")
        // Hydration stays pending while the reader composes.
        return new Promise(() => {});
      if (body.type === "get_stats")
        return json({ type: "response", command: body.type, success: true, data: { messageCount: 0 } });
      if (body.type === "get_queue")
        return json({ type: "response", command: body.type, success: true, data: { items: [], count: 0 } });
      return json({ type: "response", command: body.type, success: true, data: {} });
    }
    return json({ type: "response", command: "mock", success: true, data: {} });
  });
}

test("a send attempt on a hydrating session reports why it did not send", async ({
  page,
}) => {
  await mockHost(page);
  await page.goto(`/?session=${sessionId}`);
  const input = page.locator(".composer textarea");
  await input.fill("please review the barrel files");
  await page.locator(".send-button").click();
  await expect(page.getByText("Waiting for the session connection…")).toBeVisible();
  await input.fill("");
});
