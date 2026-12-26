/**
 * Transcript rows.
 *
 * Native messages are not flat text: an assistant turn can carry thinking blocks
 * and tool calls, and tool results arrive as their own messages. Rendering them
 * as two parallel arrays (messages + tools) loses both the order and the empty
 * assistant turns, so everything is projected into one ordered row list instead.
 */

import type { MessageKey } from "./i18n";
import type { SeqEvent } from "./api";
import { isAskTool } from "./ask";
import { extensionToolPresentation } from "./extensionToolPresentation";
import {
  goalDispatchNotice,
  isNativeGoalMessage,
  type GoalDispatchNotice,
} from "./goalDispatch";
import { goalWaitOf, type GoalWait } from "./goalWait";
import { isHiddenCompletionNote } from "./localNotes";
import { isAutomaticGoalContinuation } from "./queueKind";

function snapshotMessageKey(message: unknown): string | null {
  if (!message || typeof message !== "object") return null;
  const record = message as Record<string, unknown>;
  if (
    typeof record.timestamp !== "number" ||
    !Number.isFinite(record.timestamp)
  )
    return null;
  const stable = (value: unknown): unknown => {
    if (Array.isArray(value)) return value.map(stable);
    if (value && typeof value === "object")
      return Object.fromEntries(
        Object.entries(value)
          .filter(([key]) => key !== "webTiming")
          .sort(([a], [b]) => a.localeCompare(b))
          .map(([key, item]) => [key, stable(item)]),
      );
    return value;
  };
  // `entryId`/`parentId` are transport-only: the live event projection does
  // not carry them, so they must not change snapshot/event identity.
  const { entryId: _entryId, parentId: _parentId, ...native } = record;
  return JSON.stringify(stable(native));
}

/** Native history can already contain messages completed during snapshot I/O. */
export function eventsAfterSnapshot(
  messages: unknown[],
  events: { seq: number; event: SeqEvent }[],
) {
  const committed = new Set(
    messages.map(snapshotMessageKey).filter((key) => key !== null),
  );
  const results = new Set(
    messages
      .filter(
        (value) =>
          !!value &&
          typeof value === "object" &&
          (value as Record<string, unknown>).role === "toolResult",
      )
      .map((value) =>
        String((value as Record<string, unknown>).toolCallId ?? ""),
      ),
  );
  const segments = new Map<string, number[]>();
  const redundant = new Set<number>();
  events.forEach(({ event }, index) => {
    if (
      !["message_start", "message_update", "message_end"].includes(event.type)
    )
      return;
    const message = event.message as Record<string, unknown> | undefined;
    const role = String(message?.role ?? "");
    if (role !== "assistant" && role !== "user") return;
    const segment =
      event.type === "message_start" ? [] : (segments.get(role) ?? []);
    segment.push(index);
    segments.set(role, segment);
    const key = snapshotMessageKey(message);
    if (event.type === "message_end") {
      if (key && committed.has(key))
        segment.forEach((item) => redundant.add(item));
      segments.delete(role);
    }
  });
  return events.filter(
    ({ event }, index) =>
      !redundant.has(index) &&
      !(
        event.type.startsWith("tool_execution_") &&
        results.has(String(event.toolCallId ?? ""))
      ),
  );
}

export interface ImageBlock {
  data?: string;
  mimeType?: string;
  url?: string;
  alt?: string;
}

export function imageBlocksOf(value: unknown): ImageBlock[] {
  if (!value || typeof value !== "object") return [];
  const content = (value as Record<string, unknown>).content;
  if (!Array.isArray(content)) return [];
  const images: ImageBlock[] = [];
  for (const block of content) {
    if (!block || typeof block !== "object") continue;
    const item = block as Record<string, unknown>;
    if (item.type === "image_url" && item.image_url && typeof item.image_url === "object") {
      const url = (item.image_url as Record<string, unknown>).url;
      if (typeof url === "string") images.push({ url });
      continue;
    }
    if (item.type !== "image") continue;
    const data = typeof item.data === "string" ? item.data : undefined;
    if (data) images.push({
      data,
      mimeType: typeof item.mimeType === "string" ? item.mimeType : undefined,
      alt: typeof item.alt === "string" ? item.alt : undefined,
    });
  }
  return images;
}

export interface ToolTiming {
  elapsedMs: number;
  running: boolean;
  receivedAt: number;
}

export function toolTiming(value: unknown): ToolTiming | undefined {
  if (!value || typeof value !== "object") return;
  const timing = value as Record<string, unknown>;
  if (
    typeof timing.elapsedMs !== "number" ||
    !Number.isFinite(timing.elapsedMs) ||
    timing.elapsedMs < 0
  )
    return;
  return {
    elapsedMs: timing.elapsedMs,
    running: timing.running === true,
    receivedAt: performance.now(),
  };
}

