/* A long mobile draft must stay scrollable from the last line back to the
   first, both with the textarea's own six-line cap and when a short visible
   viewport (soft keyboard) clamps it further via CSS max-height. */
import { devices, expect, test, type Page } from "@playwright/test";

const capabilities = {
  protocol: "rpi",
  version: "9.9.9",
  piCompatibilityTarget: "1.2.0",
  supportedCommands: ["get_state", "get_messages", "prompt"],
  supportedActions: ["projects", "files"],
  parityComplete: false,
};
const session = {
  sessionId: "session-1",
  projectId: "project-a",
  title: "Phone draft",
  tags: [],
  status: "ready",
  createdAt: 1_800_000_000_000,
  updatedAt: 1_800_000_000_100,
  lastSeq: 0,
  error: null,
  relation: null,
  parentSessionId: null,
  forkEntryId: null,
  latestSettlement: null,
};
const response = (data: unknown) => ({
  type: "response",
  command: "mock",
  success: true,
  data,
});

async function mockHost(page: Page) {
  await page.route("**/api/v1/**", (route) => {
    const { pathname } = new URL(route.request().url());
    if (pathname === "/api/v1/auth")
      return route.fulfill({ json: { required: false, authenticated: true } });
    if (pathname === "/api/v1/capabilities")
      return route.fulfill({ json: capabilities });
    if (pathname === "/api/v1/projects")
      return route.fulfill({
        json: {
          projects: [
            {
              id: "project-a",
              name: "task",
              path: "/workspace/task",
              archived: false,
            },
          ],
          defaultProjectId: "project-a",
          projectsRoot: "/workspace",
        },
      });
    if (pathname === "/api/v1/sessions")
      return route.fulfill({ json: { sessions: [session] } });
    if (pathname.endsWith("/sessions/session-1"))
      return route.fulfill({
        json: response({
          ...session,
          events: [],
          lastSeq: 0,
          leafId: null,
          pendingResume: false,
        }),
      });
    if (pathname.includes("messages"))
      return route.fulfill({
        json: response({ messages: [], total: 0, hasMore: false }),
      });
    return route.fulfill({ json: response({}) });
  });
}

async function measureDraft(page: Page) {
  return page.locator(".composer textarea").evaluate((el) => ({
    scrollHeight: el.scrollHeight,
    clientHeight: el.clientHeight,
    scrollTop: el.scrollTop,
    maxScroll: el.scrollHeight - el.clientHeight,
    overflowY: getComputedStyle(el).overflowY,
  }));
}

test("a long mobile draft scrolls back to its first line", async ({
  browser,
}) => {
  const context = await browser.newContext({
    ...devices["Pixel 5"],
    viewport: { width: 390, height: 844 },
  });
  const page = await context.newPage();
  try {
    await mockHost(page);
    await page.goto("/?session=session-1");
    const draft = page.locator(".composer textarea");
    await expect(draft).toBeVisible();
    await draft.fill(
      Array.from({ length: 10 }, (_, i) => `line ${i + 1}`).join("\n"),
    );
    // A long draft must overflow and be vertically scrollable, not clipped
    // with `overflow-y: hidden`.
    const before = await measureDraft(page);
    expect(before.overflowY).toBe("auto");
    expect(before.maxScroll).toBeGreaterThan(0);
    await draft.evaluate((el) => {
      el.scrollTop = el.scrollHeight;
    });
    expect(await draft.evaluate((el) => el.scrollTop)).toBe(before.maxScroll);

    const box = (await draft.boundingBox())!;
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
    await page.mouse.wheel(0, -before.maxScroll);
    await expect
      .poll(async () => (await measureDraft(page)).scrollTop, {
        message: "scrolling up returns the draft to line 1",
      })
      .toBe(0);
  } finally {
    await context.close();
  }
});

test("a short draft clipped by a soft-keyboard viewport stays scrollable", async ({
  browser,
}) => {
  const context = await browser.newContext({
    ...devices["Pixel 5"],
    viewport: { width: 390, height: 420 },
  });
  const page = await context.newPage();
  try {
    await mockHost(page);
    await page.goto("/?session=session-1");
    const draft = page.locator(".composer textarea");
    await expect(draft).toBeVisible();
    // Four lines fit inside the six-line inline budget, but the short viewport
    // clamps the box below that; it must still scroll instead of clipping.
    await draft.fill(
      Array.from({ length: 4 }, (_, i) => `line ${i + 1}`).join("\n"),
    );
    const measured = await measureDraft(page);
    expect(measured.maxScroll).toBeGreaterThan(0);
    expect(measured.overflowY).toBe("auto");
    await draft.evaluate((el) => {
      el.scrollTop = el.scrollHeight;
    });
    expect(await draft.evaluate((el) => el.scrollTop)).toBe(measured.maxScroll);
    await draft.evaluate((el) => {
      el.scrollTop = 0;
    });
  } finally {
    await context.close();
  }
});

test("a draft clipped by a short mobile viewport stays scrollable after resize", async ({
  browser,
}) => {
  const context = await browser.newContext({
    ...devices["Pixel 5"],
    viewport: { width: 390, height: 844 },
  });
  const page = await context.newPage();
  try {
    await mockHost(page);
    await page.goto("/?session=session-1");
    const draft = page.locator(".composer textarea");
    await expect(draft).toBeVisible();
    await draft.fill(
      Array.from({ length: 10 }, (_, i) => `line ${i + 1}`).join("\n"),
    );
    // Simulate a browser that resizes the layout viewport when the soft
    // keyboard opens, shrinking the CSS `max-height` below six lines.
    await page.setViewportSize({ width: 390, height: 420 });
    await expect
      .poll(async () => (await measureDraft(page)).overflowY)
      .toBe("auto");
    const after = await measureDraft(page);
    expect(after.maxScroll).toBeGreaterThan(0);
    await draft.evaluate((el) => {
      el.scrollTop = 0;
    });
    expect(await draft.evaluate((el) => el.scrollTop)).toBe(0);
  } finally {
    await context.close();
  }
});
