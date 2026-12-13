import { expect, test, type Page } from "@playwright/test";

// Vertical rhythm around tool rows. A message closes with a 24px bottom
// margin and a thinking block with 14px, but a tool row closes on its own
// divider with no room after it. Without room before the next block, the
// divider sits flush against the next heading. The room must match the room
// above the row, must not open a gap inside a flat run (those rows share one
// divider each by design), and must not move the divider itself.

const sessionId = "session-tool-spacing";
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
  title: "Tool spacing fixture",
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

// user → assistant text → two calls (grouped by default) → assistant text →
// assistant text → one call → user. The first run is followed by an assistant
// turn and the second by a user prompt, and the two assistant turns in a row
// are the control for a rule that would open every gap.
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
    content: [{ type: "text", text: "I will run the checks now." }],
  },
  {
    entryId: "message-3",
    role: "assistant",
    timestamp: 3,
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
    entryId: "message-4",
    role: "toolResult",
    toolCallId: "call-1",
    toolName: "bash",
    isError: false,
    content: [{ type: "text", text: "tests passed" }],
    timestamp: 4,
  },
  {
    entryId: "message-5",
    role: "toolResult",
    toolCallId: "call-2",
    toolName: "bash",
    isError: false,
    content: [{ type: "text", text: "lint clean" }],
    timestamp: 5,
  },
  {
    entryId: "message-6",
    role: "assistant",
    timestamp: 6,
    content: [{ type: "text", text: "Checks are done." }],
  },
  {
    // A second text turn right after the first: neither follows a tool row,
    // so the gap between them shows the rule did not open every gap.
    entryId: "message-6b",
    role: "assistant",
    timestamp: 6.5,
    content: [{ type: "text", text: "Nothing else to do." }],
  },
  {
    entryId: "message-7",
    role: "assistant",
    timestamp: 7,
    content: [
      {
        type: "toolCall",
        id: "call-3",
        name: "bash",
        arguments: { command: "npm run build" },
      },
    ],
  },
  {
    entryId: "message-8",
    role: "toolResult",
    toolCallId: "call-3",
    toolName: "bash",
    isError: false,
    content: [{ type: "text", text: "built" }],
    timestamp: 8,
  },
  {
    entryId: "message-9",
    role: "user",
    content: [{ type: "text", text: "Ship it" }],
    timestamp: 9,
  },
];

async function mockHost(page: Page) {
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
        lastSeq: 9,
        leafId: "message-9",
        pendingResume: false,
      });
    if (pathname === `/api/v1/sessions/${sessionId}/message-window`)
      return json({
        messages,
        firstId: "message-1",
        lastId: "message-9",
        nextBeforeId: null,
        nextAfterId: null,
        hasMoreBefore: false,
        hasMoreAfter: false,
        leafId: "message-9",
      });
    if (pathname === `/api/v1/sessions/${sessionId}/events`)
      return route.fulfill({
        status: 200,
        contentType: "text/event-stream",
        body: 'event: ready\ndata: {"type":"ready"}\n\n',
      });
    if (pathname === `/api/v1/sessions/${sessionId}/commands`) {
      const body = (request.postDataJSON() ?? { type: "mock" }) as {
        type?: string;
      };
      if (body.type === "get_state")
        return json(response({ modelId: "m", provider: "p" }, body.type));
      if (body.type === "get_stats")
        return json(response({ messageCount: 4 }, body.type));
      if (body.type === "get_queue")
        return json(response({ items: [], count: 0 }, body.type));
      return json(response({}, body.type));
    }
    return json(response({}));
  });
}

/**
 * Distances, in CSS px, from the bottom of one block to the heading of the
 * next. A message's bottom margin is invisible, so "room" is the gap the
 * reader sees between the last line of one block and the heading under it.
 */