export function elapsedMs(timing: ToolTiming): number {
  return (
    timing.elapsedMs +
    (timing.running ? Math.max(0, performance.now() - timing.receivedAt) : 0)
  );
}

export function stopToolTimers(rows: Row[]): Row[] {
  return rows.map((row) =>
    row.kind === "tool" && row.timing?.running
      ? {
          ...row,
          status: "error",
          timing: {
            ...row.timing,
            elapsedMs: elapsedMs(row.timing),
            running: false,
          },
        }
      : row,
  );
}

const SHELL_TOOLS = new Set([
  "bash",
  "shell",
  "sh",
  "zsh",
  "run_command",
  "exec",
  "powershell",
  "pwsh",
]);

/** Shell tools render as a command card instead of a generic JSON call. */
export function isShellTool(name: string): boolean {
  return SHELL_TOOLS.has(name.trim().toLowerCase());
}

const COMMAND_KEYS = ["command", "cmd", "script"] as const;
const COMMAND_KEY_SET = new Set<string>(COMMAND_KEYS);

/** Split shell arguments into the command line and its scalar extras. */
export function shellCommand(args: unknown): {
  command: string;
  description?: string;
  meta: string;
} {
  if (typeof args === "string") return { command: args.trim(), meta: "" };
  if (!args || typeof args !== "object" || Array.isArray(args))
    return { command: "", meta: "" };
  const record = args as Record<string, unknown>;
  let command = "";
  for (const key of COMMAND_KEYS) {
    const value = record[key];
    if (typeof value === "string" && value.trim()) {
      command = value;
      break;
    }
  }
  const description = typeof record.description === "string"
    ? record.description.trim() || undefined
    : undefined;
  const meta = Object.entries(record)
    .filter(
      ([key, value]) =>
        !COMMAND_KEY_SET.has(key) &&
        (key !== "description" || description === undefined) &&
        (typeof value === "string" ||
          typeof value === "number" ||
          typeof value === "boolean") &&
        String(value).trim().length > 0,
    )
    .map(([key, value]) => `${key}=${String(value)}`)
    .join(" · ");
  return { command, description, meta };
}

