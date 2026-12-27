/* Phone layout regressions: the composer must sit on the visible bottom edge
   while a soft keyboard is open, and an opening message must read from the top
   of the transcript instead of being pushed down onto the composer. */
import { devices, expect, test, type Page } from "@playwright/test";

const sessionId = "session-1";
const capabilities = {
  protocol: "rpi",
  version: "9.9.9",
  piCompatibilityTarget: "1.2.0",
  supportedCommands: [
    "get_state",
    "get_messages",
    "get_queue",
    "prompt",
    "abort",
    "set_model",
    "set_thinking_level",
    "get_available_models",
    "get_available_thinking_levels",
  ],
  supportedActions: ["projects", "queue", "queue_status"],
  parityComplete: false,
};
const session = {
  sessionId,
  projectId: "project-a",
  title: "Mock session",
  tags: [],
  status: "ready",
  createdAt: 1_800_000_000_000,
  updatedAt: 1_800_000_000_100,
  lastSeq: 4,
  error: null,
  relation: null,
  parentSessionId: null,
  forkEntryId: null,
  latestSettlement: null,
};
const response = (data: unknown, command = "mock") => ({
  type: "response",
  command,
  success: true,
  data,
});

async function mockHost(page: Page, messages: unknown[]) {
  await page.route("**/api/v1/**", (route) => {
    const { pathname } = new URL(route.request().url());
    if (pathname === "/api/v1/auth")
      return route.fulfill({ json: { required: false, authenticated: true } });
    if (pathname === "/api/v1/capabilities")
      return route.fulfill({ json: capabilities });
    if (pathname === "/api/v1/projects")
      return route.fulfill({
        json: {
          projects: [
            {
              id: "project-a",
              name: "pi-rust",
              path: "/workspace/pi-rust",
              archived: false,
            },
          ],
          defaultProjectId: "project-a",
          projectsRoot: "/workspace/projects",
        },
      });
    if (pathname === "/api/v1/sessions/metadata/batch")
      return route.fulfill({
        json: { updated: [], updatedSessions: [], skipped: [] },
      });
    if (pathname === "/api/v1/sessions")
      return route.fulfill({
        json: { sessions: [{ ...session, pinned: false, archived: false }] },
      });
    if (pathname === `/api/v1/sessions/${sessionId}/snapshot`)
      return route.fulfill({
        json: {
          sessionId,
          messages,
          history: {
            records: [],
            total: 0,
            limit: 100,
            hasMore: false,
            firstSeq: 0,
            lastSeq: 0,
            openOperations: [],
          },
          events: [],
          lastSeq: 4,
          leafId: "leaf-1",
          pendingResume: false,
        },
      });
    if (pathname.endsWith("/events"))
      return route.fulfill({
        status: 200,
        contentType: "text/event-stream",
        body: 'event: ready\ndata: {"type":"ready"}\n\n',
      });
    if (pathname === `/api/v1/sessions/${sessionId}/commands`) {
      const body = route.request().postDataJSON() as { type?: string } | null;
      const command = body?.type ?? "mock";
      if (command === "get_available_models")
        return route.fulfill({
          json: response(
            {
              models: [
                {
                  id: "hy4-flash-free",
                  provider: "workbuddy-cn",
                  name: "Hy4 Flash Free",
                  contextWindow: 960_000,
                },
              ],
            },
            command,
          ),
        });
      if (command === "get_available_thinking_levels")
        return route.fulfill({
          json: response({ levels: ["minimal", "high"] }, command),
        });
      if (command === "get_state")
        return route.fulfill({
          json: response(
            {
              sessionId,
              leafId: "leaf-1",
              queue: { steeringCount: 0, followUpCount: 0 },
              stats: {
                messageCount: 0,
                cachedTokens: 0,
                uncachedTokens: 0,
                totalTokens: 0,
                costTotal: 0,
              },
            },
            command,
          ),
        });
      return route.fulfill({
        json: response({ messages: [], total: 0, hasMore: false }, command),
      });
    }
    return route.fulfill({ json: {} });
  });
}

