import { test, type Page } from "@playwright/test";
import { mkdirSync } from "node:fs";

const sessionId = "session-1";
const caps = {
  protocol: "rpi", version: "1.4.0", piCompatibilityTarget: "1.2.0",
  supportedCommands: ["get_state","get_messages","get_queue","prompt","abort","set_model","set_thinking_level","get_available_models","get_available_thinking_levels"],
  supportedActions: ["projects","queue","queue_status"], parityComplete: false,
};
const session = { sessionId, projectId: "project-a", title: "打磨工作台界面", tags: [], status: "ready",
  createdAt: 1800000000000, updatedAt: 1800000000100, lastSeq: 4, error: null, relation: null,
  parentSessionId: null, forkEntryId: null, latestSettlement: null };
const resp = (data: unknown, command = "mock") => ({ type: "response", command, success: true, data });
const messages = [
  { role: "user", entryId: "u1", timestamp: 1700000000000, content: [{ type: "text", text: "梳理 mobile transcript 的间距，并修一下窄屏下的 diff 排版。" }] },
  { role: "assistant", entryId: "a1", timestamp: 1700000001000, content: [{ type: "text", text: "我先检查会话快照和消息窗口的衔接，再调整 transcript 滚动与工具卡片间距。" }] },
  { role: "assistant", entryId: "a2", timestamp: 1700000002000, content: [
    { type: "toolCall", id: "read-1", name: "read", arguments: { path: "src/transcriptWindow.ts" } },
    { type: "toolCall", id: "edit-1", name: "edit", arguments: { path: "src/transcriptWindow.ts", edits: [{ oldText: "const gap = 12;\nconst pad = 8;", newText: "const gap = 10;\nconst pad = 12;\nexport const compact = true;" }] } },
    { type: "toolCall", id: "read-2", name: "read", arguments: { path: "src/mobile.css" } },
  ]},
  { role: "toolResult", entryId: "r1", toolCallId: "read-1", toolName: "read", timestamp: 1700000002100, content: [{ type: "text", text: "export function transcriptWindow() { return 20; }" }] },
  { role: "toolResult", entryId: "r2", toolCallId: "edit-1", toolName: "edit", timestamp: 1700000002200, content: [{ type: "text", text: "Edited src/transcriptWindow.ts" }] },
  { role: "toolResult", entryId: "r3", toolCallId: "read-2", toolName: "read", timestamp: 1700000002300, content: [{ type: "text", text: ".transcript { padding: 12px; }" }] },
  { role: "assistant", entryId: "a3", timestamp: 1700000003000, content: [{ type: "text", text: "diff 视图已按阅读宽度自适应，窄屏下工具栏会自动换行：diff 在移动端可以完整展开，字段与计数都不会被截断。" }] },
];

async function mock(page: Page) {
  await page.route("**/api/v1/**", (route) => {
    const u = new URL(route.request().url()); const p = u.pathname;
    if (p === "/api/v1/auth") return route.fulfill({ json: { required: false, authenticated: true } });
    if (p === "/api/v1/capabilities") return route.fulfill({ json: caps });
    if (p === "/api/v1/projects") return route.fulfill({ json: { projects: [{ id: "project-a", name: "pi-rust", path: "/workspace/pi-rust", archived: false }], defaultProjectId: "project-a", projectsRoot: "/workspace/projects" } });
    if (p === "/api/v1/sessions/metadata/batch") return route.fulfill({ json: { updated: [], updatedSessions: [], skipped: [] } });
    if (p === "/api/v1/sessions") return route.fulfill({ json: { sessions: [{ ...session, pinned: false, archived: false }] } });
    if (p === `/api/v1/sessions/${sessionId}/snapshot`) return route.fulfill({ json: { sessionId, status: "ready", messages, events: [], history: { records: [], total: 0, limit: 100, hasMore: false, firstSeq: 0, lastSeq: 0, openOperations: [] }, lastSeq: 4, leafId: "leaf-1", pendingResume: false } });
    if (p.endsWith("/events")) return route.fulfill({ status: 200, contentType: "text/event-stream", body: 'event: ready\ndata: {"type":"ready"}\n\n' });
    if (p.endsWith("/commands")) {
      const body = route.request().postDataJSON() as { type?: string } | null; const command = body?.type ?? "mock";
      if (command === "get_available_models") return route.fulfill({ json: resp({ models: [{ id: "hy4-flash-free", provider: "workbuddy-cn", name: "Hy4 Flash Free", contextWindow: 960000 }] }, command) });
      if (command === "get_available_thinking_levels") return route.fulfill({ json: resp({ levels: ["minimal", "high"] }, command) });
      if (command === "get_state") return route.fulfill({ json: resp({ sessionId, leafId: "leaf-1", queue: { steeringCount: 0, followUpCount: 0 }, stats: { messageCount: 0, cachedTokens: 0, uncachedTokens: 0, totalTokens: 0, costTotal: 0 } }, command) });
      return route.fulfill({ json: resp({ messages: [], total: 0, hasMore: false }, command) });
    }
    return route.fulfill({ json: {} });
  });
}

test("article mobile recording", async ({ browser }) => {
  const context = await browser.newContext({ viewport: { width: 390, height: 844 }, deviceScaleFactor: 2, isMobile: true, hasTouch: true });
  const page = await context.newPage();
  mkdirSync("/tmp/shots2/webmob2x", { recursive: true });
  await mock(page);
  await page.goto(`/?session=${sessionId}`, { waitUntil: "domcontentloaded" });
  await page.waitForSelector(".transcript");
  await page.waitForTimeout(500);
  let n = 0;
  const frames: { file: string; ms: number }[] = [];
  const snap = async (ms: number) => {
    const file = `/tmp/shots2/webmob2x/${String(n).padStart(3,"0")}.png`;
    await page.screenshot({ path: file });
    frames.push({ file, ms }); n++;
  };
  await snap(900);
  const group = page.locator(".grouped-tool-card").first();
  await group.locator(":scope > summary").click();
  await page.waitForTimeout(250);
  await snap(1100);
  const edit = page.locator(".edit-card").first();
  await edit.locator(":scope > summary").scrollIntoViewIfNeeded();
  await edit.locator(":scope > summary").click();
  await page.waitForTimeout(250);
  await snap(1600);
  for (let i = 0; i < 14; i++) {
    await page.mouse.wheel(0, 38);
    await page.waitForTimeout(45);
    await snap(70);
  }
  await page.waitForTimeout(250);
  await snap(1100);
  console.log("FRAMES", JSON.stringify(frames));
  await context.close();
});