function rhythm() {
  const rect = (el: Element) => el.getBoundingClientRect();
  const articles = Array.from(
    document.querySelectorAll<HTMLElement>(".message"),
  );
  const cards = Array.from(
    document.querySelectorAll<HTMLElement>(".transcript-row > .tool-card"),
  );
  const [prompt, before, after, second, trailing] = articles as [
    HTMLElement,
    HTMLElement,
    HTMLElement,
    HTMLElement,
    HTMLElement,
  ];
  const first = cards[0]!;
  const last = cards[cards.length - 1]!;
  // The top of a message is its heading (brand mark / "You" label).
  const headingTop = (article: HTMLElement) =>
    rect(article.querySelector(".message-heading")!).top;
  // The bottom of a message is its last rendered line, not its margin.
  const textBottom = (article: HTMLElement) =>
    rect(article.querySelector(".message-body")!).bottom;
  return {
    cardCount: cards.length,
    // Room a message already leaves before a tool row: the reference value.
    roomAbove: rect(first).top - textBottom(before),
    // Room between the divider closing a tool run and the next heading.
    roomAfterToAssistant: headingTop(after) - rect(first).bottom,
    // The follower of a tool run is whichever message comes next, whatever
    // its role: an assistant turn is left-aligned and a user prompt is a
    // right-aligned bubble, and both have to get the room.
    roomAfterRun: ((): number => {
      // Zero-height boundary rows sit between a tool row and the next block;
      // skip them so the measurement ends on real content.
      let sibling = last.closest(".transcript-row")!.nextElementSibling;
      while (sibling && !sibling.querySelector(":scope > .message"))
        sibling = sibling.nextElementSibling;
      const follower = sibling?.querySelector(
        ":scope > .message",
      ) as HTMLElement | null;
      return follower ? headingTop(follower) - rect(last).bottom : NaN;
    })(),
    followerIsUser: ((): boolean => {
      let sibling = last.closest(".transcript-row")!.nextElementSibling;
      while (sibling && !sibling.querySelector(":scope > .message"))
        sibling = sibling.nextElementSibling;
      return (
        sibling
          ?.querySelector(":scope > .message")
          ?.classList.contains("user") ?? false
      );
    })(),
    // Two messages in a row, neither after a tool row. The rule must leave
    // this alone, so it has to stay at `roomAbove` and not grow.
    messageToMessage: headingTop(second) - textBottom(after),
    // Control: a message that does not follow a tool row.
    promptToMessage: headingTop(before) - textBottom(prompt),
    lastCardBorder: getComputedStyle(last).borderBottomWidth,
    // In the flat layout the next row must start where this divider ends.
    flatRunGap:
      cards.length > 1 ? rect(cards[1]!).top - rect(first).bottom : null,
  };
}

test.describe("tool row spacing", () => {
  for (const width of [1280, 390]) {
    test(`keeps room after a tool run at ${width}px`, async ({ page }) => {
      await page.setViewportSize({ width, height: 900 });
      await mockHost(page);
      await page.goto(`/?session=${sessionId}`);
      const assistant = page.locator(".message.assistant").nth(1);
      await expect(assistant).toBeVisible();

      // Grouped (default): each run is one card, then an assistant message.
      const grouped = await page.evaluate(rhythm);
      expect(grouped.cardCount).toBe(2);
      // A message leaves `roomAbove` before a tool row. The same room has to
      // follow the run, before the next heading. The room above includes the
      // tail of the last line box of the message body and the room below does
      // not, hence the one-pixel tolerance.
      const symmetric = (after: number, above: number) =>
        Math.abs(after - above) <= 1;
      expect(symmetric(grouped.roomAfterToAssistant, grouped.roomAbove)).toBe(
        true,
      );
      // The last run is followed by a user prompt: same room, other layout.
      expect(grouped.followerIsUser).toBe(true);
      expect(symmetric(grouped.roomAfterRun, grouped.roomAbove)).toBe(true);
      // Only room was added: the divider itself is unchanged.
      expect(grouped.lastCardBorder).toBe("1px");
      // Two adjacent messages that do not follow a tool row keep exactly the
      // room they had. A rule that opened every gap would fail here.
      expect(grouped.messageToMessage).toBe(grouped.promptToMessage);
      expect(symmetric(grouped.messageToMessage, grouped.roomAbove)).toBe(true);

      // Flat: one card per call, each sharing its divider with the next.
      await page.evaluate(() =>
        localStorage.setItem("rpi-web-tool-message-display", "flat"),
      );
      await page.reload();
      await expect(page.locator(".message.assistant").nth(1)).toBeVisible();
      const flat = await page.evaluate(rhythm);
      expect(flat.cardCount).toBe(3);
      // A run of tool rows still closes straight onto the next row.
      expect(flat.flatRunGap!).toBeLessThanOrEqual(1);
      // Room before the first row of the run is unchanged by the layout.
      expect(symmetric(flat.roomAbove, grouped.roomAbove)).toBe(true);
      // Room after the last row of the run, before a user message.
      expect(flat.followerIsUser).toBe(true);
      expect(symmetric(flat.roomAfterRun, flat.roomAbove)).toBe(true);
    });
  }
});
