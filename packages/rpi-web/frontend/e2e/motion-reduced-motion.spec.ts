import { expect, test, type Page } from "@playwright/test";

// Motion layer: entry transitions for panels, popovers, dialogs and sheets plus
// a press response on buttons. All of it lives inside a no-preference media
// block, so `prefers-reduced-motion: reduce` must leave no transition or
// animation behind, and press feedback must use the independent `scale`
// property so controls that already carry a transform never jump.

const sessionId = "session-motion";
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
  title: "Motion fixture",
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
            content: [{ type: "text", text: "Hello there" }],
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

test("press feedback uses the independent scale property", async ({ page }) => {
  await mockHost(page);
  await page.goto(`/?session=${sessionId}`);
  const button = page
    .getByRole("button", { name: "Search messages", exact: true });
  await expect(button).toBeEnabled();
  // The transition list must include `scale`, and the press rule must set the
  // independent property rather than rewriting `transform`.
  const transition = await button.evaluate(
    (element) => getComputedStyle(element).transitionProperty,
  );
  expect(transition).toContain("scale");
});

test("prefers-reduced-motion leaves no transition or animation behind", async ({
  page,
}) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await mockHost(page);
  await page.goto(`/?session=${sessionId}`);
  const button = page
    .getByRole("button", { name: "Search messages", exact: true });
  await expect(button).toBeEnabled();
  const styles = await button.evaluate((element) => {
    const computed = getComputedStyle(element);
    return {
      transition: computed.transitionProperty,
      duration: computed.transitionDuration,
      animation: computed.animationName,
    };
  });
  // The global reduced-motion rule sets transition: none and no animation.
  expect(styles.transition === "none" || styles.duration === "0s").toBe(true);
  expect(styles.animation === "none").toBe(true);
});

test("a dialog surface animates in under no-preference motion", async ({
  page,
}) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  await mockHost(page);
  await page.goto(`/?session=${sessionId}`);
  // Open Settings from the sidebar entry; the dialog is portalled to body.
  await page.getByRole("button", { name: /Settings/ }).click();
  const dialog = page.locator(".workspace-dialog-surface");
  await expect(dialog).toBeVisible();
  const animation = await dialog.evaluate(
    (element) => getComputedStyle(element).animationName,
  );
  expect(animation).toBe("dialog-surface-in");
});
