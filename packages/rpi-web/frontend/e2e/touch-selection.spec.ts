/* Regression coverage for touch text selection and tap feedback: taps on rows
   and tool cards must not paint a blue selection block or leave a latched
   hover/press highlight, while deliberate text selection inside messages and
   command output still works. */
import { devices, expect, test, type Page } from "@playwright/test";

const sessionId = "session-1";
const capabilities = {
  protocol: "rpi",
  version: "9.9.9",
  piCompatibilityTarget: "1.2.0",
  supportedCommands: [
    "get_state",
    "get_messages",
    "prompt",
    "set_model",
    "set_thinking_level",
  ],
  supportedActions: ["projects", "create_project"],
  parityComplete: false,
};
const session = {
  sessionId,
  projectId: "project-a",
  title: "Selection regression",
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
          messages: [
            {
              role: "user",
              entryId: "message-1",
              content: [{ type: "text", text: "Selectable user text" }],
              timestamp: 1,
            },
            {
              role: "assistant",
              timestamp: 2,
              content: [
                {
                  type: "toolCall",
                  id: "call-1",
                  name: "bash",
                  arguments: { command: "cd /home/ubuntu/work/rpi-extension" },
                },
              ],
            },
            {
              role: "toolResult",
              toolCallId: "call-1",
              toolName: "bash",
              isError: false,
              content: [{ type: "text", text: "done" }],
              timestamp: 3,
            },
          ],
          events: [],
          lastSeq: 3,
          leafId: "message-2",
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
      if (body.type === "get_state")
        return route.fulfill({
          json: response(
            { modelId: "remembered", provider: "remembered" },
            body.type,
          ),
        });
      if (body.type === "get_history")
        return route.fulfill({
          json: response(
            { records: [], total: 0, hasMore: false, openOperations: [] },
            body.type,
          ),
        });
      if (body.type === "get_queue")
        return route.fulfill({
          json: response({ items: [], count: 0 }, body.type),
        });
      return route.fulfill({ json: response({}, body.type) });
    }
    return route.fulfill({ json: response({}) });
  });
}

test.use({ ...devices["Pixel 5"] });

function focusedControl(page: Page) {
  return page.evaluate(() => {
    const element = document.activeElement;
    return element instanceof HTMLElement && element !== document.body
      ? element.className || element.tagName
      : null;
  });
}

function focusVisibleCount(page: Page) {
  return page.evaluate(
    () => document.querySelectorAll(":focus-visible").length,
  );
}

function sendButtonStyle(page: Page) {
  return page.locator(".composer-controls .send-button").evaluate((button) => {
    const style = getComputedStyle(button);
    return { background: style.backgroundColor, disabled: button.disabled };
  });
}

test("mobile taps on transcript rows do not create text selections", async ({
  page,
}) => {
  await mockHost(page);
  await page.goto(`/?session=${sessionId}`);

  const summary = page.locator(".tool-card > summary").first();
  await expect(summary).toContainText("bash");
  await summary.click();

  const state = await page.evaluate(() => {
    const style = (selector: string) => {
      const element = document.querySelector(selector);
      if (!element) return null;
      const computed = getComputedStyle(element);
      return {
        select: computed.userSelect || computed.webkitUserSelect,
        tapHighlight: computed.webkitTapHighlightColor,
      };
    };
    return {
      selection: String(window.getSelection() ?? ""),
      body: style("body"),
      message: style(".message-body"),
      command: style(".shell-command-code"),
      summary: style(".tool-card > summary"),
    };
  });

  expect(state.selection).toBe("");
  expect(state.body?.select).toBe("none");
  expect(state.summary?.select).toBe("none");
  expect(state.summary?.tapHighlight).toBe("rgba(0, 0, 0, 0)");
  // Copyable text remains explicitly selectable.
  expect(state.message?.select).toBe("text");
  expect(state.command?.select).toBe("text");
});

test("mobile taps leave no focus highlight on rows", async ({ page }) => {
  await mockHost(page);
  await page.addInitScript(() => {
    localStorage.setItem("rpi-web-language", "en");
  });
  await page.goto(`/?session=${sessionId}`);

  await page.getByRole("button", { name: "Toggle sidebar" }).tap();
  const projectName = page.locator(".project-name").first();
  const projectRow = page.locator(".project-group-header").first();
  await expect(projectName).toContainText("task");

  const baseline = await projectRow.evaluate(
    (element) => getComputedStyle(element).backgroundColor,
  );
  await projectName.tap();
  await expect(projectRow).toHaveCSS("background-color", baseline);
  await expect.poll(() => focusedControl(page)).toBeNull();
  await expect.poll(() => focusVisibleCount(page)).toBe(0);
  await expect(projectName).not.toHaveCSS("opacity", "0.78");

  await projectName.tap();
  await expect(projectRow).toHaveCSS("background-color", baseline);
  await expect.poll(() => focusedControl(page)).toBeNull();
  await expect.poll(() => focusVisibleCount(page)).toBe(0);

  await page.getByRole("button", { name: "Close sidebar" }).tap();
  const summary = page.locator(".tool-card > summary").first();
  await expect(summary).toContainText("bash");
  await summary.tap();
  await expect.poll(() => focusedControl(page)).toBeNull();
  await expect.poll(() => focusVisibleCount(page)).toBe(0);

  await page.keyboard.press("Tab");
  expect(await focusedControl(page)).not.toBeNull();
  expect(await focusVisibleCount(page)).toBe(1);
});

