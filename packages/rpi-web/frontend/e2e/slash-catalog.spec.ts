import { test, expect, type Page } from "@playwright/test";

// The slash palette must discover extension-registered commands through the
// native `get_commands` catalog and route their execution to the host's
// `execute_command`, while the eight browser-owned routes keep working and
// unknown slash words still fall through to the prompt path.

const sessionId = "session-slash-catalog";
const capabilities = {
  protocol: "rpi",
  version: "9.9.9",
  piCompatibilityTarget: "1.2.0",
  supportedCommands: [
    "get_state",
    "get_messages",
    "get_history",
    "get_queue",
    "get_commands",
    "execute_command",
    "prompt",
    "compact",
  ],
  supportedActions: [],
  parityComplete: false,
};
const session = {
  sessionId,
  projectId: "project-a",
  title: "Slash catalog fixture",
  status: "ready",
  createdAt: 1_800_000_000_000,
  updatedAt: 1_800_000_000_100,
};
const reply = (command: string, data: unknown = {}) => ({
  type: "response",
  command,
  success: true,
  data,
});

async function mockHost(page: Page, options: { catalog?: unknown } = {}) {
  const commandCalls: Array<{ type?: string; body: Record<string, unknown> }> =
    [];
  const promptBodies: Array<Record<string, unknown>> = [];
  let released = false;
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
        messages: [],
        events: [],
        lastSeq: 0,
        leafId: null,
        pendingResume: false,
      });
    if (pathname === `/api/v1/sessions/${sessionId}/events`) {
      // Hold the stream open (long retry, no EOF) so the session stays ready
      // instead of flapping to reconnecting.
      return route.fulfill({
        status: 200,
        contentType: "text/event-stream",
        body: released
          ? ""
          : 'retry: 60000\n\nid: 0\nevent: ready\ndata: {"type":"ready"}\n\n',
      });
    }
    if (pathname === `/api/v1/sessions/${sessionId}/commands`) {
      const body = request.postDataJSON() as Record<string, unknown>;
      const type = String(body.type ?? "");
      commandCalls.push({ type, body });
      if (type === "get_commands")
        return json(reply(type, options.catalog ?? {}));
      if (type === "execute_command") {
        const args = String(body.args ?? "");
        return json(
          reply(type, {
            kind: "message",
            text: args ? `goal ran with: ${args}` : "🎯 Goal status: idle",
          }),
        );
      }
      if (type === "prompt") promptBodies.push(body);
      return json(reply(type));
    }
    return json(reply("mock"));
  });
  return {
    commandCalls,
    promptBodies,
    closeStream: () => {
      released = true;
    },
  };
}

const input = () => page.locator(".composer textarea");
const menu = () => page.locator(".slash-menu");
let page: Page;

test.beforeEach(async ({ browser }) => {
  page = await browser.newPage();
});

test.afterEach(async () => {
  await page.close();
});

test("extension commands appear in the palette and execute server-side", async () => {
  const host = await mockHost(page, {
    catalog: {
      commands: [
        {
          name: "goal",
          description: "Show, start, pause, or budget the active goal",
        },
        { name: "/slash-catalog-dup", description: "prefixed row" },
        { name: "skill:review", description: "needs argument completion" },
        { name: "template:plan", description: "needs argument completion" },
        { name: "", description: "nameless row" },
        { name: 42, description: "non-string name" },
        { name: "goal", description: "duplicate" },
      ],
      builtins: [
        { name: "model", description: "builtins are display-only for web" },
        { name: "compact", description: "browser-owned route wins" },
      ],
    },
  });
  await page.goto(`/?session=${sessionId}`);
  await expect(input()).toBeVisible();

  // The one extension row is the only /g match; browser routes never merge in.
  await input().fill("/g");
  const items = menu().locator(".slash-item");
  await expect(items.first()).toContainText("/goal");
  await expect(items.first()).toContainText(
    "Show, start, pause, or budget the active goal",
  );
  await expect(items).toHaveCount(1);

  // /help lists only the enabled rows: the browser routes this mock host
  // supports (/compact plus the always-on /new and /help) and the extension
  // row with its host description. Catalog builtins stay display-only.
  await input().fill("/help");
  await page.keyboard.press("Enter");
  const help = page.locator(".transcript-note").last();
  await expect(help).toBeVisible();
  await expect(help).toContainText(
    "/goal — Show, start, pause, or budget the active goal",
  );
  const helpText = await help.textContent();
  expect(helpText).toContain("/compact [instructions]");
  expect(helpText).not.toContain("builtins are display-only for web");
  // A host-provided leading slash normalizes to one row, not a duplicate.
  expect(helpText).toContain("/slash-catalog-dup — prefixed row");
  expect(helpText.split("/slash-catalog-dup").length).toBe(2);

  await input().fill("/goal turns 12");
  await page.keyboard.press("Enter");
  await expect(
    page
      .locator(".transcript-note")
      .filter({ hasText: "goal ran with: turns 12" }),
  ).toBeVisible();
  const executed = host.commandCalls.find(
    (call) => call.type === "execute_command",
  );
  expect(executed).toMatchObject({
    body: { command: "/goal", args: "turns 12" },
  });
  // A matched extension command must never leak into the transcript as a
  // prompt for the model to paraphrase.
  expect(host.promptBodies).toEqual([]);
});

test("an unknown slash word still falls through to the prompt path", async () => {
  const host = await mockHost(page, {
    catalog: { commands: [{ name: "goal", description: "goal command" }] },
  });
  await page.goto(`/?session=${sessionId}`);
  await expect(input()).toBeVisible();
  // Wait until the session is hydrated and writable (a ready send button),
  // otherwise Enter hits the composerNotReady guard instead of the prompt.
  await input().fill("wait for ready");
  await expect(page.locator(".send-button")).toBeEnabled();
  await input().fill("/path/to/file looks broken");
  await page.keyboard.press("Enter");
  await expect.poll(() => host.promptBodies.length, { timeout: 5_000 }).toBe(1);
  expect(host.promptBodies[0]).toMatchObject({
    message: "/path/to/file looks broken",
  });
  expect(
    host.commandCalls.some((call) => call.type === "execute_command"),
  ).toBe(false);
});

test("a host without a catalog keeps the eight browser routes", async () => {
  const host = await mockHost(page);
  await page.goto(`/?session=${sessionId}`);
  await expect(input()).toBeVisible();
  await input().fill("/");
  const items = menu().locator(".slash-item");
  await expect(items.first()).toContainText("/model");
  const usages = await items.evaluateAll((rows) =>
    rows.map((row) => row.querySelector("code")?.textContent?.trim()),
  );
  expect(usages).toEqual([
    "/model <provider/model or name>",
    "/thinking <level>",
    "/tools",
    "/compact [instructions]",
    "/continue",
    "/abort",
    "/new",
    "/help",
  ]);
  // The discovery read still happened; an empty catalog just adds no rows.
  expect(host.commandCalls.some((call) => call.type === "get_commands")).toBe(
    true,
  );
});
