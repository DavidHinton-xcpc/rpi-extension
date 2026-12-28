import { test, expect, type Page } from "@playwright/test";

const sessionId = "session-block-release";
const snapshotRoute = (url: URL) =>
  url.pathname === `/api/v1/sessions/${sessionId}/snapshot`;

const capabilities = {
  protocol: "rpi",
  version: "9.9.9",
  piCompatibilityTarget: "1.2.0",
  supportedCommands: [
    "get_state",
    "get_messages",
    "get_history",
    "get_stats",
    "get_queue",
    "prompt",
    "abort",
  ],
  supportedActions: ["history", "queue", "queue_status"],
  sessionPush: true,
  sessionWebSocket: false,
  nativeMessageQueries: true,
};

function response(data: Record<string, unknown>, command: string) {
  return {
    type: "response",
    command,
    success: true,
    data,
  };
}

// A short live tail means the released older page's 26px strip fits back inside
// the viewport while the reader stays at the tail. If the scan re-expands a
// visible strip, the taller block leaves the viewport again: release and
// restore would loop every frame, matching the flicker on entering a history
// session.
const current = [
  {
    role: "user",
    entryId: "current-0",
    content: "Current message\nSecond line",
  },
  {
    role: "assistant",
    entryId: "current-1",
    content: "Short current reply\nSecond line",
  },
];
const older = Array.from({ length: 48 }, (_, index) => ({
  role: "user",
  entryId: `older-${index}`,
  content: `Older message ${index}\nSecond line\nThird line\nFourth line`,
}));

async function mockHost(page: Page) {
  await page.addInitScript(() => {
    localStorage.setItem("rpi-web-language", "zh");
  });
  await page.route("**/api/v1/auth", (route) =>
    route.fulfill({ json: { required: false, authenticated: true } }),
  );
  await page.route("**/api/v1/capabilities", (route) =>
    route.fulfill({ json: capabilities }),
  );
  await page.route("**/api/v1/projects", (route) =>
    route.fulfill({
      json: {
        projects: [
          { id: "project-a", name: "pi-rust", path: "/workspace/pi-rust" },
        ],
        defaultProjectId: "project-a",
      },
    }),
  );
  await page.route("**/api/v1/sessions", (route) => {
    if (route.request().method() === "POST")
      return route.fulfill({
        status: 201,
        json: { sessionId, projectId: "project-a", status: "ready" },
      });
    return route.fulfill({
      json: {
        sessions: [
          {
            sessionId,
            projectId: "project-a",
            title: "Mock session",
            status: "ready",
            createdAt: 1_800_000_000_000,
            updatedAt: 1_800_000_000_100,
            lastSeq: 4,
            error: null,
            relation: null,
            parentSessionId: null,
            forkEntryId: null,
            latestSettlement: null,
          },
        ],
      },
    });
  });
  await page.route(snapshotRoute, (route) =>
    route.fulfill({
      json: {
        sessionId,
        messages: current,
        events: [],
        lastSeq: 4,
        leafId: "leaf-1",
        firstId: "current-0",
        hasMore: true,
        pendingResume: false,
        status: "ready",
      },
    }),
  );
  await page.route("**/api/v1/**", async (route) => {
    const url = new URL(route.request().url());
    if (url.pathname === `/api/v1/sessions/${sessionId}/open`)
      return route.fulfill({
        json: { sessionId, projectId: "project-a", status: "ready" },
      });
    if (url.pathname.endsWith("/run-timings/query"))
      return route.fulfill({ json: { runs: [] } });
    if (url.pathname === `/api/v1/sessions/${sessionId}`)
      return route.fulfill({
        json: { sessionId, projectId: "project-a", status: "ready" },
      });
    if (url.pathname.endsWith("/events")) {
      if (url.pathname.includes(`/sessions/${sessionId}/`))
        return route.fulfill({
          contentType: "text/event-stream",
          // agent_settled triggers the run-boundary snapshot refresh that
          // registers the live tail as its own history block.
          body: 'retry: 60000\nid: 4\nevent: ready\ndata: {"type":"ready"}\n\nid: 5\nevent: agent_settled\ndata: {"type":"agent_settled","outcome":"completed","runId":"fixture"}\n\n',
        });
      return route.fulfill({ status: 204 });
    }
    const body = route.request().postDataJSON?.();
    if (body?.type === "get_queue")
      return route.fulfill({
        json: response({ items: [], count: 0 }, body.type),
      });
    if (body?.type === "get_stats")
      return route.fulfill({ json: response({ messageCount: 2 }, body.type) });
    if (body?.type === "get_state")
      return route.fulfill({
        json: response(
          {
            sessionId,
            leafId: "leaf-1",
            status: "ready",
            queue: { steeringCount: 0, followUpCount: 0 },
            stats: {
              messageCount: 2,
              cachedTokens: 0,
              uncachedTokens: 0,
              totalTokens: 0,
              costTotal: 0,
            },
          },
          "get_state",
        ),
      });
    if (body?.type === "get_history")
      return route.fulfill({
        json: response(
          {
            records: [],
            total: 0,
            limit: 100,
            hasMore: false,
            firstSeq: null,
            lastSeq: null,
            openOperations: [],
          },
          "get_history",
        ),
      });
    if (body?.type === "get_messages")
      return route.fulfill({
        json: response(
          {
            messages: older,
            firstId: older[0]?.entryId,
            hasMore: false,
          },
          "get_messages",
        ),
      });
    return route.fallback();
  });
}

async function scrollToTail(page: Page) {
  // Two passes: a scan scheduled from the first scroll still reads the
  // following state of the render that preceded it. The second pass observes
  // the committed tail-following state, matching a reader who keeps scrolling
  // to the bottom.
  for (let pass = 0; pass < 2; pass++) {
    await page.locator(".transcript").evaluate(async (element) => {
      element.scrollTop = element.scrollHeight;
      element.dispatchEvent(new Event("scroll", { bubbles: true }));
      await new Promise<void>((resolve) =>
        requestAnimationFrame(() => requestAnimationFrame(() => resolve())),
      );
    });
  }
}

async function sampleCollapsed(page: Page, frames: number) {
  return page.evaluate(async (count) => {
    const transcript = document.querySelector<HTMLDivElement>(".transcript");
    if (!transcript) throw new Error("missing transcript");
    const counts: number[] = [];
    const frame = () =>
      new Promise<void>((resolve) => requestAnimationFrame(() => resolve()));
    for (let i = 0; i < count; i++) {
      counts.push(document.querySelectorAll(".history-block-collapsed").length);
      await frame();
    }
    return {
      counts,
      scrollTop: transcript.scrollTop,
      scrollHeight: transcript.scrollHeight,
      clientHeight: transcript.clientHeight,
    };
  }, frames);
}

test("released history block does not flicker between strip and content", async ({
  page,
}) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await mockHost(page);
  await page.goto("/");
  // The short live tail lets the viewport fill pull in the older page.
  await expect(page.locator(".history-block-collapsed")).toHaveCount(1);
  await scrollToTail(page);
  await expect(page.locator(".history-block-collapsed")).toHaveCount(1);

  // While the reader stays at the live tail, the released block must remain a
  // stable strip instead of flashing back to its full content each frame.
  const samples = await sampleCollapsed(page, 90);
  expect(
    samples.counts.every((count) => count === 1),
    JSON.stringify(samples),
  ).toBe(true);
});
