import { test as base, expect, type Page } from "@playwright/test";

// The select menu popover is portalled to the document body. Opening it from
// the keyboard must move focus into the listbox, otherwise every following
// Arrow/Enter event stays on the trigger and the menu cannot be driven without
// a mouse. Closing must return focus to the trigger.

type Json = Record<string, unknown>;
const envelope = (command: string, data: unknown) => ({
  type: "response",
  command,
  success: true,
  data,
});

class Host {
  states: Record<string, Json> = {
    old: { provider: "native", modelId: "default", thinkingLevel: "off" },
  };
  constructor(readonly page: Page) {}
  async install() {
    await this.page.route("**/api/**", async (route) => {
      const req = route.request();
      const path = new URL(req.url()).pathname.replace("/api/v1", "");
      const json = (data: unknown) => route.fulfill({ json: data });
      if (req.method() === "GET" && path === "/auth")
        return json({ required: false, authenticated: true });
      if (req.method() === "GET" && path === "/capabilities")
        return json({
          protocol: "rpi",
          supportedCommands: [
            "get_state",
            "get_messages",
            "get_available_models",
            "get_available_thinking_levels",
            "set_thinking_level",
            "set_model",
            "prompt",
          ],
          supportedActions: ["projects"],
          parityComplete: false,
        });
      if (req.method() === "GET" && path === "/projects")
        return json({
          projects: [{ id: "p1", name: "Project 1", path: "/mock/1" }],
          defaultProjectId: "p1",
          projectsRoot: "/mock",
        });
      if (path === "/sessions") {
        if (req.method() === "GET")
          return json({
            sessions: [
              {
                sessionId: "old",
                projectId: "p1",
                title: "Session old",
                status: "ready",
                createdAt: 1_800_000_000_000,
                updatedAt: 1_800_000_000_100,
                lastSeq: 0,
                pinned: false,
                archived: false,
              },
            ],
          });
      }
      const match = path.match(
        /^\/sessions\/([^/]+)\/(open|snapshot|events|commands|run-timings\/query)$/,
      );
      if (match && this.states[match[1]]) {
        const [, session, endpoint] = match;
        if (endpoint === "open")
          return json({
            sessionId: session,
            projectId: "p1",
            title: "Session old",
            status: "ready",
          });
        if (endpoint === "snapshot")
          return json({
            sessionId: session,
            status: "ready",
            lastSeq: 0,
            messages: [],
            events: [],
            total: 0,
            hasMore: false,
            truncated: false,
            leafId: `${session}-leaf`,
            pendingResume: false,
          });
        if (endpoint === "events")
          return route.fulfill({
            contentType: "text/event-stream",
            body: 'retry: 3600000\nevent: ready\ndata: {"type":"ready"}\n\n',
          });
        if (endpoint === "run-timings/query")
          return json({ timings: [], complete: true, cursor: null });
        const body = req.postDataJSON() as Json;
        const type = String(body.type);
        if (type === "set_thinking_level") {
          this.states[session] = {
            ...this.states[session],
            thinkingLevel: body.level,
          };
          return json(envelope(type, {}));
        }
        if (type === "get_state")
          return json(
            envelope(type, { sessionId: session, ...this.states[session] }),
          );
        if (type === "get_available_models")
          return json(
            envelope(type, {
              models: [
                { provider: "native", id: "default", name: "Native default" },
              ],
            }),
          );
        if (type === "get_available_thinking_levels")
          return json(envelope(type, { levels: ["off", "low", "high"] }));
        if (type === "get_messages")
          return json(
            envelope(type, { messages: [], total: 0, hasMore: false }),
          );
        if (type === "get_queue")
          return json(envelope(type, { items: [], count: 0 }));
        if (type === "get_stats")
          return json(envelope(type, { messageCount: 0 }));
        return json(envelope(type, {}));
      }
      return route.fulfill({
        status: 501,
        json: { error: "Unmocked API" },
      });
    });
  }
  async dispose() {
    await this.page.unrouteAll({ behavior: "wait" });
  }
}

const test = base.extend<{ host: Host }>({
  host: [
    async ({ page }, use) => {
      const host = new Host(page);
      await host.install();
      await page.addInitScript(() =>
        localStorage.setItem("rpi-web-language", "en"),
      );
      try {
        await use(host);
      } finally {
        await host.dispose();
      }
    },
    { auto: true },
  ],
});

async function ready(page: Page) {
  await expect(page.locator(".toolbar .breadcrumb h1")).toHaveText(
    "Session old",
  );
  await expect(
    page.getByRole("textbox", {
      name: "Send a prompt, or type / for commands…",
      exact: true,
    }),
  ).toBeEnabled();
  await expect(
    page.getByRole("button", { name: "Choose model", exact: true }),
  ).toBeEnabled();
}

async function openSettings(page: Page) {
  await ready(page);
  await page.keyboard.press("Control+,");
  const dialog = page.getByRole("dialog");
  await expect(dialog).toBeVisible();
  return dialog;
}

test("the select menu can be opened and driven entirely from the keyboard", async ({
  page,
}) => {
  await page.goto("/?session=old");
  const dialog = await openSettings(page);
  const trigger = dialog.getByRole("button", { name: "Language", exact: true });
  await expect(trigger).toBeEnabled();
  await trigger.focus();
  await trigger.press("ArrowDown");
  const listbox = page.getByRole("listbox", { name: "Language", exact: true });
  await expect(listbox).toBeVisible();
  // The listbox itself receives focus so its arrow/Enter handler runs.
  await expect(listbox).toBeFocused();
  await expect(listbox.getByRole("option")).toHaveCount(2);
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Enter");
  await expect(listbox).toBeHidden();
  // Closing by keyboard returns focus to the trigger, not the document body.
  // Choosing 简体中文 also switches the language; identify the trigger by its
  // stable id rather than the now-localized label.
  const localized = page.getByRole("button", { name: "语言", exact: true });
  await expect(localized).toBeFocused();
  await expect(localized).toContainText("简体中文");
});

test("escape closes the select menu and restores trigger focus", async ({
  page,
}) => {
  await page.goto("/?session=old");
  const dialog = await openSettings(page);
  const trigger = dialog.getByRole("button", { name: "Language", exact: true });
  await trigger.focus();
  await trigger.press("Enter");
  const listbox = page.getByRole("listbox", { name: "Language", exact: true });
  await expect(listbox).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(listbox).toBeHidden();
  await expect(trigger).toBeFocused();
});
