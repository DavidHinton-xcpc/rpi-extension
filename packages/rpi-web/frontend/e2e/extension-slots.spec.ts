/* Host-owned plugin slots: an extension registers composer slots, settings
   sections and toolbar buttons through the public bridge; the host renders the
   E1 dock at the composer top-left and never asks the plugin to edit CSS or
   mount into .composer-options. */
import { expect, test, type Page } from "@playwright/test";

const sessionId = "slot-session";
const capabilities = {
  protocol: "rpi",
  version: "9.9.9",
  piCompatibilityTarget: "1.2.0",
  supportedCommands: [
    "get_state",
    "get_messages",
    "get_history",
    "prompt",
    "set_model",
    "set_thinking_level",
  ],
  supportedActions: ["projects", "create_project"],
  parityComplete: false,
  webExtensions: [
    {
      name: "demo-slots",
      title: "Demo Slots",
      version: "1.2.3",
      ui: "/extensions/demo-slots/entry.js",
      apiPrefix: "/api/v1/extensions/demo-slots",
    },
  ],
};
const session = {
  sessionId,
  projectId: "project-a",
  title: "Extension slots",
  status: "ready",
  createdAt: 1_800_000_000_000,
  updatedAt: 1_800_000_000_000,
};

const pluginScript = `
export function register(host) {
  const icon = '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><circle cx="12" cy="12" r="4"/></svg>';
  host.registerSlot({ id: "mic", slot: "composer-1", title: "Dictate", order: 1, mount(button) {
    button.innerHTML = icon;
    button.dataset.pluginMounted = "mic";
    const press = () => button.setAttribute("aria-pressed", button.getAttribute("aria-pressed") === "true" ? "false" : "true");
    button.addEventListener("click", press);
    return () => button.removeEventListener("click", press);
  }});
  host.registerSlot({ id: "polish", slot: "composer-2", title: "Polish", order: 2, mount(button) {
    button.innerHTML = icon;
    button.addEventListener("click", () => { document.body.dataset.polished = "yes"; });
  }});
  host.registerSettingsSection({ id: "api", title: "Endpoint", render(container) {
    const input = document.createElement("input");
    input.dataset.pluginSettings = "endpoint";
    input.value = localStorage.getItem("demo-endpoint") ?? "";
    input.addEventListener("change", () => localStorage.setItem("demo-endpoint", input.value));
    container.appendChild(input);
  }});
  host.registerToolbar({ id: "trace", title: "Trace", icon, onPress() { document.body.dataset.trace = "on"; } });
  document.body.dataset.pluginRegistered = "yes";
}
`;