test("a soft keyboard leaves no blank band under the composer", async ({
  browser,
}) => {
  const context = await browser.newContext({
    ...devices["Pixel 5"],
    viewport: { width: 390, height: 844 },
  });
  const page = await context.newPage();
  try {
    await mockHost(page, []);
    await page.goto(`/?session=${sessionId}`);
    const composerArea = page.locator(".composer-area");
    await expect(composerArea).toBeVisible();
    await expect
      .poll(() =>
        composerArea.evaluate((node) => node.getBoundingClientRect().bottom),
      )
      .toBeGreaterThan(0);

    // Chromium on Android keeps the layout viewport at the full screen and
    // shrinks only the visual viewport. Reproduce that exact shape: the keyboard
    // covers the bottom 344px, the visual viewport stays top-anchored at scale 1.
    await page.evaluate(() => {
      const viewport = window.visualViewport!;
      Object.defineProperty(viewport, "height", {
        configurable: true,
        get: () => 500,
      });
      Object.defineProperty(viewport, "offsetTop", {
        configurable: true,
        get: () => 0,
      });
      viewport.dispatchEvent(new Event("resize"));
    });

    // The shell follows the visible area, so the composer's bottom edge lands on
    // the keyboard instead of stopping above a tall empty band.
    await expect
      .poll(() =>
        page.evaluate(() =>
          Math.round(
            document.querySelector(".workspace")!.getBoundingClientRect()
              .bottom,
          ),
        ),
      )
      .toBe(500);
    await expect
      .poll(() =>
        composerArea.evaluate((node) =>
          Math.round(node.getBoundingClientRect().bottom),
        ),
      )
      .toBe(500);
    await expect
      .poll(() =>
        page.evaluate(() =>
          Math.round(
            document.querySelector(".composer")!.getBoundingClientRect().bottom,
          ),
        ),
      )
      .toBeLessThanOrEqual(500);
  } finally {
    await context.close();
  }
});

test("a live opening message reads from the toolbar, not the composer", async ({
  browser,
}) => {
  const context = await browser.newContext({
    ...devices["Pixel 5"],
    viewport: { width: 390, height: 844 },
  });
  const page = await context.newPage();
  try {
    await mockHost(page, [
      {
        role: "user",
        entryId: "opening-message",
        content: [{ type: "text", text: "hi" }],
        timestamp: 1,
      },
    ]);
    await page.goto(`/?session=${sessionId}`);
    const transcript = page.locator(".transcript");
    await expect(transcript).toHaveAttribute("data-live-tail", "true");
    await expect(page.getByText("hi", { exact: true })).toBeVisible();

    const geometry = await page.evaluate(() => {
      const box = (selector: string) => {
        const node = document.querySelector(selector);
        return node ? node.getBoundingClientRect() : null;
      };
      const first = document.querySelector(".message-list > *");
      return {
        toolbarBottom: box(".toolbar")?.bottom ?? 0,
        firstTop: first?.getBoundingClientRect().top ?? 0,
        composerTop: box(".composer-area")?.top ?? 0,
        transcriptBottom: box(".transcript")?.bottom ?? 0,
      };
    });

    // Under the toolbar, with breathing room, and far from the composer: the
    // whole transcript pane is no longer collapsed to the bottom.
    expect(geometry.firstTop).toBeLessThan(geometry.toolbarBottom + 80);
    expect(geometry.composerTop - geometry.firstTop).toBeGreaterThan(200);
    // The list still fills the pane so the working indicator stays anchored to
    // the transcript's bottom edge rather than floating under the last row.
    const fill = await page.evaluate(() => {
      const transcript = document.querySelector(".transcript") as HTMLElement;
      const list = document.querySelector(".message-list") as HTMLElement;
      const style = getComputedStyle(transcript);
      const content =
        transcript.clientHeight -
        parseFloat(style.paddingTop) -
        parseFloat(style.paddingBottom);
      return { content, list: list.getBoundingClientRect().height };
    });
    expect(fill.list).toBeGreaterThanOrEqual(fill.content - 1);
  } finally {
    await context.close();
  }
});

async function shrinkViewport(page: Page, height = 500) {
  await page.evaluate((visibleHeight) => {
    const viewport = window.visualViewport!;
    Object.defineProperty(viewport, "height", {
      configurable: true,
      get: () => visibleHeight,
    });
    Object.defineProperty(viewport, "offsetTop", {
      configurable: true,
      get: () => 0,
    });
    viewport.dispatchEvent(new Event("resize"));
  }, height);
}

