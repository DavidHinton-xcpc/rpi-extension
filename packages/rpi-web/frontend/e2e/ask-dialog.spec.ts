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

test("a question takes the composer slot on one page and takes a typed answer", async ({
  page,
}) => {
  const commands = await mockAskHost(page);
  await page.goto(`/?session=${sessionId}`);

  const card = page.getByRole("dialog", {
    name: "Which option should the assistant use?",
  });
  await expect(card).toBeVisible();
  // The card replaces the composer instead of covering the window: no backdrop,
  // no fixed-position box, and the composer it answers for is not rendered.
  await expect(page.locator(".dialog-backdrop")).toHaveCount(0);
  await expect(card).not.toHaveCSS("position", "fixed");
  // The composer stays mounted underneath but is hidden behind the card, so a
  // draft typed before the question is not lost.
  // The composer stays mounted but fully transparent behind the answer card:
  // live-run controls remain reachable while a question is pending.
  await expect(
    page.locator(".composer-area-answering > .composer"),
  ).toHaveCSS("opacity", "0");
  // The card shares the composer's slot, so the column does not move.
  await expect(
    page.locator(".composer-area-answering > .dialog-card"),
  ).toHaveCount(1);

  // Everything on the card is visible at once: the card never pages, and the
  // body only scrolls when its own content is longer than the viewport.
  const viewport = page.viewportSize()!;
  const box = (await card.boundingBox())!;
  expect(box.y).toBeGreaterThanOrEqual(0);
  expect(box.y + box.height).toBeLessThanOrEqual(viewport.height);

  // The page underneath remains reachable: a settings dialog can be opened
  // through the settings button while the answer card is visible.
  await page.getByRole("button", { name: "Settings Ctrl ," }).click();
  await expect(page.getByRole("dialog", { name: "Settings" })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(card).toBeVisible();

  // The free-text answer sits on the same page as the options.
  const answer = card.getByRole("textbox", {
    name: /Or write your own answer/,
  });
  await expect(answer).toBeVisible();
  await answer.fill("Use the second option because of this context.");
  const submit = card.getByRole("button", { name: "Submit" });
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

test("mobile Ask fits the composer and wraps long context", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await page.addInitScript(() => localStorage.setItem("rpi-web-language", "zh"));
  const question = "这次发布需要使用哪个配置？请提供文件路径或条目名称。";
  await mockAskHost(page, {
    type: "ui_dialog_request",
    requestId: "ask-mobile-layout",
    ui: {
      purpose: "question",
      kind: "input",
      header: "发布配置".repeat(20),
      question,
      context: `这里是问题的背景说明。\n${"configuration-path/".repeat(12)}`,
    },
  });
  await page.goto(`/?session=${sessionId}`);
  const card = page.getByRole("dialog", { name: question });
  const answer = card.getByRole("textbox", { name: "回答", exact: true });
  await expect(answer).toBeFocused();
  for (const width of [390, 320]) {
    await page.setViewportSize({ width, height: 844 });
    const [panel, composer] = await Promise.all([
      card.boundingBox(),
      page.locator(".composer-area-answering > .composer").boundingBox(),
    ]);
    expect(panel).not.toBeNull();
    expect(composer).not.toBeNull();
    expect(Math.abs(panel!.x - composer!.x)).toBeLessThan(1);
    expect(Math.abs(panel!.width - composer!.width)).toBeLessThan(1);
    expect(panel!.x + panel!.width).toBeLessThan(width);
    await expect(
      card.getByRole("button", { name: "关闭对话框", exact: true }),
    ).toBeInViewport({ ratio: 1 });
    await expect(card.getByRole("button", { name: "取消" })).toBeInViewport({
      ratio: 1,
    });
    await expect(card.getByRole("button", { name: "提交" })).toBeInViewport({
      ratio: 1,
    });
    const layout = await card.evaluate((root) => {
      const heading = root.querySelector<HTMLElement>(".dialog-heading")!;
      const body = root.querySelector<HTMLElement>(".dialog-body")!;
      const context = root.querySelector<HTMLElement>(".dialog-context")!;
      const actions = root.querySelector<HTMLElement>(".dialog-actions")!;
      return {
        headerInset: getComputedStyle(heading).paddingLeft,
        actionsInset: getComputedStyle(actions).paddingTop,
        contextFits: context.scrollWidth <= context.clientWidth,
        bodyFits: body.scrollWidth <= body.clientWidth,
        contextFont: getComputedStyle(context).fontFamily,
        bodyFont: getComputedStyle(root).fontFamily,
      };
    });
    expect(layout.headerInset).toBe("0px");
    expect(layout.actionsInset).toBe("0px");
    expect(layout.contextFits).toBe(true);
    expect(layout.bodyFits).toBe(true);
    expect(layout.contextFont).toBe(layout.bodyFont);
    await expect(answer).toHaveCSS("outline-offset", "-2px");
  }
});

test("Enter sends a typed answer and Shift+Enter breaks the line", async ({
  page,
}) => {
  const commands = await mockAskHost(page, {
    type: "ui_dialog_request",
    requestId: "ask-enter",
    ui: {
      purpose: "question",
      kind: "input",
      question: "Which URL should the assistant read?",
      allowFreeform: true,
    },
  });
  await page.goto(`/?session=${sessionId}`);
  const answer = page.getByRole("textbox", { name: "Answer" });
  await expect(answer).toBeVisible();

  // Shift+Enter inserts a newline instead of answering.
  await answer.fill("first line");
  await answer.press("Shift+Enter");
  await answer.pressSequentially("second line");
  await expect(answer).toHaveValue("first line\nsecond line");
  await expect
    .poll(() =>
      commands.filter((command) => command.type === "ui_dialog_response"),
    )
    .toEqual([]);

  // Enter sends: no extra Submit click, and the line break travels with it.
  await answer.press("Enter");
  await expect
    .poll(() => commands)
    .toContainEqual({
      type: "ui_dialog_response",
      requestId: "ask-enter",
      answer: {
        values: ["first line\nsecond line"],
        text: "first line\nsecond line",
      },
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
  await page
    .locator(".dialog-actions")
    .getByRole("button", { name: "Cancel", exact: true })
    .click();
  await expect
    .poll(() => commands)
    .toContainEqual({
      type: "ui_dialog_response",
      requestId: "ask-1",
      cancelled: true,
    });
});

// A long option list used to make the overlay taller than the viewport, so the
// card's own actions could not be reached at all. The card is now sized for a
// short list, so the cap is enforced by the tool; an oversized payload still
// stays usable because only the option area scrolls and the actions stay put.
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

test("an oversized option list scrolls inside the body, not the card", async ({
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
  // The card itself never scrolls: only its body does, so the actions and the
  // heading stay where they are.
  expect(
    await card.evaluate((element) => getComputedStyle(element).overflowY),
  ).not.toBe("auto");

  const body = card.locator(".dialog-body");
  const scroll = await body.evaluate((element) => ({
    scrollHeight: element.scrollHeight,
    clientHeight: element.clientHeight,
    overflowY: getComputedStyle(element).overflowY,
  }));
  expect(scroll.overflowY).toBe("auto");
  expect(scroll.scrollHeight).toBeGreaterThan(scroll.clientHeight);

  // The options past the fold are reachable, and the chosen title still travels
  // back in the native shape.
  const last = card.getByRole("button", { name: /Option 20/ });
  await body.evaluate((element) => {
    element.scrollTop = element.scrollHeight;
  });
  await expect(last).toBeInViewport();
  await last.click();
  await expect(card.getByRole("button", { name: "Submit" })).toBeEnabled();
  await card.getByRole("button", { name: "Submit" }).click();
  await expect
    .poll(() => commands)
    .toContainEqual({
      type: "ui_dialog_response",
      requestId: "ask-long",
      answer: { values: ["Option 20"] },
    });
});

test("a choice card shows its countdown when the tool set a deadline", async ({
  page,
}) => {
  await mockAskHost(page, {
    type: "ui_dialog_request",
    requestId: "ask-timeout",
    ui: {
      purpose: "question",
      kind: "input",
      question: "Paste the URL",
      allowFreeform: true,
      timeout: 125,
    },
  });
  await page.goto(`/?session=${sessionId}`);
  const card = page.getByRole("dialog", { name: "Paste the URL" });
  const countdown = card.locator(".dialog-countdown");
  await expect(countdown).toBeVisible();
  // A plugin deadline is always shown, and it counts down instead of showing a
  // static budget the user has to interpret.
  await expect(countdown).toContainText("2:0");
  const before = await countdown.textContent();
  await expect
    .poll(() => countdown.textContent(), { timeout: 4_000 })
    .not.toBe(before);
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