const ANSI_ESCAPE = /\u001b\[[0-?]*[ -/]*[@-~]/g;

/** Terminal output is plain text: drop colour codes and normalise newlines. */
export function stripAnsi(text: string): string {
  return text.replace(ANSI_ESCAPE, "").replace(/\r\n/g, "\n");
}

function blocksToText(value: unknown): string {
  if (!Array.isArray(value)) return "";
  return value
    .map((block) =>
      block && typeof block === "object"
        ? String((block as Record<string, unknown>).text ?? "")
        : typeof block === "string"
          ? block
          : "",
    )
    .filter((text) => text.length > 0)
    .join("\n");
}

function toolResultRecord(result: unknown): Record<string, unknown> | null {
  if (typeof result !== "string") {
    return result && typeof result === "object"
      ? (result as Record<string, unknown>)
      : null;
  }
  if (!result.trimStart().startsWith("{")) return null;
  try {
    const parsed = JSON.parse(result) as Record<string, unknown> | null;
    if (
      parsed &&
      Array.isArray(parsed.content) &&
      ("details" in parsed || "usage" in parsed || "terminate" in parsed)
    ) {
      return parsed;
    }
  } catch {
    // Plain tool text can contain JSON-like output.
  }
  return null;
}

/** Extract text blocks without rendering the native tool result envelope. */
export function readOutput(result: unknown): string | null {
  const record = toolResultRecord(result);
  if (!record) return typeof result === "string" ? result : null;
  if (Array.isArray(record.content)) {
    const text = blocksToText(record.content);
    return text || null;
  }
  for (const key of ["text", "output", "result"]) {
    if (typeof record[key] === "string") return record[key] as string;
  }
  return null;
}
export function fileToolKind(name: string) {
  const tool = name.trim().toLowerCase().replace(/^functions\./, "");
  if (["read", "read_file", "readfile", "cat"].includes(tool)) return "read";
  if (["write", "write_file", "writefile"].includes(tool)) return "write";
  if (["edit", "apply_patch"].includes(tool)) return "edit";
}

export function toolResultSummaryKind(name: string) {
  const tool = name.trim().toLowerCase().replace(/^functions\./, "");
  if (["ls", "list", "list_files", "list_directory"].includes(tool)) return "directory";
  if (["rg", "grep", "glob", "find", "search", "search_files", "file_search", "websearch", "web_search"].includes(tool)) return "search";
  if (["fetch", "webfetch", "web_fetch", "http_get", "open_url"].includes(tool)) return "page";
}

export function toolResultMetadata(
  name: string,
  kind: NonNullable<ReturnType<typeof toolResultSummaryKind>>,
  result: unknown,
): { key: "toolEntryCount" | "toolMatchCount"; count: number } | { key: "toolHttpStatus"; code: number } | undefined {
  const record = toolResultRecord(result);
  const details = toolResultRecord(record?.details);
  const number = (...keys: string[]) => {
    for (const key of keys) {
      const value = details?.[key] ?? record?.[key];
      if (typeof value === "number" && Number.isSafeInteger(value) && value >= 0) return value;
    }
  };
  if (kind === "page") {
    const code = number("statusCode", "status_code", "httpStatus", "http_status", "status");
    return code !== undefined && code >= 100 && code <= 599
      ? { key: "toolHttpStatus", code }
      : undefined;
  }

  const key = kind === "directory" ? "toolEntryCount" : "toolMatchCount";
  const total = kind === "directory"
    ? number("totalEntries", "total_entries")
    : number("totalMatches", "total_matches");
  if (total !== undefined) return { key, count: total };
  if (
    details?.truncation || details?.entry_limit_reached || details?.entryLimitReached ||
    details?.match_limit_reached || details?.matchLimitReached
  ) return;
  const count = kind === "directory"
    ? number("entryCount", "entry_count")
    : number("matchCount", "match_count");
  if (count !== undefined) return { key, count };

  // Native ls prints one item per line. Grep uses ':' for matches and '-' for
  // context. Other tools may print prose or arbitrary command output.
  const tool = name.trim().toLowerCase().replace(/^functions\./, "");
  const text = readOutput(result)?.trim();
  if (!text) return;
  if (tool === "ls") {
    if (text === "(empty directory)") return { key, count: 0 };
    if (/\n\s*\n/.test(text)) return;
    return { key, count: text.split(/\r?\n/).length };
  }
  if (tool !== "rg" && tool !== "grep") return;
  if (text === "No matches found") return { key, count: 0 };
  const lines = text.split(/\r?\n/);
  const match = /^.+?:[1-9]\d*:/;
  const context = /^(?:.+?-[1-9]\d*-|--$)/;
  if (lines.every((line) => match.test(line) || context.test(line))) {
    const count = lines.filter((line) => match.test(line)).length;
    if (count > 0) return { key, count };
  }
}

export function shellResult(result: unknown) {
  const record = toolResultRecord(result);
  const details = toolResultRecord(record?.details);
  const exitCode = [
    record?.exitCode,
    record?.exit_code,
    record?.code,
    details?.exit_code,
  ].find(
    (code): code is number =>
      typeof code === "number" && Number.isInteger(code),
  );
  const stderr = typeof record?.stderr === "string" && !!record.stderr.trim();
  const streams = [record?.stdout, record?.stderr].filter(
    (value): value is string => typeof value === "string" && !!value.trim(),
  );
  let text = streams.length
    ? streams.join("\n")
    : readOutput(record ?? result) ?? "";
  if (!text.trim() && result != null && !Array.isArray(record?.content)) {
    try {
      text = typeof result === "object"
        ? JSON.stringify(result, null, 2)
        : String(result);
    } catch {
      text = String(result);
    }
  }
  const output = stripAnsi(text).replace(/\n+$/, "");
  return { output: output.trim() ? output : "", exitCode, stderr };
}

/** One node of an orchestrator execution DAG (`details.nodes`). */
export interface PlanNode {
  id: string;
  task: string;
  deps: string[];
  status: string;
  result?: string;
}

export interface PlanInfo {
  plan: string;
  outline: string[];
  active: boolean;
  /** Structured execution DAG; empty when the result is only prose. */
  nodes: PlanNode[];
  /** Nodes already `done`, derived from `nodes`. */
  done: number;
}

/**
 * Tools that publish a structured plan result: plan-mode's read-only design
 * workflow (`details.kind === "plan"`) and the orchestrator's execution DAG
 * (`details.nodes`).
 *
 * The name set also covers a host that returns only the prose content for
 * these calls; the tool name still routes them to the plan card.
 */
export const PLAN_TOOLS = new Set([
  "plan",
  "plan_mode_start",
  "plan_mode_complete",
]);

export function isPlanTool(name: string): boolean {
  return PLAN_TOOLS.has(
    name
      .trim()
      .toLowerCase()
      .replace(/^functions\./, ""),
  );
}

const PLAN_NODE_STATUSES = new Set([
  "pending",
  "running",
  "done",
  "failed",
  "skipped",
]);

/**
 * The orchestrator publishes its graph as `details.nodes`; anything unexpected
 * is dropped rather than rendered, so a malformed result degrades to the prose
 * fallback instead of an empty DAG panel.
 */
function planNodes(value: unknown): PlanNode[] {
  if (!Array.isArray(value)) return [];
  const nodes: PlanNode[] = [];
  for (const item of value) {
    if (!item || typeof item !== "object" || Array.isArray(item)) continue;
    const record = item as Record<string, unknown>;
    const id = typeof record.id === "string" ? record.id.trim() : "";
    if (!id) continue;
    const status =
      typeof record.status === "string"
        ? record.status.trim().toLowerCase()
        : "";
    const deps = Array.isArray(record.deps)
      ? record.deps
          .map((dep) => (typeof dep === "string" ? dep.trim() : ""))
          .filter(Boolean)
      : [];
    const result =
      typeof record.result === "string" && record.result.trim()
        ? record.result.trim()
        : undefined;
    nodes.push({
      id,
      task: typeof record.task === "string" ? record.task.trim() : "",
      deps,
      status: PLAN_NODE_STATUSES.has(status) ? status : "pending",
      result,
    });
  }
  return nodes;
}

function outlineFromMarkdown(plan: string): string[] {
  const lines = plan.split("\n");
  const list: string[] = [];
  const headings: string[] = [];
  for (const line of lines) {
    const item = line.match(/^\s*(?:[-*+]\s+|\d+\.\s+)(.+)$/);
    if (item) list.push(item[1].trim());
    const heading = line.match(/^\s*#{1,3}\s+(.+)$/);
    if (heading) headings.push(heading[1].trim());
    if (list.length >= 10) break;
  }
  return (list.length > 0 ? list : headings).slice(0, 10);
}

/** Extract a structured plan from a plan-mode/orchestrator call or result. */
export function planInfo(args: unknown, result: unknown): PlanInfo | null {
  let plan = "";
  let outline: string[] = [];
  let active = false;
  let nodes: PlanNode[] = [];
  const read = (value: unknown) =>
    value && typeof value === "object"
      ? (value as Record<string, unknown>)
      : null;
  const res = read(result);
  const details = res?.details;
  if (details && typeof details === "object") {
    const record = details as Record<string, unknown>;
    if (record.kind === "plan") {
      if (typeof record.plan === "string") plan = record.plan;
      if (Array.isArray(record.outline))
        outline = record.outline.filter(
          (item): item is string => typeof item === "string",
        );
      active = record.active === true;
    }
    nodes = planNodes(record.nodes);
    // A DAG counts as active while any node can still make progress, which is
    // true of a freshly authored plan and of a wave that left work behind.
    if (nodes.length > 0)
      active = nodes.some(
        (node) => node.status === "pending" || node.status === "running",
      );
  }
  if (!plan && res && Array.isArray(res.content)) {
    plan = blocksToText(res.content);
  }
  if (!plan && typeof result === "string") plan = result;
  if (!plan) {
    const argObj = read(args);
    if (argObj && typeof argObj.plan === "string") plan = argObj.plan;
  }
  if (!plan.trim() && nodes.length === 0) return null;
  if (outline.length === 0) outline = outlineFromMarkdown(plan);
  return {
    plan,
    outline,
    active,
    nodes,
    done: nodes.filter((node) => node.status === "done").length,
  };
}

export interface TodoItem {
  text: string;
  done: boolean;
  inProgress: boolean;
}

export interface TodoInfo {
  items: TodoItem[];
  done: number;
  total: number;
}

/** Native list results may hide completed items; their header counts the whole list. */
export function todoInfo(result: unknown): TodoInfo | null {
  let text = "";
  if (typeof result === "string") text = result;
  else if (result && typeof result === "object") {
    const record = result as Record<string, unknown>;
    if (Array.isArray(record.content)) text = blocksToText(record.content);
    else if (typeof record.text === "string") text = record.text;
  }
  text = text.trim();
  if (!text) return null;
  if (text === "No todos") return { items: [], done: 0, total: 0 };
  const items: TodoItem[] = [];
  for (const line of text.split("\n")) {
    const match = line.match(
      /^\s*\[([\u2713\u2714xX\u2022 ])\]\s*(?:#\d+:\s*)?(.+)$/,
    );
    if (match) {
      const mark = match[1];
      items.push({
        done: /[\u2713\u2714xX]/.test(mark),
        inProgress: mark === "\u2022",
        text: match[2].trim(),
      });
    }
  }
  const visibleDone = items.filter((item) => item.done).length;
  const firstLine = text.split("\n", 1)[0].trim();
  const summary = firstLine.match(/^(\d+)\/(\d+) completed$/);
  if (summary) {
    const done = Number(summary[1]);
    const total = Number(summary[2]);
    if (
      Number.isSafeInteger(done) &&
      Number.isSafeInteger(total) &&
      done <= total &&
      done >= visibleDone &&
      total - done >= items.length - visibleDone &&
      (items.length > 0 || text === firstLine)
    )
      return { items, done, total };
  }
  // Older tool results may contain only checklist lines, without a global header.
  return items.length ? { items, done: visibleDone, total: items.length } : null;
}

export interface EditInfo {
  path: string;
  edits: { oldText: string; newText: string }[];
}

function stringField(value: unknown): string {
  return typeof value === "string" ? value : "";
}

/** Extract `edit`/`write` tool arguments into a diff-shaped view. */
export function editInfo(name: string, args: unknown): EditInfo | null {
  if (!args || typeof args !== "object" || Array.isArray(args)) return null;
  const record = args as Record<string, unknown>;
  const path = stringField(record.path ?? record.filePath);

  if (name === "write") {
    const content = stringField(record.content);
    if (!content) return null;
    return { path, edits: [{ oldText: "", newText: content }] };
  }

  if (name !== "edit") return null;
  const edits: { oldText: string; newText: string }[] = [];
  if (Array.isArray(record.edits)) {
    for (const edit of record.edits) {
      if (!edit || typeof edit !== "object") continue;
      const item = edit as Record<string, unknown>;
      edits.push({
        oldText: stringField(item.oldText),
        newText: stringField(item.newText),
      });
    }
  } else if (
    typeof record.oldText === "string" ||
    typeof record.newText === "string"
  ) {
    edits.push({
      oldText: stringField(record.oldText),
      newText: stringField(record.newText),
    });
  }
  if (!path && edits.length === 0) return null;
  return { path, edits };
}

/** Heuristic for tool results that are prose worth rendering as Markdown. */
export function formattedToolJson(text: string): string | undefined {
  if (text.length > 128 * 1024 || !/^\s*[{[]/.test(text)) return undefined;
  try {
    const value: unknown = JSON.parse(text);
    const tokens = text.replace(/("(?:[^"\\]|\\.)*")|\s+/g, "$1");
    if (JSON.stringify(value) === tokens) return JSON.stringify(value, null, 2);
  } catch {
    // Tool output can start with a brace without being valid JSON.
  }
  return undefined;
}

export function isMarkdownText(text: string): boolean {
  if (/\*\*[^*]+\*\*|__[^_]+__|\[[^\]]+\]\([^)]+\)/.test(text)) return true;
  return /(^|\n)\s*(#{1,6}\s|[-*+]\s|\d+\.\s|```|>\s|\|.*\|)/.test(text);
}

export type ToolStatus = "pending" | "running" | "done" | "error";

export type Row = RowContent & {
  entryId?: string;
  /**
   * Native parent entry of `entryId` (null for a root entry). Undefined means
   * the source could not report it (live SSE rows, older hosts), so callers
   * must not infer a rewind target from position alone.
   */
  parentId?: string | null;
};

type RowContent =
  | { kind: "boundary"; id: string }
  | { kind: "text"; id: string; role: "user" | "assistant"; text: string }
  | {
      kind: "image";
      id: string;
      role: "user" | "assistant";
      image: ImageBlock;
      /** Payload stripped while the owning block is released. */
      released?: boolean;
    }
  | { kind: "thinking"; id: string; text: string }
  | {
      kind: "tool";
      presentation?: string;
      presentationBlocks?: unknown;
      id: string;
      /** Observed native ID only; row IDs may contain synthetic fallbacks. */
      nativeToolCallId?: string;
      name: string;
      args?: unknown;
      result?: unknown;
      images?: ImageBlock[];
      status: ToolStatus;
      timing?: ToolTiming;
    }
  | {
      kind: "note";
      id: string;
      text: string;
      goalDispatch?: GoalDispatchNotice;
      goalWait?: GoalWait;
      translation?: {
        key: MessageKey;
        values?: Record<string, string | number>;
      };
    };

type Block = Record<string, unknown>;

function blocksOf(message: Record<string, unknown>): Block[] {
  const content = message.content;
  if (!Array.isArray(content)) return [];
  return content.filter(
    (block): block is Block => !!block && typeof block === "object",
  );
}

function textBlocks(message: Record<string, unknown>): string[] {
  const content = message.content;
  if (typeof content === "string") return content.trim() ? [content] : [];
  return blocksOf(message)
    .filter((block) => block.type === "text" && typeof block.text === "string")
    .map((block) => String(block.text))
    .filter((text) => text.trim().length > 0);
}

/** Visible text of a message; thinking and tool calls are projected separately. */
export function textOf(value: unknown): string {
  if (!value || typeof value !== "object") return "";
  return textBlocks(value as Record<string, unknown>).join("\n\n");
}

/** Rows for one assistant message, in block order. */
export function rowsFromAssistant(
  message: Record<string, unknown>,
  prefix: string,
): Row[] {
  const rows: Row[] = [];
  for (const [index, block] of blocksOf(message).entries()) {
    if (block.type === "text" && typeof block.text === "string") {
      if (!block.text.trim()) continue;
      const previous = rows[rows.length - 1];
      if (previous?.kind === "text" && previous.role === "assistant") {
        previous.text = `${previous.text}\n\n${block.text}`;
      } else {
        rows.push({
          kind: "text",
          id: `${prefix}:b${index}`,
          role: "assistant",
          text: block.text,
        });
      }
    } else if (block.type === "image" || block.type === "image_url") {
      const image = imageBlocksOf({ content: [block] })[0];
      if (image) rows.push({ kind: "image", id: `${prefix}:b${index}`, role: "assistant", image });
    } else if (block.type === "thinking") {
      const text =
        typeof block.thinking === "string"
          ? block.thinking
          : typeof block.text === "string"
            ? block.text
            : "";
      if (!text.trim()) continue;
      rows.push({ kind: "thinking", id: `${prefix}:b${index}`, text });
    } else if (block.type === "toolCall") {
      // A streamed tool call only carries its id once it is complete; before
      // that there is nothing to key the row on, and `tool_execution_start`
      // opens the row anyway.
      const callId = typeof block.id === "string" ? block.id : "";
      if (!callId) continue;
      rows.push({
        kind: "tool",
        id: `call-${callId}`,
        nativeToolCallId: callId,
        name: String(block.name ?? "tool"),
        args: block.arguments,
        status: (block.webTiming as { running?: boolean } | undefined)?.running
          ? "running"
          : "pending",
        timing: toolTiming(block.webTiming),
      });
    }
  }
  return rows;
}

/**
 * Most tools need only text; ask history needs its native answer metadata and a
 * plan card needs the structured `details` its result publishes. Without the
 * latter a restored or refreshed plan renders the tool's raw text as prose.
 */
export function resultOf(message: Record<string, unknown>): unknown {
  const name = String(message.toolName ?? "");
  if (
    message.details &&
    typeof message.details === "object" &&
    (isAskTool(name) || isPlanTool(name) || toolResultSummaryKind(name) ||
      extensionToolPresentation(name)?.group ||
      (isShellTool(name) && Number.isInteger((message.details as Record<string, unknown>).exit_code)))
  )
    return { content: message.content, details: message.details };
  const texts = textBlocks(message);
  if (texts.length > 0) return texts.join("\n");
  return (message.content as unknown) ?? "";
}

/** Keep user text IDs compatible while projecting native image blocks too. */
export function rowsFromUser(
  message: unknown,
  prefix: string,
  entryId?: string,
): Row[] {
  const rows: Row[] = [];
  const text = textOf(message);
  const images = imageBlocksOf(message);
  if (text) {
    const identity = { id: prefix, ...(entryId ? { entryId } : {}) };
    const goal = images.length ? undefined : goalDispatchRow(text, identity);
    rows.push(goal ?? { kind: "text", ...identity, role: "user", text });
  }
  images.forEach((image, index) => {
    rows.push({ kind: "image", id: `${prefix}:image${index}`, role: "user", image });
  });
  return rows;
}

function goalDispatchRow(
  text: string,
  identity: { id: string; entryId?: string },
): Row | undefined {
  if (isAutomaticGoalContinuation(text)) {
    // Keep the native entry as a boundary for rewind and run timing.
    return { kind: "boundary", ...identity };
  }
  const goalDispatch = goalDispatchNotice(text);
  if (goalDispatch) return { kind: "note", ...identity, text, goalDispatch };
}

/**
 * Project a native `get_messages` snapshot into rows, keeping message order and
 * folding each tool result into the row of the call it answers.
 */
export function rowsFromMessages(raw: unknown[]): Row[] {
  const rows: Row[] = [];
  raw.forEach((value, index) => {
    if (!value || typeof value !== "object") return;
    const message = value as Record<string, unknown>;
    const role = String(message.role ?? "assistant");
    // The session entry id makes a row stable across pages and reloads; the
    // index only backs it when a source lacks one (older hosts).
    const key =
      typeof message.entryId === "string" ? message.entryId : `s${index}`;
    const before = rows.length;
    const parentId =
      typeof message.parentId === "string"
        ? message.parentId
        : message.parentId === null
          ? null
          : undefined;
    try {
    if (role === "user") {
      rows.push(
        ...rowsFromUser(
          message,
          key,
          typeof message.entryId === "string" ? message.entryId : undefined,
        ),
      );
      return;
    }

    if (role === "assistant") {
      const assistant = rowsFromAssistant(message, key);
      rows.push(...assistant);
      if (
        !assistant.length &&
        (message.stopReason === "error" || message.stopReason === "aborted")
      ) {
        // Keep the failed run between the wait notices on either side.
        rows.push({ kind: "boundary", id: key });
      }
      return;
    }

    if (role === "toolResult") {
      const callId = String(message.toolCallId ?? "");
      const id = callId ? `call-${callId}` : `call-${key}`;
      const status: ToolStatus = message.isError ? "error" : "done";
      const existing = rows.findIndex(
        (row) => row.kind === "tool" && row.id === id,
      );
      if (existing >= 0) {
        const row = rows[existing];
        if (row.kind === "tool") {
          rows[existing] = {
            ...row,
            result: resultOf(message),
            images: imageBlocksOf(message),
            status,
            timing: toolTiming(message.webTiming) ?? row.timing,
          };
        }
        // Tool results fold into an earlier card, but their chronological
        // boundary must stay here: a stopped run can end on this result.
        rows.push({ kind: "boundary", id: `${key}:end` });
        return;
      }
      rows.push({
        kind: "tool",
        id,
        nativeToolCallId: typeof message.toolCallId === "string" ? message.toolCallId : undefined,
        name: String(message.toolName ?? "tool"),
        result: resultOf(message),
        images: imageBlocksOf(message),
        status,
        timing: toolTiming(message.webTiming),
      });
      rows.push({ kind: "boundary", id: `${key}:end` });
      return;
    }

    if (role === "compaction") {
      const before = Number(message.tokensBefore ?? 0);
      const kept = Number(message.retainedMessages ?? 0);
      rows.push({
        kind: "note",
        id: `compaction-${key}`,
        text: `Conversation compacted · ${before.toLocaleString()} tokens before, ${kept} messages kept.`,
        translation: {
          key: "compactedMessage",
          values: { before: before.toLocaleString(), kept },
        },
      });
      return;
    }

    const text = textOf(message);
    if (text) {
      const nativeGoal = isNativeGoalMessage(message);
      const goal = nativeGoal ? goalDispatchRow(text, { id: key }) : undefined;
      const goalWait = nativeGoal ? goalWaitOf(message, text) : undefined;
      rows.push(goal ?? { kind: "note", id: key, text, goalWait });
    }
    } finally {
      // Multiple projected blocks share one native entry. The footer goes
      // after its last row, never after every text/tool/image block.
      if (typeof message.entryId === "string") {
        for (let n = before; n < rows.length; n++) rows[n].entryId = message.entryId;
      }
      if (parentId !== undefined) {
        for (let n = before; n < rows.length; n++) rows[n].parentId = parentId;
      }
    }
  });
  return rows;
}

/** Collapse adjacent wait notices for the same goal after history pages merge. */
export function groupConsecutiveGoalWaits(rows: Row[]): Row[] {
  let grouped: Row[] | undefined;
  for (let index = 0; index < rows.length; index++) {
    const first = rows[index];
    if (first.kind !== "note" || !first.goalWait) continue;
    const wait = first.goalWait;
    const reasons = new Set([wait.reason]);
    let count = 1;
    let next = index + 1;
    for (; next < rows.length; next++) {
      const row = rows[next];
      if (isHiddenCompletionNote(row)) continue;
      const candidate = row.kind === "note" ? row.goalWait : undefined;
      if (candidate?.goalId !== wait.goalId || candidate.title !== wait.title)
        break;
      reasons.add(candidate.reason);
      count++;
      grouped ??= rows.slice();
      // Preserve native anchors, including a run footer on a folded row.
      const { id, entryId, parentId } = row;
      grouped[next] = { kind: "boundary", id, entryId, parentId };
    }
    if (grouped && count > 1) {
      const uniqueReasons = [...reasons];
      grouped[index] = {
        ...first,
        text: [first.text, ...uniqueReasons.slice(1)].join("\n"),
        goalWait: { ...wait, group: { count, reasons: uniqueReasons } },
      };
      index = next - 1;
    }
  }
  return grouped ?? rows;
}

type ToolRow = Extract<Row, { kind: "tool" }>;

export interface ToolGroups {
  /** Owner row id → the tool rows folded into it (never empty). */
  groups: Map<string, ToolRow[]>;
  /** Rows rendered inside an owner; they must not render on their own. */
  folded: Set<string>;
}

/**
 * Display-only grouping of adjacent tool messages.
 *
 * A folded tool result leaves a chronological boundary after its card so run
 * footers stay accurate; that `:end` boundary is not a visual break. Any other
 * boundary, a non-tool row, an ineligible card, or a row whose run footer
 * renders beneath it ends the group, so nothing is folded across a real
 * separation in the transcript.
 */
export function groupConsecutiveTools(
  rows: Row[],
  groupable: (row: ToolRow) => boolean,
  footerRows: ReadonlySet<string>,
): ToolGroups {
  const groups = new Map<string, ToolRow[]>();
  const folded = new Set<string>();
  let current: ToolRow[] = [];
  const flush = () => {
    if (current.length >= 2) {
      groups.set(current[0].id, current.slice(1));
      for (const row of current.slice(1)) folded.add(row.id);
    }
    current = [];
  };
  for (const row of rows) {
    if (row.kind === "boundary") {
      if (!/:end$/.test(row.id)) flush();
      continue;
    }
    if (row.kind !== "tool" || !groupable(row)) {
      flush();
      continue;
    }
    // A run footer renders inside this row's own transcript slot. Folding the
    // row away would drop the footer, and folding later calls above it would
    // move them before the run boundary, so such a row stays on its own.
    if (footerRows.has(row.id)) {
      flush();
      continue;
    }
    current.push(row);
  }
  flush();
  return { groups, folded };
}

export function prependRows(older: Row[], current: Row[]): Row[] {
  const merged = [...older];
  for (const row of current) {
    const existing = merged.findIndex(
      (candidate) =>
        candidate.kind === "tool" &&
        row.kind === "tool" &&
        candidate.id === row.id,
    );
    if (existing < 0) {
      if (!merged.some((candidate) => candidate.id === row.id))
        merged.push(row);
      continue;
    }
    const candidate = merged[existing];
    if (candidate.kind !== "tool" || row.kind !== "tool") continue;
    merged[existing] = {
      ...candidate,
      nativeToolCallId: row.nativeToolCallId ?? candidate.nativeToolCallId,
      name: row.name !== "tool" ? row.name : candidate.name,
      args: row.args ?? candidate.args,
      result: row.result ?? candidate.result,
      images: row.images ?? candidate.images,
      timing: row.timing ?? candidate.timing,
      entryId: row.result !== undefined ? row.entryId ?? candidate.entryId
        : candidate.result !== undefined ? candidate.entryId ?? row.entryId : row.entryId ?? candidate.entryId,
      status:
        row.status === "error" || row.status === "done"
          ? row.status
          : candidate.status,
    };
  }
  return merged;
}

/** Replace the rows a live tool row would be rendered from. */
export function upsertTool(
  rows: Row[],
  id: string,
  patch: {
    nativeToolCallId?: string;
    presentation?: string;
    presentationBlocks?: unknown;
    name?: string;
    args?: unknown;
    result?: unknown;
    images?: ImageBlock[];
    status?: ToolStatus;
    timing?: ToolTiming;
  },
): Row[] {
  const rowId = `call-${id}`;
  const index = rows.findIndex(
    (row) => row.kind === "tool" && row.id === rowId,
  );
  if (index < 0) {
    return [
      ...rows,
      {
        kind: "tool",
        id: rowId,
        nativeToolCallId: patch.nativeToolCallId,
        presentation: patch.presentation,
        presentationBlocks: patch.presentationBlocks,
        name: patch.name ?? "tool",
        args: patch.args,
        result: patch.result,
        images: patch.images,
        status: patch.status ?? "running",
        timing: patch.timing,
      },
    ];
  }
  const next = [...rows];
  const row = next[index];
  if (row.kind === "tool") {
    next[index] = {
      ...row,
      nativeToolCallId: patch.nativeToolCallId ?? row.nativeToolCallId,
      name: patch.name ?? row.name,
      presentationBlocks: patch.presentationBlocks,
      presentation: patch.presentation ?? (patch.name && patch.name !== row.name ? undefined : row.presentation),
      args: patch.args ?? row.args,
      result: patch.result ?? row.result,
      images: patch.images ?? row.images,
      status: patch.status ?? row.status,
      timing: patch.timing ?? row.timing,
    };
  }
  return next;
}

/** Drop every row produced by one streaming assistant message. */
export function withoutPrefix(rows: Row[], prefix: string): Row[] {
  return rows.filter((row) => !row.id.startsWith(`${prefix}:`));
}

/**
 * Cut the transcript back to just before one user entry.
 *
 * Used when a prompt is re-edited: the host rewinds the branch to that entry's
 * parent, so every row from the edited prompt onwards belongs to a branch the
 * conversation no longer follows. Matching is by native entry identity only; a
 * row without one (a local notice, an optimistic send) is kept, and the next
 * run-boundary snapshot is authoritative for the rest.
 */
export function trimToEntry(rows: Row[], entryId: string): Row[] {
  const cut = rows.findIndex((row) => row.entryId === entryId);
  return cut < 0 ? rows : rows.slice(0, cut);
}