test("a pending touch reset preserves subsequent keyboard focus", async ({ page }) => {
  await mockHost(page);
  const now = new Date("2026-01-01T00:00:00Z");
  await page.clock.install({ time: now });
  await page.clock.pauseAt(now);
  await page.goto(`/?session=${sessionId}`);
  // Let Tab land on the same control before the pending pointerup frame.
  // A touch that becomes a scroll has no compatibility click.
  await page.evaluate(() => {
    const before = document.createElement("button");
    const target = document.createElement("button");
    target.id = "touch-to-keyboard";
    document.body.append(before, target);
    for (const type of ["pointerdown", "pointerup"]) {
      target.dispatchEvent(new PointerEvent(type, { pointerType: "touch", bubbles: true }));
    }
    before.focus();
  });
  await page.keyboard.press("Tab");
  const target = page.locator("#touch-to-keyboard");
  await expect(target).toBeFocused();
  await page.clock.runFor(120);
  await expect(target).toBeFocused();
  expect(await focusVisibleCount(page)).toBe(1);
});

test("mobile taps clear latched hover and active press highlights within 0.5s", async ({
  browser,
  browserName,
  baseURL,
}) => {
  test.skip(
    browserName !== "chromium",
    "Native touch and forced pseudo-states use Chromium CDP",
  );
  const context = await browser.newContext({
    baseURL,
    ...devices["Pixel 5"],
  });
  const page = await context.newPage();
  await mockHost(page);
  await page.addInitScript(() => {
    localStorage.setItem("rpi-web-language", "en");
  });
  const cdp = await context.newCDPSession(page);
  try {
    await page.goto(`/?session=${sessionId}`);
    await page.getByRole("button", { name: "Toggle sidebar" }).tap();
    const projectRow = page.locator(".project-group-header").first();
    const projectName = page.locator(".project-name").first();
    const summary = page.locator(".tool-card > summary").first();
    const baseline = await projectRow.evaluate(
      (element) => getComputedStyle(element).backgroundColor,
    );

    // Expand, then collapse; force :hover/:active to simulate the Android
    // WebView/WebKit latched pseudo-states that leave the grey residue.
    await projectName.tap();
    await cdp.send("DOM.enable");
    await cdp.send("CSS.enable");
    const doc = await cdp.send("DOM.getDocument", { depth: -1 });
    const rowNode = await cdp.send("DOM.querySelector", {
      nodeId: doc.root.nodeId,
      selector: ".project-group-header",
    });
    await cdp.send("CSS.forcePseudoState", {
      nodeId: rowNode.nodeId,
      forcedPseudoClasses: ["hover", "active"],
    });
    expect(await projectRow.evaluate((el) => el.matches(":hover"))).toBe(true);
    await projectName.tap();
    await expect(projectRow).toHaveCSS("background-color", baseline);
    await expect(projectName).not.toHaveCSS("opacity", "0.78");
    await expect.poll(() => focusedControl(page)).toBeNull();
    await expect.poll(() => focusVisibleCount(page)).toBe(0);
    await cdp.send("CSS.forcePseudoState", {
      nodeId: rowNode.nodeId,
      forcedPseudoClasses: [],
    });

    await page.getByRole("button", { name: "Close sidebar" }).tap();
    await summary.tap();
    const summaryNode = await cdp.send("DOM.querySelector", {
      nodeId: doc.root.nodeId,
      selector: ".tool-card > summary",
    });
    await cdp.send("CSS.forcePseudoState", {
      nodeId: summaryNode.nodeId,
      forcedPseudoClasses: ["hover", "active"],
    });
    const summaryBaseline = await summary.evaluate(
      (element) => getComputedStyle(element).backgroundColor,
    );
    await cdp.send("CSS.forcePseudoState", {
      nodeId: summaryNode.nodeId,
      forcedPseudoClasses: [],
    });
    await summary.tap();
    await expect(summary).toHaveCSS("background-color", summaryBaseline);
    await expect.poll(() => focusedControl(page)).toBeNull();
    await expect.poll(() => focusVisibleCount(page)).toBe(0);
  } finally {
    await cdp.detach();
    await context.close();
  }
});

test("mouse hover on a focused message copy button stays visible", async ({
  page,
}) => {
  await page.goto(`/?session=${sessionId}`);
  await page.evaluate(() => {
    const message = document.createElement("div");
    message.className = "message";
    message.id = "probe-message";
    const button = document.createElement("button");
    button.className = "message-copy";
    button.textContent = "copy";
    message.appendChild(button);
    document.body.appendChild(message);
  });
  const copy = page.locator("#probe-message .message-copy");
  await copy.click();
  await copy.hover();
  await expect(copy).toHaveCSS("opacity", "1");
});

