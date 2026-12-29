/* Some Android WebViews report `(hover: hover)` while the primary pointer is
   still `(pointer: coarse)` (a stylus or mouse-like input device can set the
   hover bit while the touchscreen stays primary). Hover-only paint then
   latches after a tap and leaves the project row dimmed or the composer's
   attach button with its hover border/fill until the user taps elsewhere.
   Hover paint must require a fine pointer so touch WebViews never receive it,
   while a real mouse keeps its hover feedback. */
import { expect, test, type Page } from "@playwright/test";

const sessionId = "session-1";
const capabilities = {
  protocol: "rpi",
  version: "9.9.9",
  piCompatibilityTarget: "1.2.0",
  supportedCommands: ["get_state", "get_messages"],
  supportedActions: ["projects"],
  parityComplete: false,
};
const session = {
  sessionId,
  projectId: "project-a",
  title: "Hover residue regression",
  status: "ready",
  createdAt: 1_800_000_000_000,
  updatedAt: 1_800_000_000_000,
};
const response = (data: unknown, command = "mock") => ({
  type: "response",
  command,
  success: true,
  data,
});

async function mockHost(page: Page) {
  await page.route("**/api/v1/**", (route) => {
    const { pathname } = new URL(route.request().url());
    if (pathname === "/api/v1/projects")
      return route.fulfill({
        json: {
          projects: [
            { id: "project-a", name: "task", path: "/workspace/task" },
          ],
          defaultProjectId: "project-a",
        },
      });
    if (pathname === "/api/v1/auth")
      return route.fulfill({ json: { required: false, authenticated: true } });
    if (pathname === "/api/v1/capabilities")
      return route.fulfill({ json: capabilities });
    if (pathname === "/api/v1/sessions")
      return route.fulfill({ json: { sessions: [session] } });
    if (pathname === `/api/v1/sessions/${sessionId}/open`)
      return route.fulfill({ json: session });
    if (pathname === `/api/v1/sessions/${sessionId}/snapshot`)
      return route.fulfill({
        json: {
          sessionId,
          messages: [],
          events: [],
          lastSeq: 0,
          leafId: null,
          pendingResume: false,
        },
      });
    if (pathname === `/api/v1/sessions/${sessionId}/events`)
      return route.fulfill({
        status: 200,
        contentType: "text/event-stream",
        body: 'event: ready\ndata: {"type":"ready"}\n\n',
      });
    if (pathname === `/api/v1/sessions/${sessionId}/commands`) {
      const body = route.request().postDataJSON() as { type?: string };
      return route.fulfill({ json: response({}, body.type) });
    }
    return route.fulfill({ json: response({}) });
  });
}

test.use({
  viewport: { width: 393, height: 851 },
  hasTouch: false,
  isMobile: false,
  launchOptions: {
    args: [
      "--blink-settings=primaryHoverType=2,availableHoverTypes=2,primaryPointerType=2,availablePointerTypes=2",
    ],
  },
});

test("hover and coarse pointer latches no residue on rows or composer buttons", async ({
  browserName,
  page,
}) => {
  test.skip(
    browserName !== "chromium",
    "Forced pseudo-states use Chromium CDP and blink-settings",
  );
  await mockHost(page);
  await page.addInitScript(() => {
    localStorage.setItem("rpi-web-language", "en");
  });
  await page.goto(`/?session=${sessionId}`);
  // The emulated WebView state: hover reported, primary pointer coarse.
  expect(await page.evaluate(() => matchMedia("(hover: hover)").matches)).toBe(
    true,
  );
  expect(
    await page.evaluate(() => matchMedia("(pointer: coarse)").matches),
  ).toBe(true);

  await page.getByRole("button", { name: "Toggle sidebar" }).click();
  const projectRow = page.locator(".project-group-header").first();
  await expect(projectRow).toBeVisible();
  const rowBaseline = await projectRow.evaluate(
    (element) => getComputedStyle(element).backgroundColor,
  );
  const attach = page.locator(".composer-attach");
  await expect(attach).toBeVisible();
  const attachBaseline = await attach.evaluate((element) => {
    const style = getComputedStyle(element);
    return {
      background: style.backgroundColor,
      border: style.borderColor,
      color: style.color,
    };
  });

  const cdp = await page.context().newCDPSession(page);
  try {
    await cdp.send("DOM.enable");
    await cdp.send("CSS.enable");
    const doc = await cdp.send("DOM.getDocument", { depth: -1 });
    const force = async (selector: string, classes: string[]) => {
      const node = await cdp.send("DOM.querySelector", {
        nodeId: doc.root.nodeId,
        selector,
      });
      await cdp.send("CSS.forcePseudoState", {
        nodeId: node.nodeId,
        forcedPseudoClasses: classes,
      });
      return node.nodeId;
    };

    // Latched hover/active on the project row must not repaint it.
    const rowNode = await force(".project-group-header", ["hover", "active"]);
    await expect(projectRow).toHaveCSS("background-color", rowBaseline);
    await cdp.send("CSS.forcePseudoState", {
      nodeId: rowNode,
      forcedPseudoClasses: [],
    });

    // The composer's attach button must keep its resting border/fill/colour.
    const attachNode = await force(".composer-attach", ["hover", "active"]);
    const residue = await attach.evaluate((element) => {
      const style = getComputedStyle(element);
      return {
        background: style.backgroundColor,
        border: style.borderColor,
        color: style.color,
      };
    });
    expect(residue).toEqual(attachBaseline);
    await cdp.send("CSS.forcePseudoState", {
      nodeId: attachNode,
      forcedPseudoClasses: [],
    });
  } finally {
    await cdp.detach();
  }
});
