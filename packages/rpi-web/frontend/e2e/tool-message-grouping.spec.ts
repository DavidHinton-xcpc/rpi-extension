import { expect, test, type Page } from "@playwright/test";
import { openSettings } from "./controls";

// Grouped tool messages: adjacent tool calls in one assistant turn collapse
// into a single "Tool process · N" card, and the flat layout stays available
// from Settings. Native rows, arguments and results must survive both modes.

const sessionId = "session-tool-display";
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
  title: "Tool display fixture",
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
        name: "edit",
        arguments: {
          path: "src/app.ts",
          edits: [{ oldText: "before", newText: "after" }],
        },
      },
      {
        type: "toolCall",
        id: "call-3",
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
    toolName: "edit",
    isError: false,
    content: [{ type: "text", text: "Edited src/app.ts" }],
    timestamp: 4,
  },
  {
    entryId: "message-5",
    role: "toolResult",
    toolCallId: "call-3",
    toolName: "bash",
    isError: false,
    content: [{ type: "text", text: "lint clean" }],
    timestamp: 5,
  },
];

async function mockHost(page: Page, fixtureMessages = messages) {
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
        messages: fixtureMessages,
        events: [],
        lastSeq: 5,
        leafId: "message-5",
        pendingResume: false,
      });
    if (pathname === `/api/v1/sessions/${sessionId}/message-window`)
      return json({
        messages: fixtureMessages,
        firstId: "message-1",
        lastId: "message-5",
        nextBeforeId: null,
        nextAfterId: null,
        hasMoreBefore: false,
        hasMoreAfter: false,
        leafId: "message-4",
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
        return json(response({ modelId: "m", provider: "p" }, body.type));
      if (body.type === "get_stats")
        return json(response({ messageCount: 2 }, body.type));
      if (body.type === "get_queue")
        return json(response({ items: [], count: 0 }, body.type));
      return json(response({}, body.type));
    }
    return json(response({}));
  });
}

test("grouped tool messages collapse adjacent calls and keep every detail", async ({
  page,
}) => {
  await mockHost(page);
  await page.goto(`/?session=${sessionId}`);

  // Grouping is the default, so a fresh browser already renders one card.
  const cards = page.locator(".transcript-row > .tool-card");
  await expect(cards).toHaveCount(1);
  await expect(cards.first()).toHaveClass(/grouped-tool-card/);

  const dialog = await openSettings(page);
  await expect(
    dialog
      .getByRole("group", { name: "Tool message display", exact: true })
      .getByRole("button", { name: "Grouped", exact: true }),
  ).toHaveAttribute("aria-pressed", "true");
  await page.keyboard.press("Escape");
  await expect(page.getByRole("dialog")).toHaveCount(0);

  // One card for the run, not one per call.
  const card = cards.first();
  await expect(card).toHaveClass(/grouped-tool-card/);
  await expect(card.locator(":scope > summary .tool-action")).toHaveText(
    "Tool process · 3 commands",
  );
  await expect(card.locator(":scope > summary .tool-target")).toHaveText(
    "Run command",
  );

  // Every call stays individually expandable, including the edit card.
  await card.locator(":scope > summary").click();
  const members = card.locator(".grouped-tool-item .tool-card");
  await expect(members).toHaveCount(3);
  await expect(members.nth(0).locator("summary")).toContainText("npm test");
  await expect(members.nth(1)).toHaveClass(/edit-card/);
  await expect(members.nth(1).locator("summary")).toContainText("src/app.ts");
  await expect(members.nth(2).locator("summary")).toContainText("npm run lint");
  await members.nth(0).locator(":scope > summary").click();
  await expect(members.nth(0).locator(".shell-output")).toContainText(
    "tests passed",
  );
  await members.nth(1).locator(":scope > summary").click();
  await expect(members.nth(1).locator(".edit-line.add")).toContainText("after");

  // Switching back to the flat layout restores one card per call.
  const settings = await openSettings(page);
  await settings
    .getByRole("group", { name: "Tool message display", exact: true })
    .getByRole("button", { name: "Flat", exact: true })
    .click();
  await page.keyboard.press("Escape");
  await expect(page.locator(".transcript-row > .tool-card")).toHaveCount(3);
  await expect(page.locator(".grouped-tool-card")).toHaveCount(0);
  await expect
    .poll(() =>
      page.evaluate(() => localStorage.getItem("rpi-web-tool-message-display")),
    )
    .toBe("flat");
});

test("failed tool calls keep the group and their details collapsed", async ({
  page,
}) => {
  const failedResult = {
    entryId: "message-3",
    role: "toolResult",
    toolCallId: "call-1",
    toolName: "bash",
    isError: true,
    content: [{ type: "text", text: "tests failed" }],
    timestamp: 3,
  };
  const failedMessages = [
    ...messages.slice(0, 2),
    failedResult,
    ...messages.slice(3),
  ];
  await mockHost(page, failedMessages);
  await page.goto(`/?session=${sessionId}`);

  const card = page.locator(".transcript-row > .grouped-tool-card");
  await expect(card).toHaveCount(1);
  await expect(card).not.toHaveAttribute("open", "");
  // The failure annotation survives in the header even while collapsed.
  await expect(card.locator(":scope > summary")).toContainText("failed");

  await card.locator(":scope > summary").click();
  const members = card.locator(".grouped-tool-item .tool-card");
  await expect(members).toHaveCount(3);
  await expect(members.nth(0)).toHaveClass(/failed/);
  await expect(members.nth(0)).not.toHaveAttribute("open", "");
  await expect(members.nth(0).locator("summary")).toContainText("npm test");
  await expect(members.nth(0).locator("summary")).toContainText("failed");
});

test("a single failed command stays collapsed", async ({ page }) => {
  await page.addInitScript(() => {
    localStorage.setItem("rpi-web-language", "en");
    localStorage.setItem("rpi-web-tool-message-display", "flat");
  });
  await mockHost(page, [
    ...messages.slice(0, 2),
    {
      entryId: "message-3",
      role: "toolResult",
      toolCallId: "call-1",
      toolName: "bash",
      isError: true,
      content: [{ type: "text", text: "tests failed" }],
      timestamp: 3,
    },
  ]);
  await page.goto(`/?session=${sessionId}`);

  const card = page.locator(".transcript-row > .shell-card.failed");
  await expect(card).toHaveCount(1);
  await expect(card).not.toHaveAttribute("open", "");
  await expect(card.locator(":scope > summary")).toContainText("npm test");
  await expect(card.locator(":scope > summary")).toContainText("failed");

  await card.locator(":scope > summary").click();
  await expect(card.locator(".shell-output")).toContainText("tests failed");
});
