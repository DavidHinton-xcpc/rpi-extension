import { expect, test, type Page } from "@playwright/test";

// Closing the message search panel used to drop keyboard focus to the page
// body, so a keyboard user lost their place in the toolbar. Closing now
// returns focus to the button that opened the panel.

const sessionId = "session-search-focus";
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
  title: "Search focus fixture",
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
        messages: [
          {
            entryId: "message-1",
            role: "user",
            content: [{ type: "text", text: "Please search this loaded message" }],
            timestamp: 1_700_000_000_000,
          },
        ],
        events: [],
        lastSeq: 1,
        leafId: "message-1",
        pendingResume: false,
      });
    if (pathname === `/api/v1/sessions/${sessionId}/events`)
      return route.fulfill({
        status: 200,
        contentType: "text/event-stream",
        body: 'retry: 3600000\nevent: ready\ndata: {"type":"ready"}\n\n',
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

test("closing message search returns focus to its toolbar button", async ({
  page,
}) => {
  await mockHost(page);
  await page.goto(`/?session=${sessionId}`);
  const trigger = page.getByRole("button", {
    name: "Search messages",
    exact: true,
  });
  await expect(trigger).toBeEnabled();
  await trigger.click();
  const input = page.getByRole("textbox", {
    name: "Search this conversation…",
    exact: true,
  });
  await expect(input).toBeFocused();
  // Closing from the keyboard must put focus back on the control that opened
  // the panel, not on the document body.
  await input.press("Escape");
  await expect(page.locator(".message-search")).toBeHidden();
  await expect(trigger).toBeFocused();
});