test("a long draft and attachments keep the send button and metrics visible", async ({
  browser,
}) => {
  const context = await browser.newContext({
    ...devices["Pixel 5"],
    viewport: { width: 390, height: 844 },
  });
  const page = await context.newPage();
  try {
    await mockHost(page, []);
    await page.route("**/api/v1/projects/*/upload", async (route) => {
      const name = "screenshot.jpg";
      await route.fulfill({
        json: {
          name,
          path: `.rpi/uploads/${name}`,
          size: 10,
        },
      });
    });
    await page.goto(`/?session=${sessionId}`);
    await expect
      .poll(() =>
        page.evaluate(() => document.querySelectorAll(".composer").length),
      )
      .toBe(1);
    await page.locator('input[type="file"]').setInputFiles({
      name: "screenshot.jpg",
      mimeType: "image/jpeg",
      buffer: Buffer.from("x"),
    });
    await expect(page.locator(".composer-attachment")).toBeVisible();
    await page
      .locator(".composer textarea")
      .fill(Array.from({ length: 30 }, (_, i) => `line ${i}`).join("\n"));
    await shrinkViewport(page);

    await expect
      .poll(() =>
        page.evaluate(() =>
          Math.round(
            document.querySelector(".composer-metrics")!.getBoundingClientRect()
              .bottom,
          ),
        ),
      )
      .toBeLessThanOrEqual(500);
    const geometry = await page.evaluate(() => {
      const box = (selector: string) =>
        document.querySelector(selector)!.getBoundingClientRect();
      const attachments = document.querySelector(
        ".composer-attachments",
      ) as HTMLElement;
      return {
        sendBottom: box(".send-button").bottom,
        metricsBottom: box(".composer-metrics").bottom,
        attachmentsBottom: attachments.getBoundingClientRect().bottom,
        transcriptTop: box(".transcript").top,
        attachmentsScrollable:
          attachments.scrollHeight <= attachments.clientHeight + 1 ||
          getComputedStyle(attachments).overflowY === "auto",
      };
    });
    expect(geometry.sendBottom).toBeLessThanOrEqual(500);
    expect(geometry.metricsBottom).toBeLessThanOrEqual(500);
    // The attachment strip never paints over the conversation text.
    expect(geometry.attachmentsBottom).toBeGreaterThan(geometry.transcriptTop);
    expect(geometry.attachmentsScrollable).toBe(true);
  } finally {
    await context.close();
  }
});

test("the slash palette starts at its first command on a keyboard-sized screen", async ({
  browser,
}) => {
  const context = await browser.newContext({
    ...devices["Pixel 5"],
    viewport: { width: 390, height: 844 },
  });
  const page = await context.newPage();
  try {
    await mockHost(page, []);
    await page.goto(`/?session=${sessionId}`);
    await shrinkViewport(page);
    await page.locator(".composer textarea").fill("/");
    const menu = page.locator(".slash-menu");
    await expect(menu).toBeVisible();
    await expect(menu.locator(".slash-item").first()).toContainText("/model");
    await expect(menu.locator(".slash-item").first()).toContainText(
      "switch model",
    );
    await expect(menu.locator(".slash-item").first()).not.toContainText(
      "当前为",
    );
    await expect(menu.locator(".slash-item").nth(1)).toContainText(
      "set thinking level",
    );
    await expect(menu.locator(".slash-item").nth(1)).not.toContainText(
      "当前为",
    );

    const geometry = await page.evaluate(() => {
      const top = document
        .querySelector(".toolbar")!
        .getBoundingClientRect().bottom;
      const first = document
        .querySelector(".slash-item")!
        .getBoundingClientRect();
      const palette = document
        .querySelector(".slash-menu")!
        .getBoundingClientRect();
      return {
        toolbarBottom: top,
        firstTop: first.top,
        paletteTop: palette.top,
      };
    });
    expect(geometry.firstTop).toBeGreaterThanOrEqual(
      geometry.toolbarBottom - 1,
    );
    expect(geometry.paletteTop).toBeGreaterThanOrEqual(
      geometry.toolbarBottom - 1,
    );
  } finally {
    await context.close();
  }
});

test("a soft keyboard hides the empty-state welcome copy", async ({
  browser,
}) => {
  const context = await browser.newContext({
    ...devices["Pixel 5"],
    viewport: { width: 390, height: 844 },
  });
  const page = await context.newPage();
  try {
    await mockHost(page, []);
    await page.goto(`/?session=${sessionId}`);

    const welcome = page.locator(".welcome");
    const suggestions = page.locator(".welcome .suggestions");
    await expect(welcome).toBeVisible();
    await expect(suggestions).toBeVisible();
    await expect(page.locator(".welcome-symbol")).toBeVisible();

    // The keyboard covers the bottom of the layout viewport and shrinks the
    // visual viewport; the composer rises into the welcome block's space.
    await shrinkViewport(page);

    await expect(welcome).toBeHidden();
    await expect(suggestions).toBeHidden();
    await expect(page.locator(".welcome-symbol")).toBeHidden();
    await expect(page.locator(".composer textarea")).toBeVisible();
    await expect(page.locator(".workspace")).toHaveClass(
      /workspace--soft-keyboard/,
    );

    // Closing the keyboard restores the empty-state guidance.
    await page.evaluate(() => {
      const viewport = window.visualViewport!;
      Object.defineProperty(viewport, "height", {
        configurable: true,
        get: () => window.innerHeight,
      });
      viewport.dispatchEvent(new Event("resize"));
    });
    await expect(welcome).toBeVisible();
    await expect(suggestions).toBeVisible();
    await expect(page.locator(".workspace")).not.toHaveClass(
      /workspace--soft-keyboard/,
    );
  } finally {
    await context.close();
  }
});
