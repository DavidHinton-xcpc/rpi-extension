import { expect, test, type Page } from "@playwright/test";
import { visibleSearchResults } from "../src/messageSearch";
import type { Row } from "../src/transcript";

// Message search scans the loaded rows for the query. Doing that on every
// transcript change is wasted work while the panel is closed: `displayedRows`
// changes on every streamed token, and searching stringifies tool payloads.
// The scan is therefore gated on the panel being open; this spec keeps the
// visible behaviour honest: text that arrives while the panel is closed is
// still found when it opens.

const sessionId = "session-message-search-scan";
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
  title: "Search scan fixture",
  status: "ready",
  createdAt: 1_800_000_000_000,
  updatedAt: 1_800_000_000_000,
};

async function mockHost(page: Page, body: string) {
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
        status: "running",
        messages: [
          {
            entryId: "question-1",
            role: "user",
            content: [{ type: "text", text: "Start the run" }],
            timestamp: 1_700_000_000_000,
          },
        ],
        events: [],
        lastSeq: 5,
        leafId: "leaf-1",
        pendingResume: false,
      });
    if (pathname === `/api/v1/sessions/${sessionId}/events`)
      return route.fulfill({
        status: 200,
        contentType: "text/event-stream",
        body,
      });
    if (pathname === `/api/v1/sessions/${sessionId}/commands`) {
      const payload = request.postDataJSON() as { type?: string };
      return json({
        type: "response",
        command: payload.type,
        success: true,
        data: {},
      });
    }
    return json({ type: "response", command: "mock", success: true, data: {} });
  });
}

test("text streamed while the search panel is closed is found when it opens", async ({
  page,
}) => {
  const update = JSON.stringify({
    type: "message_update",
    message: {
      role: "assistant",
      content: [{ type: "text", text: "the lantern identifier is ready" }],
    },
  });
  await mockHost(
    page,
    "retry: 3600000\n" +
      'id: 6\nevent: message_start\ndata: {"type":"message_start","message":{"role":"assistant","content":[]}}\n\n' +
      `id: 7\nevent: message_update\ndata: ${update}\n\n`,
  );
  await page.goto(`/?session=${sessionId}`);
  await expect(page.locator(".message.assistant .markdown-body")).toContainText(
    "lantern identifier",
  );
  // The panel was never open, so nothing was searched yet.
  await expect(page.locator(".message-search")).toBeHidden();
  await page
    .getByRole("button", { name: "Search messages", exact: true })
    .click();
  await page
    .getByRole("textbox", { name: "Search this conversation…", exact: true })
    .fill("lantern identifier");
  const result = page.locator(".message-search-result");
  await expect(result).toHaveCount(1);
  await expect(result).toContainText("the lantern identifier is ready");
});

test("the scan is skipped while the panel is closed and runs once it opens", () => {
  const rows = [
    { id: "row-1", kind: "text", text: "the lantern identifier" },
    { id: "row-2", kind: "text", text: "unrelated reply" },
  ] as unknown as Row[];
  // Closed: no scan, no results, even with a matching query.
  expect(visibleSearchResults(false, rows, "lantern", "leaf-1")).toEqual([]);
  // Open: the same rows and query produce the match.
  const open = visibleSearchResults(true, rows, "lantern", "leaf-1");
  expect(open).toHaveLength(1);
  expect(open[0].entryId).toBe("row-1");
  expect(open[0].preview).toContain("lantern identifier");
  // An open panel with an empty query stays empty rather than matching all rows.
  expect(visibleSearchResults(true, rows, "   ", "leaf-1")).toEqual([]);
});