async function mockHost(page: Page) {
  await page.route("**/api/v1/**", (route) => {
    const { pathname } = new URL(route.request().url());
    const response = (data: unknown, command = "mock") => ({
      type: "response",
      command,
      success: true,
      data,
    });
    if (pathname === "/api/v1/projects")
      return route.fulfill({
        json: {
          projects: [{ id: "project-a", name: "task", path: "/workspace/task" }],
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
      if (body.type === "get_state")
        return route.fulfill({
          json: response({ modelId: "m", provider: "p" }, body.type),
        });
      if (body.type === "get_history")
        return route.fulfill({
          json: response({ records: [], total: 0, hasMore: false }, body.type),
        });
      if (body.type === "get_queue")
        return route.fulfill({
          json: response({ items: [], count: 0 }, body.type),
        });
      return route.fulfill({ json: response({}, body.type) });
    }
    return route.fulfill({ json: response({}) });
  });
  await page.route("**/extensions/demo-slots/entry.js", (route) =>
    route.fulfill({
      status: 200,
      contentType: "text/javascript; charset=utf-8",
      body: pluginScript,
    }),
  );
}

test("an extension registers slots without editing host CSS or .composer-options", async ({
  page,
}) => {
  await page.addInitScript(() => localStorage.setItem("rpi-web-language", "zh"));
  await mockHost(page);
  await page.goto(`/?session=${sessionId}`);
  await expect(page.locator(".composer-dock")).toBeVisible();
  await expect(page.locator(".composer-dock [data-plugin-mounted='mic']")).toBeVisible();
  await expect(page.locator(".composer-options .composer-dock")).toHaveCount(0);

  const geometry = await page.evaluate(() => {
    const dock = document.querySelector(".composer-dock")!;
    const composer = document.querySelector(".composer")!;
    const d = dock.getBoundingClientRect();
    const c = composer.getBoundingClientRect();
    return {
      used: dock.getAttribute("data-used"),
      cells: dock.querySelectorAll(".composer-dock-button").length,
      dockLeft: Math.round(d.left),
      dockTop: Math.round(d.top),
      dockRight: Math.round(d.right),
      dockBottom: Math.round(d.bottom),
      cardLeft: Math.round(c.left),
      cardTop: Math.round(c.top),
      cardRight: Math.round(c.right),
      cardBottom: Math.round(c.bottom),
      dockBorder: getComputedStyle(dock).borderTopWidth,
      dockBackground: getComputedStyle(dock).backgroundColor,
      dockWidth: Math.round(d.width),
      dockHeight: Math.round(d.height),
      textareaHeight: Math.round(
        document.querySelector<HTMLTextAreaElement>(".composer textarea")!
          .getBoundingClientRect().height,
      ),
    };
  });
  expect(geometry.used).toBe("2");
  expect(geometry.cells).toBe(2);
  await expect(page.locator("[data-slot='composer-6']")).toHaveCount(0);
  await expect(page.locator(".composer-dock-settings")).toHaveCount(0);
  // The dock is a row inside the composer card: the card border wraps it
  // 1:1 and the dock contributes no border, radius or fill of its own.
  expect(geometry.dockLeft).toBeGreaterThanOrEqual(geometry.cardLeft);
  expect(geometry.dockTop).toBeGreaterThanOrEqual(geometry.cardTop);
  expect(geometry.dockRight).toBeLessThanOrEqual(geometry.cardRight);
  expect(geometry.dockBottom).toBeLessThan(geometry.cardBottom);
  expect(geometry.dockBorder).toBe("0px");
  expect(geometry.dockBackground).toBe("rgba(0, 0, 0, 0)");

  // Slot press does not submit the form; plugin listener still fires.
  await page.locator("[data-plugin-mounted='mic']").click();
  await expect(page.locator("[data-plugin-mounted='mic']")).toHaveAttribute(
    "aria-pressed",
    "true",
  );
  await page.locator("[data-slot='polish']").click();
  await expect.poll(() => page.evaluate(() => document.body.dataset.polished)).toBe(
    "yes",
  );

  // Toolbar plugin button is rendered by the host.
  await page.locator(".toolbar-extension").click();
  await expect.poll(() => page.evaluate(() => document.body.dataset.trace)).toBe(
    "on",
  );

  // Sidebar Extensions entry opens the host dialog with the plugin-rendered
  // form inside it (the redundant dock slot 6 button is gone).
  await page.locator(".slim-settings", { hasText: "扩展" }).click();
  await expect(page.locator(".workspace-dialog")).toBeVisible();
  // Each extension group starts folded; its header keeps the title flush
  // left and places the sole disclosure chevron on the right.
  const group = page.locator(".extension-settings-group");
  await expect(group).not.toHaveAttribute("open", "");
  const groupSummary = group.locator(".extension-settings-group-head");
  await expect(groupSummary).toContainText("Demo Slots");
  await expect(groupSummary).toContainText("v1.2.3");
  await expect
    .poll(() =>
      groupSummary.evaluate((node) => ({
        before: getComputedStyle(node, "::before").content,
        after: getComputedStyle(node, "::after").content,
      })),
    )
    .toEqual({ before: "none", after: '"›"' });
  await expect(
    page.locator(".extension-settings-card [data-plugin-settings='endpoint']"),
  ).toBeHidden();
  await groupSummary.click();
  await expect(group).toHaveAttribute("open", "");
  await expect(
    page.locator(".extension-settings-card [data-plugin-settings='endpoint']"),
  ).toBeVisible();
  // Opening the dialog must not focus the plugin's first input (pops the
  // mobile soft keyboard and selects Base URL).
  await expect(page.locator(".workspace-dialog input:focus")).toHaveCount(0);
  await page.locator(".workspace-dialog .icon-button").click();
  await expect(page.locator(".workspace-dialog")).toHaveCount(0);
  await page.locator(".slim-settings", { hasText: "扩展" }).click();
  await expect(page.locator(".workspace-dialog")).toBeVisible();
  // Reopening the dialog resets every group to folded.
  await expect(page.locator(".extension-settings-group")).not.toHaveAttribute(
    "open",
    "",
  );
});

test("no extension keeps the composer free of a dock and starts at one line", async ({
  page,
}) => {
  await mockHost(page);
  await page.route("**/api/v1/capabilities", (route) =>
    route.fulfill({ json: { ...capabilities, webExtensions: [] } }),
  );
  await page.goto(`/?session=${sessionId}`);
  await expect(page.locator(".composer textarea")).toBeVisible();
  await expect(page.locator(".composer-dock")).toHaveCount(0);
  const heights = await page.evaluate(() => {
    const ta = document.querySelector<HTMLTextAreaElement>(
      ".composer textarea",
    )!;
    return {
      height: Math.round(ta.getBoundingClientRect().height),
      line: parseFloat(getComputedStyle(ta).lineHeight),
    };
  });
  expect(heights.height).toBeLessThan(heights.line * 2 + 2);
  await page.locator(".composer textarea").fill("one\ntwo\nthree");
  const grown = await page.evaluate(() => {
    const ta = document.querySelector<HTMLTextAreaElement>(
      ".composer textarea",
    )!;
    return { height: Math.round(ta.getBoundingClientRect().height) };
  });
  expect(grown.height).toBeGreaterThan(heights.height + heights.line);
});