test("mouse hover on a focused project header keeps its menu trigger visible", async ({
  page,
}) => {
  await page.goto(`/?session=${sessionId}`);
  await page.evaluate(() => {
    const header = document.createElement("div");
    header.className = "project-group-header";
    header.id = "probe-header";
    const trigger = document.createElement("button");
    trigger.className = "project-menu-trigger";
    trigger.setAttribute("aria-expanded", "true");
    trigger.textContent = "menu";
    header.appendChild(trigger);
    document.body.appendChild(header);
  });
  const trigger = page.locator("#probe-header .project-menu-trigger");
  await trigger.click();
  await expect(trigger).toHaveCSS("opacity", "1");
});

test("a restored draft turns the send button ready as soon as it is enabled", async ({
  page,
}) => {
  await page.addInitScript((id) => {
    localStorage.setItem("rpi-web-language", "en");
    localStorage.setItem(
      `rpi-web-session-runtime:${location.origin}:${id}`,
      JSON.stringify({
        provider: "remembered",
        modelId: "remembered",
        thinkingLevel: "high",
      }),
    );
    localStorage.setItem(
      "rpi-session-drafts",
      JSON.stringify({ [id]: "改动后pr" }),
    );
  }, sessionId);
  await mockHost(page);
  await page.goto(`/?session=${sessionId}`);

  const composer = page.locator(".composer textarea");
  const send = page.locator(".composer-controls .send-button");
  await expect(composer).toHaveValue("改动后pr");
  await expect(send).toBeEnabled();
  const state = await sendButtonStyle(page);
  expect(state.background).not.toBe("rgb(41, 41, 39)");
  expect(state.disabled).toBe(false);

  await send.tap();
  await expect(composer).toHaveValue("");
});

test("touch tap residue suppression does not repaint unrelated overlay layers", async ({
  browserName,
  page,
}) => {
  test.skip(
    browserName !== "chromium",
    "Native touch and forced pseudo-states use Chromium CDP",
  );
  await mockHost(page);
  await page.addInitScript(() => {
    localStorage.setItem("rpi-web-language", "en");
  });
  await page.goto(`/?session=${sessionId}`);
  // Keep the sidebar mounted (mobile CSS hides it rather than unmounting on
  // close) so its translucent surface is exercised by the same touch input.
  await page.getByRole("button", { name: "Toggle sidebar" }).tap();
  const sidebar = page.locator(".sidebar");
  const baselineSidebar = await sidebar.evaluate(
    (el) => getComputedStyle(el).backgroundColor,
  );
  expect(baselineSidebar).not.toBe("rgba(0, 0, 0, 0)");
  await page.getByRole("button", { name: "Close sidebar" }).tap();

  // Open the mobile session sheet and touch an option inside it: the dimming
  // backdrop and translucent sidebar must keep their paint while the tapped
  // row loses its press highlight. A document-wide `:hover`/`:active` override
  // would blank both backdrops on touch input, causing layers to show through.
  await page.getByRole("button", { name: "Switch session" }).tap();
  const backdrop = page.locator(".mobile-session-backdrop");
  await expect(backdrop).toBeVisible();
  const baselineBackdrop = await backdrop.evaluate(
    (el) => getComputedStyle(el).backgroundColor,
  );
  expect(baselineBackdrop).toMatch(/^rgba\(17, 19, 24, 0\.33/);

  // Force the WebView-style latched hover/active on the backdrop itself while
  // tapping an option in the sheet, then verify the dimming layer survives.
  const cdp = await page.context().newCDPSession(page);
  try {
    await cdp.send("DOM.enable");
    await cdp.send("CSS.enable");
    const doc = await cdp.send("DOM.getDocument", { depth: -1 });
    const backdropNode = await cdp.send("DOM.querySelector", {
      nodeId: doc.root.nodeId,
      selector: ".mobile-session-backdrop",
    });
    await cdp.send("CSS.forcePseudoState", {
      nodeId: backdropNode.nodeId,
      forcedPseudoClasses: ["hover", "active"],
    });

    const option = page.locator(".mobile-session-option").first();
    await expect(option).toBeVisible();
    // Dispatch a touch pointer sequence without activating the option: tapping
    // a session switches away and closes the sheet, while a touch that starts
    // on an option and ends elsewhere leaves the sheet open with latched hover.
    await page.evaluate(() => {
      const el = document.querySelector(".mobile-session-option")!;
      const rect = el.getBoundingClientRect();
      const x = rect.left + rect.width / 2;
      const y = rect.top + rect.height / 2;
      el.dispatchEvent(
        new PointerEvent("pointerdown", {
          bubbles: true,
          pointerType: "touch",
          clientX: x,
          clientY: y,
        }),
      );
      el.dispatchEvent(
        new PointerEvent("pointerup", {
          bubbles: true,
          pointerType: "touch",
          clientX: x,
          clientY: y,
        }),
      );
    });
    await expect(backdrop).toHaveCSS("background-color", baselineBackdrop);
  } finally {
    await cdp.detach();
  }
});
