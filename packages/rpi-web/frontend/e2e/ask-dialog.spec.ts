import { expect, test, type Page } from "@playwright/test";

const sessionId = "session-ask";
const dialogRequest = {
  type: "ui_dialog_request",
  requestId: "ask-1",
  ui: {
    purpose: "question",
    question: "Which option should the assistant use?",
    context: "Reference context stays visible while deciding.",
    options: [
      { title: "Option A", value: "a" },
      { title: "Option B", value: "b" },
    ],
  },
};

async function mockAskHost(
  page: Page,
  dialog: unknown = dialogRequest,
  extraSessions: Array<Record<string, unknown>> = [],
) {
  const commands: Array<Record<string, unknown>> = [];
  await page.route("**/api/v1/**", async (route) => {
    const request = route.request();
    const url = new URL(request.url());
    const path = url.pathname;
    const json = (data: unknown) => route.fulfill({ json: data });
    const response = (data: unknown, command = "mock") =>
      json({ type: "response", command, success: true, data });

    if (path === "/api/v1/auth")
      return json({ required: false, authenticated: true });
    if (path === "/api/v1/capabilities")
      return json({
        protocol: "rpi",
        version: "9.9.9",
        piCompatibilityTarget: "1.2.0",
        supportedCommands: ["get_state", "get_messages", "ui_dialog_response"],
        supportedActions: [],
        parityComplete: false,
      });
    if (path === "/api/v1/projects")
      return json({
        projects: [
          { id: "project-a", name: "pi-rust", path: "/workspace/pi-rust" },
        ],
        defaultProjectId: "project-a",
        projectsRoot: "/workspace/projects",
      });
    if (path === "/api/v1/sessions" && request.method() === "GET")
      return json({
        sessions: [
          {
            sessionId,
            projectId: "project-a",
            title: "Ask session",
            tags: [],
            status: "awaiting_input",
            createdAt: 1_800_000_000_000,
            updatedAt: 1_800_000_000_000,
            lastSeq: 5,
            error: null,
            relation: null,
            parentSessionId: null,
            forkEntryId: null,
            latestSettlement: null,
          },
          ...extraSessions,
        ],
      });
    if (/^\/api\/v1\/sessions\/[^/]+\/snapshot$/.test(path))
      return json({
        sessionId,
        messages: [],
        total: 0,
        truncated: false,
        events: [],
        lastSeq: 5,
        pendingDialog: dialog,
        status: "awaiting_input",
      });
    if (/^\/api\/v1\/sessions\/[^/]+\/events$/.test(path))
      return route.fulfill({
        contentType: "text/event-stream",
        body: 'event: ready\ndata: {"type":"ready"}\n\n',
      });
    if (/^\/api\/v1\/sessions\/[^/]+\/commands$/.test(path)) {
      const body = request.postDataJSON() as Record<string, unknown>;
      commands.push(body);
      if (body.type === "ui_dialog_response")
        return response({}, "ui_dialog_response");
      if (body.type === "get_state")
        return response(
          {
            sessionId,
            leafId: "leaf",
            queue: { steeringCount: 0, followUpCount: 0 },
            stats: {
              messageCount: 0,
              cachedTokens: 0,
              uncancelledTokens: 0,
              totalTokens: 0,
              costTotal: 0,
            },
          },
          body.type,
        );
      return response({}, String(body.type ?? "unknown"));
    }
    return json({});
  });
  return commands;
}

