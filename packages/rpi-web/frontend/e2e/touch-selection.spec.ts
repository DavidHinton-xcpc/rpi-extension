/* Regression coverage for touch text selection: taps on rows and tool cards
   must not paint the browser's blue selection block, while deliberate text
   selection inside messages and command output still works. */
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
  await page.route(`**/api/v1/sessions/${sessionId}/commands`, async (route) => {
    const body = route.request().postDataJSON() as { type?: string };
    if (body.type === "set_model" || body.type === "set_thinking_level") {
      await new Promise((resolve) => setTimeout(resolve, 200));
    }
    return route.fallback();
  });
  await mockHost(page);
  await page.goto(`/?session=${sessionId}`);

  const composer = page.locator(".composer textarea");
  const send = page.locator(".composer-controls .send-button");
  await expect(composer).toHaveValue("改动后pr");
  await expect(send).toBeDisabled();
  const idle = await sendButtonStyle(page);
  await expect(send).toBeEnabled();
  const ready = await sendButtonStyle(page);
  expect(ready.background).not.toBe(idle.background);
  expect(ready.disabled).toBe(false);

  await send.tap();
  await expect(composer).toHaveValue("");
});
