import { expect, test, type Page } from "@playwright/test";

// Collapsed tool cards stay summary-only: the member list and every card's
// inner detail live outside the DOM until the reader expands them. The data
// itself stays in the transcript state, so expansion must restore everything.

const sessionId = "session-tool-card-lazy-mount";
const capabilities = {
  protocol: "rpi",
  version: "9.9.9",
  piCompatibilityTarget: "1.2.0",
  supportedCommands: ["get_state", "get_messages", "get_stats", "get_queue"],
  supportedActions: [],
  parityComplete: false,
};
const session = {
  sessionId,
  projectId: "project-a",
  title: "Tool card lazy mount fixture",
  status: "ready",
  createdAt: 1_800_000_000_000,
  updatedAt: 1_800_000_000_000,
};

const messages = [
  {
    entryId: "message-1",
    role: "user",
    content: [{ type: "text", text: "Run both checks" }],
    timestamp: 1,
  },
  {
    entryId: "message-2",
    role: "assistant",
    timestamp: 2,
    content: [
      {
        type: "toolCall",
        id: "call-1",
        name: "bash",
        arguments: { command: "npm test" },
      },
      {
        type: "toolCall",
        id: "call-2",
        name: "bash",
        arguments: { command: "npm run lint" },
      },
    ],
  },
  {
    entryId: "message-3",
    role: "toolResult",
    toolCallId: "call-1",
    toolName: "bash",
    isError: false,
    content: [{ type: "text", text: "tests passed" }],
    timestamp: 3,
  },
  {
    entryId: "message-4",
    role: "toolResult",
    toolCallId: "call-2",
    toolName: "bash",
    isError: false,
    content: [{ type: "text", text: "lint clean" }],
    timestamp: 4,
  },
];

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
        messages,
        events: [],
        lastSeq: 4,
        leafId: "message-4",
        pendingResume: false,
      });
    if (pathname === `/api/v1/sessions/${sessionId}/message-window`)
      return json({
        messages,
        firstId: "message-1",
        lastId: "message-4",
        nextBeforeId: null,
        nextAfterId: null,
        hasMoreBefore: false,
        hasMoreAfter: false,
        leafId: "message-3",
      });
    if (pathname === `/api/v1/sessions/${sessionId}/events`)
      return route.fulfill({
        status: 200,
        contentType: "text/event-stream",
        body: 'event: ready\ndata: {"type":"ready"}\n\n',
      });
    if (pathname === `/api/v1/sessions/${sessionId}/commands`) {
      const body = request.postDataJSON() as { type?: string };
      if (body.type === "get_state")
        return json({
          type: "response",
          command: body.type,
          success: true,
          data: { modelId: "m", provider: "p" },
        });
      if (body.type === "get_stats")
        return json({
          type: "response",
          command: body.type,
          success: true,
          data: { messageCount: 2 },
        });
      if (body.type === "get_queue")
        return json({
          type: "response",
          command: body.type,
          success: true,
          data: { items: [], count: 0 },
        });
      return json({
        type: "response",
        command: body.type,
        success: true,
        data: {},
      });
    }
    return json({ type: "response", command: "mock", success: true, data: {} });
  });
}

test("collapsed tool process keeps member content out of the DOM", async ({
  page,
}) => {
  await mockHost(page);
  await page.goto(`/?session=${sessionId}`);

  const card = page.locator(".transcript-row > .grouped-tool-card");
  await expect(card).toHaveCount(1);
  await expect(card.locator(":scope > .grouped-tools")).toHaveCount(0);
  await expect(card.locator(".grouped-tool-item")).toHaveCount(0);
  await expect(card.locator(".shell-output")).toHaveCount(0);

  // Expansion mounts the member list and keeps each member summary-only
  // until the reader opens it.
  await card.locator(":scope > summary").click();
  const members = card.locator(".grouped-tool-item .tool-card");
  await expect(members).toHaveCount(2);
  await expect(members.nth(0).locator(".shell-output")).toHaveCount(0);
  await expect(members.nth(0).locator(":scope > summary")).toContainText(
    "npm test",
  );
  await members.nth(0).locator(":scope > summary").click();
  await expect(members.nth(0).locator(".shell-output")).toContainText(
    "tests passed",
  );

  // Collapsing the group unmounts its content again.
  await card.locator(":scope > summary").click();
  await expect(card.locator(".grouped-tool-item")).toHaveCount(0);
  await expect(card.locator(".shell-output")).toHaveCount(0);
});

test("collapsed thinking rows keep their markdown out of the DOM", async ({
  page,
}) => {
  await mockHost(page);
  await page.route(
    (url) => url.pathname === `/api/v1/sessions/${sessionId}/snapshot`,
    (route) =>
      route.fulfill({
        json: {
          sessionId,
          messages: [
            {
              entryId: "thoughts",
              role: "assistant",
              content: [
                {
                  type: "thinking",
                  thinking: "Hidden reasoning **body** stays unmounted",
                },
                { type: "text", text: "Visible reply" },
              ],
              timestamp: 1,
            },
          ],
          events: [],
          lastSeq: 1,
          leafId: "thoughts",
          pendingResume: false,
        },
      }),
  );
  await page.goto(`/?session=${sessionId}`);
  const thinking = page.locator(".thinking-row");
  await expect(thinking).toHaveCount(1);
  // Collapsed: the markdown body is not in the DOM at all.
  await expect(thinking.locator(".markdown-body")).toHaveCount(0);
  await thinking.locator("summary").click();
  await expect(thinking).toHaveAttribute("open", "");
  await expect(thinking.locator(".markdown-body")).toContainText(
    "Hidden reasoning",
  );
  await thinking.locator("summary").click();
  await expect(thinking.locator(".markdown-body")).toHaveCount(0);
});
