import { expect, test, type Page } from "@playwright/test";

const A = "session-a";
const B = "session-b";

// Long provider payload without natural break points, like the 503 account
// error that pushed the close control off a narrow mobile viewport.
const LONG_ERROR =
  'http error 503: {"error":{"code":"no_healthy_account","message":"\\u003chtml\\u003e\\u003chead\\u003e\\u003ctitle\\u003eAuthorization Required\\u003c/title\\u003e\\u003c/head\\u003e\\u003cbody\\u003e\\u003ch1\\u003eAuthorization Required\\u003c/h1\\u003e\\u003c/body\\u003e\\u003c/html\\u003e"}}';

const commands = [
  "get_state",
  "get_messages",
  "get_queue",
  "prompt",
  "set_model",
  "set_thinking_level",
  "get_available_models",
  "get_available_thinking_levels",
];
const capabilities = {
  protocol: "rpi",
  supportedCommands: commands,
  supportedActions: ["projects"],
  parityComplete: false,
};

function sessionSummary(id: string) {
  return {
    sessionId: id,
    projectId: "project-a",
    title: `Session ${id}`,
    status: "ready",
    createdAt: 1_800_000_000_000,
    updatedAt: 1_800_000_000_100,
    lastSeq: 1,
    error: null,
    latestSettlement: null,
    pinned: false,
    archived: false,
  };
}

async function mockHost(
  page: Page,
  options: {
    settlementError?: string;
    failingOpen?: Record<string, string>;
    onOpen?: (id: string) => void;
  } = {},
) {
  await page.route("**/api/v1/**", async (route) => {
    const request = route.request();
    const { pathname } = new URL(request.url());
    if (pathname === "/api/v1/auth")
      return route.fulfill({
        json: { required: false, authenticated: true },
      });
    if (pathname === "/api/v1/capabilities")
      return route.fulfill({ json: capabilities });
    if (pathname === "/api/v1/projects")
      return route.fulfill({
        json: {
          projects: [
            {
              id: "project-a",
              name: "ThinkPad",
              path: "/mock/project",
              archived: false,
            },
          ],
          defaultProjectId: "project-a",
          projectsRoot: "/mock",
        },
      });
    if (pathname === "/api/v1/sessions" && request.method() === "GET")
      return route.fulfill({
        json: { sessions: [sessionSummary(A), sessionSummary(B)] },
      });

    const match = pathname.match(/^\/api\/v1\/sessions\/([^/]+)\/(.*)$/);
    if (!match) return route.fulfill({ json: {} });
    const [, id, sub] = match;

    if (sub === "open") {
      options.onOpen?.(id);
      const failure = options.failingOpen?.[id];
      if (failure)
        return route.fulfill({ status: 503, json: { error: failure } });
      return route.fulfill({ json: sessionSummary(id) });
    }
    if (sub === "snapshot")
      return route.fulfill({
        json: {
          sessionId: id,
          status: "ready",
          messages: [],
          events: [],
          lastSeq: 1,
          total: 0,
          truncated: false,
          hasMore: false,
          pendingResume: false,
          pendingDialogs: [],
          supportedCommands: commands,
          ...(id === A && options.settlementError
            ? {
                latestSettlement: {
                  outcome: "failed",
                  error: options.settlementError,
                },
              }
            : {}),
        },
      });
    if (sub === "events") {
      // Keep the stream pending so EventSource does not immediately retry and
      // flip the toolbar status to `reconnecting`.
      return await new Promise<void>((resolve) => {
        const close = () => resolve();
        request.frame()?.page()?.once("close", close);
        setTimeout(close, 20_000);
      }).then(() =>
        route
          .fulfill({
            contentType: "text/event-stream",
            body: "retry: 60000\n\n",
          })
          .catch(() => undefined),
      );
    }
    if (sub === "commands") {
      const body = request.postDataJSON() as { type?: string };
      const data: Record<string, unknown> =
        body.type === "get_state"
          ? { modelId: "mock", provider: "offline", thinkingLevel: "off" }
          : body.type === "get_queue"
            ? { items: [], count: 0 }
            : body.type === "get_available_models"
              ? { models: [] }
              : body.type === "get_available_thinking_levels"
                ? { levels: ["off", "high"] }
                : {};
      return route.fulfill({
        json: {
          type: "response",
          command: body.type ?? "",
          success: true,
          data,
        },
      });
    }
    return route.fulfill({ json: sessionSummary(id) });
  });
}

for (const viewport of [
  { width: 390, height: 844 },
  { width: 1280, height: 800 },
]) {
  test(`generic error banner keeps one right close button inside a ${viewport.width}px viewport`, async ({
    page,
  }) => {
    await page.setViewportSize(viewport);
    await page.addInitScript(() =>
      localStorage.setItem("rpi-web-language", "en"),
    );
    await mockHost(page, { settlementError: LONG_ERROR });
    await page.goto(`/?session=${A}`);

    const banner = page.locator(".error-banner").filter({ hasText: "503" });
    await expect(banner).toBeVisible();
    const buttons = banner.getByRole("button");
    await expect(buttons).toHaveCount(1);
    const close = banner.getByRole("button", { name: "Dismiss", exact: true });
    await expect(close).toBeVisible();
    await expect(banner).toHaveAttribute("role", "alert");

    const [bannerBox, textBox, closeBox] = await Promise.all([
      banner.boundingBox(),
      banner.locator("span").boundingBox(),
      close.boundingBox(),
    ]);
    expect(bannerBox!.x + bannerBox!.width).toBeLessThanOrEqual(viewport.width);
    expect(await banner.evaluate((el) => el.scrollWidth)).toBeLessThanOrEqual(
      viewport.width,
    );
    expect(textBox!.x + textBox!.width).toBeLessThanOrEqual(closeBox!.x);
    expect(closeBox!.x + closeBox!.width).toBeLessThanOrEqual(
      bannerBox!.x + bannerBox!.width,
    );

    await close.click();
    await expect(banner).toHaveCount(0);
  });
}

