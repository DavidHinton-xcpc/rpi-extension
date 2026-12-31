import { expect, test, type Page } from "@playwright/test";

// Both search inputs treat Enter/arrows as navigation. An IME candidate window
// also owns those keys while a word is being composed, so committing a
// half-typed Chinese word would jump the result selection, close the panel or
// open a session. The handlers ignore keys while `isComposing` is set.

const sessionId = "session-search-ime";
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
  title: "Search IME fixture",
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
          {
            entryId: "message-2",
            role: "assistant",
            content: [
              { type: "text", text: "Another loaded message to match" },
            ],
            timestamp: 1_700_000_000_001,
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

test("message search keeps the panel open on an IME Enter", async ({ page }) => {
  await mockHost(page);
  await page.goto(`/?session=${sessionId}`);
  await page
    .getByRole("button", { name: "Search messages", exact: true })
    .click();
  const input = page.getByRole("textbox", {
    name: "Search this conversation…",
    exact: true,
  });
  await input.fill("loaded message");
  await expect(page.locator(".message-search-result")).toHaveCount(2);

  // ArrowDown while composing must not move the active result.
  const results = page.locator(".message-search-result");
  const before = await results.evaluateAll((nodes) =>
    nodes.map((node) => node.className),
  );
  await input.dispatchEvent("keydown", {
    key: "ArrowDown",
    code: "ArrowDown",
    isComposing: true,
    bubbles: true,
  });
  expect(
    await results.evaluateAll((nodes) => nodes.map((node) => node.className)),
  ).toEqual(before);

  // Escape while composing cancels the candidate, not the panel.
  await input.dispatchEvent("keydown", {
    key: "Escape",
    code: "Escape",
    isComposing: true,
    bubbles: true,
  });
  await expect(page.locator(".message-search")).toBeVisible();

  // A real (non-composing) Escape still closes the panel.
  await input.dispatchEvent("keydown", {
    key: "Escape",
    code: "Escape",
    isComposing: false,
    bubbles: true,
  });
  await expect(page.locator(".message-search")).toBeHidden();
});

test("session search does not open a chat on an IME Enter", async ({ page }) => {
  await mockHost(page);
  await page.goto(`/?session=${sessionId}`);
  // Open through the visible sidebar entry rather than the shortcut, so the
  // test does not depend on window focus when the key is pressed.
  await page
    .getByRole("button", { name: "Search chats", exact: true })
    .click();
  const input = page.getByRole("textbox", { name: "Search chats", exact: true });
  await expect(input).toBeVisible();
  await input.fill("Search IME");
  await expect(page.locator(".slim-chat-search-list")).toBeVisible();

  // Enter while composing is the IME committing a candidate, not a selection.
  await input.dispatchEvent("keydown", {
    key: "Enter",
    code: "Enter",
    isComposing: true,
    bubbles: true,
  });
  // The search dialog is still open, so no session was committed.
  await expect(input).toBeVisible();

  // ArrowDown while composing must not move the highlight either.
  const firstRow = page.locator(".slim-chat-search-row").first();
  const before = await firstRow.getAttribute("class");
  await input.dispatchEvent("keydown", {
    key: "ArrowDown",
    code: "ArrowDown",
    isComposing: true,
    bubbles: true,
  });
  expect(await firstRow.getAttribute("class")).toBe(before);
});
