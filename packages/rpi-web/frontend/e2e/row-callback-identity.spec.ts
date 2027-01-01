import { expect, test, type Page } from "@playwright/test";

// `RowView` is memoized so that composer keystrokes do not re-render every
// transcript row. Passing a fresh arrow function for `onFork` / `onEdit` /
// `onRewind` per render defeats that memo: every keystroke changes the prop
// identity of every row. This spec reads the memoized row's props from the
// React fiber tree and asserts the callbacks keep their identity.

const sessionId = "session-row-callbacks";
const capabilities = {
  protocol: "rpi",
  version: "9.9.9",
  piCompatibilityTarget: "1.2.0",
  supportedCommands: [
    "get_state",
    "get_messages",
    "get_stats",
    "get_queue",
    "navigate",
  ],
  supportedActions: ["fork", "history_mutation"],
  parityComplete: false,
};
const session = {
  sessionId,
  projectId: "project-a",
  title: "Row callback fixture",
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
            parentId: "root",
            role: "user",
            content: [{ type: "text", text: "First question" }],
            timestamp: 1_700_000_000_000,
          },
          {
            entryId: "message-2",
            role: "assistant",
            content: [{ type: "text", text: "First answer" }],
            timestamp: 1_700_000_000_001,
          },
        ],
        events: [],
        lastSeq: 1,
        leafId: "message-2",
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

declare global {
  interface Window {
    __rowProps?: () => Record<string, unknown> | null;
  }
}

// Installed once, then re-invoked around a keystroke. Walking the fiber tree
// avoids depending on any component-internal marker in the rendered DOM.
const installProbe = () => {
  window.__rowProps = () => {
    const row = document.querySelector("[data-transcript-row]");
    const key = row
      ? Object.keys(row).find((name) => name.startsWith("__reactFiber$"))
      : undefined;
    const start = key
      ? (row as unknown as Record<string, unknown>)[key]
      : null;
    const queue: unknown[] = [start];
    while (queue.length) {
      const node = queue.shift() as {
        memoizedProps?: Record<string, unknown>;
        child?: unknown;
        sibling?: unknown;
      } | null;
      if (!node) continue;
      const props = node.memoizedProps;
      if (props && "row" in props && "onFork" in props) return props;
      if (node.child) queue.push(node.child);
      if (node.sibling) queue.push(node.sibling);
    }
    return null;
  };
};

test("composer keystrokes keep transcript row callback identities", async ({
  page,
}) => {
  await mockHost(page);
  await page.addInitScript(installProbe);
  await page.goto(`/?session=${sessionId}`);
  await expect(page.locator(".message.user")).toContainText("First question");
  const before = await page.evaluate(() => {
    const props = window.__rowProps?.();
    if (!props) return null;
    (window as unknown as { __saved?: Record<string, unknown> }).__saved = props;
    return {
      onFork: typeof props.onFork,
      onEdit: typeof props.onEdit,
      onRewind: typeof props.onRewind,
    };
  });
  // The user row offers all three row actions in this fixture.
  expect(before).toEqual({ onFork: "function", onEdit: "function", onRewind: "function" });

  const input = page.locator(".composer textarea");
  await input.fill("a draft that re-renders the app");
  await input.press("ArrowLeft");
  await expect(input).toHaveValue("a draft that re-renders the app");

  const after = await page.evaluate(() => {
    const saved = (window as unknown as { __saved?: Record<string, unknown> })
      .__saved;
    const props = window.__rowProps?.();
    if (!saved || !props) return null;
    return {
      onFork: saved.onFork === props.onFork,
      onEdit: saved.onEdit === props.onEdit,
      onRewind: saved.onRewind === props.onRewind,
    };
  });
  expect(after).toEqual({ onFork: true, onEdit: true, onRewind: true });
});