test("connection failure banner keeps close on mobile and re-arms on session revisit", async ({
  page,
}) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await page.addInitScript(() =>
    localStorage.setItem("rpi-web-language", "zh"),
  );
  let openCalls = 0;
  const failures: Record<string, string> = { [A]: LONG_ERROR };
  await mockHost(page, {
    failingOpen: failures,
    onOpen: (id) => {
      if (id === A) openCalls += 1;
    },
  });
  await page.goto(`/?session=${A}`);

  const banner = page.locator(".error-banner");
  await expect(banner).toContainText("503");
  const close = banner.getByRole("button", { name: "关闭提示", exact: true });
  const retry = banner.getByRole("button", { name: "重试连接", exact: true });
  await expect(close).toBeVisible();
  await expect(retry).toBeVisible();

  // Close sits at the right edge inside the mobile viewport, after the text.
  const [bannerBox, textBox, closeBox] = await Promise.all([
    banner.boundingBox(),
    banner.locator("span").boundingBox(),
    close.boundingBox(),
  ]);
  expect(await banner.evaluate((el) => el.scrollWidth)).toBeLessThanOrEqual(
    390,
  );
  expect(textBox!.x + textBox!.width).toBeLessThanOrEqual(closeBox!.x);
  expect(closeBox!.x + closeBox!.width).toBeLessThanOrEqual(
    bannerBox!.x + bannerBox!.width,
  );

  const opensBeforeDismiss = openCalls;
  await close.click();
  await expect(banner).toHaveCount(0);
  // Dismissing hides the notice only: it does not reconnect on the user's
  // behalf, and the offline indicator still reflects the failed connection.
  await page.waitForTimeout(300);
  expect(openCalls).toBe(opensBeforeDismiss);
  await expect(page.locator(".connection")).toHaveClass(/offline/);
  await expect(
    page.locator(".toolbar").getByRole("button", { name: "重试连接" }),
  ).toBeVisible();

  // Revisiting the session runs a fresh open attempt, so a still-failing host
  // shows a closable notice again (the repeated text is deduplicated to the
  // generic label, which must also carry its own close button).
  await page.getByRole("button", { name: "切换会话", exact: true }).click();
  await page
    .locator(".mobile-session-option", { hasText: "Session session-b" })
    .click();
  await expect(page.locator(".error-banner")).toHaveCount(0);
  await page.getByRole("button", { name: "切换会话", exact: true }).click();
  await page
    .locator(".mobile-session-option", { hasText: "Session session-a" })
    .click();
  const genericConnectionBanner = page
    .locator(".error-banner")
    .filter({ hasText: "连接失败" });
  await expect(genericConnectionBanner).toBeVisible();
  await expect(
    genericConnectionBanner.getByRole("button", {
      name: "关闭提示",
      exact: true,
    }),
  ).toBeVisible();
  await genericConnectionBanner
    .getByRole("button", { name: "关闭提示", exact: true })
    .click();
  await expect(page.locator(".error-banner")).toHaveCount(0);

  // A genuinely new failure on a later visit still surfaces its detail and
  // close control even after earlier dismissals.
  failures[A] = "second distinct failure";
  await page.getByRole("button", { name: "切换会话", exact: true }).click();
  await page
    .locator(".mobile-session-option", { hasText: "Session session-b" })
    .click();
  await page.getByRole("button", { name: "切换会话", exact: true }).click();
  await page
    .locator(".mobile-session-option", { hasText: "Session session-a" })
    .click();
  await expect(banner).toContainText("second distinct failure");
  await expect(retry).toBeVisible();
  await expect(close).toBeVisible();
  await close.click();
  await expect(banner).toHaveCount(0);
});

test("dismissing one error banner does not swallow a later run error", async ({
  page,
}) => {
  await page.addInitScript(() =>
    localStorage.setItem("rpi-web-language", "en"),
  );
  await mockHost(page, { settlementError: "model quota exhausted" });
  await page.goto(`/?session=${A}`);

  const banner = page.locator(".error-banner");
  await expect(banner).toContainText("model quota exhausted");
  await expect(
    banner.getByRole("button", { name: "Dismiss", exact: true }),
  ).toHaveCount(1);
  await banner.getByRole("button", { name: "Dismiss", exact: true }).click();
  await expect(banner).toHaveCount(0);

  // A different session with its own failure still surfaces its banner with a
  // working close button.
  await page.getByText("Session session-b", { exact: true }).first().click();
  await expect(banner).toHaveCount(0);
});