test("ask dialog is non-modal and supports manual and skipped answers", async ({
  page,
}) => {
  const commands = await mockAskHost(page);
  await page.goto(`/?session=${sessionId}`);

  const dock = page.locator(".dialog-dock");
  const card = page.getByRole("dialog", {
    name: "Which option should the assistant use?",
  });
  await expect(card).toBeVisible();
  await expect(card).toHaveAttribute("aria-modal", "false");
  // The question is an inline panel, not a covering overlay: no backdrop and
  // no fixed-position box over the window.
  await expect(page.locator(".dialog-backdrop")).toHaveCount(0);
  await expect(dock).not.toHaveCSS("position", "fixed");
  await expect(card).not.toHaveCSS("position", "fixed");
  // The page underneath remains reachable: a settings dialog can be opened
  // through the settings button while the answer card is visible.
  await page.getByRole("button", { name: "Settings Ctrl ," }).click();
  await expect(page.getByRole("dialog", { name: "Settings" })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(card).toBeVisible();

  await page.getByRole("button", { name: "Answer manually" }).click();
  const answer = page.getByRole("textbox", { name: "Answer" });
  await expect(answer).toBeVisible();
  await answer.fill("Use the second option because of this context.");
  const submit = page.getByRole("button", { name: "Submit" });
  await expect(submit).toBeEnabled();
  await submit.click();
  // Native plugins read a choice from `values`; `dialogs::answer`, the TUI and
  // ACP all use the same object, so a bare string is not a valid answer.
  await expect
    .poll(() => commands)
    .toContainEqual({
      type: "ui_dialog_response",
      requestId: "ask-1",
      answer: { values: ["Use the second option because of this context."] },
    });
});

test("ask dialog can be dismissed without answering", async ({ page }) => {
  const commands = await mockAskHost(page);
  await page.goto(`/?session=${sessionId}`);
  await expect(
    page.getByRole("dialog", {
      name: "Which option should the assistant use?",
    }),
  ).toBeVisible();
  await page.getByRole("button", { name: "Don't answer" }).click();
  await expect
    .poll(() => commands)
    .toContainEqual({
      type: "ui_dialog_response",
      requestId: "ask-1",
      cancelled: true,
    });
});

// A long option list used to make the overlay taller than the viewport, so the
// card's own actions could not be reached at all. The dock keeps a bounded
// scroll area instead: the footer stays visible and the list scrolls.
const manyOptions = {
  type: "ui_dialog_request",
  requestId: "ask-long",
  ui: {
    purpose: "question",
    kind: "selector",
    header: "Weekend",
    question: "What would you most like to do with a free Saturday?",
    options: Array.from({ length: 20 }, (_, index) => ({
      title: `Option ${index + 1}`,
      value: `v${index}`,
      description: `Description for option ${index + 1}, long enough to add height.`,
    })),
  },
};

test("a long question keeps its actions on screen and scrolls internally", async ({
  page,
}) => {
  const commands = await mockAskHost(page, manyOptions);
  await page.goto(`/?session=${sessionId}`);
  const card = page.getByRole("dialog", { name: manyOptions.ui.question });
  await expect(card).toBeVisible();

  const viewport = page.viewportSize()!;
  const box = (await card.boundingBox())!;
  expect(box.y).toBeGreaterThanOrEqual(0);
  expect(box.y + box.height).toBeLessThanOrEqual(viewport.height);

  const body = card.locator(".dialog-body");
  const scroll = await body.evaluate((element) => ({
    scrollHeight: element.scrollHeight,
    clientHeight: element.clientHeight,
    overflowY: getComputedStyle(element).overflowY,
  }));
  expect(scroll.overflowY).toBe("auto");
  expect(scroll.scrollHeight).toBeGreaterThan(scroll.clientHeight);

  // The options past the fold used to be unreachable; the panel scrolls to
  // them, and the chosen title still travels back in the native shape.
  const last = card.getByRole("button", { name: /Option 20/ });
  await body.evaluate((element) => {
    element.scrollTop = element.scrollHeight;
  });
  await expect(last).toBeInViewport();
  await last.click();
  await expect
    .poll(() => commands)
    .toContainEqual({
      type: "ui_dialog_response",
      requestId: "ask-long",
      answer: { values: ["Option 20"] },
    });
});

test("the transcript and the sidebar stay usable while a question waits", async ({
  page,
}) => {
  const other = {
    sessionId: "session-other",
    projectId: "project-a",
    title: "Other session",
    tags: [],
    status: "ready",
    createdAt: 1_800_000_000_000,
    updatedAt: 1_800_000_000_000,
    lastSeq: 1,
    error: null,
    relation: null,
    parentSessionId: null,
    forkEntryId: null,
    latestSettlement: null,
  };
  await page.route("**/api/v1/sessions/session-other/**", (route) =>
    route.fulfill({
      json: {
        sessionId: "session-other",
        messages: [],
        total: 0,
        truncated: false,
        events: [],
        lastSeq: 1,
        status: "ready",
      },
    }),
  );
  await mockAskHost(page, dialogRequest, [other]);
  await page.goto(`/?session=${sessionId}`);
  await expect(page.locator(".dialog-card")).toBeVisible();

  // Another session can be opened from the sidebar without answering first.
  await page.getByRole("button", { name: /Other session/ }).click();
  await expect(page).toHaveURL(/session=session-other/);
});
