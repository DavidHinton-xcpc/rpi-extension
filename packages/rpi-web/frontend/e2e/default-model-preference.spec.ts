import { test as base, expect, type Page } from "@playwright/test";
import {
  chooseMenuOption,
  clickRowAction,
  openRuntimeSettings,
} from "./controls";

// New-session defaults: the Runtime settings panel exposes explicit selectors
// for the model and thinking level every NEW session starts with. Setting a
// default is a pure preference write — it must never change the current
// session's runtime, and existing sessions keep their own model on resume.

type Json = Record<string, unknown>;
const models = [
  { provider: "native", id: "default", name: "Native default" },
  { provider: "chosen", id: "special", name: "Chosen model" },
];
const envelope = (command: string, data: unknown) => ({
  type: "response",
  command,
  success: true,
  data,
});
function gate() {
  let release!: () => void;
  const promise = new Promise<void>((resolve) => {
    release = resolve;
  });
  return { promise, release };
}
class Host {
  calls: { session: string; type: string; body: Json }[] = [];
  unexpected: string[] = [];
  states: Record<string, Json> = {
    old: { provider: "native", modelId: "default", thinkingLevel: "off" },
    other: { provider: "native", modelId: "default", thinkingLevel: "off" },
  };
  projects: Record<string, string> = { old: "p1", other: "p2" };
  failModel = false;
  failThinking = false;
  holdNext: ReturnType<typeof gate> | null = null;
  streams: ReturnType<typeof gate>[] = [];
  live = new Set<string>(["old", "other"]);
  empty = new Set<string>();
  /** Fail the first setter on a retired host so the retry path is required. */
  constructor(readonly page: Page) {}
  summary(sessionId: string) {
    return {
      sessionId,
      projectId: this.projects[sessionId],
      title: this.empty.has(sessionId) ? null : `Session ${sessionId}`,
      status: this.live.has(sessionId) ? "ready" : "offline",
      // Inside the default 15-day auto-archive window; a tiny epoch would
      // make the boot sweep archive this fixture before the test runs.
      createdAt: 1_800_000_000_000,
      updatedAt: 1_800_000_000_100,
      lastSeq: 0,
      pinned: false,
      archived: false,
    };
  }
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
            "get_auth_status",
            "set_model",
            "set_thinking_level",
            "prompt",
          ],
          supportedActions: ["projects", "provider_auth"],
          parityComplete: false,
        });
      if (req.method() === "GET" && path === "/projects")
        return json({
          projects: [1, 2].map((n) => ({
            id: `p${n}`,
            name: `Project ${n}`,
            path: `/mock/${n}`,
            archived: false,
          })),
          defaultProjectId: "p1",
          projectsRoot: "/mock",
        });
      // The runtime panel embeds the read-only resource catalog; both scopes
      // are requested through the same project.
      if (path.match(/^\/projects\/[^/]+\/resources$/))
        return json({
          version: 1,
          success: true,
          operation: "list",
          scope: new URL(req.url()).searchParams.get("scope"),
          kind: null,
          name: null,
          data: { outcome: "observed", resources: [], diagnostics: [] },
        });
      if (path === "/sessions") {
        if (req.method() === "GET")
          return json({
            sessions: Object.keys(this.states).map((id) => this.summary(id)),
          });
        if (req.method() === "POST") {
          const id = `new${Object.keys(this.states).length}`;
          this.projects[id] = req.postDataJSON().projectId;
          this.states[id] = {
            provider: "native",
            modelId: "default",
            thinkingLevel: "off",
          };
          this.calls.push({
            session: id,
            type: "create",
            body: req.postDataJSON(),
          });
          this.live.add(id);
          return json({ sessionId: id, status: "ready" });
        }
      }
      const preview = path.match(/^\/sessions\/([^/]+)\/preview$/);
      if (preview && this.states[preview[1]])
        return json({ sessionId: preview[1], messages: [], hasMore: false });
      const match = path.match(
        /^\/sessions\/([^/]+)\/(open|snapshot|events|commands|run-timings\/query)$/,
      );
      if (match && this.states[match[1]]) {
        const [, session, endpoint] = match;
        if (endpoint === "open") {
          this.live.add(session);
          return json(this.summary(session));
        }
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
        if (endpoint === "events") {
          const stream = gate();
          this.streams.push(stream);
          await stream.promise;
          return route.fulfill({
            contentType: "text/event-stream",
            body: "retry: 60000\n\n",
          });
        }
        if (endpoint === "run-timings/query")
          return json({ timings: [], complete: true, cursor: null });
        const body = req.postDataJSON() as Json;
        const type = String(body.type);
        this.calls.push({ session, type, body });
        if (!this.live.has(session)) {
          return route.fulfill({
            status: 404,
            json: { error: "session not found" },
          });
        }
        if (type === "set_model" || type === "set_thinking_level") {
          const fail =
            type === "set_model" ? this.failModel : this.failThinking;
          if (type === "set_model") this.failModel = false;
          else this.failThinking = false;
          const hold = this.holdNext;
          this.holdNext = null;
          if (hold) await hold.promise;
          if (fail)
            return json({
              type: "response",
              command: type,
              success: false,
              error: `Mock ${type} unavailable`,
            });
          this.states[session] = {
            ...this.states[session],
            ...(type === "set_model"
              ? { provider: body.provider, modelId: body.modelId }
              : { thinkingLevel: body.level }),
          };
          return json(envelope(type, {}));
        }
        if (type === "prompt") return json(envelope(type, {}));
        if (type === "get_state")
          return json(
            envelope(type, {
              sessionId: session,
              ...this.states[session],
            }),
          );
        if (type === "get_available_models")
          return json(envelope(type, { models }));
        if (type === "get_available_thinking_levels")
          return json(envelope(type, { levels: ["off", "low", "high"] }));
        if (type === "get_messages")
          return json(
            envelope(type, { messages: [], total: 0, hasMore: false }),
          );
        if (type === "get_auth_status")
          return json(envelope(type, { providers: [] }));
      }
      this.unexpected.push(`${req.method()} ${path}`);
      return route.fulfill({ status: 501, json: { error: "Unmocked API" } });
    });
  }
  writes(session?: string) {
    return this.calls.filter(
      (call) =>
        ["set_model", "set_thinking_level"].includes(call.type) &&
        (!session || call.session === session),
    );
  }
  async dispose() {
    this.holdNext?.release();
    for (const stream of this.streams) stream.release();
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
        expect(host.unexpected).toEqual([]);
      }
    },
    { auto: true },
  ],
});
async function readyEmpty(page: Page) {
  await expect(page.locator(".toolbar .breadcrumb h1")).toHaveText(
    "New session",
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
async function ready(page: Page, id = "old") {
  await expect(page.locator(".toolbar .breadcrumb h1")).toHaveText(
    `Session ${id}`,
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
async function start(page: Page) {
  await page.goto("/?session=old");
  await ready(page);
}
async function runtime(page: Page) {
  await openRuntimeSettings(page);
  await expect(page.locator(".inspector")).toBeVisible();
}
async function newSession(page: Page, project = 1) {
  await clickRowAction(page, `New session in: Project ${project}`);
}
async function stored(page: Page) {
  return page.evaluate(() =>
    Object.entries(localStorage).filter(([key]) =>
      key.startsWith("rpi-web-model-preference:"),
    ),
  );
}

test("default selectors set the new-session default without touching the current session", async ({
  page,
  host,
}) => {
  await start(page);
  await runtime(page);
  // Nothing is chosen yet: both selectors offer the native default and the
  // restore button is inert.
  await expect(
    page.getByRole("button", {
      name: "Restore native defaults (future sessions only)",
      exact: true,
    }),
  ).toBeDisabled();
  await chooseMenuOption(page, "Default model", {
    label: "Chosen model (chosen)",
  });
  await chooseMenuOption(page, "Default thinking level", { label: "high" });
  await expect.poll(async () => (await stored(page)).length).toBe(1);
  expect(JSON.parse((await stored(page))[0][1])).toMatchObject({
    provider: "chosen",
    modelId: "special",
    thinkingLevel: "high",
  });
  // Setting a default is a preference write only: the current session keeps
  // its own runtime and no set_model / set_thinking_level was sent for it.
  expect(host.writes("old")).toHaveLength(0);
  expect(host.states.old).toMatchObject({
    provider: "native",
    modelId: "default",
    thinkingLevel: "off",
  });
  // The panel reflects the chosen default, distinct from the live model.
  await expect(
    page.getByRole("button", { name: "Model", exact: true }),
  ).toHaveText(/—|Native default/);
  // The choice survives a reload.
  await page.reload();
  await ready(page);
  await runtime(page);
  await expect(
    page.getByRole("button", { name: "Default model", exact: true }),
  ).toContainText("Chosen model");
  await expect(
    page.getByRole("button", { name: "Default thinking level", exact: true }),
  ).toContainText("high");
});

test("the default is applied to new sessions only, never to resumed ones, and restores to native", async ({
  page,
  host,
}) => {
  await start(page);
  await runtime(page);
  await chooseMenuOption(page, "Default model", {
    label: "Chosen model (chosen)",
  });
  await chooseMenuOption(page, "Default thinking level", { label: "low" });
  await expect.poll(async () => (await stored(page)).length).toBe(1);
  await newSession(page);
  await ready(page, "new2");
  expect(host.states.new2).toMatchObject({
    provider: "chosen",
    modelId: "special",
    thinkingLevel: "low",
  });
  expect(
    host
      .writes("new2")
      .map((call) => call.type)
      .sort(),
  ).toEqual(["set_model", "set_thinking_level"]);
  // Reopening an existing session that never had that model never re-applies.
  // Defaults are per project: `other` lives in Project 2, which has none, so
  // entering it writes nothing and its panel offers no default to restore.
  await page.goto("/?session=other");
  await ready(page, "other");
  expect(host.writes("other")).toHaveLength(0);
  expect(host.states.other).toMatchObject({
    provider: "native",
    thinkingLevel: "off",
  });
  await runtime(page);
  await expect(
    page.getByRole("button", {
      name: "Restore native defaults (future sessions only)",
      exact: true,
    }),
  ).toBeDisabled();
  // Back in Project 1 the default is present and can be restored: future
  // sessions use native defaults again.
  await page.goto("/?session=old");
  await ready(page);
  await runtime(page);
  await page
    .getByRole("button", {
      name: "Restore native defaults (future sessions only)",
      exact: true,
    })
    .click();
  expect(await stored(page)).toEqual([]);
  await newSession(page);
  await ready(page, "new3");
  expect(host.states.new3).toMatchObject({
    provider: "native",
    modelId: "default",
    thinkingLevel: "off",
  });
  expect(host.writes("new3")).toHaveLength(0);
});

test("defaults are per project and never bleed into another project's new sessions", async ({
  page,
  host,
}) => {
  await start(page);
  await runtime(page);
  await chooseMenuOption(page, "Default model", {
    label: "Chosen model (chosen)",
  });
  await expect.poll(async () => (await stored(page)).length).toBe(1);
  await newSession(page, 2);
  await ready(page, "new2");
  expect(host.states.new2).toMatchObject({ provider: "native" });
  expect(host.writes("new2")).toHaveLength(0);
  await newSession(page, 1);
  await ready(page, "new3");
  expect(host.states.new3).toMatchObject({
    provider: "chosen",
    modelId: "special",
  });
});

test("a failed remembered default is repaired from its banner without hunting for a control", async ({
  page,
  host,
}) => {
  await start(page);
  await runtime(page);
  await chooseMenuOption(page, "Default model", {
    label: "Chosen model (chosen)",
  });
  await expect.poll(async () => (await stored(page)).length).toBe(1);
  host.failModel = true;
  await newSession(page);
  await ready(page, "new2");
  const alert = page.getByRole("alert").filter({
    hasText: "Could not apply remembered model chosen/special",
  });
  await expect(alert).toBeVisible();
  expect(host.states.new2).toMatchObject({ provider: "native" });
  // One action resets the default and dismisses the notice.
  await alert.getByRole("button", { name: "Use native default" }).click();
  await expect(alert).toHaveCount(0);
  expect(await stored(page)).toEqual([]);
  // The same session is still usable with the native model.
  const input = page.getByRole("textbox", {
    name: "Send a prompt, or type / for commands…",
    exact: true,
  });
  await input.fill("Mock-only prompt after repairing the default");
  await input.press("Enter");
  await expect
    .poll(() =>
      host.calls.some(
        (call) => call.session === "new2" && call.type === "prompt",
      ),
    )
    .toBe(true);
  // And the next session starts clean without any extra write.
  await newSession(page);
  await ready(page, "new3");
  expect(host.writes("new3")).toHaveLength(0);
});

test("failed thinking defaults offer the same one-action repair and keep the model default", async ({
  page,
  host,
}) => {
  await start(page);
  await runtime(page);
  await chooseMenuOption(page, "Default model", {
    label: "Chosen model (chosen)",
  });
  await chooseMenuOption(page, "Default thinking level", { label: "high" });
  await expect.poll(async () => (await stored(page)).length).toBe(1);
  host.failThinking = true;
  await newSession(page);
  await ready(page, "new2");
  const alert = page.getByRole("alert").filter({
    hasText: "Could not apply remembered thinking level high",
  });
  await expect(alert).toBeVisible();
  await alert.getByRole("button", { name: "Use default level" }).click();
  await expect(alert).toHaveCount(0);
  // Only the thinking part is reset; the model default is kept.
  expect(JSON.parse((await stored(page))[0][1])).toMatchObject({
    provider: "chosen",
    modelId: "special",
  });
  expect(JSON.parse((await stored(page))[0][1]).thinkingLevel).toBeUndefined();
});

test("a reused empty session whose host was retired applies defaults after opening it", async ({
  page,
  host,
}) => {
  // The untouched chat is all that remains after the idle reaper closed its
  // native host. Its record is listed at boot, then selected by "New session".
  host.states.empty = {
    provider: "native",
    modelId: "default",
    thinkingLevel: "off",
  };
  host.projects.empty = "p1";
  host.empty.add("empty");
  host.live.clear();
  await start(page);
  await runtime(page);
  await chooseMenuOption(page, "Default model", {
    label: "Chosen model (chosen)",
  });
  await chooseMenuOption(page, "Default thinking level", { label: "high" });
  await expect.poll(async () => (await stored(page)).length).toBe(1);
  await newSession(page);
  await readyEmpty(page);
  expect(host.states.empty).toMatchObject({
    provider: "chosen",
    modelId: "special",
    thinkingLevel: "high",
  });
  expect(host.writes("empty").map((call) => call.type)).toEqual([
    "set_thinking_level",
    "set_model",
  ]);
  await expect(page.getByRole("alert")).toHaveCount(0);
});

test("opening an untouched empty session from the list applies project defaults once", async ({
  page,
  host,
}) => {
  host.states.empty = {
    provider: "native",
    modelId: "default",
    thinkingLevel: "off",
  };
  host.projects.empty = "p1";
  host.empty.add("empty");
  host.live.clear();
  await page.goto("/?session=empty");
  await readyEmpty(page);
  await runtime(page);
  await chooseMenuOption(page, "Default model", {
    label: "Chosen model (chosen)",
  });
  await chooseMenuOption(page, "Default thinking level", { label: "high" });
  await expect.poll(async () => (await stored(page)).length).toBe(1);
  await page.reload();
  await readyEmpty(page);
  expect(host.states.empty).toMatchObject({
    provider: "chosen",
    modelId: "special",
    thinkingLevel: "high",
  });
  expect(host.writes("empty").map((call) => call.type)).toEqual([
    "set_thinking_level",
    "set_model",
  ]);
});

test("a failed default on a reused empty session clears after a successful retry", async ({
  page,
  host,
}) => {
  host.states.empty = {
    provider: "native",
    modelId: "default",
    thinkingLevel: "off",
  };
  host.projects.empty = "p1";
  host.empty.add("empty");
  host.live.clear();
  await start(page);
  await runtime(page);
  await chooseMenuOption(page, "Default model", {
    label: "Chosen model (chosen)",
  });
  await chooseMenuOption(page, "Default thinking level", { label: "high" });
  await expect.poll(async () => (await stored(page)).length).toBe(1);
  host.failModel = true;
  await newSession(page);
  await readyEmpty(page);
  await expect.poll(() => host.states.empty.modelId).toBe("special");
  await expect(page.getByRole("alert")).toHaveCount(0);
  // One transient failure is overwritten by the successful hydration retry,
  // never leaving a stale "remembered model" banner behind.
  expect(
    host.calls.filter(
      (call) => call.session === "empty" && call.type === "set_model",
    ),
  ).toHaveLength(2);
});
