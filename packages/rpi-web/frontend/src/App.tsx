import { workspaceFeatures } from "./workspace";
import { createPortal } from "react-dom";
import { BrandLogo } from "./BrandLogo";
import { writeClipboardText } from "./clipboard";
import { startVisibleInterval } from "./visibleInterval";
import {
  memo,
  useCallback,
  useContext,
  useEffect,
  useEffectEvent,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type FormEvent,
  type CSSProperties,
  type DragEvent as ReactDragEvent,
  type ReactNode,
} from "react";
import {
  AlertTriangle,
  ArrowDown,
  Blocks,
  ArrowUp,
  Bot,
  Check,
  ChevronDown,
  Code2,
  Copy,
  Download,
  Files,
  GitBranch,
  ListOrdered,
  ListTodo,
  Loader2,
  Image,
  LogOut,
  Maximize2,
  Minimize2,
  Moon,
  Paperclip,
  PanelLeft,
  Play,
  RotateCcw,
  Search,
  Settings2,
  ShieldCheck,
  SlidersHorizontal,
  Sparkles,
  SquarePen,
  Sun,
  Target,
  Timer,
  Volume2,
  VolumeX,
  X,
} from "lucide-react";
import { useInstallApp } from "./installApp";
import { FilePreview } from "./FilePreview";
import { readPreviewLink } from "./previewLink";
import type { ProjectFileLink } from "./messageLinks";
import { speakableText, splitForSpeech } from "./speech";
import { loadWebExtensions } from "./webExtensions";
import {
  ComposerDock,
  ExtensionSettingsSections,
  ExtensionToolbar,
} from "./composerDock";
import { autoGrowTextarea } from "./composerSize";
import { resolveComposerDock, useExtensionStore } from "./extensionHost";
import { MarkdownBody } from "./MarkdownBody";
import { FOOTER_METRIC_ICONS } from "./footerMetricIcons";
import { ShellCommand } from "./ShellCommand";
import { GrepResult, parseGrepOutput } from "./GrepResult";
import {
  extensionToolPresentation,
  nativeToolPresentation,
  type ExtensionToolGroup,
} from "./extensionToolPresentation";
import { NativeToolBlocks } from "./NativeToolBlocks";
import { StructuredToolResult } from "./StructuredToolResult";
import { playwrightFailure, ShellTestFailure } from "./ShellTestFailure";
import { SessionAnswerBadge, SessionIssueBadge } from "./SessionIssueBadge";
import { ConversationTimeline } from "./ConversationTimeline";
import { MessageSearch } from "./MessageSearchPanel";
import { ProviderManager, type ProviderOAuth } from "./ProviderManager";
import {
  OAuthApprovalDialog,
  oauthApproval,
  parseAuthorizationUrl,
  type OAuthApproval,
} from "./OAuthApprovalDialog";
import {
  readModelPreference,
  writeModelPreference,
  type ModelPreference,
  type ModelSelected,
} from "./modelPreference";
import {
  readSessionRuntimePreference,
  writeSessionRuntimePreference,
  type SessionRuntimeChoice,
} from "./sessionRuntimePreference";
import { rememberConnectionError } from "./connectionErrors";
import {
  FOOTER_METRICS,
  FOOTER_METRIC_LABELS,
  normalizeFooterMetrics,
  readFooterMetricPreference,
  writeFooterMetricPreference,
  type FooterMetric,
  type FooterMetricPreference,
} from "./footerMetrics";
import {
  formatFooterTokensPerSecond,
  formatFooterTtft,
  readFooterTiming,
  reduceFooterTiming,
  writeFooterTiming,
  EMPTY_FOOTER_TIMING_CLOCK,
  type FooterTimingClock,
} from "./footerTiming";
import {
  readToolMessageDisplay,
  writeToolMessageDisplay,
  type ToolMessageDisplay,
} from "./toolMessageDisplay";
import {
  normalizeSessionAutoArchiveDays,
  sessionAutoArchiveOptions,
  readSessionAutoArchivePreference,
  bulkMetadataSessionLimit,
  staleSessionIds,
  writeSessionAutoArchivePreference,
  type SessionAutoArchivePreference,
} from "./sessionAutoArchive";
import {
  clampCompactionPercent,
  compactionPercentOptions,
  DEFAULT_COMPACTION_SETTINGS,
  normalizeCompactionSettings,
  percentToReserveTokens,
  reserveTokensToPercent,
  type CompactionSettings as CompactionSettingsValue,
} from "./compactionSettings";
import { ResourcePanel } from "./ResourcePanel";
import { useTheme } from "./useTheme";
import { useComposerRuntimeLabels } from "./useComposerRuntimeLabels";
import { useHistoricalMessages } from "./useHistoricalMessages";
import {
  createUpdateScheduler,
  type UpdateScheduler,
} from "./streamUpdates";
import {
  segmentBlocks,
  stripReleasedImages,
} from "./historyBlocks";
import { AskCard } from "./AskCard";
import { askInfo, isAskTool } from "./ask";
import { DelegationCard } from "./DelegationCard";
import {
  latestMessageStats,
  mergeRuntimeRead,
  messageContext,
  messageOutputTokens,
} from "./messageStats";
import {
  delegationInfo,
  isDelegationTool,
  retainDelegationProgress,
} from "./delegation";
import { isGoalDispatchPrompt, queueDeliverAs } from "./queueKind";
import {
  api,
  ApiError,
  commandData,
  extensionCommands,
  hostIsRetired,
  roleOf,
  type AbortResult,
  type HostSlashCommand,
  type StopRunResult,
  type Capabilities,
  type ModelDescriptor,
  type Project,
  type QueueItem,
  type RuntimeState,
  type SeqEvent,
  type SessionSummary,
  type ToolCatalog,
} from "./api";
import {
  detectLanguage,
  saveLanguage,
  translate,
  valueLabel,
  type Language,
  type MessageKey,
} from "./i18n";
import { Splitter, useStoredNumber, Workbench } from "./Workbench";
import { displayedVersion } from "./version";
import { MenuSelect } from "./MenuSelect";
import { LoginScreen } from "./LoginScreen";
import { ZoomableImage } from "./ZoomableImage";
import { ProjectImageContext, projectImageSource } from "./projectImages";
import { useTranscriptViewport } from "./useTranscriptViewport";
import {
  previewTranscriptWindow,
  retainEarlierTranscript,
  type EarlierTranscriptPage,
  type TranscriptWindow,
} from "./transcriptWindow";
import { openSessionEventStream } from "./sessionEventStream";
import { armMonitor, disarmMonitor, listenToMonitor } from "./monitorBridge";
import {
  createBufferedAssistantView,
  withBufferedAssistantEvents,
  type BufferedAssistantView,
} from "./bufferedAssistant";
import {
  coalesceRefresh,
  isPushInvalidation,
  isRetryablePushRead,
  SESSION_PUSH_EVENTS,
} from "./sessionPush";
import { isHiddenCompletionNote, restoreRowsWithNotes } from "./localNotes";
import { GoalWaitNotice } from "./GoalWaitNotice";
import {
  useRunTimings,
  useSessionRunTimings,
  timingByRow,
} from "./useRunTimings";
import { groupTodoUpdates, isTodoTool } from "./todoGroups";
import { RunElapsed } from "./RunElapsed";
import { SessionWork } from "./SessionWork";
import {
  ToolProgramChildren,
  ToolProgramProvider,
} from "./ToolProgramChildren";
import { parentToolCallId } from "./toolProgram";
import { AttachmentCard, UserMessageBody } from "./AttachmentCard";
import {
  ToolDisclosure,
  ToolDetailDisclosure,
  ToolOutputPane,
  toolSummary,
  useToolExpansion,
  type ToolExpansion,
} from "./ToolDisclosure";
import {
  ConfirmDialog,
  Modal,
  PromptDialog,
  ProjectDialog,
  ProjectRenameDialog,
  ProjectSidebar,
  RenameDialog,
  TagsDialog,
} from "./ProjectSidebar";
import {
  loadedSearchResults,
  summaryMatches,
  type MessageSearchResult,
} from "./messageSearch";
import {
  rowsFromAssistant,
  rowsFromMessages,
  rowsFromUser,
  groupConsecutiveGoalWaits,
  prependRows,
  upsertTool,
  withoutPrefix,
  trimToEntry,
  groupConsecutiveTools,
  eventsAfterSnapshot,
  toolTiming,
  isShellTool,
  readOutput,
  shellCommand,
  shellResult,
  fileToolKind,
  formattedToolJson,
  toolResultSummaryKind,
  toolResultMetadata,
  planInfo,
  isPlanTool,
  todoInfo,
  editInfo,
  isMarkdownText,
  imageBlocksOf,
  type ImageBlock,
  type PlanInfo,
  type TodoInfo,
  type EditInfo,
  elapsedMs,
  stopToolTimers,
  type ToolTiming,
  textOf,
  type Row,
} from "./transcript";

// Huawei Browser/HarmonyOS needs a page-side cutout strip in Element
// Fullscreen; see the `huaweiFullscreen` state below.
function isHuaweiBrowser() {
  return /HuaweiBrowser|HarmonyOS/i.test(navigator.userAgent);
}

function isImageAttachment(name: string, mimeType = "") {
  return (
    mimeType.toLowerCase().startsWith("image/") ||
    /\.(?:avif|bmp|gif|jpe?g|png|svg|webp)$/i.test(name)
  );
}

type Attachment = {
  name: string;
  path: string;
  size: number;
  previewUrl?: string;
};

const DRAFT_STORAGE_KEY = "rpi-session-drafts";

function loadDrafts(): Map<string, string> {
  try {
    const raw = localStorage.getItem(DRAFT_STORAGE_KEY);
    if (!raw) return new Map();
    const parsed = JSON.parse(raw) as unknown;
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed))
      return new Map();
    return new Map(
      Object.entries(parsed as Record<string, unknown>).filter(
        (entry): entry is [string, string] =>
          typeof entry[0] === "string" &&
          typeof entry[1] === "string" &&
          entry[1].length > 0,
      ),
    );
  } catch {
    return new Map();
  }
}

/**
 * 50 ms of silence: enough for a gesture-initiated play to unlock the shared
 * audio element without making a sound.
 */
const SILENT_AUDIO =
  "data:audio/wav;base64,UklGRrQBAABXQVZFZm10IBAAAAABAAEAQB8AAEAfAAABAAgAZGF0YZABAACAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICA";

/** `play()` outside a gesture is rejected by autoplay policies. */
function isAutoplayBlocked(cause: unknown) {
  if (!(cause instanceof DOMException)) return false;
  return (
    cause.name === "NotAllowedError" ||
    /user gesture|not allowed by the user agent|autoplay/i.test(cause.message)
  );
}

/**
 * Touch keyboards have no Shift, so Enter must keep inserting newlines there.
 * A coarse pointer is the reliable signal, but some Android browsers report a
 * fine pointer (desktop or stylus modes) while still running on a phone.
 */
function isMobileViewport() {
  return (
    window.matchMedia("(pointer: coarse)").matches ||
    /Android|iPhone|iPad|iPod|Mobile|HarmonyOS|HuaweiBrowser/i.test(
      navigator.userAgent,
    )
  );
}

function saveDrafts(drafts: Map<string, string>) {
  try {
    if (drafts.size === 0) {
      localStorage.removeItem(DRAFT_STORAGE_KEY);
      return;
    }
    localStorage.setItem(
      DRAFT_STORAGE_KEY,
      JSON.stringify(Object.fromEntries(drafts)),
    );
  } catch {
    /* optional browser persistence */
  }
}

const EVENT_TYPES = [
  "ready",
  "agent_start",
  "operation_accepted",
  "agent_end",
  "agent_settled",
  "turn_start",
  "turn_end",
  "message_start",
  "message_update",
  "message_end",
  "tool_execution_start",
  "tool_execution_update",
  "tool_execution_end",
  "ui_dialog_request",
  "ui_dialog_closed",
  "retry_scheduled",
  "host_error",
  "host_closed",
] as const;

type ToolRow = Extract<Row, { kind: "tool" }>;

function latestUserText(rows: Row[]) {
  for (let index = rows.length - 1; index >= 0; index--) {
    const row = rows[index];
    if (row.kind === "text" && row.role === "user") return row;
  }
}

function formatToolDuration(timing: ToolTiming) {
  const seconds = elapsedMs(timing) / 1000;
  return seconds < 60
    ? `${seconds.toFixed(1)}s`
    : seconds < 3600
      ? `${Math.floor(seconds / 60)}m ${Math.floor(seconds % 60)}s`
      : `${Math.floor(seconds / 3600)}h ${Math.floor(seconds / 60) % 60}m ${Math.floor(seconds % 60)}s`;
}

const ZERO_TIMING: ToolTiming = { elapsedMs: 0, running: false, receivedAt: 0 };

function isGroupableTool(row: ToolRow) {
  // Match WorkrPi's adjacent tool-card grouping: edit/read/bash all stay
  // eligible, while Web-only cards that need direct interaction stay flat.
  return (
    !row.images?.length &&
    !isTodoTool(row.name) &&
    !isPlanTool(row.name) &&
    !isAskTool(row.name) &&
    !isDelegationTool(row.name)
  );
}

/**
 * The branch point to rewind to before re-sending an edited prompt.
 *
 * A user entry's parent is the entry immediately before it on the branch, so
 * rewinding there discards the prompt and everything the run produced from it.
 * `null` means the prompt is the branch root. The host-reported `parentId` is the
 * only exact source: position in the loaded window is not the same thing (the
 * parent can be an entry the transcript does not render at all), and guessing
 * wrong would cut a different branch. `undefined` therefore means "unknown",
 * and callers must refuse the edit instead of falling back to a neighbour.
 */
function editRewindTarget(
  row: Extract<Row, { kind: "text" }>,
): string | null | undefined {
  return row.parentId;
}

type QueuedSend = {
  sessionId: string;
  item: QueueItem;
  index: number;
  steeringId?: string;
  promptAfter?: { seq: number; lastEntryId?: string };
};

type UiDialogOption = {
  title?: string;
  description?: string;
  value?: unknown;
  permission?: string;
};

type UiDialog = {
  requestId: string;
  toolCallId?: string;
  /** Plugin deadline in seconds, counted from the moment the card opens. */
  timeout?: number;
  ui: {
    purpose?: "question" | "permission" | string;
    question?: string;
    header?: string;
    message?: string;
    context?: string;
    kind?: string;
    options?: UiDialogOption[];
    allowFreeform?: boolean;
    allowMultiple?: boolean;
    allowComment?: boolean;
    suggest?: string;
    freeform?: boolean;
    timeout?: number;
  };
};

type TextRequest =
  | {
      kind: "prompt";
      title: string;
      message?: string;
      actionLink?: { url: string; label: string };
      defaultValue?: string;
    }
  | { kind: "confirm"; title: string; message: string; confirmLabel?: string };
type SlashCommand = {
  name: string;
  usage: string;
  hint: string;
  enabled: boolean;
};

/** Resolve a `/model` argument against the advertised catalog. */
function modelKey(model: { provider?: string | null; id: string }) {
  return JSON.stringify([model.provider ?? "", model.id]);
}

function matchModel(models: ModelDescriptor[], query: string) {
  const needle = query.toLowerCase();
  if (!needle) return undefined;
  for (const predicate of [
    (entry: ModelDescriptor) =>
      `${entry.provider}/${entry.id}`.toLowerCase() === needle,
    (entry: ModelDescriptor) => entry.id.toLowerCase() === needle,
    (entry: ModelDescriptor) => entry.name.toLowerCase() === needle,
    (entry: ModelDescriptor) => entry.provider.toLowerCase() === needle,
    (entry: ModelDescriptor) => entry.id.toLowerCase().includes(needle),
    (entry: ModelDescriptor) => entry.name.toLowerCase().includes(needle),
    (entry: ModelDescriptor) => entry.provider.toLowerCase().includes(needle),
  ]) {
    const matches = models.filter(predicate);
    if (matches.length) return matches.length === 1 ? matches[0] : undefined;
  }
  return undefined;
}

const LOCAL_SLASH_COMMANDS = new Set(["/help", "/tools"]);

/**
 * How many times a failing event stream may reopen its host before the client
 * reports the session as unavailable. A healthy stream refills the budget.
 */
const MAX_REARMS = 3;

const FAST_SNAPSHOT_OPTIONS = {
  limit: 40,
  includeHistory: false,
  includeParentIds: true,
} as const;

/**
 * Read the native snapshot, reopening the session first when its host is not
 * running (a bridge restart leaves only the registry entry behind).
 *
 * Keep the first paint small and defer history to the diagnostics refresh. The
 * transcript can request older messages on demand, so loading 80 messages plus
 * 100 history records is unnecessary on every session switch.
 */
async function snapshotOf(
  sessionId: string,
  options: {
    limit?: number;
    includeHistory?: boolean;
    includeParentIds?: boolean;
    signal?: AbortSignal;
    liveOnly?: boolean;
  } = FAST_SNAPSHOT_OPTIONS,
) {
  try {
    return await api.snapshot(sessionId, options);
  } catch (cause) {
    // Aborting a superseded read must not reopen its old session. Authentication
    // failures also belong to the access boundary, not the host lifecycle.
    if (
      options.liveOnly ||
      options.signal?.aborted ||
      (cause instanceof ApiError && cause.status === 401)
    )
      throw cause;
    await api.openSession(sessionId, options.signal);
    return api.snapshot(sessionId, options);
  }
}

function Mark({ large = false }: { large?: boolean }) {
  return (
    <div className={`brand-mark ${large ? "large" : ""}`} aria-hidden="true">
      <BrandLogo size={large ? 58 : 28} />
    </div>
  );
}

function safeJson(value: unknown) {
  if (typeof value === "string") return value;
  try {
    return JSON.stringify(value, null, 2);
  } catch {
    return String(value);
  }
}

function pathOfArgs(args: unknown) {
  if (!args || typeof args !== "object" || Array.isArray(args)) return "";
  const record = args as Record<string, unknown>;
  return typeof record.path === "string"
    ? record.path
    : typeof record.filePath === "string"
      ? record.filePath
      : typeof record.file_path === "string"
        ? record.file_path
        : "";
}

function syntaxForPath(path: string) {
  const file = path.split(/[\\/]/).pop()?.toLowerCase() ?? "";
  if (file === "dockerfile") return "dockerfile";
  if (file === "makefile") return "makefile";
  const extension = file.includes(".") ? file.split(".").pop() : "";
  const syntax: Record<string, string> = {
    c: "c",
    cc: "cpp",
    cpp: "cpp",
    cs: "csharp",
    css: "css",
    gd: "gdscript",
    go: "go",
    h: "c",
    hpp: "cpp",
    html: "xml",
    java: "java",
    js: "javascript",
    json: "json",
    jsx: "jsx",
    md: "markdown",
    mjs: "javascript",
    py: "python",
    rs: "rust",
    sh: "bash",
    sql: "sql",
    svelte: "xml",
    toml: "ini",
    ts: "typescript",
    tsx: "tsx",
    vue: "xml",
    xml: "xml",
    yaml: "yaml",
    yml: "yaml",
  };
  return syntax[extension ?? ""] ?? "text";
}

function fencedCode(text: string, syntax: string) {
  const longestFence = Math.max(
    2,
    ...Array.from(text.matchAll(/`+/g), (match) => match[0].length),
  );
  const fence = "`".repeat(longestFence + 1);
  return `${fence}${syntax}\n${text.replace(/\r\n/g, "\n")}\n${fence}`;
}

function nativeReadRange(args: unknown, text: string) {
  const offset = args && typeof args === "object" && "offset" in args ? args.offset : 1;
  if (typeof offset !== "number" || !Number.isSafeInteger(offset) || offset < 0 || !text || /^\[Line \d+ is /.test(text)) return;
  const first = Math.max(offset, 1);
  const normalized = text.replace(/\r\n/g, "\n");
  const suffix = /\n\n(\[(?:Showing lines \d+-\d+ of \d+(?: \([^\n]+\))?|\d+ more lines in file)\. Use offset=\d+ to continue\.\])$/.exec(normalized);
  const source = suffix ? normalized.slice(0, suffix.index) : normalized;
  const last = first + source.split("\n").length - 1;
  if (Number.isSafeInteger(last)) return { first, last, source, notice: suffix?.[1] };
}

/** Render read results as source code instead of wrapping them as prose. */
function ReadCode({
  path,
  text,
  range,
  language,
}: {
  path: string;
  text: string;
  range?: ReturnType<typeof nativeReadRange>;
  language: Language;
}) {
  const syntax = syntaxForPath(path);
  const filename = path.split(/[/\\]/).at(-1);
  const title = filename === "SKILL.md" ? filename : path;
  return (
    <div className="read-code">
      <MarkdownBody
        text={fencedCode(range?.source ?? text, syntax)}
        language={language}
        allowCodeWrap
        firstCodeLine={range?.first}
        codeHeader={title ? (
          <span className="read-code-file">
            <span className="read-code-path" title={path}>{title}</span>
            {range ? (
              <span className="read-code-syntax">
                {range.first === range.last
                  ? translate(language, "readCodeLine", { line: range.first })
                  : translate(language, "readCodeLines", { first: range.first, last: range.last })}
              </span>
            ) : syntax !== "text" && <span className="read-code-syntax">{syntax.toUpperCase()}</span>}
          </span>
        ) : undefined}
      />
      {range?.notice && <p className="read-code-notice">{range.notice}</p>}
    </div>
  );
}

/** 1234 -> 1.2k, 1234567 -> 1.2M. */
function formatTokens(value: number) {
  if (!Number.isFinite(value) || value <= 0) return "0";
  if (value >= 1_000_000) return `${(value / 1_000_000).toFixed(1)}M`;
  if (value >= 1_000)
    return `${(value / 1_000).toFixed(value >= 10_000 ? 0 : 1)}k`;
  return String(Math.round(value));
}

function formatOutputTokens(value: number | null) {
  if (value == null) return "—";
  if (value >= 10_000_000) return `${Math.round(value / 1_000_000)}M`;
  // The TUI rounds the exact .25 tie to even. Both formatters round .75 up.
  if (value >= 1_000_000 && value % 1_000_000 === 250_000)
    return `${Math.floor(value / 1_000_000)}.2M`;
  if (value >= 1_000 && value < 10_000 && value % 1_000 === 250)
    return `${Math.floor(value / 1_000)}.2k`;
  return formatTokens(value);
}

function formatFooterTokens(value: number | null) {
  return value == null ? "—" : formatTokens(value);
}

function statNumber(
  stats: RuntimeState["stats"],
  keys: string[],
): number | null {
  if (!stats) return null;
  const values = stats as unknown as Record<string, unknown>;
  for (const key of keys) {
    const value = values[key];
    if (typeof value === "number" && Number.isFinite(value)) return value;
  }
  return null;
}

function normalizeRuntimeStats(value: unknown): RuntimeState["stats"] {
  if (!value || typeof value !== "object" || Array.isArray(value)) return null;
  const record = value as Record<string, unknown>;
  const looksLikeStats = (candidate: Record<string, unknown>) =>
    [
      "input",
      "output",
      "inputTokens",
      "outputTokens",
      "cacheRead",
      "cachedTokens",
      "totalTokens",
      "operationCount",
    ].some((key) => key in candidate);
  if (looksLikeStats(record)) return record as unknown as RuntimeState["stats"];
  for (const key of ["stats", "usage", "data"]) {
    const nested = record[key];
    if (nested && typeof nested === "object" && !Array.isArray(nested)) {
      const nestedRecord = nested as Record<string, unknown>;
      if (looksLikeStats(nestedRecord)) {
        return nestedRecord as unknown as RuntimeState["stats"];
      }
    }
  }
  for (const nested of Object.values(record)) {
    if (nested && typeof nested === "object" && !Array.isArray(nested)) {
      const nestedRecord = nested as Record<string, unknown>;
      if (looksLikeStats(nestedRecord)) {
        return nestedRecord as unknown as RuntimeState["stats"];
      }
    }
  }
  return record as unknown as RuntimeState["stats"];
}

function inputTokenCount(stats: RuntimeState["stats"]) {
  const input = statNumber(stats, ["inputTokens", "input", "promptTokens"]);
  if (input != null) return input;
  const cached = cachedTokenCount(stats);
  const uncached = statNumber(stats, ["uncachedTokens"]);
  return cached != null && uncached != null ? cached + uncached : null;
}

function outputTokenCount(stats: RuntimeState["stats"]) {
  const output = statNumber(stats, [
    "outputTokens",
    "output",
    "completionTokens",
  ]);
  if (output != null) return output;
  const total = statNumber(stats, ["totalTokens"]);
  const input = inputTokenCount(stats);
  return total != null && input != null ? Math.max(0, total - input) : null;
}

function cachedTokenCount(stats: RuntimeState["stats"]) {
  return statNumber(stats, ["cachedTokens", "cacheRead"]);
}

function totalTokenCount(stats: RuntimeState["stats"]) {
  const total = statNumber(stats, ["totalTokens"]);
  if (total != null) return total;
  const input = inputTokenCount(stats) ?? 0;
  const output = outputTokenCount(stats) ?? 0;
  const cached = cachedTokenCount(stats) ?? 0;
  const written = statNumber(stats, ["cacheWrite"]) ?? 0;
  return input + output + cached + written > 0
    ? input + output + cached + written
    : null;
}

function cacheHitRatio(stats: RuntimeState["stats"]): number | null {
  if (!stats) return null;
  if (
    typeof stats.cacheHitRatio === "number" &&
    Number.isFinite(stats.cacheHitRatio)
  ) {
    return Math.max(0, Math.min(1, stats.cacheHitRatio));
  }
  const cached = cachedTokenCount(stats) ?? 0;
  const uncached = statNumber(stats, ["uncachedTokens"]);
  const input = inputTokenCount(stats);
  const total = uncached != null ? cached + uncached : (input ?? 0);
  return total > 0 ? cached / total : null;
}

/** One line of a provider error, for a transcript row. */
function shortReason(value: unknown) {
  if (value == null) return "";
  const text = typeof value === "string" ? value : errorText(value);
  const line = text.split("\n")[0] ?? "";
  return line.length > 160 ? `${line.slice(0, 157)}…` : line;
}

function errorText(cause: unknown) {
  return cause instanceof Error ? cause.message : String(cause);
}

function sessionLifecycleError(cause: unknown, language: Language) {
  if (!(cause instanceof ApiError)) return null;
  const zh = language === "zh";
  switch (cause.code) {
    case "session_busy":
      return zh
        ? "会话仍在运行，请先停止并等待结束后再操作。"
        : "Session is running. Stop it and wait for it to settle before trying again.";
    case "session_idle_unknown":
      return zh
        ? "暂时无法确认会话是否空闲，请稍后重试。"
        : "Cannot confirm the session is idle. Try again later.";
    case "session_deleting":
      return zh
        ? "会话正在删除，无法打开或操作。请在会话操作菜单中重试永久删除。"
        : "Session deletion is incomplete. Retry permanent deletion from Session actions before opening or using it.";
    case "session_archived":
      return zh
        ? "请先恢复会话再打开（会话操作 → 恢复会话）。"
        : "Restore the chat before opening it (Session actions → Restore chat).";
    default:
      // Never display remote deletion diagnostics (which may contain private paths).
      if (cause.code?.includes("delet"))
        return zh
          ? "永久删除未完成。请检查会话状态后手动重试。"
          : "Permanent deletion did not complete. Check the session state, then retry manually.";
      return null;
  }
}

function sessionSelectionError(session?: SessionSummary) {
  return session?.deleting
    ? new ApiError("", 409, "session_deleting")
    : session?.archived
      ? new ApiError("", 409, "session_archived")
      : null;
}

type SessionCompletionNotification = {
  id: string;
  sessionId: string;
  title: string;
  outcome: string;
  error: string;
};

function isFailedOutcome(outcome: string) {
  return ["failed", "error", "interrupted", "aborted", "stopped"].includes(
    outcome,
  );
}

function hasUserTurn(session: SessionSummary) {
  return Boolean(
    session.title?.trim() ||
    session.lastTurnEndedAt ||
    session.latestSettlement ||
    session.lastSeq > 0,
  );
}

type SettlementIdentity = NonNullable<SessionSummary["latestSettlement"]>;
const SESSION_NOTIFICATION_SUCCESS_TIMEOUT_MS = 6_000;
const SESSION_NOTIFICATION_ERROR_TIMEOUT_MS = 12_000;

function settlementKey(
  settlement: SettlementIdentity | null | undefined,
  fallbackSeq?: number,
) {
  if (!settlement) return null;
  if (settlement.runId) return `run:${settlement.runId}`;
  if (settlement.seq != null) return `seq:${settlement.seq}`;
  // Older native settlement payloads do not carry a run ID or their SSE
  // sequence. The session summary still exposes the sequence as lastSeq;
  // use it so the live event and the polling refresh share one identity.
  if (fallbackSeq != null) return `seq:${fallbackSeq}`;
  if (settlement.outcome) return `outcome:${settlement.outcome}`;
  return null;
}

function normalizeLevel(value: unknown) {
  return typeof value === "string" ? value : "";
}

export default function App() {
  function errorText(cause: unknown) {
    return (
      sessionLifecycleError(cause, language) ??
      (cause instanceof Error ? cause.message : String(cause))
    );
  }

  function retirementError(cause: unknown, deleting = false) {
    return (
      sessionLifecycleError(cause, language) ??
      (language === "zh"
        ? deleting
          ? "永久删除未完成。请检查会话状态后手动重试。"
          : "无法更新会话，请稍后重试。"
        : deleting
          ? "Permanent deletion did not complete. Check the session state, then retry manually."
          : "Could not update the chat. Try again later.")
    );
  }
  const [capabilities, setCapabilities] = useState<Capabilities | null>(null);
  const [sessionSelectionInitialized, setSessionSelectionInitialized] = useState(false);
  const workspace = useMemo(() => workspaceFeatures(capabilities), [capabilities]);
  const {
    liveOnly,
    actions,
    sessionPush,
    sessionWebSocket,
    livePrompt: desktopLivePrompt,
  } = workspace;
  const [missingDesktopSession, setMissingDesktopSession] = useState<string | null>(null);
  const [nativeMessageQueries, setNativeMessageQueries] = useState(false);
  // `/capabilities` describes the Web service's static command surface, not the
  // native host that happens to be running under it. A session snapshot carries
  // the child's own `supportedCommands`, which is the only authoritative answer
  // for a command the adapter merely forwards (`stop_run`). `null` means the
  // live host has not reported yet, so callers fall back to the static list.
  const [supportsStreamingPrompt, setSupportsStreamingPrompt] = useState(false);
  const [hostCommands, setHostCommands] = useState<Set<string> | null>(null);
  // Extension-registered slash commands from the native `get_commands`
  // catalog. Browser-side routes always win name conflicts; `null` keeps the
  // palette on the built-in list (older host or the read failed).
  const [extensionSlashCommands, setExtensionSlashCommands] = useState<
    HostSlashCommand[] | null
  >(null);
  const [authRequired, setAuthRequired] = useState(false);
  const [authenticated, setAuthenticated] = useState(false);
  const [authChecked, setAuthChecked] = useState(false);
  const [accessCheckFailed, setAccessCheckFailed] = useState(false);
  const [authRevision, setAuthRevision] = useState(0);
  const [passwordDraft, setPasswordDraft] = useState("");
  const [authBusy, setAuthBusy] = useState(false);
  const [authError, setAuthError] = useState("");
  const [sessions, setSessions] = useState<SessionSummary[]>([]);
  // Carry a blocked-link explanation through the first conversation reset.
  const initialSelectionError = useRef("");
  const [sessionId, setSessionId] = useState("");
  const [timelineOpen, setTimelineOpen] = useState(false);
  const [immersive, setImmersive] = useState(false);
  // Mobile keeps the whole page visible (including the composer) and only
  // asks the browser to hide its own chrome. Desktop keeps the CSS immersive
  // reading mode; the two paths are deliberately independent.
  const [browserFullscreen, setBrowserFullscreen] = useState(false);
  const browserFullscreenRef = useRef(false);
  // Huawei Browser/HarmonyOS extends the WebView under the camera cutout on
  // Element Fullscreen while `env(safe-area-inset-top)` stays 0, so its sticky
  // toolbar lands in the hardware row. Other browsers (Edge, Safari) already
  // draw that row themselves and must keep the untouched 0.1.85 behaviour.
  const huaweiFullscreen = browserFullscreen && isHuaweiBrowser();
  const immersiveActionsRef = useRef<{ exit: () => void } | null>(null);
  useEffect(() => {
    setTimelineOpen(false);
  }, [sessionId]);

  useEffect(() => {
    if (!immersive) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") immersiveActionsRef.current?.exit();
    };
    document.addEventListener("keydown", onKeyDown);
    return () => document.removeEventListener("keydown", onKeyDown);
  }, [immersive]);

  // Only observes browser fullscreen we requested. A system gesture or Esc
  // that leaves fullscreen just resets the toggle; page UI is never hidden.
  useEffect(() => {
    const onChange = () => {
      const active = Boolean(document.fullscreenElement);
      if (!active && browserFullscreenRef.current) {
        browserFullscreenRef.current = false;
        setBrowserFullscreen(false);
      }
    };
    document.addEventListener("fullscreenchange", onChange);
    return () => document.removeEventListener("fullscreenchange", onChange);
  }, []);
  const [projects, setProjects] = useState<Project[]>([]);
  const [projectsRoot, setProjectsRoot] = useState("");
  const [projectDialog, setProjectDialog] = useState(false);
  const [projectRenameTarget, setProjectRenameTarget] =
    useState<Project | null>(null);
  const [renameTarget, setRenameTarget] = useState<SessionSummary | null>(null);
  const [tagsTarget, setTagsTarget] = useState<SessionSummary | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<SessionSummary | null>(null);
  const [deletePending, setDeletePending] = useState(false);
  const deleteInFlight = useRef(false);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [extensionsOpen, setExtensionsOpen] = useState(false);
  const extensionStore = useExtensionStore();
  const extensionDock = resolveComposerDock(extensionStore);
  const hasExtensionDock = extensionDock.hasDock;
  const textareaGrowCleanup = useRef<(() => void) | null>(null);
  const textareaGrow = useCallback((node: HTMLTextAreaElement | null) => {
    // Callback refs receive null on unmount/replacement; release the observers
    // and window listener from the previous node instead of leaking them.
    textareaGrowCleanup.current?.();
    textareaGrowCleanup.current = null;
    autoGrowTextarea(node);
    if (!node || typeof ResizeObserver === "undefined") return;
    const resize = () => autoGrowTextarea(node);
    const observer = new ResizeObserver(resize);
    observer.observe(node);
    // Mobile browsers resize the layout viewport (and therefore the CSS
    // `max-height` of the textarea) when a soft keyboard opens without
    // changing the textarea box itself, so re-measure on window resize too.
    window.addEventListener("resize", resize);
    textareaGrowCleanup.current = () => {
      observer.disconnect();
      window.removeEventListener("resize", resize);
    };
  }, []);

  const [toolMessageDisplay, setToolMessageDisplay] =
    useState<ToolMessageDisplay>(readToolMessageDisplay);
  const [autoArchive, setAutoArchive] = useState<SessionAutoArchivePreference>(
    readSessionAutoArchivePreference,
  );
  const [compactionSettings, setCompactionSettings] =
    useState<CompactionSettingsValue | null>(null);
  // Optimistic toggle state prevents the switch from snapping back while the
  // host round-trip is in flight (or if the host temporarily rejects a write).
  const [compactionEnabledDraft, setCompactionEnabledDraft] = useState<
    boolean | null
  >(null);
  const [compactionError, setCompactionError] = useState("");
  const [compactionBusy, setCompactionBusy] = useState(false);
  const [footerMetrics, setFooterMetrics] = useState<FooterMetricPreference>(
    readFooterMetricPreference,
  );
  // TTFT and tokens/s are measured from the native event stream's arrival on
  // this page. Each session keeps its own last measurement in browser storage,
  // so sessions are isolated and switching to a session without one clears the
  // readouts; only a later streamed run replaces that session's value.
  const [footerTiming, setFooterTiming] = useState<FooterTimingClock>(
    EMPTY_FOOTER_TIMING_CLOCK,
  );
  const footerTimingRef = useRef(footerTiming);
  // Reload the target session's own measurement whenever the session changes,
  // before paint, so a session without a stored value shows the empty dashes
  // instead of carrying the previous session's readouts.
  useLayoutEffect(() => {
    const stored = readFooterTiming(sessionId);
    const restored: FooterTimingClock = {
      ...EMPTY_FOOTER_TIMING_CLOCK,
      ...stored,
    };
    footerTimingRef.current = restored;
    setFooterTiming(restored);
  }, [sessionId]);
  const feedFooterTiming = useCallback(
    (event: Parameters<typeof reduceFooterTiming>[1]) => {
      const next = reduceFooterTiming(footerTimingRef.current, event);
      if (next === footerTimingRef.current) return;
      footerTimingRef.current = next;
      if (next.ttftMs !== null)
        writeFooterTiming(activeSessionRef.current, next);
      setFooterTiming(next);
    },
    [],
  );
  // The startup sweep reads the preference once, through a ref: a settings
  // change must not re-run session bootstrap or move the restored chat.
  const autoArchiveRef = useRef(autoArchive);
  autoArchiveRef.current = autoArchive;
  /** Preview restored from `?file=…`; the dialog itself keeps the URL current. */
  const [linkedPreview, setLinkedPreview] = useState<ProjectFileLink | null>(
    null,
  );
  const install = useInstallApp();
  const [installHint, setInstallHint] = useState(false);
  const [mobileSessionPicker, setMobileSessionPicker] = useState(false);
  const [mobileSessionQuery, setMobileSessionQuery] = useState("");
  const [creatingSession, setCreatingSession] = useState(false);
  const creatingSessionRef = useRef(false);
  const { theme, themePreference, setThemePreference } = useTheme();
  const [projectId, setProjectId] = useState("");
  const projectRef = useRef("");
  const [workbenchOpen, setWorkbenchOpen] = useState(false);
  const [sidebarWidth, setSidebarWidth] = useStoredNumber(
    "rpi-sidebar-width",
    248,
    200,
    360,
  );
  const [workbenchWidth, setWorkbenchWidth] = useStoredNumber(
    "rpi-workbench-width",
    440,
    300,
    900,
  );
  const [sending, setSending] = useState(false);
  const sendingRef = useRef(false);
  const sendingRevision = useRef(0);
  const [composerActionPending, setComposerActionPending] = useState<
    "send" | "continue" | null
  >(null);
  const stopRequest = useRef<number | null>(null);
  const [stopPending, setStopPending] = useState<{
    navigation: number;
    acknowledged: boolean;
  } | null>(null);
  const localMessageSeq = useRef(0);
  const activeSessionRef = useRef(sessionId);
  activeSessionRef.current = sessionId;
  const diagnosticsRevision = useRef(0);
  const diagnosticsAbort = useRef<AbortController | null>(null);
  const sessionReadsAbort = useRef<AbortController | null>(null);
  const liveConnection = useRef<{
    sessionId: string;
    navigation: number;
    revision: number;
    requests: AbortController;
  } | null>(null);
  const navigationRevision = useRef(0);
  const sessionListRevision = useRef(0);
  const sessionListRequest = useRef<Promise<SessionSummary[] | null> | null>(
    null,
  );
  const sessionListValue = useRef<SessionSummary[] | null>(null);
  // Untouched session per project: `createSession` reuses the entry for the
  // project it is asked to open instead of borrowing another project's chat.
  const lastEmptySessionId = useRef(new Map<string, string>());
  const sessionListInitialized = useRef(false);
  const sessionTitles = useRef(new Map<string, string>());
  const notifiedSettlements = useRef(new Set<string>());
  const pendingNotificationContinue = useRef<string | null>(null);
  const [sessionNotifications, setSessionNotifications] = useState<
    SessionCompletionNotification[]
  >([]);
  const notificationTimers = useRef(
    new Map<string, ReturnType<typeof setTimeout>>(),
  );
  const notifySessionCompletion = useCallback(
    (
      sessionId: string,
      title: string | null | undefined,
      settlement: SettlementIdentity | null | undefined,
      fallbackSeq?: number,
    ) => {
      // A skipped settlement releases an execution without finishing a run.
      if (settlement?.outcome === "skipped") return;
      const identity =
        settlementKey(settlement, fallbackSeq) ??
        (fallbackSeq != null ? `seq:${fallbackSeq}` : null);
      if (!identity) return;
      const id = `${sessionId}:${identity}`;
      if (notifiedSettlements.current.has(id)) return;
      notifiedSettlements.current.add(id);
      setSessionNotifications((previous) =>
        [
          ...previous,
          {
            id,
            sessionId,
            title: title?.trim() || "",
            outcome: settlement?.outcome || "completed",
            error: shortReason(settlement?.error),
          },
        ].slice(-8),
      );
    },
    [],
  );
  useEffect(() => {
    const timers = notificationTimers.current;
    const activeIds = new Set(sessionNotifications.map((item) => item.id));
    for (const [id, timer] of timers) {
      if (!activeIds.has(id)) {
        clearTimeout(timer);
        timers.delete(id);
      }
    }
    for (const notification of sessionNotifications) {
      if (timers.has(notification.id)) continue;
      const timeout = isFailedOutcome(notification.outcome)
        ? SESSION_NOTIFICATION_ERROR_TIMEOUT_MS
        : SESSION_NOTIFICATION_SUCCESS_TIMEOUT_MS;
      timers.set(
        notification.id,
        setTimeout(() => {
          timers.delete(notification.id);
          setSessionNotifications((previous) =>
            previous.filter((item) => item.id !== notification.id),
          );
        }, timeout),
      );
    }
  }, [sessionNotifications]);
  useEffect(
    () => () => {
      for (const timer of notificationTimers.current.values()) {
        clearTimeout(timer);
      }
      notificationTimers.current.clear();
    },
    [],
  );
  // Keep the slash palette inside the space that is actually visible above
  // the composer. Browser soft keyboards do not all report the same geometry:
  // Chromium keeps `innerHeight` fixed and shrinks VisualViewport, while some
  // mobile browsers shrink both (or keep VisualViewport.height stale). Always
  // measure the live DOM boxes, and update on every plausible viewport/layout
  // change instead of trying to infer whether a keyboard is open.
  useEffect(() => {
    const measure = () => {
      const root = document.querySelector<HTMLElement>(".workspace");
      if (!root) return;
      const viewport = window.visualViewport;
      // Phones: size the shell from the visible area so the composer's bottom
      // edge lands on the soft keyboard instead of behind it. `100dvh` follows
      // the layout viewport, which Chromium keeps at the full screen while the
      // keyboard only shrinks the visual viewport; that mismatch produced a
      // tall blank band under the composer.
      // Only an unscaled, top-anchored, shortened visual viewport means "the
      // keyboard took the bottom of the screen". A pinch zoom changes `scale`,
      // a panned viewport reports `offsetTop`, and browsers that already resize
      // the layout viewport report the same height for both, so each of those
      // keeps the CSS viewport height.
      if (viewport) {
        const visible = Math.round(viewport.height);
        const keyboardTookBottom =
          viewport.scale === 1 &&
          viewport.offsetTop < 1 &&
          visible > 0 &&
          visible < Math.round(window.innerHeight);
        if (keyboardTookBottom) {
          root.style.setProperty("--app-height", `${visible}px`);
          root.classList.add("workspace--soft-keyboard");
        } else {
          root.style.removeProperty("--app-height");
          root.classList.remove("workspace--soft-keyboard");
        }
      }
      // Measure after the keyboard height and empty-state rules take effect.
      const composer = root.querySelector<HTMLElement>(".composer");
      const toolbar = root.querySelector<HTMLElement>(".toolbar");
      const composerArea = root.querySelector<HTMLElement>(".composer-area");
      const composerTop = Math.min(
        composer?.getBoundingClientRect().top ?? Infinity,
        composerArea?.getBoundingClientRect().top ?? Infinity,
      );
      const toolbarBottom = toolbar?.getBoundingClientRect().bottom ?? 0;
      const visibleTop = Math.max(toolbarBottom, viewport?.offsetTop ?? 0);
      const visibleBottom = viewport?.height
        ? Math.min(window.innerHeight, viewport.offsetTop + viewport.height)
        : window.innerHeight;
      const paletteBottom = Math.min(visibleBottom, composerTop);
      const available = Math.floor(paletteBottom - visibleTop - 8);
      // Bound the palette by real DOM geometry instead of a percentage of the
      // visible height. On a keyboard-sized phone that percentage can still be
      // taller than the strip above the composer, so the palette grew upward
      // behind the toolbar and its first row was clipped.
      root.style.setProperty(
        "--slash-keyboard-max-height",
        `${Math.max(96, Math.min(340, available))}px`,
      );
      // The palette must also scroll from its top edge: `flex-end` would keep
      // the bottom rows in view and hide the first command behind the toolbar.
      root.style.setProperty(
        "--slash-keyboard-align",
        paletteBottom < visibleBottom ? "flex-start" : "flex-end",
      );
    };
    const schedule = () => requestAnimationFrame(measure);
    measure();
    window.visualViewport?.addEventListener("resize", schedule);
    window.visualViewport?.addEventListener("scroll", schedule);
    window.addEventListener("resize", schedule);
    window.addEventListener("scroll", schedule, true);
    return () => {
      window.visualViewport?.removeEventListener("resize", schedule);
      window.visualViewport?.removeEventListener("scroll", schedule);
      window.removeEventListener("resize", schedule);
      window.removeEventListener("scroll", schedule, true);
    };
  }, []);
  const draftBySession = useRef(loadDrafts());
  const transcriptRef = useRef<HTMLDivElement>(null);
  const followingRef = useRef(true);
  const [following, setFollowing] = useState(true);
  const [liveRows, setRows] = useState<Row[]>([]);
  const [blockStarts, setBlockStarts] = useState<string[]>([]);
  const [releasedBlocks, setReleasedBlocks] = useState<Set<string>>(
    () => new Set(),
  );
  const [coldImageLoading, setColdImageLoading] = useState("");
  const blocksSession = useRef("");
  const blockActivity = useRef(0);
  const blockScanFrame = useRef(0);
  const releasedBlocksRef = useRef(releasedBlocks);
  releasedBlocksRef.current = releasedBlocks;
  const [bufferedAssistant, setBufferedAssistant] = useState<
    (BufferedAssistantView & { binding: string }) | null
  >(null);
  const [previewRows, setPreviewRows] = useState<{
    sessionId: string;
    navigation: number;
    rows: Row[];
  } | null>(null);
  const visiblePreview =
    previewRows !== null &&
    previewRows.sessionId === sessionId &&
    previewRows.navigation === navigationRevision.current
      ? previewRows.rows
      : null;
  const rows = visiblePreview ?? liveRows;
  const streamingAssistant = useRef<string | null>(null);
  const [assistantStreamRevision, setAssistantStreamRevision] = useState(0);
  const rowsBySession = useRef(
    new Map<string, {
      rows: Row[];
      window?: TranscriptWindow;
      earlier?: EarlierTranscriptPage | null;
    }>(),
  );
  const rowsSessionRef = useRef(sessionId);
  const earlierPage = useRef<EarlierTranscriptPage | null>(null);
  const [runtime, setRuntime] = useState<RuntimeState | null>(null);
  const [branchOutput, setBranchOutput] = useState<number | null>(null);
  const [messageStats, setMessageStats] = useState<{
    sessionId: string;
    stats: RuntimeState["stats"];
  } | null>(null);
  const usingMessageStats =
    (totalTokenCount(runtime?.stats) ?? 0) <= 0 &&
    (inputTokenCount(runtime?.stats) ?? 0) <= 0 &&
    (outputTokenCount(runtime?.stats) ?? 0) <= 0 &&
    messageStats?.sessionId === sessionId &&
    !!messageStats?.stats;
  const displayStats = usingMessageStats
    ? { ...runtime?.stats, ...messageStats!.stats! }
    : runtime?.stats;
  const [queueItems, setQueueItems] = useState<QueueItem[]>([]);
  const [queueOpen, setQueueOpen] = useState(true);
  const [queueRunning, setQueueRunning] = useState(false);
  const queueAbort = useRef<AbortController | null>(null);
  const [sendNowPending, setSendNowPending] = useState<QueuedSend | null>(null);
  const sendNowPendingRef = useRef<QueuedSend | null>(null);
  const [, setSendNowSent] = useState<string | null>(null);
  const sendNowSentTimer = useRef<number | null>(null);
  const pendingSend =
    sendNowPending?.sessionId === sessionId ? sendNowPending : null;
  // Keep the original row and its stable React key while the host switches IDs.
  const visibleQueueItems = pendingSend
    ? queueItems.filter(
        (item) =>
          item.entryId !== pendingSend.item.entryId &&
          item.entryId !== pendingSend.steeringId,
      )
    : queueItems;
  if (pendingSend)
    visibleQueueItems.splice(pendingSend.index, 0, pendingSend.item);
  const pendingQueueItems = visibleQueueItems.filter(isEditableQueueItem);
  const [showQueueHistory] = useState(false);
  const composerInputRef = useRef<HTMLTextAreaElement>(null);
  const composerComposing = useRef(false);
  const composerShiftEnter = useRef(false);
  const [queueEditId, setQueueEditId] = useState<string | null>(null);
  // A prompt being re-edited from the transcript. `entryId` is the native user
  // entry, `rewindTo` its branch point (`null` = branch root), `previousDraft`
  // what the composer held before the edit so cancelling restores it. Cleared
  // as soon as the edit is cancelled, re-sent, or the session changes.
  const [promptEdit, setPromptEdit] = useState<{
    sessionId: string;
    entryId: string;
    rewindTo: string | null;
    text: string;
    previousDraft: string;
  } | null>(null);
  const [draft, setDraft] = useState("");
  // Only an explicit tap or keyboard action on the composer may focus it.
  // Voice dictation, polish, queue restoration and draft updates write the
  // value without showing a caret or opening the mobile soft keyboard.
  const composerExplicitFocus = useRef(false);
  function updateDraft(
    value: string,
    targetSession = activeSessionRef.current,
  ) {
    if (targetSession === activeSessionRef.current) setDraft(value);
    if (!targetSession) return;
    if (value.length > 0) draftBySession.current.set(targetSession, value);
    else draftBySession.current.delete(targetSession);
    saveDrafts(draftBySession.current);
  }

  const clearDrafts = useCallback(() => {
    draftBySession.current.clear();
    saveDrafts(draftBySession.current);
  }, []);

  /**
   * Put reclaimed queue text back into a session's composer, keeping the draft
   * the user typed after queueing it. Mirrors the native order (restored text
   * first, existing draft second) so a stop never reorders staged input.
   */
  function restoreQueuedDraft(targetSession: string, queuedText: string) {
    const current =
      (targetSession === activeSessionRef.current ? draft : "") ||
      draftBySession.current.get(targetSession) ||
      "";
    const merged = current.trim() ? `${queuedText}\n\n${current}` : queuedText;
    draftBySession.current.set(targetSession, merged);
    saveDrafts(draftBySession.current);
    if (targetSession === activeSessionRef.current) {
      setDraft(merged);
      // Reclaimed text must not raise the mobile soft keyboard by itself.
      composerInputRef.current?.blur();
    }
  }

  const draftSessionIds = useMemo(
    () => new Set(draftBySession.current.keys()),
    [draft],
  );
  const [attachments, setAttachments] = useState<Attachment[]>([]);
  const [uploading, setUploading] = useState(false);
  // Null also covers uploads whose size is still unknown.
  const [uploadProgress, setUploadProgress] = useState<number | null>(null);
  const uploadPercent =
    uploadProgress === null ? null : Math.round(uploadProgress * 100);
  const [dropping, setDropping] = useState(false);
  const dropDepth = useRef(0);
  const uploadQueue = useRef<Promise<void>>(Promise.resolve());
  const uploadScope = useRef<{
    sessionId: string;
    projectId: string;
    controller: AbortController;
    pending: number;
  } | null>(null);
  const attachmentPreviews = useRef(new Set<string>());
  const fileInputRef = useRef<HTMLInputElement>(null);
  const [status, setStatus] = useState("connecting");
  const compactingRef = useRef(false);
  const [compacting, setCompacting] = useState(false);
  const patchCompacting = useCallback((next: boolean) => {
    compactingRef.current = next;
    setCompacting(next);
  }, []);
  /** Set when the native host reports `host_closed`; cleared on session switch. */
  const hostClosedRef = useRef(false);
  const [loadingSession, setLoadingSession] = useState(false);
  const [sessionHydrated, setSessionHydrated] = useState(false);
  const [runtimeRestorePending, setRuntimeRestorePending] = useState(false);
  const [runActive, setRunActive] = useState(false);
  const [error, setError] = useState("");
  const [connectionFailed, setConnectionFailed] = useState(false);
  const connectionFailedRef = useRef(false);
  const setFailedConnection = useCallback((failed: boolean) => {
    connectionFailedRef.current = failed;
    setConnectionFailed(failed);
  }, []);
  const [connectionError, setConnectionError] = useState("");
  const [connectionNoticeDismissed, setConnectionNoticeDismissed] =
    useState(false);
  function retryConnection() {
    setConnectionNoticeDismissed(false);
    setConnectionRevision((value) => value + 1);
  }
  const reportedConnectionErrors = useRef(new Set<string>());
  const [sidebar, setSidebar] = useState(() => window.innerWidth >= 768);
  // The right-hand slot owns two mutually exclusive sheets: runtime settings
  // and the session details sheet.
  type PanelView = false | "settings" | "details";
  const [panel, setPanel] = useState<PanelView>(false);
  // Immersive view is a temporary viewport state (#304): entering hides the
  // sidebar and aux panels, so the pre-entry toggles must be snapshotted and
  // restored on exit — otherwise an expanded sidebar stays hidden after one
  // round trip. The snapshot lives in a ref on purpose: it is never written
  // back to localStorage, so a refresh or session switch does not inherit it.
  const immersiveSnapshot = useRef<{
    sidebar: boolean;
    timelineOpen: boolean;
    panel: PanelView;
    workbenchOpen: boolean;
  } | null>(null);

  // Mobile: hide only the browser's own chrome (URL bar / bottom toolbar) by
  // requesting fullscreen on the document. No page panel is hidden, so the
  // composer stays visible. iOS Safari and WebViews without the native
  // callback simply reject and leave the page unchanged.
  async function toggleBrowserFullscreen() {
    try {
      if (document.fullscreenElement) {
        await document.exitFullscreen?.();
        browserFullscreenRef.current = false;
        setBrowserFullscreen(false);
      } else if (document.documentElement.requestFullscreen) {
        await document.documentElement.requestFullscreen();
        browserFullscreenRef.current = true;
        setBrowserFullscreen(true);
      }
    } catch {
      browserFullscreenRef.current = false;
      setBrowserFullscreen(false);
    }
  }

  function toggleView() {
    if (isMobileViewport()) void toggleBrowserFullscreen();
    else if (immersive) exitImmersive();
    else enterImmersive();
  }

  function enterImmersive() {
    immersiveSnapshot.current = {
      sidebar,
      timelineOpen,
      panel,
      workbenchOpen,
    };
    setImmersive(true);
    setSidebar(false);
    setTimelineOpen(false);
    setPanel(false);
    setWorkbenchOpen(false);
  }

  function exitImmersive() {
    const snapshot = immersiveSnapshot.current;
    immersiveSnapshot.current = null;
    setImmersive(false);
    if (!snapshot) return;
    setSidebar(snapshot.sidebar);
    setTimelineOpen(snapshot.timelineOpen);
    setPanel(snapshot.panel);
    setWorkbenchOpen(snapshot.workbenchOpen);
  }
  immersiveActionsRef.current = { exit: exitImmersive };
  const [settleTick, setSettleTick] = useState(0);
  // Compaction settlements carry a legacy `stats` snapshot describing the
  // pre-compaction context. Mark them so the post-settlement get_state can
  // refresh context usage without adopting those stale token totals, until
  // the next run provides fresh usage.
  const compactSettlement = useRef(false);
  const compactRequested = useRef(false);
  const emptyStats = useRef(false);
  const [connectionRevision, setConnectionRevision] = useState(0);
  /**
   * Bounded rearm budget for a stream that keeps failing. Reset whenever a
   * stream opens successfully, so a healthy reconnect does not consume it.
   */
  const rearmBudget = useRef(0);
  const [leafId, setLeafId] = useState("");
  const [interrupted, setInterrupted] = useState(false);
  const [failedRun, setFailedRun] = useState(false);
  const [recoveryNoticeDismissed, setRecoveryNoticeDismissed] = useState(false);
  const [firstId, setFirstId] = useState("");
  const firstIdRef = useRef(firstId);
  firstIdRef.current = firstId;
  const [hasMore, setHasMore] = useState(false);
  const [loadingEarlier, setLoadingEarlier] = useState(false);
  const earlierRequest = useRef<{
    navigation: number;
    beforeId: string;
    controller: AbortController;
  } | null>(null);
  const autoEarlierCursor = useRef<string | null>(null);
  const failedEarlierCursor = useRef<string | null>(null);
  const autoEarlierRetries = useRef(new Map<string, number>());
  const retryEarlierTimer = useRef<number | null>(null);
  const continueEarlier = useRef<number | null>(null);
  const viewportFill = useRef({ navigation: -1, pages: 0 });
  const streamBinding = `${sessionId}:${connectionRevision}:${navigationRevision.current}`;
  const historical = useHistoricalMessages(sessionId, streamBinding);
  const visibleBufferedAssistant =
    !historical.active && bufferedAssistant?.binding === streamBinding
      ? bufferedAssistant
      : null;
  // Keep the active flag while the first bounded page is loading: the rows
  // arrive asynchronously, but navigation must not fall back to the live tail.
  const hasHistoricalContext = historical.active;
  const hasTranscriptRows = Boolean(
    rows.length ||
      hasHistoricalContext ||
      visibleBufferedAssistant?.rows.length,
  );
  const transcriptRows = hasHistoricalContext ? historical.rows : rows;
  const displayedRows = useMemo(
    () => groupConsecutiveGoalWaits(transcriptRows),
    [transcriptRows],
  );
  useEffect(() => {
    if (blocksSession.current !== sessionId) {
      blocksSession.current = sessionId;
      setBlockStarts([]);
      setReleasedBlocks(new Set());
      releasedBlocksRef.current = new Set();
    }
  }, [sessionId]);
  const blocks = useMemo(
    () => segmentBlocks(displayedRows, blockStarts),
    [displayedRows, blockStarts],
  );
  const renderedBlocks = useMemo(
    () =>
      blocks.map((block) =>
        releasedBlocks.has(block.cursor)
          ? { ...block, rows: stripReleasedImages(block.rows) }
          : block,
      ),
    [blocks, releasedBlocks],
  );
  const expandBlock = useCallback((cursor: string) => {
    setReleasedBlocks((previous) => {
      if (!previous.has(cursor)) return previous;
      const next = new Set(previous);
      next.delete(cursor);
      return next;
    });
  }, []);
  const coldImageLoadingRef = useRef("");
  coldImageLoadingRef.current = coldImageLoading;
  // Stable identity: RowView is memoized, and a per-render callback would
  // defeat that for every image row whenever the cold-image spinner starts.
  const loadColdImage = useCallback(
    async (row: Extract<Row, { kind: "image" }>) => {
      const entryId = row.id.replace(/:(image|b)\d+$/, "");
      if (!entryId || coldImageLoadingRef.current === row.id || !sessionId)
        return;
      coldImageLoadingRef.current = row.id;
      setColdImageLoading(row.id);
      try {
        const page = await api.messageWindow(sessionId, {
          anchorId: entryId,
          limit: 1,
        });
        const loaded = rowsFromMessages(page.messages);
        const image = loaded.find((candidate) => candidate.kind === "image");
        if (image) {
          setRows((previous) =>
            previous.map((candidate) =>
              candidate.kind === "image" && candidate.id === row.id
                ? { ...candidate, image: image.image, released: false }
                : candidate,
            ),
          );
        }
      } finally {
        if (coldImageLoadingRef.current === row.id)
          coldImageLoadingRef.current = "";
        setColdImageLoading("");
      }
    },
    [sessionId],
  );
  const scanBlocks = useCallback(() => {
    const idle = performance.now() - blockActivity.current >= 25_000;
    const node = transcriptRef.current;
    if (!node || !renderedBlocks.length) return;
    const box = node.getBoundingClientRect();
    const margin = Math.max(box.height, 240);
    const releaseOutside = following || idle;
    const rects: { cursor: string; top: number; bottom: number }[] = [];
    node.querySelectorAll<HTMLElement>("[data-block-top]").forEach((element) => {
      const cursor = element.dataset.blockTop;
      if (!cursor) return;
      const rect = element.getBoundingClientRect();
      rects.push({ cursor, top: rect.top, bottom: rect.bottom });
    });
    if (!rects.length) return;
    const tailCursor = renderedBlocks[renderedBlocks.length - 1]?.cursor ?? "";
    const next = new Set(releasedBlocksRef.current);
    let changed = false;
    for (const rect of rects) {
      const outside =
        rect.bottom < box.top - margin || rect.top > box.bottom + margin;
      // A released block shrinks to a 26px strip that can fit back inside the
      // viewport. While the tail follows (or the reader is idle), expanding it
      // again makes the taller block leave the viewport and get released on
      // the next scan, so strip and content would alternate every frame.
      if (!outside && !releaseOutside && next.has(rect.cursor)) {
        next.delete(rect.cursor);
        changed = true;
      } else if (
        outside &&
        rect.cursor !== tailCursor &&
        releaseOutside &&
        !next.has(rect.cursor)
      ) {
        next.add(rect.cursor);
        changed = true;
      }
    }
    if (changed) {
      releasedBlocksRef.current = next;
      setReleasedBlocks(next);
    }
    // Only user activity updates the idle anchor; scanning itself must not
    // postpone the 30s idle release.
    if (releaseOutside) blockActivity.current = performance.now();
  }, [following, renderedBlocks]);
  useEffect(() => {
    if (!blocks.length) return;
    const timer = window.setInterval(() => {
      if (performance.now() - blockActivity.current >= 25_000) scanBlocks();
    }, 10_000);
    return () => window.clearInterval(timer);
  }, [blocks.length, scanBlocks]);
  // The footer totals every finished native run in the session. Per-row timing
  // queries are bounded by the visible transcript window and can exclude older
  // rounds after pagination or a history jump.
  const sessionWorkEnabled = footerMetrics.includes("work");
  // The footer only renders where a composer exists. A read-only attached
  // desktop session renders no composer, so skip the timing scan entirely to
  // keep it free of writes (including read-only POST queries).
  const sessionTimings = useSessionRunTimings(
    sessionId,
    `${connectionRevision}:${navigationRevision.current}`,
    sessionWorkEnabled &&
      (workspace.composer || desktopLivePrompt) &&
      !loadingSession &&
      Boolean(capabilities),
    settleTick,
  );
  const sessionWorkMs = useMemo(
    () =>
      sessionTimings.length
        ? sessionTimings.reduce(
            (total, timing) =>
              total +
              (Number.isFinite(timing.elapsedMs) ? timing.elapsedMs : 0),
            0,
          )
        : null,
    [sessionTimings],
  );
  // Fast transcript refreshes omit native history. Keep the live clock bound to
  // the selected session and run boundary independently of the diagnostics page.
  const runClockBinding = `${streamBinding}:${settleTick}`;
  const [nativeRunStart, setNativeRunStart] = useState<{
    binding: string;
    timestamp: number;
  }>();
  const showToolCallCount = footerMetrics.includes("tools");
  const loadedToolCallCount = useMemo(() => {
    if (!showToolCallCount || loadingSession) return null;
    const calls = new Set<string>();
    for (const row of displayedRows) {
      if (row.kind === "tool") calls.add(row.nativeToolCallId ?? row.id);
    }
    return calls.size;
  }, [displayedRows, loadingSession, showToolCallCount]);
  const [messageSearchOpen, setMessageSearchOpen] = useState(false);
  const [messageSearchQuery, setMessageSearchQuery] = useState("");
  const [messageSearchHistory, setMessageSearchHistory] = useState<
    MessageSearchResult[]
  >([]);
  const [messageSearchLoading, setMessageSearchLoading] = useState(false);
  const [messageSearchIndex, setMessageSearchIndex] = useState(0);
  const messageSearchAbort = useRef<AbortController | null>(null);
  const messageSearchLoaded = useMemo(
    () => loadedSearchResults(displayedRows, messageSearchQuery, leafId),
    [displayedRows, messageSearchQuery, leafId],
  );
  const messageSearchResults = useMemo(() => {
    const seen = new Set(messageSearchLoaded.map((result) => result.entryId));
    return messageSearchLoaded.concat(
      messageSearchHistory.filter((result) => !seen.has(result.entryId)),
    );
  }, [messageSearchHistory, messageSearchLoaded]);
  const runTimings = useRunTimings(
    sessionId,
    rows,
    `${connectionRevision}:${navigationRevision.current}`,
    workspace.diagnostics && !loadingSession && Boolean(capabilities),
    settleTick,
  );
  const historicalRunTimings = useRunTimings(
    sessionId,
    historical.rows,
    `${connectionRevision}:${navigationRevision.current}`,
    workspace.diagnostics &&
      historical.active &&
      !loadingSession &&
      Boolean(capabilities),
    settleTick,
  );
  const displayedTimings = historical.active
    ? historicalRunTimings
    : runTimings;
  const runFooters = useMemo(
    () => timingByRow(displayedRows, displayedTimings),
    [displayedRows, displayedTimings],
  );
  useEffect(() => {
    messageSearchAbort.current?.abort();
    setMessageSearchHistory([]);
    setMessageSearchIndex(0);
    const query = messageSearchQuery.trim();
    if (
      !messageSearchOpen ||
      query.length < 2 ||
      !nativeMessageQueries ||
      !sessionId
    ) {
      setMessageSearchLoading(false);
      return;
    }
    const controller = new AbortController();
    messageSearchAbort.current = controller;
    const timer = window.setTimeout(() => {
      void (async () => {
        const matches: MessageSearchResult[] = [];
        let beforeId: string | undefined;
        try {
          setMessageSearchLoading(true);
          for (let pageNumber = 0; pageNumber < 20; pageNumber++) {
            const page = await api.messageSummaries(
              sessionId,
              { beforeId, leafId, limit: 100 },
              controller.signal,
            );
            matches.push(
              ...summaryMatches(page.messages, query, page.leafId ?? leafId),
            );
            if (
              matches.length >= 100 ||
              !page.hasMore ||
              !page.nextBeforeId ||
              page.nextBeforeId === beforeId
            )
              break;
            beforeId = page.nextBeforeId;
          }
          if (!controller.signal.aborted)
            setMessageSearchHistory(matches.slice(0, 100));
        } catch (cause) {
          if (!controller.signal.aborted) {
            setMessageSearchHistory([]);
            setError(errorText(cause));
          }
        } finally {
          if (!controller.signal.aborted) setMessageSearchLoading(false);
        }
      })();
    }, 180);
    return () => {
      window.clearTimeout(timer);
      controller.abort();
      if (messageSearchAbort.current === controller)
        messageSearchAbort.current = null;
    };
  }, [
    leafId,
    messageSearchOpen,
    messageSearchQuery,
    nativeMessageQueries,
    sessionId,
  ]);
  useEffect(() => {
    setMessageSearchOpen(false);
    setMessageSearchQuery("");
    setMessageSearchHistory([]);
  }, [sessionId]);
  const [flashRowId, setFlashRowId] = useState<string>("");
  useEffect(() => {
    if (!flashRowId) return;
    const timer = window.setTimeout(() => setFlashRowId(""), 1200);
    return () => window.clearTimeout(timer);
  }, [flashRowId]);
  const selectMessageSearch = useCallback(
    (index: number) => {
      const result = messageSearchResults[index];
      if (!result) return;
      setMessageSearchIndex(index);
      const target = result.rowId
        ? Array.from(
            document.querySelectorAll<HTMLElement>("[data-transcript-row]"),
          ).find((element) => element.dataset.transcriptRow === result.rowId)
        : null;
      const transcript = transcriptRef.current;
      if (target && transcript) {
        let destination = target;
        const notice = target.querySelector<HTMLDetailsElement>(
          "details.goal-wait-notice",
        );
        if (notice) {
          notice.open = true;
          const needle = messageSearchQuery.trim().toLocaleLowerCase();
          destination =
            Array.from(
              notice.querySelectorAll<HTMLElement>(
                ".goal-wait-details p, .goal-wait-details li",
              ),
            ).find((item) =>
              item.textContent?.toLocaleLowerCase().includes(needle),
            ) ?? target;
        }
        followingRef.current = false;
        setFollowing(false);
        transcript.scrollTop +=
          destination.getBoundingClientRect().top -
          transcript.getBoundingClientRect().top -
          12;
        setFlashRowId(target.dataset.transcriptRow ?? "");
        return;
      }
      if (result.leafId) {
        continueEarlier.current = null;
        historical.open({ entryId: result.entryId, leafId: result.leafId });
      }
    },
    [historical, messageSearchQuery, messageSearchResults],
  );
  const todoOwners = useRef<{
    sessionId: string;
    ids: ReadonlySet<string>;
  } | null>(null);
  /**
   * Only the newest prompt is re-editable, like the chat UIs this mirrors: a
   * rewind to an older prompt would silently discard every later turn, which is
   * what the separate Rewind action is for. Its branch point has to be known
   * too — offering an edit that can only fail is worse than not offering it.
   */
  const editablePromptEntryId = useMemo(() => {
    if (historical.active) return "";
    const latest = latestUserText(rows);
    return latest?.entryId && latest.parentId !== undefined
      ? latest.entryId
      : "";
  }, [rows, historical.active]);
  const todoGroups = useMemo(
    () =>
      groupTodoUpdates(
        displayedRows,
        runFooters,
        todoOwners.current?.sessionId === sessionId
          ? todoOwners.current.ids
          : undefined,
      ),
    [displayedRows, runFooters, sessionId],
  );
  const toolGroups = useMemo(
    () =>
      toolMessageDisplay === "grouped"
        ? groupConsecutiveTools(
            displayedRows,
            (row) => isGroupableTool(row),
            new Set(runFooters.keys()),
          )
        : { groups: new Map<string, ToolRow[]>(), folded: new Set<string>() },
    [displayedRows, runFooters, toolMessageDisplay],
  );
  // Commit display ownership, not task state. A prepend keeps an existing
  // card's React instance/reading anchor; removed groups retain no cache.
  useLayoutEffect(() => {
    todoOwners.current = {
      sessionId,
      ids: new Set(
        [...todoGroups].filter(([, group]) => group !== null).map(([id]) => id),
      ),
    };
  }, [todoGroups, sessionId]);
  const [rememberTranscriptPosition, pinTranscriptAnchor] =
    useTranscriptViewport(
    transcriptRef,
    followingRef,
    `${sessionId}:${connectionRevision}:${assistantStreamRevision}`,
    Boolean(capabilities),
    displayedRows,
    status,
  );
  const alignTranscriptRow = useCallback(
    (target: HTMLElement, destination: HTMLElement = target, highlight = true) => {
      const node = transcriptRef.current;
      if (!node || !node.contains(target)) return false;
      followingRef.current = false;
      setFollowing(false);
      node.scrollTop +=
        destination.getBoundingClientRect().top -
        node.getBoundingClientRect().top -
        12;
      const rowId = target.dataset.transcriptRow ?? "";
      const offset =
        target.getBoundingClientRect().top - node.getBoundingClientRect().top;
      pinTranscriptAnchor(rowId, offset);
      if (highlight) setFlashRowId(rowId);
      return true;
    },
    [pinTranscriptAnchor],
  );
  useLayoutEffect(() => {
    const node = transcriptRef.current;
    if (!node || !capabilities || historical.active) return;

    const followCollapsedTail = (event: Event) => {
      if (
        followingRef.current ||
        !(event.target instanceof HTMLDetailsElement) ||
        event.target.open ||
        node.scrollHeight > node.clientHeight + 1
      )
        return;
      // Collapsing can reveal the entire live tail without a scroll event.
      followingRef.current = true;
      setFollowing(true);
      rememberTranscriptPosition();
    };
    node.addEventListener("toggle", followCollapsedTail, true);
    return () => node.removeEventListener("toggle", followCollapsedTail, true);
  }, [capabilities, historical.active, rememberTranscriptPosition]);
  // Inline history paging only positions once per anchor target. Prepend/append
  // pages keep the reader's current visible row via remember/restore instead of
  // re-anchoring to beforeId/afterId or jumping to 0/scrollHeight.
  const historyPositionedRevision = useRef(-1);
  const pendingRowReveal = useRef<string | null>(null);
  useLayoutEffect(() => {
    const rowId = pendingRowReveal.current;
    const node = transcriptRef.current;
    if (!rowId || !node) return;
    const target = Array.from(
      node.querySelectorAll<HTMLElement>("[data-transcript-row]"),
    ).find((element) => element.dataset.transcriptRow === rowId);
    if (!target) return;
    pendingRowReveal.current = null;
    alignTranscriptRow(target);
  }, [displayedRows, releasedBlocks, alignTranscriptRow]);
  useLayoutEffect(() => {
    const node = transcriptRef.current;
    if (!node || !historical.page) return;
    if (historyPositionedRevision.current === historical.revision) return;
    const cursor = historical.cursor;
    if (cursor && "anchorId" in cursor) {
      const row = historical.rows.find((item) => item.entryId === cursor.anchorId);
      const target =
        (row &&
          Array.from(
            node.querySelectorAll<HTMLElement>("[data-transcript-row]"),
          ).find((element) => element.dataset.transcriptRow === row.id)) ||
        node.querySelector<HTMLElement>(
          `[data-transcript-row^="${CSS.escape(cursor.anchorId)}:"]`,
        );
      if (target) {
        historyPositionedRevision.current = historical.revision;
        alignTranscriptRow(target);
        return;
      }
    }
    // A paging response committed after the anchor is already visible. Keep
    // the visible anchor stable via the viewport hook, never jump to 0/bottom.
    if (historical.rows.length > 0) {
      historyPositionedRevision.current = historical.revision;
      rememberTranscriptPosition(true);
    }
  }, [
    historical.page,
    historical.rows,
    historical.cursor,
    historical.revision,
    alignTranscriptRow,
    rememberTranscriptPosition,
  ]);
  const [mutationPending, setMutationPending] = useState(false);
  const [forkPending, setForkPending] = useState(false);
  const forkInFlight = useRef(false);
  const [models, setModels] = useState<ModelDescriptor[]>([]);
  const [runtimeSessionId, setRuntimeSessionId] = useState("");
  const composerRuntimeLabels = useComposerRuntimeLabels(
    sessionId,
    runtimeSessionId === sessionId ? runtime : null,
    models,
  );
  const activeModel = useMemo(
    () =>
      runtime?.modelId
        ? models.find(
            (entry) =>
              entry.id === runtime.modelId &&
              entry.provider === runtime.provider,
          )
        : undefined,
    [models, runtime?.modelId, runtime?.provider],
  );
  // Hosts without a native context estimate still expose per-message usage:
  // derive the readout from the last assistant message instead of showing "—".
  const displayContext =
    runtime?.context ??
    messageContext(
      messageStats?.sessionId === sessionId ? messageStats.stats : null,
      activeModel?.contextWindow ?? null,
    );
  const sessionStats = runtimeSessionId === sessionId ? runtime?.stats : null;
  const legacyOutput = outputTokenCount(sessionStats);
  // A zeroed legacy ledger does not establish branch usage.
  const cumulativeLegacyOutput =
    (legacyOutput ?? 0) > 0 || (totalTokenCount(sessionStats) ?? 0) > 0
      ? legacyOutput
      : null;
  const cumulativeBranchOutput =
    runtimeSessionId === sessionId && hostCommands?.has("get_branch_overview")
      ? branchOutput
      : null;
  const footerCacheHit = cacheHitRatio(displayStats);
  const operationCounts = displayStats?.operationCounts;
  const footerValues: Record<FooterMetric, string> = {
    cache: footerCacheHit == null ? "—" : `${Math.round(footerCacheHit * 100)}%`,
    context: displayContext
      ? `${formatTokens(displayContext.tokens)} / ${formatTokens(displayContext.window)}`
      : "—",
    work: "—",
    input: formatFooterTokens(inputTokenCount(displayStats)),
    output: formatOutputTokens(cumulativeBranchOutput ?? cumulativeLegacyOutput),
    total: formatFooterTokens(totalTokenCount(displayStats)),
    cached: formatFooterTokens(cachedTokenCount(displayStats)),
    tools: loadedToolCallCount == null ? "—" : String(loadedToolCallCount),
    runs: operationCounts ? String(operationCounts.run ?? 0) : "—",
    ttft: formatFooterTtft(footerTiming.ttftMs),
    tbt: formatFooterTokensPerSecond(footerTiming.tokensPerSecond),
  };
  const [levels, setLevels] = useState<string[]>([]);
  const [modelPending, setModelPending] = useState(false);
  const [, setModelPreferenceRevision] = useState(0);
  const [modelPreferenceFailures, setModelPreferenceFailures] = useState<
    Record<string, string>
  >({});
  const [thinkingPreferenceFailures, setThinkingPreferenceFailures] = useState<
    Record<string, string>
  >({});
  // Runtime failures are notifications, not modal state: the user must be able
  // to acknowledge a preference that cannot be applied to a freshly-created
  // session and keep chatting with the native default.
  const dismissRuntimeFailure = <T,>(
    clear: React.Dispatch<React.SetStateAction<Record<string, T>>>,
    session: string,
  ) => {
    clear((previous) => {
      if (!(session in previous)) return previous;
      const next = { ...previous };
      delete next[session];
      return next;
    });
  };
  const markPreferenceFailure = (
    kind: "model" | "thinking",
    session: string,
    value: string,
  ) => {
    const update =
      kind === "model"
        ? setModelPreferenceFailures
        : setThinkingPreferenceFailures;
    update((previous) => ({ ...previous, [session]: value }));
  };
  const clearPreferenceFailure = (
    kind: "model" | "thinking",
    session: string,
  ) => {
    const clear =
      kind === "model"
        ? setModelPreferenceFailures
        : setThinkingPreferenceFailures;
    clear((previous) => {
      if (!(session in previous)) return previous;
      const next = { ...previous };
      delete next[session];
      return next;
    });
  };
  // Capture the origin before I/O; successful old-session writes belong to its
  // project even if navigation happens while the command is in flight.
  const onModelSelected: ModelSelected = (model) => {
    const project = projectRef.current;
    const session = activeSessionRef.current;
    const navigation = navigationRevision.current;
    return () => {
      // Preserve a remembered thinking level: the model choice must not erase
      // an independently recorded thinking preference for future sessions.
      const previous = readModelPreference(project);
      writeModelPreference(project, {
        provider: model.provider,
        modelId: model.id,
        ...(previous?.thinkingLevel
          ? { thinkingLevel: previous.thinkingLevel }
          : {}),
      });
      // The completion runs only after set_model succeeded; fold the choice
      // into the session's "last used" memory for later restoration.
      rememberSessionRuntime(session, {
        provider: model.provider,
        modelId: model.id,
      });
      const current =
        session === activeSessionRef.current &&
        project === projectRef.current &&
        navigation === navigationRevision.current;
      if (current) {
        setModelPreferenceRevision((value) => value + 1);
        setModelPreferenceFailures((previous) => {
          const next = { ...previous };
          delete next[session];
          return next;
        });
      }
      return current;
    };
  };
  const recordThinkingSelected = (
    project: string,
    session: string,
    level: string,
    navigation: number,
  ) => {
    const previous = readModelPreference(project);
    writeModelPreference(project, {
      ...(previous?.provider && previous.modelId
        ? { provider: previous.provider, modelId: previous.modelId }
        : {}),
      thinkingLevel: level,
    });
    // Runs only after set_thinking_level succeeded; fold the level into the
    // session's "last used" memory for later restoration.
    rememberSessionRuntime(session, { thinkingLevel: level });
    if (
      session === activeSessionRef.current &&
      project === projectRef.current &&
      navigation === navigationRevision.current
    ) {
      setModelPreferenceRevision((value) => value + 1);
      setThinkingPreferenceFailures((prior) => {
        const next = { ...prior };
        delete next[session];
        return next;
      });
    }
  };
  const [thinkingPending, setThinkingPending] = useState(false);
  // New-session defaults live in the per-project preference. These resetters
  // touch only that preference: the current session's runtime is untouched,
  // and the latch for a session whose remembered choice failed to apply is
  // released so its banner goes away.
  const resetModelPreference = (project: string, session: string) => {
    const previous = readModelPreference(project);
    writeModelPreference(
      project,
      previous?.thinkingLevel
        ? { thinkingLevel: previous.thinkingLevel }
        : null,
    );
    setModelPreferenceFailures((prior) => {
      if (!(session in prior)) return prior;
      const next = { ...prior };
      delete next[session];
      return next;
    });
    setModelPreferenceRevision((value) => value + 1);
  };
  const resetThinkingPreference = (project: string, session: string) => {
    const previous = readModelPreference(project);
    writeModelPreference(
      project,
      previous?.provider && previous.modelId
        ? { provider: previous.provider, modelId: previous.modelId }
        : null,
    );
    setThinkingPreferenceFailures((prior) => {
      if (!(session in prior)) return prior;
      const next = { ...prior };
      delete next[session];
      return next;
    });
    setModelPreferenceRevision((value) => value + 1);
  };
  // Restore: future new sessions start from native configuration again. A
  // single explicit write (not two sequential partial resets) so the result
  // never depends on evaluation order; releases both failure latches.
  const restoreNativeDefaults = (project: string, session: string) => {
    writeModelPreference(project, null);
    for (const clear of [
      setModelPreferenceFailures,
      setThinkingPreferenceFailures,
    ])
      clear((prior) => {
        if (!(session in prior)) return prior;
        const next = { ...prior };
        delete next[session];
        return next;
      });
    setModelPreferenceRevision((value) => value + 1);
  };
  const rememberSessionRuntime = (
    session: string,
    choice: SessionRuntimeChoice,
  ) => {
    if (!session) return;
    const previous = readSessionRuntimePreference(session) ?? {};
    writeSessionRuntimePreference(session, {
      provider: choice.provider ?? previous.provider,
      modelId: choice.modelId ?? previous.modelId,
      thinkingLevel: choice.thinkingLevel ?? previous.thinkingLevel,
    });
  };
  // New-session defaults are stored per project. They are the intended
  // starting runtime for an untouched session, including an empty session
  // reused after its idle host was retired. Applying them reads the live
  // state first so a repeated entry or a reload never sends redundant writes,
  // and so a stale failure latch clears once the host state matches.
  const applyNewSessionDefaults = async (
    session: string,
    preference: ModelPreference | null,
  ) => {
    if (!session || !preference) return;
    const hasModel = Boolean(preference.provider && preference.modelId);
    const thinkingLevel = preference.thinkingLevel ?? "";
    const hasThinking = Boolean(thinkingLevel);
    if (!hasModel && !hasThinking) return;
    try {
      const state = await api.runtimeState(session);
      if (hasThinking) {
        if (state.thinkingLevel === thinkingLevel) {
          clearPreferenceFailure("thinking", session);
        } else if (
          capabilities?.supportedCommands?.includes("set_thinking_level")
        ) {
          try {
            await commandData(session, "set_thinking_level", {
              level: thinkingLevel,
            });
            rememberSessionRuntime(session, {
              thinkingLevel,
            });
            clearPreferenceFailure("thinking", session);
          } catch {
            markPreferenceFailure("thinking", session, thinkingLevel);
          }
        }
      }
      if (hasModel) {
        const modelMatches =
          state.provider === preference.provider &&
          state.modelId === preference.modelId;
        if (modelMatches) {
          clearPreferenceFailure("model", session);
        } else if (capabilities?.supportedCommands?.includes("set_model")) {
          try {
            await commandData(session, "set_model", {
              provider: preference.provider,
              modelId: preference.modelId,
            });
            rememberSessionRuntime(session, {
              provider: preference.provider,
              modelId: preference.modelId,
            });
            clearPreferenceFailure("model", session);
          } catch {
            markPreferenceFailure(
              "model",
              session,
              `${preference.provider}/${preference.modelId}`,
            );
          }
        }
      }
    } catch {
      /* The host may not be ready yet; the next session entry retries. */
    }
  };
  // Entering a session must present the model/thinking its last round used,
  // not the startup default. A reopened native host (idle retirement, crash)
  // restarts with CLI defaults, so compare the freshly read state against the
  // remembered choice and re-apply what drifted. Keep the saved preference
  // for the next entry if the host cannot apply it.
  const restoreSessionRuntime = async (
    session: string,
    remembered: SessionRuntimeChoice | null,
  ) => {
    if (!session || !remembered) return;
    if (
      !capabilities?.supportedCommands?.includes("get_state") ||
      (!remembered.thinkingLevel &&
        !(remembered.provider && remembered.modelId))
    )
      return;
    try {
      const state = await api.runtimeState(session);
      const needsModel =
        Boolean(remembered.provider && remembered.modelId) &&
        (state.provider !== remembered.provider ||
          state.modelId !== remembered.modelId);
      const needsThinking =
        Boolean(remembered.thinkingLevel) &&
        state.thinkingLevel !== remembered.thinkingLevel;
      if (!needsModel && !needsThinking) return;
      if (needsModel && capabilities.supportedCommands.includes("set_model")) {
        try {
          await commandData(session, "set_model", {
            provider: remembered.provider,
            modelId: remembered.modelId,
          });
        } catch {
          // Still apply the remembered thinking level to the active model.
        }
      }
      if (
        needsThinking &&
        capabilities.supportedCommands.includes("set_thinking_level")
      ) {
        try {
          await commandData(session, "set_thinking_level", {
            level: remembered.thinkingLevel,
          });
        } catch {
          // Read back the level the host is actually using.
        }
      }
      if (activeSessionRef.current === session) {
        const refreshed = await api.runtimeState(session);
        if (activeSessionRef.current === session)
          setRuntime((previous) =>
            previous
              ? {
                  ...previous,
                  provider: refreshed.provider,
                  modelId: refreshed.modelId,
                  thinkingLevel: refreshed.thinkingLevel,
                }
              : refreshed,
          );
      }
    } catch {
      /* A failed probe leaves the host defaults in place; the next session
         entry (or explicit choice) reconciles again. */
    }
  };
  const [language, setLanguage] = useState<Language>(() => detectLanguage());
  // Auto-read (local TTS preference) stays a plain localStorage flag: the
  // settings panel no longer hosts it, and no in-app toggle writes it now.
  const [autoRead] = useState(() => {
    try {
      return localStorage.getItem("rpi-auto-read") === "1";
    } catch {
      return false;
    }
  });
  const [readingRowId, setReadingRowId] = useState<string | null>(null);
  const ttsAudio = useRef<HTMLAudioElement | null>(null);
  const ttsUrl = useRef<string | null>(null);
  const ttsAbort = useRef<AbortController | null>(null);
  const ttsUnlocked = useRef(false);
  const autoReadLast = useRef("");
  const autoReadSettlement = useRef(0);
  /**
   * Browsers that require a gesture (Safari) allow later programmatic playback
   * once one element has been started inside a gesture; a silent clip is enough
   * and the element is then reused for every chunk. A fresh element per chunk
   * would be blocked with "play() can only be initiated by a user gesture".
   */
  const unlockAudio = useCallback(async () => {
    if (ttsUnlocked.current) return;
    const audio = ttsAudio.current ?? new Audio();
    ttsAudio.current = audio;
    audio.src = SILENT_AUDIO;
    try {
      await audio.play();
      ttsUnlocked.current = true;
      // Retract only the silent clip: a real chunk may have taken the element.
      if (audio.src === SILENT_AUDIO) audio.pause();
    } catch {
      // Blocked: keep the element so the next gesture can try again.
    }
  }, []);
  useEffect(() => {
    const gestures: Array<keyof WindowEventMap> = [
      "pointerdown",
      "keydown",
      "touchstart",
    ];
    for (const gesture of gestures)
      window.addEventListener(gesture, unlockAudio, {
        capture: true,
        passive: true,
      });
    return () => {
      for (const gesture of gestures)
        window.removeEventListener(gesture, unlockAudio, { capture: true });
    };
  }, [unlockAudio]);
  const stopReading = useCallback(() => {
    ttsAbort.current?.abort();
    ttsAbort.current = null;
    // Keep the element: it may already be unlocked, and a new one would need
    // another gesture on Safari. Never pause the silent unlock clip either —
    // that aborts its own play() and can undo the unlock.
    const audio = ttsAudio.current;
    if (audio && audio.src !== SILENT_AUDIO) audio.pause();
    if (ttsUrl.current) URL.revokeObjectURL(ttsUrl.current);
    ttsUrl.current = null;
    setReadingRowId(null);
  }, []);
  /**
   * Play one synthesized chunk on the shared element and resolve when it ends
   * or the run is cancelled. Each chunk's object URL is revoked when it ends.
   */
  const playSpeech = useCallback(
    (blob: Blob, signal: AbortSignal) =>
      new Promise<void>((resolve, reject) => {
        const url = URL.createObjectURL(blob);
        const audio = ttsAudio.current ?? new Audio();
        ttsAudio.current = audio;
        ttsUrl.current = url;
        const settle = (error?: unknown) => {
          audio.onended = null;
          audio.onerror = null;
          signal.removeEventListener("abort", cancel);
          if (ttsUrl.current === url) ttsUrl.current = null;
          URL.revokeObjectURL(url);
          if (error) reject(error);
          else resolve();
        };
        const cancel = () => {
          audio.pause();
          settle();
        };
        audio.onended = () => settle();
        audio.onerror = () => settle(new Error("audio playback failed"));
        signal.addEventListener("abort", cancel, { once: true });
        audio.src = url;
        void audio.play().catch(settle);
      }),
    [],
  );
  const speakMessage = useCallback(
    async (rowId: string, text: string) => {
      if (readingRowId === rowId) {
        stopReading();
        return;
      }
      // Stop first: pausing the element in the same tick would cancel the
      // gesture-initiated silent play that unlocks it.
      stopReading();
      // Started synchronously inside the click; awaited before the first chunk.
      const unlocked = unlockAudio();
      // Only prose is spoken, and only a sentence or two per request: the first
      // chunk can start playing while later chunks are still being synthesized.
      const chunks = splitForSpeech(speakableText(text));
      if (chunks.length === 0) {
        note(translate(language, "nothingToRead"));
        return;
      }
      const controller = new AbortController();
      ttsAbort.current = controller;
      // Show Stop immediately: the first chunk must not look like a dead button.
      setReadingRowId(rowId);
      const voice =
        language === "zh" ? "zh-CN-XiaoxiaoNeural" : "en-US-AriaNeural";
      // Edge synthesis fails intermittently; one short retry keeps a long
      // reading from dying on a single blip. Client errors are not retried.
      const fetchChunk = async (index: number) => {
        for (let attempt = 0; ; attempt += 1) {
          try {
            return await api.tts(chunks[index], voice, controller.signal);
          } catch (cause) {
            const retryable =
              !(cause instanceof ApiError) || cause.status >= 500;
            if (controller.signal.aborted || !retryable || attempt >= 1)
              throw cause;
            await new Promise((resolve) => window.setTimeout(resolve, 400));
            if (controller.signal.aborted) throw cause;
          }
        }
      };
      let next = fetchChunk(0);
      try {
        for (let index = 0; index < chunks.length; index += 1) {
          const blob = await next;
          if (controller.signal.aborted) return;
          // Keep one chunk of synthesis ahead of playback. A prefetch that
          // nobody awaits (stop) must not surface as an unhandled rejection.
          if (index + 1 < chunks.length) {
            next = fetchChunk(index + 1);
            void next.catch(() => {});
          }
          // A gesture-gated browser must have finished the silent unlock before
          // the first chunk asks to play.
          await unlocked;
          if (controller.signal.aborted) return;
          await playSpeech(blob, controller.signal);
          if (controller.signal.aborted) return;
        }
      } catch (cause) {
        if (controller.signal.aborted) return;
        // Autoplay policies are not a failure: say what to do next.
        if (isAutoplayBlocked(cause))
          note(translate(language, "autoplayBlocked"));
        else setError(errorText(cause));
      } finally {
        if (ttsAbort.current === controller) stopReading();
      }
    },
    [language, note, playSpeech, readingRowId, stopReading, unlockAudio],
  );
  useEffect(() => {
    stopReading();
    autoReadLast.current = "";
    autoReadSettlement.current = 0;
  }, [sessionId, stopReading]);
  useEffect(() => () => stopReading(), [stopReading]);
  useEffect(() => {
    if (!sessionHydrated || historical.active || !sessionId) return;
    const row = [...displayedRows]
      .reverse()
      .find(
        (candidate): candidate is Extract<Row, { kind: "text" }> =>
          candidate.kind === "text" &&
          candidate.role === "assistant" &&
          Boolean(candidate.text.trim()),
      );
    if (row) autoReadLast.current = `${sessionId}:${row.id}`;
    autoReadSettlement.current = settleTick;
  }, [historical.active, sessionHydrated, sessionId]);
  useEffect(() => {
    if (
      !workspace.speech ||
      !autoRead ||
      !sessionHydrated ||
      historical.active ||
      !sessionId ||
      settleTick === 0
    )
      return;
    if (autoReadSettlement.current === settleTick) return;
    autoReadSettlement.current = settleTick;
    const row = [...displayedRows]
      .reverse()
      .find(
        (candidate): candidate is Extract<Row, { kind: "text" }> =>
          candidate.kind === "text" &&
          candidate.role === "assistant" &&
          Boolean(candidate.text.trim()),
      );
    if (!row) return;
    const key = `${sessionId}:${row.id}`;
    if (autoReadLast.current === key) return;
    autoReadLast.current = key;
    // A settlement can re-key rows from a snapshot while manual audio plays.
    if (!readingRowId) void speakMessage(row.id, row.text);
  }, [
    autoRead,
    workspace.speech,
    displayedRows,
    historical.active,
    sessionId,
    settleTick,
    readingRowId,
    speakMessage,
  ]);
  const [dialog, setDialog] = useState<UiDialog | null>(null);
  const dialogRequests = useRef(new Map<string, UiDialog>());
  const dialogEventSeq = useRef(0);
  const activeDialogId = useRef("");
  const [dialogAnswer, setDialogAnswer] = useState("");
  const [dialogBusy, setDialogBusy] = useState(false);
  const [textRequest, setTextRequest] = useState<TextRequest | null>(null);
  const [automaticOAuth, setAutomaticOAuth] = useState<{
    sessionId: string;
    login: OAuthApproval;
    onAuthenticated: () => void;
  } | null>(null);
  const oauthRevision = useRef(0);
  const textRequestResolver = useRef<((value: string | null) => void) | null>(
    null,
  );

  useLayoutEffect(() => {
    const scope = {
      sessionId,
      projectId,
      controller: new AbortController(),
      pending: 0,
    };
    uploadScope.current = scope;
    uploadQueue.current = Promise.resolve();
    setUploading(false);
    setUploadProgress(null);
    setAttachments([]);
    return () => {
      scope.controller.abort();
      if (uploadScope.current === scope) uploadScope.current = null;
      attachmentPreviews.current.forEach((url) => URL.revokeObjectURL(url));
      attachmentPreviews.current.clear();
    };
  }, [sessionId, projectId]);
  function requestText(request: TextRequest) {
    // Replacing the shared prompt must also release the previous caller.
    textRequestResolver.current?.(null);
    // A confirmation dialog about to replace the draft is an explicit user
    // edit flow; allow the composer to keep focus once confirmed.
    if (request.kind === "confirm") composerExplicitFocus.current = true;
    return new Promise<string | null>((resolve) => {
      textRequestResolver.current = resolve;
      setTextRequest(request);
    });
  }

  function resolveTextRequest(value: string | null) {
    const resolve = textRequestResolver.current;
    textRequestResolver.current = null;
    setTextRequest(null);
    resolve?.(value);
  }

  const lastSeq = useRef(0);
  /**
   * Background run monitoring through the Android shell.
   *
   * Once the app is backgrounded the system WebView suspends this page, so
   * neither its event stream nor its completion toast can run. The shell
   * keeps the stream open itself and posts a system notification when the run
   * settles. The page only tells it what to watch, re-arming on every run
   * boundary so the shell resumes from the newest event already applied here.
   * In an ordinary browser tab the shell is absent and every call is a no-op.
   */
  useEffect(() => {
    if (!runActive || !sessionId) {
      disarmMonitor();
      return;
    }
    armMonitor({
      sessionId,
      after: lastSeq.current,
      title: sessionTitles.current.get(sessionId) ?? "",
    });
  }, [runActive, sessionId, settleTick]);
  const noteSeq = useRef(0);
  const [extensionNotes, setExtensionNotes] = useState<string[]>([]);
  const snapshotMessageIds = useRef(new Set<string>());
  const currentAssistant = useRef<string | null>(null);
  const currentUser = useRef<string | null>(null);
  const credentialRevision = useRef(0);
  const dialogRevision = useRef(0);
  const queueSubmission = useRef(new Set<string>());
  const queueRunSubmission = useRef(new Set<string>());
  const metadataQueues = useRef(new Map<string, Promise<void>>());
  const metadataRevisions = useRef(new Map<string, number>());
  const source = useRef<ReturnType<typeof openSessionEventStream> | null>(null);
  const [desktopPromptStream, setDesktopPromptStream] =
    useState<ReturnType<typeof openSessionEventStream> | null>(null);
  const desktopSendingRef = useRef(false);
  const [desktopSending, setDesktopSending] = useState(false);

  const supported = useMemo(
    () => new Set((capabilities?.supportedCommands ?? []).filter((command) =>
      !workspace.attached || liveOnly || !hostCommands || hostCommands.has(command),
    )),
    [capabilities, workspace.attached, liveOnly, hostCommands],
  );
  // Whether the *live native child* accepts a command. Fall back to the static
  // service list only while no snapshot has arrived yet; otherwise a host that
  // predates `stop_run` would be told it supports the command and Stop would
  // fail with "unknown command type".
  const hostSupports = useCallback(
    (command: string) => (hostCommands ?? supported).has(command),
    [hostCommands, supported],
  );
  const readBranchOutput =
    footerMetrics.includes("output") &&
    supported.has("get_branch_overview") &&
    hostCommands?.has("get_branch_overview") === true;
  // Stop preserves the queue only on a host that advertises `stop_run`.
  const stopPreservesQueue = hostSupports("stop_run");
  const canStopRun = stopPreservesQueue || hostSupports("abort");
  const busy =
    runActive ||
    status === "running" ||
    status === "compacting" ||
    status === "starting" ||
    status === "awaiting_input";
  const desktopComposerReady =
    desktopLivePrompt &&
    Boolean(sessionId) &&
    !loadingSession &&
    !connectionFailed &&
    !busy &&
    status === "ready" &&
    desktopPromptStream !== null &&
    desktopPromptStream === source.current &&
    desktopPromptStream.isOpen();
  // The indicator names the operation kind, not the transport state: a Web
  // session that is compacting keeps that label while its SSE reconnects,
  // otherwise a dropped stream relabels an in-flight compaction as an ordinary
  // run. `compacting` is cleared on settlement, close, rejection and session
  // switch, so it stays authoritative for the current operation.
  const activeCompacting = compacting && busy;
  useEffect(() => {
    const ta = document.querySelector<HTMLTextAreaElement>(".composer textarea");
    autoGrowTextarea(ta);
  }, [desktopComposerReady, draft, extensionStore.version]);
  const stopping = stopPending?.navigation === navigationRevision.current;
  useEffect(() => {
    if (!stopPending) return;
    const { navigation, acknowledged } = stopPending;
    if (
      !stopping ||
      connectionFailed ||
      status === "closed" ||
      status === "error" ||
      (acknowledged && !loadingSession && !busy)
    ) {
      if (stopRequest.current === navigation) stopRequest.current = null;
      setStopPending(null);
    }
  }, [busy, connectionFailed, loadingSession, status, stopPending, stopping]);
  // Agents create linked worktrees while a run is in progress and then report
  // the files they wrote there. Refresh the roots once the run settles so those
  // paths become previewable without a page reload; a failed refresh keeps the
  // previous roots, and previews still fall back to the project root.
  const refreshProjectRoots = useCallback(async () => {
    try {
      const result = await api.projects();
      setProjects(result.projects);
      setProjectsRoot(result.projectsRoot ?? "");
    } catch {
      // Offline or locked servers keep the previous list; nothing to report.
    }
  }, []);
  const projectInvalidator = useCallback((signal: AbortSignal, current: () => boolean) => {
    const refresh = coalesceRefresh(signal, async () => {
      const result = await api.projects(signal);
      if (signal.aborted || !current()) return;
      setProjects(result.projects);
      setProjectsRoot(result.projectsRoot ?? "");
    });
    return (event: MessageEvent<string>) => {
      if (workspace.attached && JSON.parse(event.data).projectsChanged === true) refresh();
    };
  }, [workspace.attached]);
  const previouslyBusy = useRef(busy);
  useEffect(() => {
    if (workspace.images && previouslyBusy.current && !busy)
      void refreshProjectRoots();
    previouslyBusy.current = busy;
  }, [busy, workspace.images, refreshProjectRoots]);
  const trackQueuedSend = useCallback((pending: QueuedSend | null) => {
    sendNowPendingRef.current = pending;
    setSendNowPending(pending);
  }, []);
  const markSendNowSent = useCallback(
    (pending: QueuedSend) => {
      if (
        sendNowPendingRef.current !== pending ||
        activeSessionRef.current !== pending.sessionId
      )
        return;
      queueAbort.current?.abort();
      setQueueItems((items) =>
        items.filter(
          (item) =>
            !isEditableQueueItem(item) ||
            (item.entryId !== pending.item.entryId &&
              item.entryId !== pending.steeringId),
        ),
      );
      trackQueuedSend(null);
      setSendNowSent(pending.sessionId);
      if (sendNowSentTimer.current !== null)
        window.clearTimeout(sendNowSentTimer.current);
      sendNowSentTimer.current = window.setTimeout(() => {
        sendNowSentTimer.current = null;
        setSendNowSent(null);
      }, 1600);
    },
    [trackQueuedSend],
  );
  useLayoutEffect(() => {
    if (!pendingSend || loadingSession) return;
    const { steeringId, promptAfter } = pendingSend;
    if (steeringId !== undefined) {
      if (
        liveRows.some(
          (row) =>
            row.kind === "text" &&
            row.role === "user" &&
            row.entryId === steeringId,
        )
      )
        markSendNowSent(pendingSend);
    } else if (promptAfter) {
      // Direct prompts may arrive in the run-start snapshot instead of SSE.
      const latest = latestUserText(liveRows);
      if (
        latest &&
        latest.text.trim() === pendingSend.item.text.trim() &&
        ((latest.entryId !== undefined &&
          latest.entryId !== promptAfter.lastEntryId) ||
          (latest.entryId === undefined &&
            /^u\d+$/.test(latest.id) &&
            Number(latest.id.slice(1)) > promptAfter.seq))
      )
        markSendNowSent(pendingSend);
    }
  }, [liveRows, loadingSession, markSendNowSent, pendingSend]);
  useEffect(
    () => () => {
      if (sendNowSentTimer.current !== null)
        window.clearTimeout(sendNowSentTimer.current);
    },
    [],
  );
  const readyConnection = liveConnection.current;
  const liveReady =
    readyConnection !== null &&
    readyConnection.sessionId === sessionId &&
    readyConnection.navigation === navigationRevision.current &&
    readyConnection.revision === connectionRevision &&
    !readyConnection.requests.signal.aborted &&
    !loadingSession &&
    !connectionFailed &&
    !visiblePreview &&
    status !== "closed" &&
    status !== "error";
  // Queue operations can await an acknowledgement before sending another command.
  // Check the current connection again at that boundary.
  function canWriteSession() {
    return (
      !liveOnly &&
      liveReady &&
      liveConnection.current === readyConnection &&
      readyConnection.navigation === navigationRevision.current &&
      !readyConnection.requests.signal.aborted &&
      !hostClosedRef.current
    );
  }
  const composerAbort = busy && canStopRun && liveReady;
  // The prompt being re-edited belongs to this session and this navigation
  // generation; a switch or a rewind drops the badge with the draft.
  const editingPrompt =
    promptEdit && promptEdit.sessionId === sessionId ? promptEdit : null;
  // While a run is active the main button is Stop for an empty composer and
  // Send for a draft: touch keyboards use Enter for a newline, so the icon is
  // the only way to queue a follow-up from the same field.
  const composerDraftReady = draft.trim().length > 0 || attachments.length > 0;
  const composerRunningSend = composerAbort && composerDraftReady;
  const composerStopping = composerAbort && !composerRunningSend;
  const composerContinue =
    liveReady &&
    !busy &&
    !queueEditId &&
    !draft.trim() &&
    attachments.length === 0 &&
    ((interrupted && supported.has("resume_pending")) ||
      (failedRun && supported.has("prompt")));
  const localSlash =
    attachments.length === 0 &&
    LOCAL_SLASH_COMMANDS.has(draft.trim().split(/\s+/, 1)[0]);
  // One source of truth for the button's `disabled` prop and its visual state.
  // The old inline expression let a restored draft be accepted by `submit()`
  // while the icon stayed grey during session hydration. Rendering the ready
  // state from this same condition keeps feedback and the click handler aligned.
  const composerReady =
    !stopping &&
    (localSlash ||
      (liveReady && (!runtimeRestorePending || composerStopping))) &&
    (Boolean(composerAbort) ||
      (Boolean(sessionId) &&
        (composerContinue || composerDraftReady) &&
        !sending &&
        !uploading));
  const pendingComposerAction = stopping ? "stop" : composerActionPending;
  const t = useCallback(
    (key: MessageKey, values?: Record<string, string | number>) =>
      translate(language, key, values),
    [language],
  );
  // Only the newest action for the still-active navigation may own the ring.
  // A stale finally (session switch, superseded submit) must not clear it.
  const setActionPending = useCallback(
    (value: "send" | "continue" | null, navigation?: number) => {
      if (navigation !== undefined && navigation !== navigationRevision.current)
        return;
      setComposerActionPending(value);
    },
    [],
  );
  const composerActionLabel = t(
    stopping
      ? "stoppingRun"
      : composerAbort && !composerRunningSend
        ? "abort"
        : composerContinue
          ? "continue"
          : "send",
  );
  const connectionLabel = t(
    (status === "awaiting_input"
      ? "waitingForAnswer"
      : status === "compacting"
        ? "compacting"
        : status) as MessageKey,
  );
  const current = sessions.find((session) => session.sessionId === sessionId);
  const hostVersion = capabilities?.hostVersion?.trim() ?? "";
  const sidebarSessions = useMemo(
    () =>
      sessions.map((entry) =>
        entry.sessionId === sessionId
          ? { ...entry, status: dialog ? "awaiting_input" : status }
          : entry,
      ),
    [sessions, sessionId, status, dialog],
  );
  const mobileSessionResults = useMemo(() => {
    const query = mobileSessionQuery.trim().toLowerCase();
    return [...sidebarSessions]
      .filter((entry) => !entry.archived)
      .filter((entry) => {
        if (!query) return true;
        const projectName =
          projects.find((item) => item.id === entry.projectId)?.name ?? "";
        return `${entry.title} ${projectName}`.toLowerCase().includes(query);
      })
      .sort((a, b) => b.updatedAt - a.updatedAt);
  }, [mobileSessionQuery, projects, sidebarSessions]);
  const project = projects.find((entry) => entry.id === projectId);
  const activeSession = sidebarSessions.find(
    (entry) => entry.sessionId === sessionId,
  );
  const activeSessionRunning = [
    "running",
    "compacting",
    "starting",
    "awaiting_input",
  ].includes(activeSession?.status ?? "");
  const slashCommands = useMemo<SlashCommand[]>(() => {
    const builtin: SlashCommand[] = [
      {
        name: "/model",
        usage: "/model <provider/model or name>",
        hint: t("slashModel"),
        enabled: supported.has("set_model"),
      },
      {
        name: "/thinking",
        usage: "/thinking <level>",
        hint: t("slashThinking"),
        enabled: supported.has("set_thinking_level"),
      },
      {
        name: "/tools",
        usage: "/tools",
        hint: t("slashTools"),
        enabled: supported.has("get_available_tools"),
      },
      {
        name: "/compact",
        usage: "/compact [instructions]",
        hint: t("slashCompact"),
        enabled: supported.has("compact"),
      },
      {
        name: "/continue",
        usage: "/continue",
        hint: t("slashContinue"),
        enabled: supported.has("resume_pending"),
      },
      {
        name: "/abort",
        usage: "/abort",
        hint: t("slashAbort"),
        enabled: canStopRun,
      },
      {
        name: "/new",
        usage: "/new",
        hint: t("slashNew"),
        enabled: true,
      },
      {
        name: "/help",
        usage: "/help",
        hint: t("slashHelp"),
        enabled: true,
      },
    ];
    // Extension-registered commands ride behind the browser-owned routes and
    // run on the native host via `execute_command` (the terminal path). A
    // name the web palette already owns stays browser-routed, matching how
    // the terminal's built-in dispatch wins over an extension's `/q`.
    const browserOwned = new Set(builtin.map((command) => command.name));
    const extensions = (extensionSlashCommands ?? [])
      .filter((command) => !browserOwned.has(command.name))
      .map((command) => ({
        ...command,
        // Hydration gating is the palette's own liveReady check, so the
        // extension route has no per-session capability to gate on here.
        enabled: true,
      }));
    return [...builtin, ...extensions];
  }, [supported, canStopRun, t, extensionSlashCommands]);

  const slashMatches = useMemo(() => {
    const query = draft.trim().toLowerCase();
    if (!query.startsWith("/")) return [];
    if (/\s/.test(query)) return [];
    return slashCommands.filter((command) => command.name.startsWith(query));
  }, [draft, slashCommands]);

  const showNextDialog = useCallback(() => {
    const next = dialogRequests.current.values().next().value ?? null;
    const id = next?.requestId ?? "";
    if (id !== activeDialogId.current) {
      activeDialogId.current = id;
      dialogRevision.current++;
      setDialogBusy(false);
      setDialogAnswer("");
    }
    setDialog(next);
  }, []);

  const applyToolExecution = useCallback((event: SeqEvent, seq: number) => {
    const started = event.type === "tool_execution_start";
    const ended = event.type === "tool_execution_end";
    const result = ended ? event.result : event.partialResult;
    const id =
      typeof event.toolCallId === "string" ? event.toolCallId : undefined;
    const presentation = nativeToolPresentation(
      event.toolPresentation,
      String(event.toolName ?? "tool"),
      started ? "call" : "result",
    );
    setRows((previous) =>
      upsertTool(previous, String(event.toolCallId ?? seq), {
        nativeToolCallId: id,
        name: String(event.toolName ?? "tool"),
        presentation,
        presentationBlocks: presentation && !started
          ? (event.toolPresentation as Record<string, unknown>).blocks
          : undefined,
        args: ended ? undefined : event.args,
        result: started ? undefined : result,
        images: started ? undefined : imageBlocksOf(result),
        timing: toolTiming(event.webTiming),
        status: ended ? (event.isError ? "error" : "done") : "running",
      }),
    );
  }, []);

  // A settlement refresh is a full `get_state` patch; its generation stamps
  // every partial refresh so an older reply can never overwrite a newer read.
  const lastRuntimeSettlement = useRef(0);
  // Reads race the event stream, not each other: only the newest issued read
  // may patch the meter, so a stale in-flight read can never overwrite a
  // fresher one. Events between `message_end` and the response landing (tool
  // calls, child activity) are exactly that stream.
  const contextReadSeq = useRef(0);
  // Live assistant updates arrive per token. Applying each one re-projects
  // the whole transcript and re-renders every row; the scheduler coalesces
  // them to one apply per animation frame and drops frames recorded for a
  // session that is no longer active.
  const applyEventRef = useRef<(event: SeqEvent, seq: number) => void>(
    () => {},
  );
  const assistantUpdates = useRef<UpdateScheduler<SeqEvent> | null>(null);
  if (!assistantUpdates.current)
    assistantUpdates.current = createUpdateScheduler<SeqEvent>({
      activeSessionId: () => activeSessionRef.current,
      apply: (event, seq) => applyEventRef.current(event, seq),
    });
  const flushAssistantUpdates = useCallback(
    () => assistantUpdates.current?.flush(),
    [],
  );
  const queueAssistantUpdate = useCallback(
    (key: string, event: SeqEvent, seq: number) =>
      assistantUpdates.current?.queue(key, event, seq),
    [],
  );
  const discardAssistantUpdates = useCallback(
    () => assistantUpdates.current?.discard(),
    [],
  );

  /**
   * The context meter lives outside the event stream: native `get_state` is the
   * only source of `context`, and the footer reads `runtime.context` directly.
   * Refresh it when an assistant message completes so it tracks the same wave
   * as the cache-hit stat (message_end → usage), instead of freezing until a
   * settlement or page reload.
   */
  const refreshRuntimeContext = useCallback((seq: number) => {
    const id = activeSessionRef.current;
    if (liveOnly || !id) return;
    // A settlement read started after this one reports a newer estimate; its
    // full state patch owns the runtime, so this partial patch must stand down.
    const settlement = lastRuntimeSettlement.current;
    contextReadSeq.current = seq;
    void api
      .runtimeState(id)
      .then((state) => {
        if (
          activeSessionRef.current !== id ||
          lastRuntimeSettlement.current !== settlement ||
          contextReadSeq.current !== seq ||
          !state.context
        )
          return;
        setRuntime((previous) =>
          previous ? { ...previous, context: state.context } : previous,
        );
      })
      .catch(() => {});
  }, [liveOnly]);

  const applyEvent = useCallback(
    (event: SeqEvent, seq: number) => {
      if (
        typeof event.messageId === "string" &&
        snapshotMessageIds.current.has(event.messageId) &&
        (event.type === "message_start" ||
          event.type === "message_update" ||
          event.type === "message_end")
      )
        return;
      // Dialog controls may already have been shown while transcript I/O was
      // pending. Replaying that history must not reopen a closed question or
      // reset the answer being edited.
      const freshDialogEvent = !seq || seq > dialogEventSeq.current;
      if (
        freshDialogEvent &&
        [
          "ui_dialog_request",
          "ui_dialog_closed",
          "agent_settled",
          "host_closed",
        ].includes(event.type)
      )
        dialogEventSeq.current = seq;
      switch (event.type) {
        case "agent_start":
        case "operation_accepted": {
          const isCompacting =
            event.type === "operation_accepted" && event.command === "compact";
          patchCompacting(isCompacting);
          // A new run invalidates the post-compaction stats suppression: the
          // upcoming settlement will report fresh usage again.
          emptyStats.current = false;
          setRows((previous) =>
            previous.filter((row) => row.id !== "retry-note"),
          );
          setRunActive(true);
          setStatus(isCompacting ? "compacting" : "running");
          setInterrupted(false);
          setFailedRun(false);
          setError("");
          break;
        }
        case "agent_settled": {
          if (streamingAssistant.current !== null) {
            streamingAssistant.current = null;
            setAssistantStreamRevision((revision) => revision + 1);
          }
          setRows(stopToolTimers);
          setRunActive(false);
          patchCompacting(false);
          if (freshDialogEvent) {
            dialogRequests.current.clear();
            activeDialogId.current = "";
            setDialog(null);
            dialogRevision.current++;
            setDialogBusy(false);
          }
          setStatus(dialogRequests.current.size ? "awaiting_input" : "ready");
          setInterrupted(Boolean(event.pendingResume));
          setRecoveryNoticeDismissed(false);
          const outcome = String(event.outcome ?? "settled");
          // A compaction settlement invalidates the pre-compaction stats:
          // manual `/compact` settles as `compacted`, automatic threshold
          // compaction already flagged itself via its live summary message.
          compactRequested.current = false;
          if (outcome === "compacted") {
            compactSettlement.current = true;
            emptyStats.current = true;
          }
          const settlement: SettlementIdentity = {
            outcome,
            error: shortReason(event.error) || undefined,
            runId: typeof event.runId === "string" ? event.runId : undefined,
            seq: seq > 0 ? seq : undefined,
          };
          notifySessionCompletion(
            activeSessionRef.current,
            sessionTitles.current.get(activeSessionRef.current),
            settlement,
            seq,
          );
          const aborted =
            event.aborted && outcome !== "aborted" ? " · aborted" : "";
          const failure =
            ["failed", "error", "interrupted", "aborted", "stopped"].includes(
              outcome,
            ) || event.aborted === true;
          setFailedRun(failure);
          const errorReason = shortReason(event.error);
          const reason = errorReason ? ` · ${errorReason}` : "";
          const summary =
            typeof event.summary === "string" && event.summary.trim()
              ? event.summary
              : `Run ${outcome}${aborted}${reason}`;
          if (failure && errorReason) setError(errorReason);
          else if (outcome === "completed") setError("");
          setRows((previous) => [
            ...previous.filter(
              (row) =>
                (failure || row.id !== "retry-note") &&
                row.id !== `settled-${String(event.runId ?? seq)}` &&
                (row.kind !== "note" ||
                  row.translation?.key !== "restoredRun" ||
                  String(row.translation.values?.outcome ?? "") !== outcome),
            ),
            {
              kind: "note",
              id: `settled-${String(event.runId ?? seq)}`,
              text: summary,
              translation:
                typeof event.summary === "string" && event.summary.trim()
                  ? undefined
                  : {
                      key: "liveRun",
                      values: {
                        outcome,
                        reason,
                        aborted: aborted ? "aborted" : "",
                      },
                    },
            },
          ]);
          setSettleTick((tick) => tick + 1);
          break;
        }
        case "ui_dialog_request": {
          if (!freshDialogEvent) break;
          const request = event as unknown as UiDialog;
          if (request.requestId && request.ui) {
            dialogRequests.current.set(request.requestId, request);
            showNextDialog();
            setStatus("awaiting_input");
          }
          break;
        }
        case "ui_dialog_closed":
          if (!freshDialogEvent) break;
          if (!dialogRequests.current.delete(String(event.requestId ?? "")))
            break;
          showNextDialog();
          setStatus((status) =>
            dialogRequests.current.size
              ? "awaiting_input"
              : status === "awaiting_input"
                ? "running"
                : status,
          );
          break;
        case "host_error":
          // A host error ends the operation it was running: keeping the
          // compaction label would name a run that no longer exists.
          patchCompacting(false);
          setStatus("error");
          setError(String(event.error ?? "Native host error"));
          break;
        case "host_closed":
          setRows(stopToolTimers);
          setRunActive(false);
          patchCompacting(false);
          dialogRequests.current.clear();
          activeDialogId.current = "";
          hostClosedRef.current = true;
          source.current?.close();
          setStatus("closed");
          setDialog(null);
          break;
        case "retry_scheduled": {
          const attempt = Number(event.attempt ?? 1);
          const max = Number(event.maxRetries ?? 0);
          const retryReason = shortReason(event.error);
          if (retryReason) setError(retryReason);
          setRows((previous) => [
            ...previous.filter((row) => row.id !== "retry-note"),
            {
              kind: "note",
              id: "retry-note",
              text: `Retrying ${attempt}/${max} · ${shortReason(event.error)}`,
              translation: {
                key: "retryMessage",
                values: { attempt, max, reason: shortReason(event.error) },
              },
            },
          ]);
          break;
        }
        case "message_start": {
          if (roleOf(event.message) === "user") {
            const text = textOf(event.message);
            const pending = sendNowPendingRef.current;
            const messageId =
              typeof event.messageId === "string" ? event.messageId : null;
            setQueueItems((items) => {
              const index = items.findIndex(
                (item) =>
                  isEditableQueueItem(item) &&
                  (messageId
                    ? item.entryId === messageId
                    : item.entryId !== pending?.item.entryId &&
                      item.entryId !== pending?.steeringId &&
                      item.text?.trim() === text.trim()),
              );
              return index < 0 ? items : items.filter((_, i) => i !== index);
            });
            const prefix = `u${seq}`;
            currentUser.current = prefix;
            const initial = rowsFromUser(
              event.message,
              prefix,
              messageId ?? undefined,
            );
            if (initial.length > 0)
              setRows((previous) => {
                const optimistic = previous.find(
                  (row) =>
                    row.kind === "text" &&
                    row.role === "user" &&
                    row.id.startsWith("local-") &&
                    row.text === text,
                );
                return [
                  ...previous.filter((row) => row.id !== optimistic?.id),
                  ...initial,
                ];
              });
            break;
          }
          if (roleOf(event.message) !== "assistant") break;
          const prefix = `m${seq}`;
          currentAssistant.current = prefix;
          streamingAssistant.current = prefix;
          setAssistantStreamRevision((revision) => revision + 1);
          const initial = rowsFromAssistant(
            (event.message ?? {}) as Record<string, unknown>,
            prefix,
          );
          if (initial.length > 0)
            setRows((previous) => [...previous, ...initial]);
          break;
        }
        case "message_update":
        case "message_end": {
          if (roleOf(event.message) === "user") {
            if (event.type === "message_end") {
              const text = textOf(event.message);
              const prefix = currentUser.current ?? `u${seq}`;
              currentUser.current = null;
              const rebuilt = rowsFromUser(
                event.message,
                prefix,
                typeof event.messageId === "string"
                  ? event.messageId
                  : undefined,
              );
              if (rebuilt.length > 0)
                setRows((previous) => {
                  const optimistic = previous.find(
                    (row) =>
                      row.kind === "text" &&
                      row.role === "user" &&
                      row.id.startsWith("local-") &&
                      row.text === text,
                  );
                  return [
                    ...withoutPrefix(previous, prefix).filter(
                      (row) => row.id !== prefix && row.id !== optimistic?.id,
                    ),
                    ...rebuilt,
                  ];
                });
            }
            break;
          }
          if (roleOf(event.message) !== "assistant") {
            // The native compaction summary is a custom-role message
            // (`compactionSummary`, rpi-harness messages.rs). Its usage
            // describes the pre-compaction context, so it must not feed the
            // message-stats fallback; it flags an automatic compaction whose
            // settlement will reset the stale stats.
            if (
              event.type === "message_end" &&
              roleOf(event.message) === "compactionSummary"
            ) {
              compactSettlement.current = true;
              emptyStats.current = true;
            }
            break;
          }
          if (event.type === "message_end") {
            const stats = latestMessageStats([event.message]);
            if (stats)
              setMessageStats({ sessionId: activeSessionRef.current, stats });
            // Refresh the context meter in the same breath: usage and context
            // advance together, and this is the moment the estimate stabilizes.
            refreshRuntimeContext(seq);
          }
          const prefix = currentAssistant.current ?? `restored-${seq}`;
          currentAssistant.current = prefix;
          if (event.type === "message_end") {
            streamingAssistant.current = null;
            setAssistantStreamRevision((revision) => revision + 1);
          } else if (streamingAssistant.current !== prefix) {
            streamingAssistant.current = prefix;
            setAssistantStreamRevision((revision) => revision + 1);
          }
          const rebuilt = rowsFromAssistant(
            (event.message ?? {}) as Record<string, unknown>,
            prefix,
          );
          const rebuiltIds = new Set(rebuilt.map((row) => row.id));
          setRows((previous) => {
            // A tool row may already hold the result from `tool_execution_end`;
            // keep that while refreshing the name and arguments it was called with.
            const priorTools = new Map<string, ToolRow>(
              previous
                .filter((row): row is ToolRow => row.kind === "tool")
                .map((row) => [row.id, row]),
            );
            const merged = rebuilt.map((row) => {
              if (row.kind !== "tool") return row;
              const prior = priorTools.get(row.id);
              return prior
                ? { ...prior, name: row.name, args: row.args ?? prior.args }
                : row;
            });
            return [
              ...withoutPrefix(previous, prefix).filter(
                (row) => !(row.kind === "tool" && rebuiltIds.has(row.id)),
              ),
              ...merged,
            ];
          });
          break;
        }
        case "tool_execution_start":
        case "tool_execution_update":
        case "tool_execution_end":
          applyToolExecution(event, seq);
          break;
        default:
          break;
      }
    },
    [
      applyToolExecution,
      notifySessionCompletion,
      patchCompacting,
      refreshRuntimeContext,
      showNextDialog,
    ],
  );

  applyEventRef.current = applyEvent;

  const handleEvent = useCallback(
    (raw: MessageEvent) => {
      let event: SeqEvent;
      try {
        event = JSON.parse(raw.data) as SeqEvent;
      } catch {
        return;
      }
      const seq = Number(raw.lastEventId ?? 0);
      // Replay and live fan-out overlap on purpose; sequence numbers dedupe them.
      if (seq && seq <= lastSeq.current) return;
      if (seq) lastSeq.current = seq;
      if (
        event.type === "message_update" &&
        roleOf(event.message) === "assistant"
      ) {
        // Streamed tokens carry the whole accumulated message, so only the
        // newest frame per assistant prefix needs to be applied. Coalesce to
        // one application per animation frame; any other event flushes first
        // to preserve native ordering.
        const prefix = currentAssistant.current ?? `restored-${seq}`;
        queueAssistantUpdate(prefix, event, seq);
      } else {
        flushAssistantUpdates();
        applyEvent(event, seq);
      }
      // Timing readouts measure when live frames reach this page. Replayed
      // snapshot frames never pass through here, so they cannot fake a TTFT.
      feedFooterTiming({
        type: event.type,
        at: Date.now(),
        command: event.command,
        role:
          event.type === "message_start" || event.type === "message_end"
            ? roleOf(event.message)
            : undefined,
        outputTokens:
          event.type === "message_end"
            ? messageOutputTokens(event.message)
            : null,
      });
    },
    [
      applyEvent,
      feedFooterTiming,
      flushAssistantUpdates,
      queueAssistantUpdate,
    ],
  );

  const clearAccess = useCallback(() => {
    discardAssistantUpdates();
    diagnosticsRevision.current++;
    navigationRevision.current++;
    sessionListRevision.current++;
    sessionListRequest.current = null;
    sessionListValue.current = null;
    lastEmptySessionId.current.clear();
    sessionListInitialized.current = false;
    sessionTitles.current.clear();
    notifiedSettlements.current.clear();
    setSessionNotifications([]);
    initialSelectionError.current = "";
    setConnectionError("");
    activeSessionRef.current = "";
    sessionReadsAbort.current?.abort();
    diagnosticsAbort.current?.abort();
    rowsBySession.current.clear();
    setPreviewRows(null);
    source.current?.close();
    setAuthenticated(false);
    setAuthRequired(true);
    setCapabilities(null);
    setMissingDesktopSession(null);
    setSessionId("");
    setSessions([]);
    setRows([]);
    earlierPage.current = null;
    dialogRequests.current.clear();
    activeDialogId.current = "";
    setDialog(null);
    resolveTextRequest(null);
    setAutomaticOAuth(null);
    setRuntime(null);
    setBranchOutput(null);
    patchCompacting(false);
    setModels([]);
    credentialRevision.current++;
    setPasswordDraft("");
    setProjectDialog(false);
    setRenameTarget(null);
    setSettingsOpen(false);
    setDraft("");
    clearDrafts();
    // Signing out drops every other composer field; the ring must not survive.
    setComposerActionPending(null);
  }, [clearDrafts, discardAssistantUpdates, patchCompacting]);

  const refreshSessions = useCallback(
    (
      force = true,
      scope?: { signal: AbortSignal; isCurrent: () => boolean },
    ) => {
      const obsolete = () =>
        scope && (scope.signal.aborted || !scope.isCurrent());
      if (obsolete()) return Promise.resolve(null);
      if (!force && sessionListRequest.current)
        return sessionListRequest.current;
      const revision = ++sessionListRevision.current;
      const latest = () =>
        sessionListRequest.current ?? sessionListValue.current;
      let transientError: unknown;
      const pending = api
        .listSessions({}, scope?.signal)
        .then(
          ({ sessions: list }) => {
            if (obsolete()) return null;
            if (revision !== sessionListRevision.current) return latest();
            const previous = sessionListValue.current;
            if (sessionListInitialized.current) {
              for (const entry of list) {
                const currentKey = settlementKey(
                  entry.latestSettlement,
                  entry.lastSeq,
                );
                if (!currentKey) continue;
                const previousEntry = previous?.find(
                  (item) => item.sessionId === entry.sessionId,
                );
                if (
                  currentKey ===
                  settlementKey(
                    previousEntry?.latestSettlement,
                    previousEntry?.lastSeq,
                  )
                )
                  continue;
                notifySessionCompletion(
                  entry.sessionId,
                  entry.title,
                  entry.latestSettlement,
                  entry.lastSeq,
                );
              }
            } else {
              for (const entry of list) {
                const currentKey = settlementKey(
                  entry.latestSettlement,
                  entry.lastSeq,
                );
                if (currentKey)
                  notifiedSettlements.current.add(
                    `${entry.sessionId}:${currentKey}`,
                  );
              }
            }
            for (const entry of list) {
              if (entry.title)
                sessionTitles.current.set(entry.sessionId, entry.title);
            }
            sessionListInitialized.current = true;
            sessionListValue.current = list;
            // Reconcile the per-project tracking with the authoritative list:
            // keep a tracked entry that is still untouched, otherwise adopt the
            // oldest listed untouched chat and forget projects that lost theirs.
            for (const [project, id] of [...lastEmptySessionId.current]) {
              if (
                !list.some(
                  (entry) =>
                    entry.sessionId === id &&
                    (entry.projectId ?? "") === project &&
                    !entry.archived &&
                    !entry.deleting &&
                    !hasUserTurn(entry),
                )
              )
                lastEmptySessionId.current.delete(project);
            }
            for (const entry of list) {
              if (entry.archived || entry.deleting || hasUserTurn(entry))
                continue;
              const project = entry.projectId ?? "";
              if (!lastEmptySessionId.current.has(project))
                lastEmptySessionId.current.set(project, entry.sessionId);
            }
            setSessions(list);
            return list;
          },
          (cause) => {
            if (obsolete()) return null;
            if (revision !== sessionListRevision.current) return latest();
            if (scope && isRetryablePushRead(cause)) {
              transientError = cause;
              return null;
            }
            sessionListValue.current = null;
            if (cause instanceof ApiError && cause.status === 401)
              clearAccess();
            setError(errorText(cause));
            return null;
          },
        )
        .finally(() => {
          if (sessionListRequest.current === pending)
            sessionListRequest.current = null;
        });
      sessionListRequest.current = pending;
      // Navigation can await the shared request. Only the push caller retries.
      if (!scope) return pending;
      return pending.then((list) => {
        if (transientError && !obsolete()) throw transientError;
        return list;
      });
    },
    [clearAccess, notifySessionCompletion],
  );

  /** Reconcile with what the shell observed while this page was suspended. */
  const selectRef = useRef(select);
  selectRef.current = select;
  useEffect(
    () =>
      listenToMonitor(
        (observed) => {
          // Route the shell's settlement through the same channel as a live
          // one so the toast, its failure styling and the already-notified
          // dedupe all agree. The page's own stream replays the settlement
          // itself on reconnect, so no transcript state is guessed at here.
          const seq = observed.seq ?? undefined;
          notifySessionCompletion(
            observed.sessionId,
            sessionTitles.current.get(observed.sessionId),
            { outcome: observed.outcome, seq },
            seq,
          );
          void refreshSessions();
        },
        (target) => void selectRef.current(target),
      ),
    [notifySessionCompletion, refreshSessions],
  );

  const createSession = useCallback(
    async (selectedProject?: string) => {
      if (creatingSessionRef.current) return;
      creatingSessionRef.current = true;
      const navigation = navigationRevision.current;
      const targetProject = selectedProject || projectRef.current;
      setCreatingSession(true);
      try {
        setError("");
        const preference = readModelPreference(targetProject);
        // Keep exactly one untouched session per project: login, the New
        // session button and `/new` all land on the same empty chat until the
        // user actually sends a prompt. An untouched session has no title,
        // settlement or transcript activity, so it is safe to reuse — but only
        // for the project it belongs to, or the sidebar's "New session in
        // <project>" would silently open a chat in a different project.
        const emptyId = lastEmptySessionId.current.get(targetProject ?? "");
        const existing = sessionListValue.current?.find(
          (entry) =>
            entry.sessionId === emptyId &&
            !entry.archived &&
            !entry.deleting &&
            !hasUserTurn(entry) &&
            (entry.projectId ?? "") === (targetProject ?? ""),
        );
        const reusedProject = existing?.projectId;
        const created = existing
          ? { sessionId: existing.sessionId, status: existing.status }
          : await api.createSession(targetProject || undefined);
        // A reused untouched chat can outlive its idle native host; the host
        // must exist before setters can run. New sessions are already live.
        if (existing && existing.status !== "ready") {
          try {
            await api.openSession(created.sessionId);
          } catch {
            // Fall through: commandData can still reopen a known session.
          }
        }
        // Settle the preference before publishing the session or its composer.
        // A failure must not discard the newly-created, reachable session.
        if (preference) {
          const { thinkingLevel, ...model } = preference;
          const hasModel = Boolean(preference.provider && preference.modelId);
          if (thinkingLevel) {
            try {
              await commandData(created.sessionId, "set_thinking_level", {
                level: thinkingLevel,
              });
              rememberSessionRuntime(created.sessionId, {
                thinkingLevel,
              });
              clearPreferenceFailure("thinking", created.sessionId);
            } catch {
              markPreferenceFailure(
                "thinking",
                created.sessionId,
                thinkingLevel,
              );
            }
          }
          if (hasModel) {
            try {
              await commandData(created.sessionId, "set_model", { ...model });
              rememberSessionRuntime(created.sessionId, {
                provider: model.provider,
                modelId: model.modelId,
              });
              clearPreferenceFailure("model", created.sessionId);
            } catch {
              markPreferenceFailure(
                "model",
                created.sessionId,
                `${preference.provider}/${preference.modelId}`,
              );
            }
          }
        }
        if (navigation !== navigationRevision.current) {
          void refreshSessions();
          return;
        }
        navigationRevision.current++;
        const nextProject = reusedProject ?? targetProject;
        if (nextProject) {
          projectRef.current = nextProject;
          setProjectId(nextProject);
        }
        activeSessionRef.current = created.sessionId;
        setSessionId(created.sessionId);
        if (window.innerWidth < 768) setSidebar(false);
        const url = new URL(location.href);
        url.searchParams.set("session", created.sessionId);
        history.replaceState(null, "", url);
        void refreshSessions();
      } catch (cause) {
        if (navigation !== navigationRevision.current) return;
        if (!activeSessionRef.current) setStatus("error");
        setError(errorText(cause));
      } finally {
        creatingSessionRef.current = false;
        setCreatingSession(false);
      }
    },
    [refreshSessions],
  );

  useEffect(() => {
    writeSessionAutoArchivePreference(autoArchive);
  }, [autoArchive]);
  // Both the attached-desktop composer and the regular/mobile composer render
  // the same footer status strip. Keeping one renderer prevents the desktop
  // prompt form from silently dropping the session work readout.
  function renderComposerMetrics() {
    return (
      <div
        className="composer-metrics slim-metrics"
        aria-label={footerMetrics
          .map((metric) => t(FOOTER_METRIC_LABELS[metric].label))
          .join(", ")}
      >
        <div className="slim-metrics-readouts">
          {footerMetrics.map((metric) => {
            if (metric === "work") {
              return (
                <SessionWork
                  key={`${runClockBinding}:work`}
                  completedMs={sessionWorkMs}
                  running={runActive && !loadingSession && !connectionFailed}
                  startedAt={
                    nativeRunStart?.binding === runClockBinding
                      ? nativeRunStart.timestamp
                      : undefined
                  }
                  language={language}
                />
              );
            }
            const { label } = FOOTER_METRIC_LABELS[metric];
            const value = footerValues[metric];
            const name = `${t(label)}: ${value}`;
            const Icon = FOOTER_METRIC_ICONS[metric];
            return (
              <span
                className="composer-metric"
                key={metric}
                title={
                  metric === "context" && displayContext
                    ? `${name} (${displayContext.percent}%)`
                    : name
                }
                aria-label={name}
              >
                <Icon size={12} aria-hidden="true" />
                <strong>{value}</strong>
              </span>
            );
          })}
        </div>
        <button
          type="button"
          className="slim-metrics-more"
          onClick={() => {
            setWorkbenchOpen(false);
            setPanel("details");
          }}
        >
          {t("details")}
        </button>
      </div>
    );
  }

  useEffect(() => {
    writeFooterMetricPreference(footerMetrics);
  }, [footerMetrics]);
  useEffect(() => {
    writeToolMessageDisplay(toolMessageDisplay);
  }, [toolMessageDisplay]);
  useEffect(() => {
    const keydown = (event: KeyboardEvent) => {
      if (
        !authChecked ||
        (authRequired && !authenticated) ||
        // A pending question still owns the keyboard: global shortcuts could
        // create a session and strand a pending permission request. Pointer
        // navigation, scrolling and settings stay available.
        document.querySelector("dialog[open], .dialog-card")
      )
        return;
      if (!(event.ctrlKey || event.metaKey) || event.altKey) return;
      const key = event.key.toLowerCase();
      if (key === "n" && !event.shiftKey && workspace.create) {
        event.preventDefault();
        void createSession();
      }
      if (key === "b") {
        event.preventDefault();
        setSidebar((value) => !value);
      }
      if (key === ",") {
        event.preventDefault();
        setSettingsOpen(true);
      }
      if (key === "f" && event.shiftKey && isMobileViewport()) {
        event.preventDefault();
        if (sessionId) void toggleBrowserFullscreen();
        return;
      }
      if (key === "f") {
        event.preventDefault();
        if (activeSessionRef.current) setMessageSearchOpen(true);
      }
    };
    window.addEventListener("keydown", keydown);
    return () => window.removeEventListener("keydown", keydown);
  }, [
    createSession,
    authChecked,
    authRequired,
    authenticated,
    workspace.create,
    sessionId,
  ]);

  useEffect(() => {
    if (!capabilities || sessionPush || !authChecked || (authRequired && !authenticated))
      return;
    return startVisibleInterval(5000, () => void refreshSessions(false));
  }, [capabilities, sessionPush, authChecked, authRequired, authenticated, refreshSessions]);

  /**
   * Keep the selected host alive on legacy servers without push subscriptions.
   *
   * The bridge retires an idle host after `sessionIdleTimeoutSeconds` measured
   * from requests that *target the session*; the session-list poll above does
   * not refresh that timer, so typing a long message without sending could
   * outlive the host and fail on Enter. Probe at a third of the timeout so a
   * suspended tab or a dropped request still cannot cross the deadline. Only
   * `GET /sessions/{id}` is used: it never opens a host, so a deleted session is
   * still reported instead of being resurrected here.
   */
  const idleTimeoutSeconds = liveOnly
    ? null
    : (capabilities?.sessionIdleTimeoutSeconds ?? null);
  useEffect(() => {
    if (sessionPush || !sessionId || !idleTimeoutSeconds || idleTimeoutSeconds <= 0)
      return;
    if (!authChecked || (authRequired && !authenticated)) return;
    const probe = () => {
      if (document.hidden) return;
      void api.getSession(sessionId).catch(() => {});
    };
    const interval = Math.max(
      1000,
      Math.floor((idleTimeoutSeconds * 1000) / 3),
    );
    const timer = window.setInterval(probe, interval);
    // A backgrounded tab stops being a reliable keeper: probe as soon as it is
    // visible again so a retirement that happened while hidden is observed by
    // the session-recovery path instead of on the next send.
    document.addEventListener("visibilitychange", probe);
    return () => {
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", probe);
    };
  }, [sessionId, sessionPush, idleTimeoutSeconds, authChecked, authRequired, authenticated]);

  useEffect(() => {
    saveLanguage(language);
    document.documentElement.lang = language === "zh" ? "zh-CN" : "en";
  }, [language]);

  useEffect(() => {
    let cancelled = false;
    setAuthChecked(false);
    setAccessCheckFailed(false);
    setAuthError("");
    void (async () => {
      try {
        const auth = await api.auth();
        if (cancelled) return;
        setAuthRequired(auth.required);
        setAuthenticated(auth.authenticated || !auth.required);
      } catch (cause) {
        if (cancelled) return;
        setAuthRequired(true);
        setAuthenticated(false);
        setAccessCheckFailed(true);
        setAuthError(errorText(cause));
      } finally {
        if (!cancelled) setAuthChecked(true);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [authRevision]);

  useEffect(() => {
    if (!authChecked || (authRequired && !authenticated)) return;
    let cancelled = false;
    let availableProjects: Project[] = [];
    setSessionSelectionInitialized(false);
    setLoadingSession(true);
    void (async () => {
      try {
        const caps = await api.capabilities();
        if (cancelled) return;
        setCapabilities(caps);
        void loadWebExtensions(caps.webExtensions, {
          getElement: () =>
            document.querySelector<HTMLTextAreaElement>(".composer textarea"),
          // Resolve the active session at call time: `sessionId` captured by
          // this mount-only effect is null until the first session opens and
          // goes stale after switching sessions, which dropped transcripts.
          getDraft: () =>
            draftBySession.current.get(activeSessionRef.current ?? "") ?? "",
          setDraft: (value) => updateDraft(value, activeSessionRef.current),
          isDisabled: () =>
            Boolean(
              document.querySelector(
                "dialog[open], .dialog-card, .composer-queue-editing",
              ),
            ),
          isMobile: () => window.matchMedia("(max-width: 760px)").matches,
          note: (message) =>
            setExtensionNotes((pending) => [...pending, message]),
        });
        const features = workspaceFeatures(caps);
        if (
          features.attached ||
          caps.supportedActions?.includes("projects")
        ) {
          const result = await api.projects();
          if (cancelled) return;
          availableProjects = result.projects;
          setProjects(result.projects);
          setProjectsRoot(result.projectsRoot ?? "");
          const defaultProject =
            result.projects.find(
              (item) => item.id === result.defaultProjectId && !item.archived,
            ) ?? result.projects.find((item) => !item.archived);
          projectRef.current = defaultProject?.id ?? result.defaultProjectId;
          setProjectId(projectRef.current);
        }
        const list = await refreshSessions();
        if (cancelled || !list) return;
        const requested = new URLSearchParams(location.search).get("session");
        const requestedSession = list.find(
          (session) => session.sessionId === requested,
        );
        if (features.liveOnly) {
          const match =
            requested !== null
              ? requestedSession
              : [...list]
                  .filter((entry) => !entry.archived && !entry.deleting)
                  .sort((a, b) => b.updatedAt - a.updatedAt)[0];
          if (match) {
            select(match.sessionId, match.projectId, { readOnly: true });
          } else {
            setMissingDesktopSession(requested);
            setLoadingSession(false);
          }
          return;
        }
        const blockedRequest = sessionSelectionError(requestedSession);
        let activeList = list;
        const sweep = autoArchiveRef.current;
        if (sweep.enabled && !features.attached) {
          // Decide before selecting the restored chat: an explicit `?session=`
          // link and the current in-tab session must survive the sweep.
          const protectedIds = [requested, activeSessionRef.current].filter(
            (id): id is string => Boolean(id),
          );
          const stale = staleSessionIds(list, {
            days: sweep.days,
            now: Date.now(),
            protectedIds,
          });
          if (
            stale.length &&
            caps.supportedActions?.includes("session_bulk_metadata")
          ) {
            try {
              const result = await api.bulkSessionMetadata(
                stale,
                {
                  archived: true,
                },
                // Chunk by the ceiling the service reports; the service
                // rejects whole batches above it.
                bulkMetadataSessionLimit(caps),
              );
              if (cancelled) return;
              if (result.updated.length) {
                const refreshed = await refreshSessions();
                if (cancelled || !refreshed) return;
                activeList = refreshed;
              }
            } catch {
              // A single failure must not abort bootstrap; the next page
              // load retries the whole stale set.
            }
          } else if (stale.length) {
            // Legacy fallback: older services only expose a single-session
            // metadata endpoint. Keep writes serial there.
            const archivedIds = new Set<string>();
            for (const id of stale) {
              if (cancelled) return;
              try {
                await api.sessionMetadata(id, { archived: true });
                archivedIds.add(id);
              } catch {
                // A single failure must not abort bootstrap; the next page
                // load retries that session.
              }
            }
            if (archivedIds.size) {
              const refreshed = await refreshSessions();
              if (cancelled || !refreshed) return;
              activeList = refreshed;
            }
          }
        }
        const reusable = activeList.filter(
          (session) =>
            session.status !== "closed" &&
            !session.archived &&
            !session.deleting &&
            (!session.projectId ||
              availableProjects.some(
                (project) =>
                  project.id === session.projectId && !project.archived,
              )),
        );
        const activeRequestedSession = activeList.find(
          (session) => session.sessionId === requested,
        );
        const empty = reusable.find((session) => !hasUserTurn(session));
        const match =
          (blockedRequest ? undefined : activeRequestedSession) ??
          reusable.find(
            (session) => session.sessionId === activeSessionRef.current,
          ) ??
          reusable
            .filter((session) => hasUserTurn(session))
            .sort((a, b) => b.updatedAt - a.updatedAt)[0];
        const blocked =
          blockedRequest ??
          (!match && !empty
            ? sessionSelectionError(
                activeList.find(
                  (session) => session.archived || session.deleting,
                ),
              )
            : null);
        const selectionChanges =
          match && match.sessionId !== activeSessionRef.current;
        if (match) select(match.sessionId, match.projectId);
        else if (empty) select(empty.sessionId, empty.projectId);
        else if (blocked) {
          select("");
          setLoadingSession(false);
        } else if (features.attached) {
          // Never create a desktop session just because someone opened a URL.
          setLoadingSession(false);
        } else await createSession(projectRef.current || undefined);
        if (blocked) {
          const message = errorText(blocked);
          initialSelectionError.current = selectionChanges ? message : "";
          setError(message);
        }
        // A `?file=…` deep link opens its preview once the session exists; the
        // dialog keeps the URL in sync from there on.
        const linked = readPreviewLink(window.location.search);
        if (linked) setLinkedPreview(linked);
      } catch (cause) {
        if (cancelled) return;
        setStatus("error");
        setError(errorText(cause));
        setAccessCheckFailed(true);
        setAuthenticated(false);
        setAuthRequired(true);
        setCapabilities(null);
      } finally {
        if (!cancelled) setSessionSelectionInitialized(true);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [
    authChecked,
    authRequired,
    authenticated,
    createSession,
    refreshSessions,
  ]);

  // Session selection clears the transcript. Append even fast extension
  // failures after the initial snapshot so the notice stays visible at the tail.
  useEffect(() => {
    if (!sessionSelectionInitialized || loadingSession || !extensionNotes.length)
      return;
    extensionNotes.forEach(note);
    setExtensionNotes([]);
  }, [extensionNotes, loadingSession, sessionSelectionInitialized]);

  const needsInventoryStream = !sessionId || connectionFailed || status === "closed";
  useEffect(() => {
    if (!sessionPush || !sessionSelectionInitialized || !needsInventoryStream) return;
    if (!authChecked || (authRequired && !authenticated)) return;
    const requests = new AbortController();
    const navigation = navigationRevision.current;
    const isCurrent = () => navigation === navigationRevision.current;
    const invalidateProjects = projectInvalidator(requests.signal, isCurrent);
    const invalidate = coalesceRefresh(requests.signal, () =>
      refreshSessions(true, { signal: requests.signal, isCurrent }),
    );
    let accessProbed = false;
    const probeAccess = coalesceRefresh(requests.signal, async () => {
      if (!isCurrent()) return;
      try {
        const access = await api.auth(requests.signal);
        if (
          !requests.signal.aborted &&
          isCurrent() &&
          access.required &&
          !access.authenticated
        )
          clearAccess();
      } catch (error) {
        if (requests.signal.aborted || !isCurrent()) return;
        if (error instanceof ApiError && error.status === 401) clearAccess();
        else throw error;
      }
    });
    const stream = openSessionEventStream({
      push: true,
      useWebSocket: sessionWebSocket,
      signal: requests.signal,
      events: ["sessions_changed"],
      onEvent: (event) => {
        if (isCurrent() && isPushInvalidation(event)) {
          invalidate();
          invalidateProjects(event);
        }
      },
      onOpen: () => {
        accessProbed = false;
      },
      onError: () => {
        if (accessProbed) return;
        accessProbed = true;
        probeAccess();
      },
    });
    return () => {
      requests.abort();
      stream.close();
    };
  }, [
    authChecked,
    authRequired,
    authenticated,
    clearAccess,
    needsInventoryStream,
    projectInvalidator,
    refreshSessions,
    sessionId,
    sessionPush,
    sessionSelectionInitialized,
    sessionWebSocket,
  ]);

  useEffect(() => {
    if (!capabilities) return;
    diagnosticsRevision.current++;
    diagnosticsAbort.current?.abort();
    setSessionHydrated(false);
    const rememberedRuntime = readSessionRuntimePreference(sessionId);
    setRuntimeRestorePending(Boolean(rememberedRuntime));
    dialogRequests.current.clear();
    dialogEventSeq.current = 0;
    activeDialogId.current = "";
    const cachedTranscript = rowsBySession.current.get(sessionId);
    earlierPage.current = null;
    setRows(cachedTranscript?.rows ?? []);
    setRuntime(null);
    setBranchOutput(null);
    setRuntimeSessionId(sessionId);
    setQueueItems([]);
    setQueueEditId(null);
    setPromptEdit(null);
    setModels([]);
    setModelPending(false);
    setLeafId("");
    earlierRequest.current = null;
    autoEarlierCursor.current = null;
    continueEarlier.current = null;
    if (retryEarlierTimer.current !== null) {
      window.clearTimeout(retryEarlierTimer.current);
      retryEarlierTimer.current = null;
    }
    autoEarlierRetries.current.clear();
    setLoadingEarlier(false);
    setMutationPending(false);
    setDialogBusy(false);
    dialogRevision.current++;
    sendingRevision.current++;
    sendingRef.current = false;
    setSending(false);
    setQueueRunning(queueRunSubmission.current.has(sessionId));
    if (sendNowPendingRef.current?.sessionId !== sessionId)
      trackQueuedSend(null);
    setSendNowSent(null);
    setLevels([]);
    setError(initialSelectionError.current);
    initialSelectionError.current = "";
    setFailedConnection(false);
    setConnectionError("");
    setConnectionNoticeDismissed(false);
    patchCompacting(false);
    hostClosedRef.current = false;
    setStatus("connecting");
    setRunActive(false);
    setLoadingSession(Boolean(sessionId));
    setNativeMessageQueries(false);
    setSupportsStreamingPrompt(false);
    setHostCommands(null);
    setExtensionSlashCommands(null);
    setInterrupted(false);
    setFailedRun(false);
    // The progress ring belongs to the session that started the action. A
    // switch increments the navigation revision, so the in-flight action's
    // own finalizer is ignored; clearing here is what stops the spinner.
    setComposerActionPending(null);
    setRecoveryNoticeDismissed(false);
    setDialog(null);
    setDialogAnswer("");
    setFirstId("");
    setHasMore(false);
    lastSeq.current = 0;
    snapshotMessageIds.current.clear();
    currentAssistant.current = null;
    currentUser.current = null;
    streamingAssistant.current = null;
    setAssistantStreamRevision((revision) => revision + 1);
    followingRef.current = true;
    setFollowing(true);
    setDraft(draftBySession.current.get(sessionId) ?? "");
    if (!sessionId) {
      setStatus("ready");
      setLoadingSession(false);
      return;
    }

    const navigation = navigationRevision.current;
    let cancelled = false;
    const requests = new AbortController();
    const previewRequest = new AbortController();
    sessionReadsAbort.current = requests;
    const isCurrent = () =>
      !cancelled &&
      !requests.signal.aborted &&
      navigation === navigationRevision.current &&
      activeSessionRef.current === sessionId &&
      sessionReadsAbort.current === requests;
    let stream: ReturnType<typeof openSessionEventStream> | null = null;
    let refreshingTranscript = false;
    let bufferedEvents: MessageEvent<string>[] = [];
    let previewWindow: TranscriptWindow | undefined;
    let snapshotWindow = cachedTranscript?.window;
    const stopStreamReads = () => {
      bufferedEvents = [];
      setBufferedAssistant(null);
      requests.abort();
    };
    const resyncStream = () => {
      stopStreamReads();
      setConnectionRevision((value) => value + 1);
    };
    const reportConnectionError = (message: string) => {
      if (!isCurrent()) return;
      setStatus("error");
      setLoadingSession(false);
      setFailedConnection(true);
      const identity = JSON.stringify([sessionId, message]);
      if (reportedConnectionErrors.current.has(identity)) return;
      reportedConnectionErrors.current.add(identity);
      // Only a digest is persisted; the text itself stays in memory.
      if (!rememberConnectionError(sessionId, message)) return;
      setConnectionError(message);
    };
    const failConnection = (cause: unknown) => {
      if (!isCurrent()) return;
      liveConnection.current = null;
      if (cause instanceof ApiError && cause.status === 401) {
        cancelled = true;
        requests.abort();
        clearAccess();
        return;
      }
      stream?.close();
      reportConnectionError(
        liveOnly && cause instanceof ApiError && cause.status === 404
          ? t("desktopSessionOffline")
          : errorText(cause),
      );
    };
    const restoreSnapshotStatus = (
      snapshot: Awaited<ReturnType<typeof snapshotOf>>,
      preserveDialogs = false,
    ) => {
      setNativeMessageQueries(
        liveOnly ||
          ["get_message_summaries", "get_message_window"].every((command) =>
            snapshot.supportedCommands?.includes(command),
          ),
      );
      setSupportsStreamingPrompt(snapshot.promptStreamingBehavior === "v1");
      setHostCommands(
        snapshot.supportedCommands ? new Set(snapshot.supportedCommands) : null,
      );
      setMessageStats({
        sessionId,
        stats: latestMessageStats(snapshot.messages),
      });
      if (snapshot.status && !preserveDialogs) {
        const restoringCompacting =
          compactingRef.current && snapshot.status !== "ready";
        setStatus(restoringCompacting ? "compacting" : snapshot.status);
        setRunActive(
          ["running", "awaiting_input"].includes(snapshot.status) ||
            restoringCompacting,
        );
      }
      if (
        !preserveDialogs &&
        (snapshot.status || snapshot.pendingDialog || snapshot.pendingDialogs)
      ) {
        const requests =
          snapshot.pendingDialogs ??
          (snapshot.pendingDialog ? [snapshot.pendingDialog] : []);
        dialogRequests.current = new Map(
          requests.map((request) => [request.requestId, request as UiDialog]),
        );
        showNextDialog();
      }
      if (dialogRequests.current.size) {
        setStatus("awaiting_input");
      }
    };

    const installTranscriptWindow = (
      snapshot: Awaited<ReturnType<typeof snapshotOf>>,
      initial = false,
    ) => {
      const previous = initial && previewWindow ? previewWindow : snapshotWindow;
      const earlier = initial
        ? (previewWindow ? null : (cachedTranscript?.earlier ?? null))
        : earlierPage.current;
      const retained = retainEarlierTranscript(previous, earlier, snapshot);
      const first = retained?.firstId ?? snapshot.firstId ?? "";
      if (earlierRequest.current && earlierRequest.current.beforeId !== first) {
        earlierRequest.current = null;
        continueEarlier.current = null;
        autoEarlierCursor.current = null;
        if (retryEarlierTimer.current !== null) {
          window.clearTimeout(retryEarlierTimer.current);
          retryEarlierTimer.current = null;
        }
        autoEarlierRetries.current.clear();
        setLoadingEarlier(false);
      }
      earlierPage.current = retained;
      snapshotWindow = {
        firstId: snapshot.firstId,
        messages: snapshot.messages,
        hasMore: snapshot.hasMore,
      };
      const cached = rowsBySession.current.get(sessionId);
      rowsBySession.current.set(sessionId, {
        rows: cached?.rows ?? [],
        window: snapshotWindow,
        earlier: retained,
      });
      return prependRows(
        retained?.rows ?? [],
        rowsFromMessages(snapshot.messages),
      );
    };

    const replaySnapshot = (
      snapshot: Awaited<ReturnType<typeof snapshotOf>>,
      pending: MessageEvent<string>[] = [],
    ) => {
      // History can see a committed entry before its final event reaches SSE.
      // Use native entry IDs across replay and the subsequent live stream.
      const committed = new Set<string>();
      for (const message of snapshot.messages) {
        const entryId = (message as { entryId?: unknown } | null)?.entryId;
        if (typeof entryId === "string" && entryId) committed.add(entryId);
      }
      snapshotMessageIds.current = committed;
      for (const entry of eventsAfterSnapshot(
        snapshot.messages,
        withBufferedAssistantEvents(snapshot.events, pending, snapshot.lastSeq),
      ))
        applyEvent(entry.event, entry.seq);
      lastSeq.current = snapshot.lastSeq;
    };

    // Direct prompts are persisted by the native harness without user message
    // events. Refresh at run boundaries so every open page sees that input.
    let connectedEpoch: string | undefined;
    let projectBufferedAssistant = createBufferedAssistantView();
    const refreshTranscript = async () => {
      if (refreshingTranscript || !isCurrent()) return;
      refreshingTranscript = true;
      projectBufferedAssistant = createBufferedAssistantView();
      const dialogSeqBeforeRead = dialogEventSeq.current;
      try {
        const snapshot = await snapshotOf(sessionId, {
          ...FAST_SNAPSHOT_OPTIONS,
          signal: requests.signal,
          liveOnly,
        });
        if (!isCurrent()) return;
        if (
          connectedEpoch &&
          snapshot.eventEpoch &&
          connectedEpoch !== snapshot.eventEpoch
        ) {
          resyncStream();
          return;
        }
        restoreSnapshotStatus(
          snapshot,
          dialogEventSeq.current !== dialogSeqBeforeRead,
        );
        currentAssistant.current = null;
        currentUser.current = null;
        streamingAssistant.current = null;
        setAssistantStreamRevision((revision) => revision + 1);
        const restored = installTranscriptWindow(snapshot);
        setRows((previous) => {
          const merged = retainDelegationProgress(
            restoreRowsWithNotes(restored, previous),
            previous,
          );
          const firstRestored = merged[0]?.id ?? "";
          if (firstRestored)
            setBlockStarts((starts) =>
              starts.includes(firstRestored) ? starts : [firstRestored, ...starts],
            );
          return merged;
        });
        setLeafId(snapshot.leafId ?? "");
        setInterrupted(Boolean(snapshot.pendingResume));
        setFailedRun(
          ["failed", "error", "interrupted", "aborted", "stopped"].includes(
            String(snapshot.latestSettlement?.outcome ?? ""),
          ) || snapshot.latestSettlement?.aborted === true,
        );
        const snapshotError = shortReason(snapshot.latestSettlement?.error);
        if (snapshotError) setError(snapshotError);
        setRecoveryNoticeDismissed(false);
        setFirstId(earlierPage.current?.firstId ?? snapshot.firstId ?? "");
        setHasMore(earlierPage.current?.hasMore ?? Boolean(snapshot.hasMore));
        replaySnapshot(snapshot, bufferedEvents);
      } catch (cause) {
        if (!isCurrent()) return;
        if (cause instanceof ApiError && cause.status === 401) {
          cancelled = true;
          requests.abort();
          clearAccess();
          return;
        }
        setError(errorText(cause));
      } finally {
        refreshingTranscript = false;
        const pending = bufferedEvents;
        bufferedEvents = [];
        if (isCurrent()) {
          setBufferedAssistant(null);
          let anotherBoundary = false;
          for (const raw of pending) {
            if (Number(raw.lastEventId) <= lastSeq.current) continue;
            const type = raw.type;
            handleEvent(raw);
            anotherBoundary ||=
              type === "agent_start" || type === "agent_settled";
          }
          if (anotherBoundary) void refreshTranscript();
        }
      }
    };

    const connect = (eventEpoch?: string) => {
      connectedEpoch = eventEpoch;
      let rearmPending = false;
      let priorStatus = "ready";
      const onOpen = () => {
        if (!isCurrent()) return;
        if (desktopLivePrompt) setDesktopPromptStream(stream);
        // A stream that opens proves the host is healthy again; refill the budget
        // so a later genuine retirement still gets its own recovery attempt.
        rearmBudget.current = 0;
        setStatus((previous) =>
          previous === "reconnecting" ? priorStatus : previous,
        );
      };
      const scope = { signal: requests.signal, isCurrent };
      const invalidateProjects = projectInvalidator(requests.signal, isCurrent);
      const invalidateSessions = coalesceRefresh(requests.signal, () =>
        refreshSessions(true, scope),
      );
      const invalidateQueue = coalesceRefresh(requests.signal, () =>
        refreshPushedQueue(sessionId, requests.signal),
      );
      const onEvent = (event: MessageEvent<string>) => {
        if (!isCurrent()) return;
        const name = event.type;
        // EventSource may carry the preceding native ID on an id-less frame.
        if (name === "sessions_changed" || name === "queue_changed") {
          if (isPushInvalidation(event)) {
            if (name === "sessions_changed") {
              invalidateSessions();
              invalidateProjects(event);
            } else invalidateQueue();
          }
          return;
        }
        if (name === "resync_required") {
          let terminal = false;
          try {
            const hint = JSON.parse(event.data) as { terminal?: boolean } | null;
            terminal = hint?.terminal === true;
          } catch {
            // Older services may omit the recovery details.
          }
          if (terminal) {
            const seq = lastSeq.current;
            applyEvent({ type: "host_closed", seq }, seq);
            stopStreamReads();
          } else {
            resyncStream();
          }
          return;
        }
        if (name === "host_closed") {
          handleEvent(event);
          if (hostClosedRef.current) stopStreamReads();
          return;
        }
        const seq = Number(event.lastEventId);
        if (seq <= lastSeq.current) return;
        if (refreshingTranscript) {
          // A resumed stream can replay frames already buffered during this read.
          if (seq <= Number(bufferedEvents.at(-1)?.lastEventId ?? 0)) return;
          // Dialogs and delegate cards remain interactive during a slow
          // snapshot. Keep frames for ordered replay without advancing the cursor.
          const dialog =
            name === "ui_dialog_request" || name === "ui_dialog_closed";
          if (dialog || name.startsWith("tool_execution_")) {
            try {
              const update = JSON.parse(event.data) as SeqEvent;
              if (update.type === name) {
                if (dialog) applyEvent(update, seq);
                else if (
                  typeof update.toolName === "string" &&
                  isDelegationTool(update.toolName)
                )
                  applyToolExecution(update, seq);
              }
            } catch {
              // Malformed frames are ignored by the normal event reader too.
            }
          }
          bufferedEvents.push(event);
          if (bufferedEvents.length > 512) {
            resyncStream();
            return;
          }
          const view = projectBufferedAssistant(event);
          if (view) setBufferedAssistant({ ...view, binding: streamBinding });
          return;
        }
        handleEvent(event);
        if (name === "agent_start" || name === "agent_settled")
          void refreshTranscript();
      };
      const onError = (terminal: boolean) => {
        if (!isCurrent()) return;
        if (desktopLivePrompt) setDesktopPromptStream(null);
        // `host_closed` is the native host shutting down on purpose, not an idle
        // retirement. Reviving it here would silently undo that decision.
        if (hostClosedRef.current) return;
        setStatus((previous) => {
          if (previous === "closed") return previous;
          if (previous !== "reconnecting") priorStatus = previous;
          return "reconnecting";
        });
        if (liveOnly) {
          if (terminal)
            failConnection(new Error(t("desktopStreamUnavailable")));
          return;
        }
        // EventSource retries 404 forever without ever reopening the host, so a
        // retired session would stay stuck on "reconnecting". Probing first keeps
        // an ordinary reconnect (upload EOF, proxy hiccup) from reopening a host
        // that is still alive.
        if (rearmPending) return;
        rearmPending = true;
        void (async () => {
          try {
            const retired = await hostIsRetired(sessionId, requests.signal);
            if (!isCurrent()) return;
            // A live host only lost this stream. Let EventSource reconnect.
            if (retired !== true) {
              rearmPending = false;
              return;
            }
            if (rearmBudget.current >= MAX_REARMS) {
              failConnection(new Error(t("sessionUnavailable")));
              return;
            }
            rearmBudget.current += 1;
            await api.openSession(sessionId, requests.signal);
            if (isCurrent()) setConnectionRevision((value) => value + 1);
          } catch (cause) {
            failConnection(cause);
          }
        })();
      };
      stream = openSessionEventStream({
        sessionId,
        eventEpoch,
        useWebSocket: sessionWebSocket,
        push: sessionPush,
        getAfter: () => lastSeq.current,
        signal: requests.signal,
        events: [
          ...EVENT_TYPES,
          "resync_required",
          ...(sessionPush ? SESSION_PUSH_EVENTS : []),
        ],
        onEvent,
        onOpen,
        onError,
      });
      source.current = stream;
    };

    // Only remembered offline sessions can supply a saved preview. The list
    // can lag a newly-created session, which already has a live host.
    const knownStatus = sessionListValue.current?.find(
      (session) => session.sessionId === sessionId,
    )?.status;
    if (
      workspace.savedPreview &&
      !cachedTranscript?.rows.length &&
      (knownStatus === "offline" || knownStatus === "closed")
    ) {
      void api
        .sessionPreview(sessionId, previewRequest.signal)
        .then((preview) => {
          if (
            !isCurrent() ||
            previewRequest.signal.aborted ||
            preview?.sessionId !== sessionId ||
            !Array.isArray(preview.messages)
          )
            return;
          const restored = rowsFromMessages(preview.messages);
          if (restored.length) {
            previewWindow = previewTranscriptWindow(preview);
            setPreviewRows({ sessionId, navigation, rows: restored });
          }
        })
        .catch(() => {
          // This read is optional, including on services without the preview route.
        });
    }

    void (async () => {
      // Open is idempotent for a live host. Prioritize the bounded transcript:
      // native reads can share a queue, so even a parallel get_state can delay it.
      if (!liveOnly) {
        try {
          await api.openSession(sessionId, requests.signal);
          if (!isCurrent()) return;
          if (!sessionPush) void refreshSessions();
        } catch (cause) {
          failConnection(cause);
          return;
        }
      }

      const readRuntime = async () => {
        // A settlement refresh that starts while this read is in flight owns a
        // newer `get_state`, so its patch must not be replaced by this one.
        const settlement = lastRuntimeSettlement.current;
        const state = await api.runtimeState(sessionId, requests.signal);
        if (isCurrent()) {
          // A settlement or user action may already have refreshed metadata.
          // This initial read fills missing fields, not newer authoritative data.
          setRuntime((previous) =>
            // A settlement read that started after this one already wrote newer
            // state; replaying this older read would overwrite it.
            lastRuntimeSettlement.current !== settlement
              ? previous
              : mergeRuntimeRead(previous, state),
          );
          if (capabilities?.supportedCommands?.includes("get_compaction_settings")) {
            void api
              .compactionSettings(sessionId)
              .then((settings) => {
                if (isCurrent()) {
                  setCompactionSettings(normalizeCompactionSettings(settings));
                  setCompactionEnabledDraft(null);
                }
              })
              .catch(() => null);
          }
          const activeCompacting = state.activeOperation?.kind === "compact";
          if (activeCompacting || !state.activeOperation) {
            patchCompacting(activeCompacting);
          }
        }
        return state;
      };
      let stateLoaded = false;
      let eventEpoch: string | undefined;
      try {
        const snapshot =
          liveOnly ||
          capabilities.supportedCommands.includes("get_messages")
            ? await snapshotOf(sessionId, {
                ...FAST_SNAPSHOT_OPTIONS,
                signal: requests.signal,
                liveOnly,
              })
            : null;
        if (!isCurrent()) return;

        if (snapshot) {
          previewRequest.abort();
          setPreviewRows(null);
          const restored = installTranscriptWindow(snapshot, true);
          setRows((previous) => restoreRowsWithNotes(restored, previous));
          setLeafId(snapshot.leafId ?? "");
          setInterrupted(Boolean(snapshot.pendingResume));
          setFailedRun(
            ["failed", "error", "interrupted", "aborted", "stopped"].includes(
              String(snapshot.latestSettlement?.outcome ?? ""),
            ) || snapshot.latestSettlement?.aborted === true,
          );
          const snapshotError = shortReason(snapshot.latestSettlement?.error);
          if (snapshotError) setError(snapshotError);
          setRecoveryNoticeDismissed(false);
          setFirstId(earlierPage.current?.firstId ?? snapshot.firstId ?? "");
          setHasMore(earlierPage.current?.hasMore ?? Boolean(snapshot.hasMore));
        }
        // Older snapshots lack lifecycle status. Paint their rows now, but seed
        // status before replay so a later runtime read cannot undo replay events.
        if (liveOnly && !snapshot?.status) {
          setRunActive(false);
          setStatus("ready");
        } else if (!snapshot?.status) {
          const state = await readRuntime();
          if (!isCurrent()) return;
          stateLoaded = true;
          const activeCompacting = state.activeOperation?.kind === "compact";
          setRunActive(Boolean(state.activeOperation));
          setStatus(
            activeCompacting
              ? "compacting"
              : state.activeOperation
                ? "running"
                : "ready",
          );
        }
        if (snapshot) {
          restoreSnapshotStatus(snapshot);
          replaySnapshot(snapshot);
          eventEpoch = snapshot.eventEpoch;
        }
      } catch (cause) {
        failConnection(cause);
        return;
      }
      if (!isCurrent()) return;
      previewRequest.abort();
      setPreviewRows(null);
      if (!hostClosedRef.current) {
        connect(eventEpoch);
        liveConnection.current = {
          sessionId,
          navigation,
          revision: connectionRevision,
          requests,
        };
      }
      setLoadingSession(false);
      if (liveOnly) return;

      // Snapshot + replay own lifecycle status. Metadata never delays first
      // paint/SSE or overwrites a newer running, settled, closed or dialog state.
      if (!stateLoaded) {
        try {
          await readRuntime();
        } catch (cause) {
          if (!isCurrent()) return;
          if (cause instanceof ApiError && cause.status === 401) {
            failConnection(cause);
            return;
          }
          setError(errorText(cause));
        }
      }
      // Restore the last round's model/thinking for a historical session
      // before the composer opens: a reopened native host starts on CLI
      // defaults, and prompts sent before the repair would run on them.
      try {
        if (workspace.restoreRuntime) await restoreSessionRuntime(sessionId, rememberedRuntime);
        // An untouched session is a new session even when it was reused from
        // the list: its project default is the intended runtime.
        const knownEntry = sessionListValue.current?.find(
          (entry) => entry.sessionId === sessionId,
        );
        if (workspace.restoreRuntime && knownEntry && !hasUserTurn(knownEntry)) {
          await applyNewSessionDefaults(
            sessionId,
            readModelPreference(knownEntry.projectId ?? projectRef.current),
          );
        }
      } finally {
        if (isCurrent()) setRuntimeRestorePending(false);
      }
      if (!isCurrent()) return;
      // Warm slash-command catalogs sequentially, only after the primary reads.
      const warmups: Array<() => Promise<void>> = [];
      if (capabilities.supportedCommands.includes("get_available_models")) {
        warmups.push(async () => {
          const data = await api.models(sessionId, requests.signal);
          if (isCurrent()) setModels(data.models ?? []);
        });
      }
      if (
        capabilities.supportedCommands.includes("get_available_thinking_levels")
      ) {
        warmups.push(async () => {
          const data = await api.thinkingLevels(sessionId, requests.signal);
          if (isCurrent()) setLevels(data.levels ?? []);
        });
      }
      // The palette only gains extension rows when the live host answers the
      // catalog; an old host ("unsupported command") or a failed read keeps
      // the browser-side list, like the terminal's frontend fallback.
      if (capabilities.supportedCommands.includes("get_commands")) {
        warmups.push(async () => {
          const rows = await extensionCommands(sessionId, requests.signal);
          if (isCurrent()) setExtensionSlashCommands(rows);
        });
      }
      for (const warm of warmups) {
        if (!isCurrent()) return;
        try {
          await warm();
        } catch (cause) {
          if (!isCurrent()) return;
          if (cause instanceof ApiError && cause.status === 401) {
            failConnection(cause);
            return;
          }
        }
      }
      if (isCurrent()) setSessionHydrated(true);
    })();

    return () => {
      cancelled = true;
      if (retryEarlierTimer.current !== null) {
        window.clearTimeout(retryEarlierTimer.current);
        retryEarlierTimer.current = null;
      }
      requests.abort();
      previewRequest.abort();
      if (liveConnection.current?.requests === requests)
        liveConnection.current = null;
      if (sessionReadsAbort.current === requests)
        sessionReadsAbort.current = null;
      diagnosticsAbort.current?.abort();
      stream?.close();
      if (source.current === stream) source.current = null;
    };
  }, [
    applyEvent,
    applyToolExecution,
    capabilities,
    clearAccess,
    liveOnly,
    desktopLivePrompt,
    handleEvent,
    workspace.restoreRuntime,
    workspace.savedPreview,
    projectInvalidator,
    patchCompacting,
    sessionId,
    connectionRevision,
    showNextDialog,
    refreshSessions,
    sessionPush,
    sessionWebSocket,
  ]);

  useEffect(() => {
    if (rowsSessionRef.current !== sessionId) {
      rowsSessionRef.current = sessionId;
      return;
    }
    if (!sessionId) return;
    const cached = rowsBySession.current.get(sessionId);
    rowsBySession.current.set(sessionId, { ...cached, rows: liveRows });
    if (rowsBySession.current.size > 24) {
      const oldest = rowsBySession.current.keys().next().value;
      if (oldest && oldest !== sessionId) rowsBySession.current.delete(oldest);
    }
  }, [liveRows, sessionId]);

  /** Server truth for the waiting queue; the host owns delivery. */
  const refreshQueue = useCallback(
    async (id: string, signal?: AbortSignal) => {
      if (signal?.aborted || !supported.has("get_queue")) return;
      if (activeSessionRef.current !== id) return;
      queueAbort.current?.abort();
      const navigation = navigationRevision.current;
      const controller = new AbortController();
      queueAbort.current = controller;
      const abort = () => controller.abort();
      signal?.addEventListener("abort", abort, { once: true });
      const isCurrent = () =>
        !controller.signal.aborted &&
        activeSessionRef.current === id &&
        navigation === navigationRevision.current;
      try {
        const tracked = sendNowPendingRef.current;
        const readDelivery =
          tracked?.sessionId === id && tracked.steeringId !== undefined;
        const value = await api.queue(
          id,
          showQueueHistory || readDelivery,
          controller.signal,
        );
        if (!isCurrent()) return;
        const items = value.items ?? [];
        // Keep deferred transcript writes and Goal-owned turns out of the
        // composer queue and its history.
        const userItems = items.filter(
          (item) =>
            item.queue !== "context" &&
            !(item.queue === "steer" && isGoalDispatchPrompt(item.text)),
        );
        const displayed =
          readDelivery && !showQueueHistory
            ? userItems.filter(isEditableQueueItem)
            : userItems;
        setQueueItems((previous) =>
          displayed.length === 0 && queueSubmission.current.has(id)
            ? previous.filter(isEditableQueueItem)
            : displayed,
        );
        // The transcript confirms delivery. Queue history can report cancellation
        // without waiting for a transcript row that will never arrive.
        if (readDelivery && sendNowPendingRef.current === tracked) {
          const delivery = items.find(
            (item) => item.entryId === tracked.steeringId,
          );
          if (delivery?.status === "cancelled") {
            trackQueuedSend(null);
            setError(translate(language, "queueSendCancelled"));
          }
        }
      } catch (cause) {
        // A revoked session must log out exactly like any other current read.
        if (isCurrent() && cause instanceof ApiError && cause.status === 401) {
          controller.abort();
          clearAccess();
          return;
        }
        if (signal && isCurrent() && isRetryablePushRead(cause)) throw cause;
        // Keep the last known list until a refresh succeeds.
      } finally {
        signal?.removeEventListener("abort", abort);
        if (queueAbort.current === controller) queueAbort.current = null;
      }
    },
    [clearAccess, language, showQueueHistory, supported, trackQueuedSend],
  );

  const refreshPushedQueue = useEffectEvent((id: string, signal: AbortSignal) =>
    refreshQueue(id, signal),
  );

  const refreshDiagnostics = useCallback(
    async (id: string, includeQueue = true) => {
      if (activeSessionRef.current !== id) return;
      diagnosticsAbort.current?.abort();
      const controller = new AbortController();
      diagnosticsAbort.current = controller;
      const revision = ++diagnosticsRevision.current;
      const current = () =>
        !controller.signal.aborted &&
        activeSessionRef.current === id &&
        diagnosticsRevision.current === revision;
      const jobs: Array<() => Promise<void>> = [];
      if (includeQueue && supported.has("get_queue")) {
        jobs.push(async () => {
          if (!current()) return;
          await refreshQueue(id);
        });
      }
      if (supported.has("get_stats")) {
        jobs.push(async () => {
          const rawStats = await api.stats(id, controller.signal);
          if (!current()) return;
          const stats = emptyStats.current
            ? {
                messageCount: 0,
                cachedTokens: 0,
                uncachedTokens: 0,
                totalTokens: 0,
                inputTokens: 0,
                outputTokens: 0,
                cacheWrite: 0,
                cacheHitRatio: null,
                costTotal: 0,
              }
            : normalizeRuntimeStats(rawStats);
          if (stats)
            setRuntime((previous) =>
              previous ? { ...previous, stats } : { stats },
            );
        });
      }
      if (readBranchOutput) {
        jobs.push(async () => {
          const { output } = await api
            .branchOverview(id, controller.signal)
            .catch((cause) => {
              if (current()) setBranchOutput(null);
              throw cause;
            });
          if (current()) {
            setBranchOutput(
              typeof output === "number" &&
                Number.isSafeInteger(output) &&
                output >= 0
                ? output
                : null,
            );
          }
        });
      }
      // `openOperations` only feeds the live work clock, so the history read
      // runs only while a run is in flight. An idle session never gains an
      // extra diagnostics read just because the session work readout is
      // visible, and the idle sequence stays queue, stats, auth.
      if (sessionWorkEnabled && runActive && supported.has("get_history")) {
        jobs.push(async () => {
          const value = await api.history(id, {}, controller.signal);
          if (!current()) return;
          if (runActive) {
            const timestamp = value.openOperations?.find((record) => {
              const intent = record.intent as
                | { kind?: unknown }
                | null
                | undefined;
              return record.lane === "main" && intent?.kind === "run";
            })?.timestamp;
            if (
              typeof timestamp === "number" &&
              Number.isSafeInteger(timestamp) &&
              timestamp > 0
            )
              setNativeRunStart({ binding: runClockBinding, timestamp });
          }
        });
      }
      if (actions.has("provider_auth") && supported.has("get_auth_status")) {
        jobs.push(async () => {
          await api.authStatus(id, controller.signal);
        });
      }
      try {
        // Do not queue every native read at once: navigation can abort this
        // browser read and, importantly, prevent the remaining jobs being sent.
        for (const job of jobs) {
          if (!current()) break;
          await job().catch((cause) => {
            if (
              current() &&
              cause instanceof ApiError &&
              cause.status === 401
            ) {
              controller.abort();
              clearAccess();
            }
          });
        }
      } finally {
        if (diagnosticsAbort.current === controller)
          diagnosticsAbort.current = null;
      }
    },
    [
      supported,
      actions,
      clearAccess,
      refreshQueue,
      readBranchOutput,
      runActive,
      runClockBinding,
      sessionWorkEnabled,
    ],
  );

  // Older servers only expose the current queue as a read. Modern streams
  // invalidate it after native acceptance and delivery.
  useEffect(() => {
    if (
      liveOnly || sessionPush || !sessionId ||
      (!runActive && !pendingSend) || !sessionHydrated
    ) return;
    if (!supported.has("get_queue")) return;
    return startVisibleInterval(1500, () => {
      if (!queueAbort.current) void refreshQueue(sessionId);
    });
  }, [
    liveOnly,
    sessionPush,
    sessionId,
    runActive,
    pendingSend,
    sessionHydrated,
    supported,
    refreshQueue,
  ]);

  useEffect(() => {
    if (!workspace.diagnostics || !sessionId || loadingSession || !sessionHydrated) return;
    const timer = window.setTimeout(() => {
      void refreshDiagnostics(sessionId, !sessionPush);
    }, 450);
    return () => {
      window.clearTimeout(timer);
      diagnosticsAbort.current?.abort();
    };
  }, [
    workspace.diagnostics,
    refreshDiagnostics,
    sessionId,
    sessionPush,
    settleTick,
    loadingSession,
    sessionHydrated,
  ]);

  async function refreshSessionDiagnostics() {
    if (sessionId) await refreshDiagnostics(sessionId);
  }

  useEffect(() => {
    // A remembered settlement tick is not a new settlement on session switch.
    if (liveOnly || lastRuntimeSettlement.current === settleTick) return;
    lastRuntimeSettlement.current = settleTick;
    if (!sessionPush) void refreshSessions();
    if (!sessionId) return;
    const controller = new AbortController();
    const clearStaleStats = compactSettlement.current;
    compactSettlement.current = false;
    void api
      .runtimeState(sessionId, controller.signal)
      .then((state) => {
        if (
          !controller.signal.aborted &&
          activeSessionRef.current === sessionId
        ) {
          setRuntime(
            clearStaleStats
              ? {
                  ...state,
                  stats: {
                    messageCount: 0,
                    cachedTokens: 0,
                    uncachedTokens: 0,
                    totalTokens: 0,
                    inputTokens: 0,
                    outputTokens: 0,
                    cacheWrite: 0,
                    cacheHitRatio: null,
                    costTotal: 0,
                  },
                }
              : state,
          );
        }
        if (clearStaleStats) setMessageStats({ sessionId, stats: null });
      })
      .catch(() => {});
    return () => controller.abort();
  }, [liveOnly, refreshSessions, sessionId, sessionPush, settleTick]);

  function note(text: string) {
    noteSeq.current += 1;
    const id = `cmd-${noteSeq.current}`;
    setRows((previous) => [...previous, { kind: "note", id, text }]);
  }

  async function selectModel(entry: ModelDescriptor) {
    if (!sessionId || modelPending) return;
    const targetSession = sessionId;
    const navigation = navigationRevision.current;
    const current = () =>
      navigation === navigationRevision.current &&
      targetSession === activeSessionRef.current;
    const remember = onModelSelected(entry);
    setModelPending(true);
    setError("");
    try {
      await commandData(targetSession, "set_model", {
        modelId: entry.id,
        provider: entry.provider,
      });
      if (!remember()) return;
      const state = await api.runtimeState(targetSession);
      if (!current()) return;
      setRuntime(state);
      note(
        language === "zh"
          ? `模型 → ${entry.name} (${entry.provider})`
          : `Model → ${entry.name} (${entry.provider})`,
      );
    } catch (cause) {
      if (current()) setError(errorText(cause));
    } finally {
      if (current()) setModelPending(false);
    }
  }

  async function selectThinkingLevel(level: string) {
    if (!sessionId || thinkingPending) return;
    const targetSession = sessionId;
    const project = projectRef.current;
    const navigation = navigationRevision.current;
    const current = () =>
      navigation === navigationRevision.current &&
      targetSession === activeSessionRef.current;
    setThinkingPending(true);
    setError("");
    try {
      await commandData(targetSession, "set_thinking_level", { level });
      recordThinkingSelected(project, targetSession, level, navigation);
      const state = await api.runtimeState(targetSession);
      if (!current()) return;
      setRuntime(state);
      note(
        language === "zh"
          ? `思考深度 → ${valueLabel(language, level)}`
          : `Thinking level → ${level}`,
      );
    } catch (cause) {
      if (current()) setError(errorText(cause));
    } finally {
      if (current()) setThinkingPending(false);
    }
  }

  /**
   * Slash commands are a browser-side affordance over the same RPC commands the
   * Runtime panel uses; nothing here reaches the model as a prompt. Callers
   * route only known commands here (`submit` checks the first word against
   * `slashCommands` first) so an unknown slash-prefixed message falls through
   * to the normal prompt path instead of an "Unknown command" error.
   *
   * Extension-registered names (from the native `get_commands` catalog) are
   * not browser routes: their text goes to the host's `execute_command`, the
   * same server-side execution the terminal uses, and the reply text is
   * rendered as a local note.
   */
  async function runSlash(raw: string) {
    if (!sessionId) return;
    const targetSession = sessionId;
    const navigation = navigationRevision.current;
    const cursor = lastSeq.current;
    const priorStatus = status;
    const priorActive = runActive;
    const [name = "", ...rest] = raw.trim().split(/\s+/);
    const arg = rest.join(" ").trim();
    // The merged `slashCommands` list carries extension rows too, so the
    // extension catalog decides the route first; a browser-owned name can
    // never collide with it (the merge filters those out).
    const extensionCommand = (extensionSlashCommands ?? []).some(
      (command) => command.name === name,
    );
    const browserCommand =
      !extensionCommand &&
      slashCommands.some((command) => command.name === name);
    if (!browserCommand && !extensionCommand) return;
    if (!canWriteSession() && !LOCAL_SLASH_COMMANDS.has(name)) return;
    updateDraft("");
    setError("");
    try {
      if (name === "/help") {
        note(
          slashCommands
            .filter((command) => command.enabled)
            .map((command) => `${command.usage} — ${command.hint}`)
            .join("\n"),
        );
        return;
      }
      if (name === "/new") {
        await createSession();
        return;
      }
      if (name === "/compact") {
        if (!supported.has("compact")) {
          note("compact is not advertised by this host.");
          return;
        }
        compactRequested.current = true;
        patchCompacting(true);
        setStatus("compacting");
        setRunActive(true);
        await commandData(
          sessionId,
          "compact",
          arg ? { customInstructions: arg } : {},
        );
        return;
      }
      if (name === "/continue") {
        await resumePending();
        return;
      }
      if (name === "/abort") {
        if (!canStopRun) {
          note("/abort is not advertised by this host.");
          return;
        }
        if (!busy) {
          note("Nothing is running.");
          return;
        }
        await abort();
        return;
      }
      if (name === "/tools") {
        setPanel("settings");
        note(
          `${runtime?.activeTools?.length ?? 0} active tools — toggle them in Runtime.`,
        );
        return;
      }
      if (name === "/model") {
        if (!supported.has("set_model")) {
          note("set_model is not advertised by this host.");
          return;
        }
        const available = models.length
          ? models
          : ((await api.models(sessionId)).models ?? []);
        if (navigation !== navigationRevision.current) return;
        setModels(available);
        const target = matchModel(available, arg);
        if (!target) {
          setPanel("settings");
          note(
            arg
              ? language === "zh"
                ? `无法唯一确定模型“${arg}”，请使用 服务商/模型ID 或在运行时设置中选择。`
                : `No unique model matches "${arg}". Use provider/model-id or select it in Runtime.`
              : `Runtime lists ${available.length} models.`,
          );
          return;
        }
        const remember = onModelSelected(target);
        await commandData(targetSession, "set_model", {
          modelId: target.id,
          provider: target.provider,
        });
        if (!remember()) return;
        const state = await api.runtimeState(targetSession);
        if (navigation !== navigationRevision.current) return;
        setRuntime(state);
        note(`Model → ${target.name} (${target.provider})`);
        return;
      }
      if (name === "/thinking") {
        if (!supported.has("set_thinking_level")) {
          note("set_thinking_level is not advertised by this host.");
          return;
        }
        const level = levels.find(
          (entry) => entry.toLowerCase() === arg.toLowerCase(),
        );
        if (!level) {
          setPanel("settings");
          note(
            arg
              ? `No thinking level "${arg}". Available: ${levels.join(", ")}.`
              : `Available levels: ${levels.join(", ")}.`,
          );
          return;
        }
        await commandData(targetSession, "set_thinking_level", { level });
        recordThinkingSelected(
          projectRef.current,
          targetSession,
          level,
          navigation,
        );
        const state = await api.runtimeState(targetSession);
        if (navigation !== navigationRevision.current) return;
        setRuntime(state);
        note(`Thinking level → ${level}`);
        return;
      }
      if (extensionCommand && !browserCommand) {
        // Server-side execution is the contract for extension commands; a
        // prompt fallback would leak the command line into the transcript as
        // a user message and let the model paraphrase it.
        const data = await commandData<Record<string, unknown>>(
          targetSession,
          "execute_command",
          { command: name, args: arg },
        );
        if (navigation !== navigationRevision.current) return;
        const text =
          typeof data.text === "string" && data.text.trim()
            ? data.text
            : data && Object.keys(data).length
              ? JSON.stringify(data, null, 2)
              : "";
        if (text) note(text);
        return;
      }
      note(`Unknown command ${name}. Try /help.`);
    } catch (cause) {
      if (!draftBySession.current.get(targetSession))
        updateDraft(raw, targetSession);
      if (navigation !== navigationRevision.current) return;
      if (name === "/compact" && cursor === lastSeq.current) {
        compactRequested.current = false;
        patchCompacting(false);
        setStatus((current) =>
          current === "reconnecting" ? current : priorStatus,
        );
        setRunActive(priorActive);
      }
      const text = errorText(cause);
      setError(text);
      note(`${name} failed: ${text}`);
    }
  }

  // Some clipboard providers expose a pasted path as a File whose name is the
  // path itself. `file://` URLs and paths whose first segment is `file` are
  // references, not uploadable documents: the upload endpoint always rejects
  // them. Real file names such as `file.txt` are unaffected.
  function isPathLikePastedFile(file: File): boolean {
    const name = file.name.trim();
    if (/^file:\/\//i.test(name)) return true;
    return /^file(?:[\\/]|$)/i.test(name);
  }

  /**
   * Whether this drag carries files rather than text or a selected row.
   *
   * `dragover` only exposes types, and an empty list appears while the pointer
   * is over some browsers' drop targets, so only an explicit "Files" entry
   * opens the drop zone. Text drags keep the textarea's native behaviour.
   */
  function dragHasFiles(event: ReactDragEvent): boolean {
    const types = event.dataTransfer?.types;
    if (!types) return false;
    return Array.from(types).includes("Files");
  }

  function onComposerDragEnter(event: ReactDragEvent) {
    if (!dragHasFiles(event) || visiblePreview) return;
    event.preventDefault();
    dropDepth.current++;
    setDropping(true);
  }

  function onComposerDragOver(event: ReactDragEvent) {
    if (!dragHasFiles(event) || visiblePreview) return;
    // Preventing the default is what makes this element a valid drop target.
    event.preventDefault();
    if (event.dataTransfer) event.dataTransfer.dropEffect = "copy";
  }

  function onComposerDragLeave(event: ReactDragEvent) {
    // A real `dragleave` often reports no types at all, so it cannot be gated
    // on `dragHasFiles`: only `dragenter` decides whether a drag is ours, and
    // this only unwinds the depth that enter/leave pairs maintain.
    if (dropDepth.current === 0) return;
    event.preventDefault();
    dropDepth.current = Math.max(0, dropDepth.current - 1);
    if (dropDepth.current === 0) setDropping(false);
  }

  function onComposerDrop(event: ReactDragEvent) {
    if (!dragHasFiles(event)) return;
    event.preventDefault();
    dropDepth.current = 0;
    setDropping(false);
    if (visiblePreview) return;
    const files = Array.from(event.dataTransfer?.files ?? []);
    if (files.length) void uploadFiles(files);
  }

  async function uploadFiles(files: FileList | File[] | null) {
    const batch = Array.from(files ?? []);
    const scope = uploadScope.current;
    if (
      !batch.length ||
      visiblePreview ||
      !projectId ||
      !sessionId ||
      !scope ||
      scope.sessionId !== sessionId ||
      scope.projectId !== projectId
    )
      return;
    scope.pending++;
    setUploading(true);
    setError("");
    const current = () =>
      uploadScope.current === scope && !scope.controller.signal.aborted;
    // Snapshot clipboard/input files immediately, then serialize batches so a
    // second paste neither disappears nor clears another batch's busy state.
    uploadQueue.current = uploadQueue.current.then(async () => {
      try {
        if (!current()) return;
        for (const file of batch) {
          // Wait for each file’s first measurable progress event.
          if (current()) setUploadProgress(null);
          const result = await api.upload(
            projectId,
            file,
            scope.controller.signal,
            (sent, total) => {
              if (current()) setUploadProgress(total > 0 ? sent / total : null);
            },
          );
          if (!current()) return;
          setUploadProgress(null);
          const previewUrl =
            isImageAttachment(file.name, file.type) ||
            isImageAttachment(result.name)
              ? URL.createObjectURL(file)
              : undefined;
          if (previewUrl) attachmentPreviews.current.add(previewUrl);
          // Keep successful files even if a later file in the batch fails.
          setAttachments((previous) => [
            ...previous,
            { ...result, previewUrl },
          ]);
        }
      } catch (cause) {
        if (current()) setError(`${t("uploadFailed")}: ${errorText(cause)}`);
      } finally {
        if (current()) {
          setUploadProgress(null);
          scope.pending--;
          setUploading(scope.pending > 0);
        }
      }
    });
    await uploadQueue.current;
  }

  function removeAttachment(path: string) {
    setAttachments((current) => {
      const removed = current.find((file) => file.path === path);
      if (removed?.previewUrl) {
        URL.revokeObjectURL(removed.previewUrl);
        attachmentPreviews.current.delete(removed.previewUrl);
      }
      return current.filter((file) => file.path !== path);
    });
  }

  async function submitDesktopPrompt(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (
      !desktopComposerReady ||
      desktopSendingRef.current ||
      !desktopPromptStream?.isOpen() ||
      sessionId !== activeSessionRef.current ||
      !draft.trim()
    )
      return;
    if (new TextEncoder().encode(draft).byteLength > 16 * 1024) {
      setError(t("desktopPromptTooLong"));
      return;
    }
    const target = sessionId;
    const navigation = navigationRevision.current;
    const message = draft;
    desktopSendingRef.current = true;
    setDesktopSending(true);
    setError("");
    try {
      const result = await api.desktopPrompt(target, message);
      if (result?.success !== true)
        throw new Error(result?.error || t("desktopPromptFailed"));
      if (draftBySession.current.get(target) === message)
        updateDraft("", target);
    } catch (cause) {
      if (navigation === navigationRevision.current) {
        setError(
          cause instanceof ApiError && cause.status >= 400 && cause.status < 500
            ? errorText(cause)
            : t("desktopPromptFailed"),
        );
      }
    } finally {
      desktopSendingRef.current = false;
      setDesktopSending(false);
    }
  }

  async function submit(event?: FormEvent, forceContinue = false) {
    event?.preventDefault();
    if (
      stopRequest.current === navigationRevision.current ||
      uploadScope.current?.pending
    )
      return;
    const continuing = forceContinue || composerContinue;
    const message = continuing ? t("continueTaskPrompt") : draft.trim();
    if (
      (!message && attachments.length === 0) ||
      !sessionId ||
      sendingRef.current
    )
      return;
    // A prompt being re-edited is always a prompt: its text must not be routed
    // to the browser-side slash handler, which would skip the rewind.
    const editingPromptNow =
      promptEdit && promptEdit.sessionId === sessionId ? promptEdit : null;
    // Slash commands stay interactive while the session is still hydrating
    // (their feedback must be visible during a held snapshot); real prompts
    // wait for hydration so the restored model/thinking precedes them.
    if (
      !editingPromptNow &&
      message.startsWith("/") &&
      attachments.length === 0
    ) {
      // Route only known commands to the browser-side slash handler; an
      // unknown first word (for example a "/path/to/file" question) is not a
      // command and is sent as a normal prompt, like the terminal UI does.
      // Extension-registered names count as known: they are routed to the
      // host's `execute_command` inside `runSlash` instead of a prompt.
      const firstToken = message.split(/\s+/, 1)[0] ?? "";
      if (
        slashCommands.some((command) => command.name === firstToken) ||
        (extensionSlashCommands ?? []).some(
          (command) => command.name === firstToken,
        )
      ) {
        void runSlash(message);
        return;
      }
    }
    // A ready-looking button can still meet a hydrating or unwritable
    // session; name the reason instead of swallowing the click until a
    // refresh makes it feel revived. A read-only composer already carries
    // its own refusal notice, so it stays quiet.
    if (!canWriteSession() || (!forceContinue && !sessionHydrated)) {
      if (message && !visiblePreview) setError(t("composerNotReady"));
      return;
    }
    if (composerContinue && interrupted && supported.has("resume_pending")) {
      await resumePending();
      return;
    }
    if (!supported.has("prompt")) return;
    const attachedText = attachments.length
      ? `\n\n${t("attachedFiles")}:\n${attachments.map((file) => `- ${file.path}`).join("\n")}`
      : "";
    const submissionMessage = `${message}${attachedText}`.trim();
    const targetSession = sessionId;
    const navigation = navigationRevision.current;
    const cursor = lastSeq.current;
    const priorFailed = failedRun;
    const priorInterrupted = interrupted;
    const submission = ++sendingRevision.current;
    const wasBusy = busy;
    const editingQueueId = queueEditId;
    const useStreamingPrompt = supportsStreamingPrompt && !editingQueueId;
    // Editing a prompt rewrites the branch, so the run has to be idle: queuing
    // the edit would append a second copy instead of replacing the turn.
    const pendingEdit =
      promptEdit && promptEdit.sessionId === targetSession ? promptEdit : null;
    if (pendingEdit && (wasBusy || Boolean(editingQueueId))) {
      setError(t("editPromptBusy"));
      return;
    }
    const shouldQueue =
      Boolean(editingQueueId) || (!useStreamingPrompt && wasBusy);
    const optimisticRun = !useStreamingPrompt && !shouldQueue && !pendingEdit;
    // Set once the host accepted the rewind: a later failure must still reload
    // the transcript, because the branch is no longer the one on screen.
    let rewound = false;
    const clearAttachments = () => {
      attachments.forEach((file) => {
        if (file.previewUrl) {
          URL.revokeObjectURL(file.previewUrl);
          attachmentPreviews.current.delete(file.previewUrl);
        }
      });
      // An acknowledgement must not clear files pasted after this submission,
      // including attachments belonging to a newly selected session.
      setAttachments((current) =>
        current.filter((file) => !attachments.includes(file)),
      );
    };
    sendingRef.current = true;
    setSending(true);
    setActionPending(continuing ? "continue" : "send");
    updateDraft("");
    setError("");
    setInterrupted(false);
    setFailedRun(false);
    const key = `local-${++localMessageSeq.current}`;
    // An edited prompt is added after its rewind: the optimistic row must land
    // on the rewritten branch, not above the answer it replaces.
    const addOptimistic = () =>
      setRows((previous) => [
        ...previous,
        { kind: "text", id: key, role: "user", text: submissionMessage },
      ]);
    // The host can still queue this prompt if another run wins admission.
    if (optimisticRun || (useStreamingPrompt && !wasBusy && !pendingEdit))
      addOptimistic();
    if (!shouldQueue) {
      setStatus("running");
      setRunActive(true);
    }
    try {
      if (pendingEdit) {
        await rewindForEdit(targetSession, pendingEdit.rewindTo);
        if (navigation !== navigationRevision.current) return;
        rewound = true;
        // The host dropped the edited prompt and everything it produced; drop
        // the same tail locally so the new turn does not render on top of the
        // old answer. The next run-boundary snapshot reconciles the rest.
        setRows((previous) => trimToEntry(previous, pendingEdit.entryId));
        // A pinned reading window belongs to the branch that was just left.
        historical.close();
        followingRef.current = true;
        setFollowing(true);
        setPromptEdit(null);
        addOptimistic();
      }
      if (useStreamingPrompt) {
        const receipt = await commandData<{
          disposition: "started" | "queued";
        }>(targetSession, "prompt", {
          message: submissionMessage,
          streamingBehavior: "followUp",
        });
        if (
          navigation === navigationRevision.current &&
          receipt.disposition === "queued"
        ) {
          setRows((previous) => previous.filter((row) => row.id !== key));
          // A follow-up can be consumed before its HTTP receipt arrives.
          // Read the live queue to avoid resurrecting an already consumed item.
          void refreshDiagnostics(targetSession);
        }
        clearAttachments();
      } else if (shouldQueue) {
        if (!supported.has("queue_message")) throw new Error(t("runBusy"));
        if (editingQueueId) {
          await api.cancelQueued(targetSession, editingQueueId);
          if (!canWriteSession()) return;
        }
        const queued = await api.queueMessage(
          targetSession,
          submissionMessage,
          "followUp",
        );
        if (navigation === navigationRevision.current) {
          setQueueItems((previous) => [
            ...previous.filter((item) => item.entryId !== editingQueueId),
            {
              entryId: queued.entryId,
              queue: queued.queue || "followUp",
              text: submissionMessage,
              status: "queued",
            },
          ]);
          setQueueEditId(null);
          void refreshDiagnostics(targetSession);
        }
        clearAttachments();
      } else {
        await commandData(targetSession, "prompt", {
          message: submissionMessage,
        });
        clearAttachments();
      }
    } catch (cause) {
      if (!continuing && !draftBySession.current.get(targetSession))
        updateDraft(message, targetSession);
      if (navigation === navigationRevision.current) {
        // The rewind succeeded but the prompt did not: the host branch already
        // changed, so reconcile the transcript with it instead of leaving the
        // locally trimmed rows as the only record of the rewrite.
        if (rewound) setConnectionRevision((value) => value + 1);
        if (
          cursor === lastSeq.current &&
          (useStreamingPrompt || optimisticRun)
        ) {
          setInterrupted(priorInterrupted);
          setFailedRun(priorFailed);
        }
        if (optimisticRun && (!continuing || cursor === lastSeq.current)) {
          setStatus((current) =>
            current === "reconnecting" ? current : "ready",
          );
          setRunActive(false);
        }
        setRows((previous) => previous.filter((row) => row.id !== key));
        setError(errorText(cause));
      }
    } finally {
      if (submission === sendingRevision.current) {
        sendingRef.current = false;
        setSending(false);
        setActionPending(null, navigation);
      }
    }
  }

  async function resumePending() {
    if (
      !canWriteSession() ||
      !supported.has("resume_pending") ||
      busy ||
      stopRequest.current === navigationRevision.current ||
      sendingRef.current
    )
      return;
    const submission = ++sendingRevision.current;
    const navigation = navigationRevision.current;
    sendingRef.current = true;
    setSending(true);
    setActionPending("continue", navigation);
    const cursor = lastSeq.current;
    const priorStatus = status;
    const priorActive = runActive;
    const priorInterrupted = interrupted;
    const priorFailed = failedRun;
    setInterrupted(false);
    setFailedRun(false);
    setError("");
    setStatus("running");
    setRunActive(true);
    try {
      const data = await commandData<{ resumed?: boolean }>(
        sessionId,
        "resume_pending",
      );
      if (navigation !== navigationRevision.current) return;
      if (data.resumed === false) {
        if (cursor === lastSeq.current) {
          setStatus((current) =>
            current === "reconnecting" ? current : priorStatus,
          );
          setRunActive(priorActive);
          setFailedRun(priorFailed);
        }
        note("Nothing left to resume on this branch.");
      }
    } catch (cause) {
      if (navigation !== navigationRevision.current) return;
      if (cursor === lastSeq.current) {
        setStatus((current) =>
          current === "reconnecting" ? current : priorStatus,
        );
        setRunActive(priorActive);
        setInterrupted(priorInterrupted);
        setFailedRun(priorFailed);
      }
      setError(errorText(cause));
    } finally {
      if (submission === sendingRevision.current) {
        sendingRef.current = false;
        setSending(false);
        setActionPending(null, navigation);
      }
    }
  }

  async function continueCurrent(forcePrompt = false) {
    if (interrupted && supported.has("resume_pending")) {
      await resumePending();
      return;
    }
    if ((failedRun || forcePrompt) && supported.has("prompt"))
      await submit(undefined, forcePrompt);
  }

  function continueFromNotification(
    notification: SessionCompletionNotification,
  ) {
    setSessionNotifications((previous) =>
      previous.filter((item) => item.id !== notification.id),
    );
    if (notification.sessionId === activeSessionRef.current) {
      if (!canWriteSession() || !sessionHydrated || busy) {
        pendingNotificationContinue.current = notification.sessionId;
        return;
      }
      void continueCurrent(true);
      return;
    }
    select(notification.sessionId);
    pendingNotificationContinue.current = notification.sessionId;
  }

  useEffect(() => {
    if (
      !pendingNotificationContinue.current ||
      pendingNotificationContinue.current !== sessionId ||
      !liveReady ||
      !sessionHydrated
    )
      return;
    pendingNotificationContinue.current = null;
    void continueCurrent(true);
  }, [sessionHydrated, sessionId, liveReady, interrupted, failedRun]);

  /** Page backwards through the branch, prepending entries older than the
   * current first row. The bridge forwards `get_messages` unchanged, so this is
   * the same native projection the first snapshot used. */
  const loadEarlier = useCallback(
    async (
      automatic = false,
      source: "transcript" | "timeline" = "transcript",
      requestedBeforeId?: string,
      keepFollowing = false,
    ) => {
      const effectiveFirstId = requestedBeforeId ?? firstId;
      const navigation = navigationRevision.current;
      const cursor = `${navigation}:${sessionId}:${effectiveFirstId}`;
      if (
        !sessionId ||
        !effectiveFirstId ||
        !hasMore ||
        historical.active ||
        loadingSession ||
        mutationPending ||
        earlierRequest.current ||
        (!liveOnly && !supported.has("get_messages"))
      )
        return;
      const controller = new AbortController();
      const request = { navigation, beforeId: effectiveFirstId, controller };
      earlierRequest.current = request;
      continueEarlier.current = null;
      if (retryEarlierTimer.current !== null) {
        window.clearTimeout(retryEarlierTimer.current);
        retryEarlierTimer.current = null;
      }
      // A no-progress cursor is still suppressed until the reader leaves the top.
      autoEarlierCursor.current = cursor;
      if (automatic)
        // An explicit upward paging gesture takes over history reads; cold-start
        // viewport filling must not race anchor restoration and chain pages.
        viewportFill.current = { navigation, pages: 3 };
      failedEarlierCursor.current = null;
      setLoadingEarlier(true);
      // Abort stalled reads so the progress ring never spins forever on a hung host.
      let timedOut = false;
      const timeout = window.setTimeout(() => {
        timedOut = true;
        controller.abort();
      }, 20_000);
      try {
        const query = {
          beforeId: historical.nextBeforeId || effectiveFirstId,
          limit: 48,
        };
        const signal = controller.signal;
        const page = liveOnly
          ? await api.messageWindow(sessionId, { ...query, leafId }, signal)
          : await api.messages(sessionId, query, signal);
        if (
          navigation !== navigationRevision.current ||
          earlierRequest.current !== request ||
          signal.aborted
        )
          return;
        autoEarlierRetries.current.delete(cursor);
        const older = rowsFromMessages(page.messages);
        const nextId = page.firstId ?? "";
        const blockStart = older[0]?.id ?? nextId;
        setBlockStarts((previous) =>
          previous.includes(blockStart)
            ? previous
            : [blockStart, ...previous],
        );
        const more = Boolean(
          ("hasMoreBefore" in page ? page.hasMoreBefore : page.hasMore) &&
          nextId &&
          nextId !== request.beforeId,
        );
        // Keep the current visible row fixed before prepending older rows.
        // A user paging gesture means reading history, not following the tail
        // (short windows can be both near-top and near-bottom at once). The
        // initial viewport fill still follows the tail so cold-start filling
        // can release off-screen pages instead of pinning them open.
        if (!keepFollowing) {
          followingRef.current = false;
          setFollowing(false);
        }
        rememberTranscriptPosition(true);
        earlierPage.current = {
          messages: [...page.messages, ...(earlierPage.current?.messages ?? [])],
          rows: prependRows(older, earlierPage.current?.rows ?? []),
          firstId: nextId,
          hasMore: more,
        };
        const cached = rowsBySession.current.get(sessionId);
        if (cached) cached.earlier = earlierPage.current;
        setRows((previous) => prependRows(older, previous));
        setFirstId(nextId);
        setHasMore(more);
        if (source === "timeline") {
          // An anchor restoration after a rail page must not start the
          // transcript's automatic continuation on the newly advanced cursor.
          autoEarlierCursor.current = `${navigation}:${sessionId}:${nextId}`;
        } else if (!followingRef.current && older.length > 0) {
          // Consume the new cursor so a top-of-viewport anchor restoration
          // neither re-triggers nor jumps to the top of the newly loaded page.
          autoEarlierCursor.current = `${navigation}:${sessionId}:${nextId}`;
        }
        if (automatic && more && older.length === 0)
          continueEarlier.current = navigation;
      } catch (cause) {
        if (
          navigation !== navigationRevision.current ||
          earlierRequest.current !== request ||
          (controller.signal.aborted && !timedOut)
        )
          return;
        failedEarlierCursor.current = cursor;
        if (!automatic) setError(errorText(cause));
        const attempts = (autoEarlierRetries.current.get(cursor) ?? 0) + 1;
        autoEarlierRetries.current.set(cursor, attempts);
        // Bound consecutive backoff retries per cursor (about 12s total).
        // Scrolling away, tapping again, or a new cursor resets the budget.
        const status = cause instanceof ApiError ? cause.status : 0;
        const retryable = status === 0 || status === 408 || status >= 500;
        if (
          source === "transcript" &&
          retryable &&
          attempts <= 5 &&
          navigation === navigationRevision.current &&
          !connectionFailedRef.current
        ) {
          retryEarlierTimer.current = window.setTimeout(() => {
            retryEarlierTimer.current = null;
            if (
              navigation !== navigationRevision.current ||
              earlierRequest.current !== null ||
              connectionFailedRef.current
            )
              return;
            const node = transcriptRef.current;
            if (!node || node.scrollTop > 160 || followingRef.current) return;
            autoEarlierCursor.current = null;
            void loadEarlier(true);
          }, 400 * 2 ** (attempts - 1));
        }
      } finally {
        window.clearTimeout(timeout);
        if (earlierRequest.current === request) {
          earlierRequest.current = null;
          setLoadingEarlier(false);
        }
      }
    },
    [
      sessionId,
      firstId,
      hasMore,
      liveOnly,
      leafId,
      historical.active,
      historical.nextBeforeId,
      loadingSession,
      mutationPending,
      supported,
      rememberTranscriptPosition,
    ],
  );

  useEffect(() => {
    if (loadingEarlier || continueEarlier.current === null) return;
    const navigation = continueEarlier.current;
    continueEarlier.current = null;
    const node = transcriptRef.current;
    // A page can advance the native cursor without adding visible rows. At the
    // absolute top, another wheel gesture may not emit a scroll event at all.
    if (
      navigation === navigationRevision.current &&
      node &&
      node.scrollTop <= 160 &&
      !followingRef.current &&
      !connectionFailed
    ) {
      void loadEarlier(true);
    }
  }, [loadEarlier, loadingEarlier, rows, connectionFailed]);

  const hasLiveRows = rows.length > 0;
  useEffect(() => {
    const node = transcriptRef.current;
    const list = node?.querySelector(".message-list");
    if (
      !node ||
      !list ||
      !sessionHydrated ||
      !hasLiveRows ||
      !hasMore ||
      !firstId ||
      historical.active ||
      timelineOpen ||
      loadingSession ||
      loadingEarlier ||
      mutationPending ||
      connectionFailed ||
      !supported.has("get_messages")
    )
      return;
    const navigation = navigationRevision.current;
    const cursor = `${navigation}:${sessionId}:${firstId}`;
    if (viewportFill.current.navigation !== navigation)
      viewportFill.current = { navigation, pages: 0 };
    const fill = () => {
      if (
        navigation !== navigationRevision.current ||
        document.hidden ||
        earlierRequest.current ||
        autoEarlierCursor.current === cursor ||
        viewportFill.current.pages >= 3 ||
        node.clientHeight === 0 ||
        node.scrollHeight > node.clientHeight + 1
      )
        return;
      // Keep using the normal cursor and request lock. If several pages
      // collapse into a few rows, stop after three automatic reads.
      viewportFill.current.pages++;
      void loadEarlier(false, "transcript", undefined, true);
    };
    const observer = new ResizeObserver(fill);
    observer.observe(node);
    observer.observe(list);
    document.addEventListener("visibilitychange", fill);
    return () => {
      observer.disconnect();
      document.removeEventListener("visibilitychange", fill);
    };
  }, [
    connectionFailed,
    firstId,
    hasLiveRows,
    hasMore,
    historical.active,
    loadEarlier,
    loadingEarlier,
    loadingSession,
    mutationPending,
    sessionHydrated,
    sessionId,
    supported,
    timelineOpen,
  ]);

  async function reportOAuth(
    provider: string,
    status: string,
    onAuthenticated: () => void,
  ) {
    const key =
      status !== "authenticated"
        ? "oauthStatus"
        : models.some((model) => model.provider === provider)
          ? "oauthSaved"
          : "oauthSavedNewSession";
    setError(t(key, { provider, status }));
    if (status === "authenticated") onAuthenticated();
    await refreshSessionDiagnostics();
  }

  async function startOAuth(
    provider: string,
    onAuthenticated: () => void,
    manual = false,
  ) {
    if (!sessionId || !supported.has("oauth")) return;
    const navigation = navigationRevision.current;
    const revision = ++oauthRevision.current;
    const isCurrent = () =>
      navigation === navigationRevision.current &&
      revision === oauthRevision.current;
    const isCodex = provider === "openai-codex";
    const local = ["localhost", "127.0.0.1", "[::1]"].includes(
      window.location.hostname,
    );
    const mode = manual ? "manual" : local ? "browser" : "device";
    setAutomaticOAuth(null);
    try {
      let result = await api.oauth(
        sessionId,
        provider,
        "begin",
        isCodex ? { mode } : {},
      );
      if (result.status === "interaction") {
        const display = result.display ?? {};
        const login = oauthApproval(provider, display);
        if (!isCurrent()) {
          if (login) {
            void api
              .oauth(sessionId, provider, "exchange", {
                mode: login.mode,
                value: login.value,
                cancel: true,
              })
              .catch(() => {});
          }
          return;
        }
        if (login) {
          setAutomaticOAuth({ sessionId, login, onAuthenticated });
          return;
        }
        const url = typeof display.url === "string" ? display.url : "";
        const actionLink =
          isCodex &&
          parseAuthorizationUrl(url)?.origin === "https://auth.openai.com"
            ? { url, label: t("oauthOpenAuthorization", { provider: "ChatGPT" }) }
            : undefined;
        if (url && !actionLink)
          window.open(url, "rpi-oauth", "noopener,noreferrer");
        const instructions =
          typeof display.instructions === "string"
            ? display.instructions
            : Array.isArray(display.instructions)
              ? display.instructions.join("\n")
              : t("oauthInstructions");
        const value = await requestText({
          kind: "prompt",
          title: t("oauthSignIn"),
          message: `${instructions}${url && !actionLink ? `\n\n${url}` : ""}`,
          actionLink,
        });
        if (!value?.trim() || !isCurrent()) return;
        result = await api.oauth(sessionId, provider, "exchange", {
          value: value.trim(),
        });
      }
      if (isCurrent()) await reportOAuth(provider, result.status, onAuthenticated);
    } catch (cause) {
      if (!isCurrent()) return;
      if (isCodex && mode === "device") {
        await startOAuth(provider, onAuthenticated, true);
      } else {
        setError(errorText(cause));
      }
    }
  }

  function renderQueueActions(item: QueueItem) {
    const sending = pendingSend?.item.entryId === item.entryId;
    const disabled = !liveReady || sending;
    return (
      <span className="queue-item-actions">
        {item.text?.trim() &&
          supported.has("cancel_queued") &&
          (sending ||
            supported.has(runActive ? "queue_message" : "prompt")) && (
            <button
              type="button"
              className="icon-button queue-send-now"
              aria-label={`${t("sendNow")}: ${item.text}`}
              aria-busy={sending}
              title={t(sending ? "queueSending" : "sendNow")}
              disabled={disabled || queueRunning || Boolean(pendingSend)}
              onClick={() => void sendQueuedNow(item.entryId)}
            >
              {sending ? (
                <Loader2 size={13} className="spin" />
              ) : (
                <Play size={13} />
              )}
            </button>
          )}
        <button
          type="button"
          className="icon-button"
          title={t("editQueued")}
          aria-label={t("editQueued")}
          disabled={disabled}
          onClick={() => editQueued(item)}
        >
          <SquarePen size={13} />
        </button>
        <button
          type="button"
          className="icon-button"
          title={t("cancelQueued")}
          aria-label={t("cancelQueued")}
          disabled={disabled}
          onClick={() => void cancelQueued(item.entryId)}
        >
          <X size={13} />
        </button>
      </span>
    );
  }

  async function sendQueuedNow(entryId: string) {
    const targetSession = sessionId;
    const index = queueItems.findIndex((item) => item.entryId === entryId);
    const item = queueItems[index];
    const text = item?.text?.trim();
    if (
      !canWriteSession() ||
      (busy && !runActive) ||
      !text ||
      !isEditableQueueItem(item) ||
      !supported.has("cancel_queued") ||
      sendNowPendingRef.current?.sessionId === targetSession ||
      queueRunSubmission.current.has(targetSession)
    )
      return;
    const running = runActive;
    if (!supported.has(running ? "queue_message" : "prompt")) return;
    const navigation = navigationRevision.current;
    queueRunSubmission.current.add(targetSession);
    setQueueRunning(true);
    setQueueOpen(true);
    let pending: QueuedSend = { sessionId: targetSession, item, index };
    trackQueuedSend(pending);
    let removedOriginal = false;
    const cursor = lastSeq.current;
    if (!running) {
      setStatus("starting");
      setRunActive(true);
    }
    setInterrupted(false);
    setError("");
    try {
      // Enqueue before cancelling so a rejected steering request keeps the follow-up.
      const steered = running
        ? await api.queueMessage(targetSession, text, "steer")
        : null;
      const cancelled = await api.cancelQueued(targetSession, entryId);
      const consumed = cancelled.outcome === "alreadyconsumed";
      const cleared = cancelled.outcome === "alreadycleared";
      removedOriginal = !consumed && !cleared;
      const replacement =
        !removedOriginal && steered
          ? await api.cancelQueued(targetSession, steered.entryId)
          : null;
      if (navigation !== navigationRevision.current) {
        if (!running && removedOriginal)
          restoreQueuedDraft(targetSession, text);
        return;
      }
      setQueueItems((items) =>
        items.filter((queued) => queued.entryId !== entryId),
      );
      if (sendNowPendingRef.current !== pending) return;
      if (!removedOriginal) {
        const deliveredId =
          replacement?.outcome === "alreadyconsumed"
            ? steered?.entryId
            : consumed
              ? entryId
              : undefined;
        if (deliveredId) {
          pending = { ...pending, steeringId: deliveredId };
          trackQueuedSend(pending);
        } else {
          trackQueuedSend(null);
          setError(t("queueSendCancelled"));
        }
        if (!running && lastSeq.current === cursor) {
          setStatus(status);
          setRunActive(false);
        }
      } else if (steered) {
        pending = { ...pending, steeringId: steered.entryId };
        trackQueuedSend(pending);
      } else {
        const lastUserRow = latestUserText(liveRows);
        pending = {
          ...pending,
          promptAfter: {
            seq: lastSeq.current,
            lastEntryId: lastUserRow?.entryId,
          },
        };
        trackQueuedSend(pending);
        if (!canWriteSession()) throw new Error(t("sessionUnavailable"));
        await commandData(targetSession, "prompt", { message: text });
      }
      if (navigation === navigationRevision.current)
        await refreshQueue(targetSession);
    } catch (cause) {
      if (!running && removedOriginal && sendNowPendingRef.current === pending)
        restoreQueuedDraft(targetSession, text);
      if (navigation !== navigationRevision.current) return;
      if (
        !running &&
        sendNowPendingRef.current === pending &&
        lastSeq.current === cursor
      ) {
        setStatus((current) => (current === "reconnecting" ? current : status));
        setRunActive(false);
      }
      if (sendNowPendingRef.current === pending) trackQueuedSend(null);
      setError(errorText(cause));
      await refreshQueue(targetSession);
    } finally {
      queueRunSubmission.current.delete(targetSession);
      if (targetSession === activeSessionRef.current) setQueueRunning(false);
    }
  }

  function isEditableQueueItem(item: QueueItem) {
    return (
      !item.status || item.status === "queued" || item.status === "pending"
    );
  }

  async function editQueued(item: QueueItem) {
    if (!canWriteSession() || !isEditableQueueItem(item)) return;
    // The reported kind is `QueueKind::as_str()`, which spells the next-run
    // queue `nextRun` while `queue_message` accepts only `nextTurn`. Re-sending
    // the raw value fails after `cancel_queued` removed the entry, losing the
    // text, so an unmappable kind is not cancelled at all.
    const deliverAs = queueDeliverAs(item.queue);
    if (!deliverAs) {
      setError(t("queueKindNotResubmittable", { kind: item.queue }));
      return;
    }
    const navigation = navigationRevision.current;
    const previous = queueItems;
    const previousDraft = draft;
    setQueueEditId(null);
    setQueueItems((items) =>
      items.filter((queued) => queued.entryId !== item.entryId),
    );
    updateDraft(item.text);
    setQueueOpen(false);
    setPanel(false);
    // Editing a queued message is an explicit action on the queue panel,
    // not on the composer; let the user tap the composer to type.
    composerInputRef.current?.blur();
    try {
      await api.cancelQueued(sessionId, item.entryId);
      if (navigation === navigationRevision.current)
        await refreshSessionDiagnostics();
    } catch (cause) {
      if (navigation !== navigationRevision.current) return;
      setQueueItems(previous);
      setQueueOpen(true);
      updateDraft(previousDraft);
      setError(errorText(cause));
    }
  }

  function cancelQueueEdit() {
    setQueueEditId(null);
    updateDraft("");
  }

  async function cancelQueued(entryId: string) {
    if (!canWriteSession()) return;
    const navigation = navigationRevision.current;
    const previous = queueItems;
    if (queueEditId === entryId) cancelQueueEdit();
    setQueueItems((items) => items.filter((item) => item.entryId !== entryId));
    try {
      await api.cancelQueued(sessionId, entryId);
      if (navigation !== navigationRevision.current) return;
      await refreshSessionDiagnostics();
    } catch (cause) {
      if (navigation !== navigationRevision.current) return;
      setQueueItems(previous);
      setError(errorText(cause));
    }
  }

  async function editUserPrompt(row: Extract<Row, { kind: "text" }>) {
    if (!row.entryId) return;
    const rewindTo = editRewindTarget(row);
    // Unknown branch point: editing would append a second copy of the prompt
    // instead of replacing the turn, so refuse instead of guessing.
    if (rewindTo === undefined) {
      setError(t("editPromptUnavailable"));
      return;
    }
    if (!actions.has("history_mutation") || !hostSupports("navigate")) {
      setError(t("editPromptUnavailable"));
      return;
    }
    const text = row.text;
    const navigation = navigationRevision.current;
    const existing = draftBySession.current.get(sessionId);
    if (existing?.trim() && existing !== text) {
      const confirmed = await requestText({
        kind: "confirm",
        title: t("editPrompt"),
        message: t("replacePromptDraft"),
      });
      if (
        confirmed === null ||
        navigation !== navigationRevision.current ||
        draftBySession.current.get(sessionId) !== existing
      )
        return;
    }
    if (navigation !== navigationRevision.current) return;
    // Prompt editing is explicitly confirmed by the user; allow its caret.
    composerExplicitFocus.current = true;
    setPromptEdit({
      sessionId,
      entryId: row.entryId,
      rewindTo,
      text,
      // The confirmed draft (or the empty composer) to restore on cancel.
      previousDraft: existing ?? "",
    });
    updateDraft(text);
    requestAnimationFrame(() => {
      if (navigation !== navigationRevision.current) return;
      composerExplicitFocus.current = true;
      const composer = composerInputRef.current;
      // An edit or selection made before the next frame belongs to the user.
      if (!composer || composer.value !== text) return;
      composer.focus();
      composer.setSelectionRange(text.length, text.length);
    });
  }

  function cancelPromptEdit() {
    const previous = promptEdit?.previousDraft ?? "";
    setPromptEdit(null);
    composerExplicitFocus.current = true;
    updateDraft(previous);
    requestAnimationFrame(() => {
      composerExplicitFocus.current = true;
      const composer = composerInputRef.current;
      composer?.focus();
      composer?.setSelectionRange(previous.length, previous.length);
    });
  }

  async function forkSession(
    source: Pick<SessionSummary, "sessionId" | "title">,
    entryId?: string,
  ) {
    if (!source.sessionId || !actions.has("fork") || forkInFlight.current)
      return;
    const sourceSessionId = source.sessionId;
    const navigation = navigationRevision.current;
    forkInFlight.current = true;
    setForkPending(true);
    try {
      const title = await requestText({
        kind: "prompt",
        title: t("forkName"),
        defaultValue: t("forkOf", {
          title: source.title ?? sourceSessionId.slice(0, 8),
        }),
      });
      if (title === null || navigation !== navigationRevision.current) return;
      // A sent fork creates a durable session: never retry it automatically.
      const created = await api.fork(sourceSessionId, entryId, title);
      await refreshSessions();
      if (navigation !== navigationRevision.current) return;
      select(created.sessionId);
    } catch (cause) {
      if (navigation !== navigationRevision.current) return;
      setError(errorText(cause));
    } finally {
      forkInFlight.current = false;
      setForkPending(false);
    }
  }

  async function forkCurrent(entryId?: string) {
    if (!sessionId) return;
    await forkSession({ sessionId, title: current?.title ?? null }, entryId);
  }
  // RowView is memoized. Passing a fresh arrow function per render defeats
  // that for every row on each composer keystroke, so the row-level
  // callbacks keep one identity and dispatch through the latest closure.
  const forkCurrentRef = useRef(forkCurrent);
  forkCurrentRef.current = forkCurrent;
  const rewindToRef = useRef(rewindTo);
  rewindToRef.current = rewindTo;
  const editUserPromptRef = useRef(editUserPrompt);
  editUserPromptRef.current = editUserPrompt;
  const onForkRow = useCallback(
    (entryId: string) => void forkCurrentRef.current(entryId),
    [],
  );
  const onRewindRow = useCallback(
    (entryId: string) => void rewindToRef.current(entryId),
    [],
  );
  const onEditRow = useCallback(
    (row: Extract<Row, { kind: "text" }>) =>
      void editUserPromptRef.current(row),
    [],
  );

  async function cloneSession(
    source: Pick<SessionSummary, "sessionId" | "title">,
  ) {
    if (!source.sessionId || !actions.has("clone")) return;
    const sourceSessionId = source.sessionId;
    const navigation = navigationRevision.current;
    const title = await requestText({
      kind: "prompt",
      title: t("cloneName"),
      defaultValue: t("cloneOf", {
        title: source.title ?? sourceSessionId.slice(0, 8),
      }),
    });
    if (title === null || navigation !== navigationRevision.current) return;
    try {
      const created = await api.clone(sourceSessionId, title);
      await refreshSessions();
      if (navigation !== navigationRevision.current) return;
      select(created.sessionId);
    } catch (cause) {
      if (navigation !== navigationRevision.current) return;
      setError(errorText(cause));
    }
  }

  async function rewindTo(entryId: string) {
    if (!sessionId || !actions.has("history_mutation") || mutationPending)
      return;
    const confirmed = await requestText({
      kind: "confirm",
      title: t("rewind"),
      message: t("confirmRewind"),
    });
    if (confirmed === null) return;
    const navigation = navigationRevision.current;
    setMutationPending(true);
    try {
      const result = await api.navigate(sessionId, entryId);
      if (navigation !== navigationRevision.current) return;
      if (result.outcome === "failed") {
        const error = result.error;
        throw new Error(
          typeof error === "string"
            ? error
            : typeof error === "object" && error
              ? String(
                  (error as { message?: unknown }).message ??
                    "navigation failed",
                )
              : "navigation failed",
        );
      }
      setMutationPending(false);
      navigationRevision.current++;
      diagnosticsRevision.current++;
      setConnectionRevision((value) => value + 1);
    } catch (cause) {
      if (navigation !== navigationRevision.current) return;
      setError(errorText(cause));
    } finally {
      if (navigation === navigationRevision.current) setMutationPending(false);
    }
  }

  /**
   * Move the branch back to the edited prompt's parent so the re-sent text
   * replaces that turn instead of appending a second copy. No confirmation:
   * the edit itself is the user's intent, and a failed rewind aborts the send.
   *
   * Unlike the standalone rewind this deliberately keeps the current
   * connection: the caller sends the new prompt right after, and the run's
   * boundary snapshot is what reconciles the transcript with the host.
   */
  async function rewindForEdit(targetSession: string, rewindTo: string | null) {
    setMutationPending(true);
    try {
      const result = await api.navigate(targetSession, rewindTo ?? undefined);
      if (result.outcome === "failed") {
        const error = result.error;
        throw new Error(
          typeof error === "string"
            ? error
            : typeof error === "object" && error
              ? String(
                  (error as { message?: unknown }).message ??
                    "navigation failed",
                )
              : "navigation failed",
        );
      }
      // `declined`/`aborted` leave the branch where it was, so the re-send must
      // not happen. A missing outcome is an older host that only acknowledged
      // the command; the run's snapshot reconciles the transcript either way.
      if (result.outcome === "declined" || result.outcome === "aborted")
        throw new Error(t("editPromptBusy"));
    } finally {
      setMutationPending(false);
    }
  }

  async function answerDialog(answer: unknown, cancelled = false) {
    if (!sessionId || !dialog || dialogBusy) return;
    const navigation = navigationRevision.current;
    const request = dialogRevision.current;
    setDialogBusy(true);
    try {
      await commandData(sessionId, "ui_dialog_response", {
        requestId: dialog.requestId,
        ...(cancelled ? { cancelled: true } : { answer }),
      });
      if (navigation !== navigationRevision.current) return;
      // ui_dialog_closed is authoritative; a later dialog can arrive before
      // this command acknowledgement and must remain visible.
    } catch (cause) {
      if (
        navigation !== navigationRevision.current ||
        request !== dialogRevision.current
      )
        return;
      setError(errorText(cause));
    } finally {
      if (
        navigation === navigationRevision.current &&
        request === dialogRevision.current
      )
        setDialogBusy(false);
    }
  }

  async function abort() {
    if (!canWriteSession()) return;
    const navigation = navigationRevision.current;
    const targetSession = sessionId;
    // Use the queue-preserving stop command when the host advertises it.
    // `abort` is the fallback for older hosts: it drains steering/follow-up
    // queues and hands them back, which is useful for recovery but is the old
    // Stop behaviour being fixed here.
    const preserveQueue = stopPreservesQueue;
    if (!preserveQueue && !hostSupports("abort")) return;
    if (stopRequest.current === navigation) return;
    stopRequest.current = navigation;
    setStopPending({ navigation, acknowledged: false });
    let acknowledged = false;
    try {
      if (preserveQueue) {
        const result = await commandData<StopRunResult>(
          targetSession,
          "stop_run",
        );
        acknowledged = result.stopped !== false;
        if (navigation !== navigationRevision.current) return;
        // The host left the queue alone: keep the table rows and do not restore
        // the staged text into the composer. The queue read is authoritative
        // after the command acknowledgement, even if the poll won this race.
        void refreshQueue(targetSession);
        return;
      }
      const result = await commandData<AbortResult>(targetSession, "abort");
      acknowledged = true;
      if (navigation !== navigationRevision.current) return;
      // The legacy host drains both queues. Restore the user's staged input
      // and leave Goal's text-only steering prompts out of the draft.
      const steering = result.steer ?? [];
      const followUp = result.followUp ?? [];
      const reclaimed = [
        ...steering.filter(
          (message) =>
            message.images?.length || !isGoalDispatchPrompt(message.text ?? ""),
        ),
        ...followUp,
      ];
      // A stop drains the native queue: a pending send-now acknowledgement has
      // nothing left to wait for.
      trackQueuedSend(null);
      setSendNowSent(null);
      if (steering.length === 0 && followUp.length === 0) return;
      const queuedText = reclaimed
        .map((message) => message.text ?? "")
        .filter((text) => text.trim().length > 0)
        .join("\n\n");
      const images = reclaimed.reduce(
        (total, message) => total + (message.images?.length ?? 0),
        0,
      );
      if (queuedText) restoreQueuedDraft(targetSession, queuedText);
      if (targetSession !== activeSessionRef.current) return;
      // Any reclaimed entry means the host drained the queue, so the rows the
      // panel showed mid-run are stale whether or not they carried text.
      setQueueItems([]);
      void refreshDiagnostics(targetSession);
      if (queuedText) note(t("queueRestored", { count: reclaimed.length }));
      if (images > 0) note(t("queueRestoreImages", { count: images }));
    } catch (cause) {
      if (navigation !== navigationRevision.current) return;
      setError(errorText(cause));
      // A trampled abort reply can still have drained the native queue, so read
      // the host's list instead of showing rows that may already be gone.
      trackQueuedSend(null);
      setSendNowSent(null);
      if (targetSession === activeSessionRef.current)
        void refreshQueue(targetSession);
    } finally {
      if (
        navigation === navigationRevision.current &&
        stopRequest.current === navigation
      ) {
        // The host can acknowledge cancellation before the run settles.
        if (acknowledged) setStopPending({ navigation, acknowledged: true });
        else {
          stopRequest.current = null;
          setStopPending(null);
        }
      }
    }
  }

  async function submitLogin(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!passwordDraft.trim() || authBusy) return;
    setAuthBusy(true);
    setAuthError("");
    try {
      const result = await api.login(passwordDraft);
      setPasswordDraft("");
      setAuthenticated(result.authenticated);
    } catch (cause) {
      setAuthError(errorText(cause));
    } finally {
      setAuthBusy(false);
    }
  }

  async function logout() {
    try {
      await api.logout();
      clearAccess();
    } catch (cause) {
      setError(errorText(cause));
    }
  }

  function select(
    id: string,
    selectedProjectId?: string,
    options: { keepSidebarOpen?: boolean; panel?: PanelView; readOnly?: boolean } = {},
  ) {
    pendingNotificationContinue.current = null;
    // refreshSessions publishes this ref before React renders: URL initialization
    // and post-mutation fallbacks must guard against that latest list too.
    const known = (sessionListValue.current ?? sessions).find(
      (entry) => entry.sessionId === id,
    );
    const blocked =
      (options.readOnly ?? liveOnly)
        ? null
        : sessionSelectionError(known);
    if (blocked) {
      setError(errorText(blocked));
      if (!options.keepSidebarOpen && window.innerWidth < 768)
        setSidebar(false);
      return;
    }
    setMissingDesktopSession(null);
    const nextProject = selectedProjectId ?? known?.projectId;
    if (
      activeSessionRef.current === id &&
      (!nextProject || projectRef.current === nextProject)
    ) {
      setPanel(options.panel ?? false);
      if (!options.keepSidebarOpen && window.innerWidth < 768)
        setSidebar(false);
      return;
    }
    if (
      activeSessionRef.current !== id ||
      (nextProject && projectRef.current !== nextProject)
    ) {
      navigationRevision.current++;
      diagnosticsRevision.current++;
      sessionReadsAbort.current?.abort();
      diagnosticsAbort.current?.abort();
    }
    activeSessionRef.current = id;
    if (nextProject) {
      projectRef.current = nextProject;
      setProjectId(nextProject);
    }
    setLoadingSession(Boolean(id));
    setPreviewRows(null);
    // A preview restored from `?file=` belongs to the view that asked for it.
    setLinkedPreview(null);
    rowsSessionRef.current = id;
    setRows(rowsBySession.current.get(id)?.rows ?? []);
    followingRef.current = true;
    setFollowing(true);
    setSessionId(id);
    setPanel(options.panel ?? false);
    if (!options.keepSidebarOpen && window.innerWidth < 768) setSidebar(false);
    const url = new URL(location.href);
    if (id) url.searchParams.set("session", id);
    else url.searchParams.delete("session");
    history.replaceState(null, "", url);
  }

  function selectProject(selected: Project) {
    if (!workspace.images) return;
    if (projectRef.current === selected.id && activeSessionRef.current) return;
    if (activeSessionRef.current || projectRef.current !== selected.id) {
      navigationRevision.current++;
      diagnosticsRevision.current++;
    }
    projectRef.current = selected.id;
    setProjectId(selected.id);
    activeSessionRef.current = "";
    setSessionId("");
    const url = new URL(location.href);
    url.searchParams.delete("session");
    history.replaceState(null, "", url);
  }

  function selectSidebarSession(session: SessionSummary) {
    select(session.sessionId, session.projectId);
  }

  function retirementBusy(session: SessionSummary) {
    const state =
      session.sessionId === activeSessionRef.current ? status : session.status;
    if (
      !["running", "compacting", "starting", "awaiting_input"].includes(state)
    )
      return false;
    setError(errorText(new ApiError("", 409, "session_busy")));
    if (window.innerWidth < 768) setSidebar(false);
    return true;
  }

  async function updateSessionMetadata(
    session: SessionSummary,
    patch: { pinned?: boolean; archived?: boolean; tags?: string[] },
  ) {
    if (patch.archived && retirementBusy(session)) return;
    const id = session.sessionId;
    const navigation = navigationRevision.current;
    const revision = (metadataRevisions.current.get(id) ?? 0) + 1;
    metadataRevisions.current.set(id, revision);
    const task = (metadataQueues.current.get(id) ?? Promise.resolve()).then(
      async () => {
        try {
          await api.sessionMetadata(session.sessionId, patch);
          if (metadataRevisions.current.get(id) !== revision) return;
          const list = await refreshSessions();
          if (!list || metadataRevisions.current.get(id) !== revision) return;
          if (
            navigation === navigationRevision.current &&
            patch.archived &&
            list.find((entry) => entry.sessionId === session.sessionId)
              ?.archived &&
            session.sessionId === activeSessionRef.current
          ) {
            const next = list.find(
              (entry) =>
                entry.projectId === session.projectId &&
                !entry.archived &&
                !entry.deleting,
            );
            // Archiving from the sidebar should leave the menu open so
            // repeated session management does not need a reopen each time.
            select(
              next?.sessionId ?? "",
              next?.projectId ?? session.projectId,
              {
                keepSidebarOpen: true,
              },
            );
          }
        } catch (cause) {
          if (
            metadataRevisions.current.get(id) === revision &&
            navigation === navigationRevision.current
          )
            setError(retirementError(cause));
        }
      },
    );
    metadataQueues.current.set(id, task);
    await task;
    if (metadataQueues.current.get(id) === task) {
      metadataQueues.current.delete(id);
      metadataRevisions.current.delete(id);
    }
  }

  async function permanentlyDeleteSession(session: SessionSummary) {
    if (deleteInFlight.current || retirementBusy(session)) return;
    const id = session.sessionId;
    const navigation = navigationRevision.current;
    const wasActive = activeSessionRef.current === id;
    deleteInFlight.current = true;
    setDeletePending(true);
    try {
      // A sent DELETE may already have landed even if the response fails. Never auto-retry.
      await api.deleteSession(id);
      draftBySession.current.delete(id);
      saveDrafts(draftBySession.current);
      rowsBySession.current.delete(id);
      setSessions((previous) =>
        previous.filter((entry) => entry.sessionId !== id),
      );
      const list = await refreshSessions();
      if (
        !wasActive ||
        navigation !== navigationRevision.current ||
        activeSessionRef.current !== id
      )
        return;
      const next = list?.find(
        (entry) =>
          entry.sessionId !== id &&
          entry.projectId === session.projectId &&
          !entry.archived &&
          !entry.deleting,
      );
      select(next?.sessionId ?? "", next?.projectId ?? session.projectId, {
        keepSidebarOpen: true,
      });
    } catch (cause) {
      if (navigation !== navigationRevision.current) return;
      setError(retirementError(cause, true));
    } finally {
      deleteInFlight.current = false;
      setDeletePending(false);
      setDeleteTarget(null);
    }
  }

  async function bulkSessionMetadata(
    targets: SessionSummary[],
    patch: { pinned?: boolean; archived?: boolean },
  ) {
    const entries = targets.filter((session) => !retirementBusy(session));
    if (!entries.length) return;
    const metadata = {
      ...patch,
      ...(patch.archived ? { pinned: undefined } : {}),
    };
    const navigation = navigationRevision.current;
    if (actions.has("session_bulk_metadata")) {
      try {
        const result = await api.bulkSessionMetadata(
          entries.map((session) => session.sessionId),
          metadata,
        );
        const list = await refreshSessions();
        if (
          !list ||
          navigation !== navigationRevision.current ||
          !result.updated.length
        )
          return;
        if (
          patch.archived &&
          result.updated.includes(activeSessionRef.current)
        ) {
          const active = entries.find(
            (session) => session.sessionId === activeSessionRef.current,
          );
          const next = list.find(
            (entry) =>
              entry.projectId === active?.projectId &&
              !entry.archived &&
              !entry.deleting,
          );
          // Archiving from the sidebar should leave the menu open so
          // repeated session management does not need a reopen each time.
          select(next?.sessionId ?? "", next?.projectId ?? active?.projectId, {
            keepSidebarOpen: true,
          });
        }
        for (const skipped of result.skipped) {
          if (navigation !== navigationRevision.current) return;
          setError(errorText(new ApiError(skipped.error, 409, skipped.code)));
        }
      } catch (cause) {
        if (navigation === navigationRevision.current)
          setError(errorText(cause));
      }
      return;
    }
    // Legacy fallback: older services only expose a single-session endpoint.
    for (const session of entries) {
      await updateSessionMetadata(session, metadata);
    }
  }

  async function bulkDeleteSessions(targets: SessionSummary[]) {
    const entries = targets.filter((session) => !retirementBusy(session));
    if (!entries.length || deleteInFlight.current) return;
    const confirmed = await requestText({
      kind: "confirm",
      title:
        language === "zh"
          ? "永久删除所选会话"
          : "Delete selected sessions permanently",
      message:
        language === "zh"
          ? `确定要永久删除选中的 ${entries.length} 个会话吗？此操作会删除会话历史并释放 RPC 连接，不会删除项目文件，且无法撤销。运行中的会话请先停止并等待结束。`
          : `Permanently delete ${entries.length} selected sessions? This deletes their history and releases the RPC connections, but does not delete project files. This cannot be undone. Stop running sessions and wait for them to settle first.`,
      confirmLabel: language === "zh" ? "永久删除" : "Delete permanently",
    });
    if (confirmed === null) return;
    const navigation = navigationRevision.current;
    const activeId = activeSessionRef.current;
    const activeEntry = entries.find((entry) => entry.sessionId === activeId);
    deleteInFlight.current = true;
    setDeletePending(true);
    try {
      const removed = new Set<string>();
      for (const entry of entries) {
        try {
          // A sent DELETE may already have landed even if the response fails.
          // Never retry, but keep going so one failure cannot strand the rest.
          await api.deleteSession(entry.sessionId);
          removed.add(entry.sessionId);
          draftBySession.current.delete(entry.sessionId);
          rowsBySession.current.delete(entry.sessionId);
        } catch (cause) {
          if (navigation !== navigationRevision.current) return;
          setError(retirementError(cause, true));
        }
      }
      saveDrafts(draftBySession.current);
      if (removed.size) {
        setSessions((previous) =>
          previous.filter((item) => !removed.has(item.sessionId)),
        );
      }
      const list = await refreshSessions();
      if (
        !activeEntry ||
        !removed.has(activeEntry.sessionId) ||
        navigation !== navigationRevision.current ||
        activeSessionRef.current !== activeEntry.sessionId
      )
        return;
      const next = list?.find(
        (entry) =>
          entry.sessionId !== activeEntry.sessionId &&
          entry.projectId === activeEntry.projectId &&
          !entry.archived &&
          !entry.deleting,
      );
      select(next?.sessionId ?? "", next?.projectId ?? activeEntry.projectId, {
        keepSidebarOpen: true,
      });
    } finally {
      deleteInFlight.current = false;
      setDeletePending(false);
    }
  }

  async function updateProjectMetadata(project: Project, archived: boolean) {
    try {
      const result = await api.projectMetadata(project.id, { archived });
      setProjects((previous) =>
        previous.map((item) =>
          item.id === result.project.id ? result.project : item,
        ),
      );
      if (archived && projectRef.current === project.id) {
        const next = projects.find(
          (item) => item.id !== project.id && !item.archived,
        );
        if (next) selectProject(next);
        else {
          projectRef.current = "";
          setProjectId("");
          activeSessionRef.current = "";
          setSessionId("");
          const url = new URL(location.href);
          url.searchParams.delete("session");
          history.replaceState(null, "", url);
        }
      }
    } catch (cause) {
      setError(errorText(cause));
    }
  }

  if (!authChecked || (authRequired && !authenticated)) {
    return (
      <LoginScreen
        checking={!authChecked}
        accessError={accessCheckFailed}
        onRetry={() => setAuthRevision((value) => value + 1)}
        language={language}
        theme={theme}
        onLanguage={setLanguage}
        onTheme={setThemePreference}
        password={passwordDraft}
        onPassword={(value) => {
          setPasswordDraft(value);
          setAuthError("");
        }}
        busy={authBusy}
        error={authError}
        onSubmit={submitLogin}
      />
    );
  }

  return (
    <div
      className={`workspace${immersive ? " workspace--immersive" : ""}${
        huaweiFullscreen ? " workspace--huawei-fullscreen" : ""
      }`}
      style={
        {
          "--sidebar-width": `${sidebarWidth}px`,
          "--workbench-width": `${workbenchWidth}px`,
        } as CSSProperties
      }
    >
      {sessionNotifications.length > 0 &&
        createPortal(
          <div
            className="session-notification-stack"
            aria-label={t("sessionNotifications")}
            aria-live="polite"
          >
            {sessionNotifications.map((notification) => {
              const failed = isFailedOutcome(notification.outcome);
              const statusLabel = failed
                ? t("sessionFailed")
                : t("sessionCompleted");
              return (
                <div
                  className={`session-notification ${failed ? "session-notification--error" : "session-notification--success"}`}
                  key={notification.id}
                >
                  <button
                    type="button"
                    className="session-notification-main"
                    aria-label={`${statusLabel}: ${notification.title || t("newSession")}`}
                    onClick={() => {
                      select(notification.sessionId);
                      setSessionNotifications((previous) =>
                        previous.filter((item) => item.id !== notification.id),
                      );
                    }}
                  >
                    {failed ? (
                      <AlertTriangle size={16} aria-hidden="true" />
                    ) : (
                      <Check size={16} aria-hidden="true" />
                    )}
                    <span className="session-notification-copy">
                      <strong>{notification.title || t("newSession")}</strong>
                      <span>{statusLabel}</span>
                      <span>
                        {t("sessionCompletedOutcome", {
                          outcome: valueLabel(language, notification.outcome),
                        })}
                      </span>
                      {notification.error && <span>{notification.error}</span>}
                    </span>
                  </button>
                  {!liveOnly &&
                    failed &&
                    (supported.has("prompt") ||
                      supported.has("resume_pending")) && (
                      <button
                        type="button"
                        className="session-notification-continue"
                        aria-label={t("continue")}
                        title={t("continue")}
                        onClick={() => continueFromNotification(notification)}
                      >
                        <Play size={14} aria-hidden="true" />
                        <span>{t("continue")}</span>
                      </button>
                    )}
                  <button
                    type="button"
                    className="icon-button session-notification-close"
                    aria-label={t("closeNotification")}
                    title={t("closeNotification")}
                    onClick={() =>
                      setSessionNotifications((previous) =>
                        previous.filter((item) => item.id !== notification.id),
                      )
                    }
                  >
                    <X size={15} aria-hidden="true" />
                  </button>
                </div>
              );
            })}
          </div>,
          document.body,
        )}
      {automaticOAuth && automaticOAuth.sessionId === sessionId && (
        <OAuthApprovalDialog
          key={`${automaticOAuth.sessionId}:${automaticOAuth.login.provider}:${automaticOAuth.login.value}`}
          login={automaticOAuth.login}
          sessionId={automaticOAuth.sessionId}
          language={language}
          onClose={() => setAutomaticOAuth(null)}
          onManual={
            automaticOAuth.login.provider === "openai-codex"
              ? () =>
                  void startOAuth(
                    "openai-codex",
                    automaticOAuth.onAuthenticated,
                    true,
                  )
              : undefined
          }
          onAuthenticated={() => {
            setAutomaticOAuth(null);
            void reportOAuth(
              automaticOAuth.login.provider,
              "authenticated",
              automaticOAuth.onAuthenticated,
            );
          }}
        />
      )}
      {textRequest?.kind === "prompt" && (
        <PromptDialog
          language={language}
          title={textRequest.title}
          message={textRequest.message}
          actionLink={textRequest.actionLink}
          defaultValue={textRequest.defaultValue}
          onClose={() => resolveTextRequest(null)}
          onSubmit={(value) => resolveTextRequest(value)}
        />
      )}
      {textRequest?.kind === "confirm" && (
        <ConfirmDialog
          language={language}
          title={textRequest.title}
          message={textRequest.message}
          confirmLabel={textRequest.confirmLabel}
          onClose={() => resolveTextRequest(null)}
          onConfirm={() => resolveTextRequest("confirmed")}
        />
      )}
      {deleteTarget && (
        <ConfirmDialog
          language={language}
          title={
            language === "zh" ? "永久删除会话" : "Delete session permanently"
          }
          message={
            language === "zh"
              ? `确定要永久删除“${deleteTarget.title || "新会话"}”吗？此操作将删除会话历史记录并释放 RPC 连接，不会删除项目文件，且无法撤销。运行中的会话请先停止并等待结束。`
              : `Permanently delete “${deleteTarget.title || "New session"}”? This deletes session history and releases the RPC connection, but does not delete project files. This cannot be undone. Stop running sessions and wait for them to settle first.`
          }
          confirmLabel={language === "zh" ? "永久删除" : "Delete permanently"}
          busy={deletePending}
          onClose={() => setDeleteTarget(null)}
          onConfirm={() => {
            void permanentlyDeleteSession(deleteTarget);
          }}
        />
      )}
      {projectDialog && (
        <ProjectDialog
          language={language}
          root={projectsRoot}
          canOpenFolder={workspace.openFolder}
          onClose={() => setProjectDialog(false)}
          onCreated={async (selected) => {
            const navigation = navigationRevision.current;
            const result = await api.projects();
            if (navigation !== navigationRevision.current) return;
            setProjects(result.projects);
            setProjectsRoot(result.projectsRoot ?? "");
            await createSession(selected.id);
          }}
        />
      )}
      {projectRenameTarget && (
        <ProjectRenameDialog
          language={language}
          project={projectRenameTarget}
          onClose={() => setProjectRenameTarget(null)}
          onSave={async (name) => {
            const result = await api.renameProject(
              projectRenameTarget.id,
              name,
            );
            setProjects((previous) =>
              previous.map((project) =>
                project.id === result.project.id ? result.project : project,
              ),
            );
          }}
        />
      )}
      {renameTarget && (
        <RenameDialog
          language={language}
          session={renameTarget}
          onClose={() => setRenameTarget(null)}
          onSave={async (name) => {
            await api.rename(renameTarget.sessionId, name);
            await refreshSessions();
          }}
        />
      )}
      {tagsTarget && (
        <TagsDialog
          language={language}
          session={tagsTarget}
          onClose={() => setTagsTarget(null)}
          onSave={async (tags) => {
            await api.sessionMetadata(tagsTarget.sessionId, { tags });
            await refreshSessions();
          }}
        />
      )}
      {linkedPreview && project && (
        <FilePreview
          project={project}
          file={linkedPreview}
          language={language}
          onClose={() => setLinkedPreview(null)}
        />
      )}
      {settingsOpen && (
        <Modal
          language={language}
          title={language === "zh" ? "设置" : "Settings"}
          onClose={() => setSettingsOpen(false)}
        >
          <div className="project-form workspace-preferences">
            <label>{language === "zh" ? "外观" : "Appearance"}</label>
            <div
              className="project-mode"
              role="group"
              aria-label={language === "zh" ? "外观" : "Appearance"}
            >
              <button
                aria-pressed={themePreference === "system"}
                onClick={() => setThemePreference("system")}
              >
                {language === "zh" ? "随系统" : "System"}
              </button>
              <button
                aria-pressed={themePreference === "light"}
                onClick={() => setThemePreference("light")}
              >
                <Sun size={16} />
                {language === "zh" ? "浅色" : "Light"}
              </button>
              <button
                aria-pressed={themePreference === "dark"}
                onClick={() => setThemePreference("dark")}
              >
                <Moon size={16} />
                {language === "zh" ? "深色" : "Dark"}
              </button>
            </div>
            <div className="settings-row settings-row-tool-display">
              <div className="settings-row-label">
                <label>{t("toolMessageDisplay")}</label>
              </div>
              <div
                className="project-mode"
                role="group"
                aria-label={t("toolMessageDisplay")}
              >
                <button
                  type="button"
                  aria-pressed={toolMessageDisplay === "grouped"}
                  onClick={() => setToolMessageDisplay("grouped")}
                >
                  {toolMessageDisplay === "grouped" && (
                    <Check size={14} aria-hidden="true" />
                  )}
                  {t("toolMessagesGrouped")}
                </button>
                <button
                  type="button"
                  aria-pressed={toolMessageDisplay === "flat"}
                  onClick={() => setToolMessageDisplay("flat")}
                >
                  {toolMessageDisplay === "flat" && (
                    <Check size={14} aria-hidden="true" />
                  )}
                  {t("toolMessagesFlat")}
                </button>
              </div>
            </div>
            <label htmlFor="settings-language">{t("language")}</label>
            <MenuSelect
              label={t("language")}
              value={language}
              onChange={(value) => setLanguage(value as Language)}
              options={[
                { value: "zh", label: "简体中文" },
                { value: "en", label: "English" },
              ]}
            />
            {!liveOnly && <>
            {supported.has(
                "get_compaction_settings",
              ) && (
                <div className="auto-compaction-settings">
                  <div className="settings-row">
                    <div className="settings-row-label">
                      <label htmlFor="settings-auto-compaction-enabled">
                        {language === "zh"
                          ? "自动压缩会话上下文"
                          : "Auto-compact conversation context"}
                      </label>
                      <span className="settings-row-hint">
                        {language === "zh"
                          ? "上下文占用达到上限时自动生成摘要，保留最近对话"
                          : "Summarize automatically when context reaches the limit, keeping recent messages"}
                      </span>
                    </div>
                    <label className="settings-switch">
                      <input
                        id="settings-auto-compaction-enabled"
                        type="checkbox"
                        checked={
                          compactionEnabledDraft ??
                          compactionSettings?.enabled ??
                          true
                        }
                        disabled={compactionBusy || !sessionId}
                        onChange={(event) => {
                          const nextEnabled = event.target.checked;
                          setCompactionEnabledDraft(nextEnabled);
                          setCompactionError("");
                          setCompactionBusy(true);
                          void api
                            .setCompactionSettings(sessionId, {
                              enabled: nextEnabled,
                            })
                            .then((settings) => {
                              setCompactionSettings(
                                normalizeCompactionSettings(settings),
                              );
                              setCompactionEnabledDraft(null);
                            })
                            .catch((cause: unknown) => {
                              setCompactionEnabledDraft(null);
                              setCompactionError(errorText(cause));
                            })
                            .finally(() => setCompactionBusy(false));
                        }}
                      />
                    </label>
                  </div>
                  <div className="settings-row settings-row-days">
                    <div className="settings-row-label">
                      <label htmlFor="settings-auto-compaction-threshold">
                        {language === "zh"
                          ? "自动压缩上限"
                          : "Auto-compaction limit"}
                      </label>
                      <span className="settings-row-hint">
                        {language === "zh"
                          ? "上下文用量达到模型窗口的该百分比时触发压缩"
                          : "Compact when context usage reaches this percent of the model window"}
                      </span>
                    </div>
                    <MenuSelect
                      id="settings-auto-compaction-threshold"
                      label={
                        language === "zh"
                          ? "自动压缩上限"
                          : "Auto-compaction limit"
                      }
                      value={String(
                        reserveTokensToPercent(
                          compactionSettings?.reserveTokens ??
                            DEFAULT_COMPACTION_SETTINGS.reserveTokens,
                          runtime?.context?.window ?? 0,
                        ),
                      )}
                      disabled={compactionBusy || !sessionId}
                      onChange={(value) => {
                        const percent = clampCompactionPercent(value);
                        const reserveTokens = percentToReserveTokens(
                          percent,
                          runtime?.context?.window ?? 0,
                        );
                        setCompactionError("");
                        setCompactionBusy(true);
                        void api
                          .setCompactionSettings(sessionId, {
                            enabled: compactionSettings?.enabled ?? true,
                            reserveTokens,
                          })
                          .then((settings) => {
                            setCompactionSettings(
                              normalizeCompactionSettings(settings),
                            );
                            setCompactionEnabledDraft(null);
                          })
                          .catch((cause: unknown) =>
                            setCompactionError(errorText(cause)),
                          )
                          .finally(() => setCompactionBusy(false));
                      }}
                      options={compactionPercentOptions(
                        reserveTokensToPercent(
                          compactionSettings?.reserveTokens ??
                            DEFAULT_COMPACTION_SETTINGS.reserveTokens,
                          runtime?.context?.window ?? 0,
                        ),
                      ).map((percent) => ({
                        value: String(percent),
                        label: `${percent}%`,
                      }))}
                    />
                  </div>
                  {compactionError && (
                    <p className="form-hint update-error">{compactionError}</p>
                  )}
                </div>
              )}
            <div className="auto-archive-settings">
              <div className="settings-row settings-row-days">
                <div className="settings-row-label">
                  <label htmlFor="settings-auto-archive-days">
                    {language === "zh"
                      ? "自动归档不活跃的聊天"
                      : "Auto-archive inactive chats"}
                  </label>
                  <span className="settings-row-hint">
                    {language === "zh"
                      ? "将一段时间未活动的本地聊天归档"
                      : "Archive local chats after a period of inactivity"}
                  </span>
                </div>
                <MenuSelect
                  id="settings-auto-archive-days"
                  label={
                    language === "zh"
                      ? "自动归档不活跃的聊天"
                      : "Auto-archive inactive chats"
                  }
                  value={
                    autoArchive.enabled && autoArchive.days > 0
                      ? String(
                          normalizeSessionAutoArchiveDays(autoArchive.days),
                        )
                      : "never"
                  }
                  onChange={(value) =>
                    setAutoArchive((previous) => ({
                      ...previous,
                      enabled: value !== "never",
                      days:
                        value === "never"
                          ? previous.days
                          : normalizeSessionAutoArchiveDays(value),
                    }))
                  }
                  options={[
                    {
                      value: "never",
                      label: language === "zh" ? "永不" : "Never",
                    },
                    ...sessionAutoArchiveOptions(autoArchive.days).map(
                      (days) => ({
                        value: String(days),
                        label:
                          language === "zh"
                            ? `${days} 天`
                            : `${days} day${days === 1 ? "" : "s"}`,
                      }),
                    ),
                  ]}
                />
              </div>
            </div>
            <div className="footer-metric-settings">
              <details className="footer-metric-collapse">
                <summary className="settings-row footer-metric-summary">
                  <div className="settings-row-label">
                    <label>{t("footerMetrics")}</label>
                    <span className="settings-row-hint">
                      {t("footerMetricsHint")}
                    </span>
                  </div>
                </summary>
                {FOOTER_METRICS.map((metric) => {
                  const Icon = FOOTER_METRIC_ICONS[metric];
                  return (
                    <div className="settings-row" key={metric}>
                      <div className="settings-row-label">
                        <label htmlFor={`settings-footer-${metric}`}>
                          <Icon size={13} aria-hidden="true" />{" "}
                          {t(FOOTER_METRIC_LABELS[metric].label)}
                        </label>
                      </div>
                      <span className="settings-switch">
                        <input
                          id={`settings-footer-${metric}`}
                          type="checkbox"
                          checked={footerMetrics.includes(metric)}
                          onChange={(event) =>
                            setFooterMetrics((previous) =>
                              normalizeFooterMetrics(
                                event.target.checked
                                  ? [...previous, metric]
                                  : previous.filter((item) => item !== metric),
                              ),
                            )
                          }
                        />
                      </span>
                    </div>
                  );
                })}
              </details>
            </div>
            {capabilities?.autoName !== undefined && (
              <p className="form-hint">
                {capabilities.autoName
                  ? t("smartNamesHint")
                  : t("smartNamesDisabled")}
              </p>
            )}
            </>}
            {authRequired && (
              <button
                type="button"
                className="settings-sign-out"
                onClick={() => void logout()}
              >
                <LogOut size={14} /> {t("signOut")}
              </button>
            )}
          </div>
        </Modal>
      )}
      {extensionsOpen && (
        <Modal
          language={language}
          title={t("extensionsSettings")}
          onClose={() => setExtensionsOpen(false)}
        >
          <div className="project-form workspace-preferences extension-settings-dialog">
            <p className="form-hint">{t("extensionsSettingsHint")}</p>
            <ExtensionSettingsSections
              extensions={capabilities?.webExtensions ?? []}
            />
          </div>
        </Modal>
      )}
      {sidebar && !immersive && (
        <>
          <button
            className="sidebar-backdrop mobile-only"
            aria-label={t("dismissSidebar")}
            onClick={() => setSidebar(false)}
          />
          <aside className="sidebar open">
            <div className="sidebar-brand">
              <Mark /> <span>rpi</span>{" "}
              <span className="brand-caption">{t("workspace")}</span>
              {(displayedVersion(capabilities) || hostVersion) && (
                <span className="sidebar-brand-versions">
                  {displayedVersion(capabilities) && (
                    <span
                      className="brand-version"
                      title={
                        language === "zh"
                          ? `当前版本 v${displayedVersion(capabilities)}`
                          : `Version v${displayedVersion(capabilities)}`
                      }
                    >
                      v{displayedVersion(capabilities)}
                    </span>
                  )}
                  {hostVersion && (
                    <span
                      className="brand-version brand-host-version"
                      title={t("hostVersionTitle", { version: hostVersion })}
                    >
                      {t("hostVersion", { version: hostVersion })}
                    </span>
                  )}
                </span>
              )}
              <button
                className="icon-button mobile-only"
                aria-label={t("closeSidebar")}
                onClick={() => setSidebar(false)}
              >
                <X size={16} />
              </button>
            </div>
            <ProjectSidebar
              projects={projects}
              sessions={sidebarSessions}
              draftSessionIds={draftSessionIds}
              activeProjectId={projectId}
              sessionId={sessionId}
              language={language}
              creating={creatingSession}
              canManage={actions.has("session_organization")}
              canManageProjects={workspace.projectManagement}
              canClone={actions.has("clone")}
              canCreate={workspace.createProject}
              onSelectProject={selectProject}
              onSelectSession={selectSidebarSession}
              onNewSession={
                workspace.create ? (id) => void createSession(id) : undefined
              }
              onNewProject={() => setProjectDialog(true)}
              onRename={setRenameTarget}
              onClone={(session) => void cloneSession(session)}
              onBulkMetadata={(entries, patch) =>
                bulkSessionMetadata(entries, patch)
              }
              onBulkDelete={(entries) => bulkDeleteSessions(entries)}
              onRenameProject={setProjectRenameTarget}
              onProjectMetadata={updateProjectMetadata}
              onEditTags={workspace.sessionTags ? setTagsTarget : undefined}
              onDelete={(session) => {
                if (!deleteInFlight.current && !retirementBusy(session))
                  setDeleteTarget(session);
              }}
              onMetadata={updateSessionMetadata}
            />
            <div className="sidebar-bottom slim-bottom">
              {install.available && (
                <div className="slim-install">
                  <button
                    type="button"
                    className="slim-settings slim-install-button"
                    title={t("installApp")}
                    onClick={() => {
                      // A captured browser prompt installs directly; iOS and
                      // browsers without that event get the manual route.
                      if (install.canPrompt) void install.promptInstall();
                      else setInstallHint((open) => !open);
                    }}
                  >
                    <Download size={14} />
                    <span>{t("installApp")}</span>
                  </button>
                  <button
                    type="button"
                    className="slim-install-dismiss"
                    aria-label={t("installAppDismiss")}
                    title={t("installAppDismiss")}
                    onClick={install.dismiss}
                  >
                    <X size={12} />
                  </button>
                  {installHint && (
                    <p className="slim-install-hint" role="status">
                      {t("installAppHint")}
                    </p>
                  )}
                </div>
              )}
              <button
                type="button"
                className="slim-settings"
                onClick={() => setExtensionsOpen(true)}
                title={t("extensionsSettings")}
              >
                <Blocks size={14} />
                <span>{t("extensionsSettings")}</span>
              </button>
              <button
                type="button"
                className="slim-settings"
                onClick={() => setSettingsOpen(true)}
                title={language === "zh" ? "设置" : "Settings"}
              >
                <Settings2 size={14} />
                <span>{language === "zh" ? "设置" : "Settings"}</span>
                <kbd>Ctrl ,</kbd>
              </button>
            </div>
          </aside>
          <Splitter
            label={t("resizeSidebar")}
            value={sidebarWidth}
            min={200}
            max={360}
            onChange={setSidebarWidth}
          />
        </>
      )}

      <section className="main-shell">
        {immersive && (
          <button
            type="button"
            className="icon-button immersive-exit"
            aria-label={t("exitImmersiveView")}
            title={t("exitImmersiveView")}
            onClick={exitImmersive}
          >
            <Minimize2 size={17} aria-hidden="true" />
          </button>
        )}
        <header className="toolbar">
          <div className="toolbar-left">
            <button
              className="icon-button"
              aria-label={t("toggleSidebar")}
              onClick={() => setSidebar(!sidebar)}
            >
              <PanelLeft size={17} />
            </button>
            <div
              className="breadcrumb"
              aria-label={`${project?.name ?? "rpi"} · ${current?.title ?? t("newSession")}`}
            >
              <span
                className="breadcrumb-project"
                title={project?.name ?? "rpi"}
              >
                {project?.name ?? "rpi"}
              </span>
              <span className="breadcrumb-separator" aria-hidden="true">
                ·
              </span>
              <h1 title={current?.title ?? t("newSession")}>
                {current?.title ?? t("newSession")}
              </h1>
            </div>
            <button
              type="button"
              className="mobile-session-switcher"
              aria-label={t("switchSession")}
              aria-expanded={mobileSessionPicker}
              onClick={() => {
                setMobileSessionQuery("");
                setMobileSessionPicker(true);
              }}
            >
              <span>
                <small>{project?.name ?? "rpi"}</small>
                <strong>{current?.title ?? t("newSession")}</strong>
                {activeSessionRunning && (
                  <small
                    className={`mobile-session-status${activeSession?.status === "awaiting_input" ? " awaiting-input" : ""}`}
                  >
                    <span className="status-dot" />{" "}
                    {t(
                      activeSession?.status === "awaiting_input"
                        ? "sessionAwaitingAnswer"
                        : activeSession?.status === "compacting"
                          ? "compacting"
                          : "running",
                    )}
                  </small>
                )}
              </span>
              <ChevronDown size={15} aria-hidden="true" />
            </button>
          </div>
          <div className="toolbar-actions">
            <ExtensionToolbar capacity={isMobileViewport() ? 2 : 4} />
            {liveOnly && (
              <span className="desktop-read-only">
                {t(desktopLivePrompt ? "desktopAttached" : "desktopReadOnly")}
              </span>
            )}
            <button
              type="button"
              className={`icon-button ${messageSearchOpen ? "selected" : ""}`}
              disabled={!sessionId}
              aria-label={t("messageSearch")}
              title={t("messageSearch")}
              aria-pressed={messageSearchOpen}
              onClick={() => setMessageSearchOpen((open) => !open)}
            >
              <Search size={17} aria-hidden="true" />
            </button>
            <button
              type="button"
              className={`icon-button ${
                (isMobileViewport() ? browserFullscreen : immersive)
                  ? "selected"
                  : ""
              }`}
              disabled={!sessionId}
              aria-label={t(
                isMobileViewport()
                  ? browserFullscreen
                    ? "exitFullscreenView"
                    : "fullscreenView"
                  : immersive
                    ? "exitImmersiveView"
                    : "immersiveView",
              )}
              title={t(
                isMobileViewport()
                  ? browserFullscreen
                    ? "exitFullscreenView"
                    : "fullscreenView"
                  : immersive
                    ? "exitImmersiveView"
                    : "immersiveView",
              )}
              aria-pressed={isMobileViewport() ? browserFullscreen : immersive}
              onClick={toggleView}
            >
              <Maximize2 size={17} aria-hidden="true" />
            </button>
            {connectionFailed && connectionNoticeDismissed ? (
              <button
                className="connection offline icon-button"
                type="button"
                aria-label={t("retryConnection")}
                title={`${connectionLabel} · ${t("retryConnection")}`}
                onClick={retryConnection}
              >
                <RotateCcw size={16} aria-hidden="true" />
              </button>
            ) : !activeSessionRunning && (
              <span
                className={`connection ${status === "error" ? "offline" : ""}`}
                title={connectionLabel}
              >
                <span className="status-dot" /> {connectionLabel}
              </span>
            )}
            <button
              type="button"
              className={`icon-button ${timelineOpen ? "selected" : ""}`}
              disabled={!sessionId}
              aria-label={t("conversationTimeline")}
              aria-expanded={timelineOpen}
              aria-controls="conversation-timeline-navigation"
              title={t(timelineOpen ? "timelineCollapse" : "timelineExpand")}
              onClick={() => setTimelineOpen((open) => !open)}
            >
              <ListOrdered size={17} aria-hidden="true" />
            </button>
            {project && actions.has("files") && (
              <button
                className={`icon-button ${workbenchOpen && !panel ? "selected" : ""}`}
                aria-label={t("toggleFiles")}
                aria-pressed={workbenchOpen && !panel}
                onClick={() => {
                  setWorkbenchOpen(!workbenchOpen || panel !== false);
                  setPanel(false);
                }}
              >
                <Files size={17} />
              </button>
            )}
          </div>
        </header>

        <MessageSearch
          open={messageSearchOpen}
          query={messageSearchQuery}
          results={messageSearchResults}
          activeIndex={messageSearchIndex}
          loading={messageSearchLoading}
          historySupported={nativeMessageQueries}
          language={language}
          onQuery={(value) => {
            setMessageSearchQuery(value);
            setMessageSearchIndex(0);
          }}
          onClose={() => setMessageSearchOpen(false)}
          onSelect={selectMessageSearch}
        />

        {mobileSessionPicker && (
          <div
            className="mobile-session-backdrop"
            role="presentation"
            onClick={() => setMobileSessionPicker(false)}
          >
            <section
              className="mobile-session-sheet"
              role="dialog"
              aria-modal="true"
              aria-label={t("switchSession")}
              onClick={(event) => event.stopPropagation()}
            >
              <div className="mobile-session-sheet-heading">
                <h2>{t("switchSession")}</h2>
                <button
                  type="button"
                  className="icon-button"
                  aria-label={t("closePanel")}
                  onClick={() => setMobileSessionPicker(false)}
                >
                  <X size={16} />
                </button>
              </div>
              <input
                className="mobile-session-search"
                value={mobileSessionQuery}
                onChange={(event) => setMobileSessionQuery(event.target.value)}
                placeholder={t("search")}
                aria-label={t("search")}
              />
              <div className="mobile-session-list">
                {mobileSessionResults.length > 0 ? (
                  mobileSessionResults.map((entry) => {
                    const entryProject = projects.find(
                      (item) => item.id === entry.projectId,
                    );
                    const selected = entry.sessionId === sessionId;
                    const entryAwaitingAnswer =
                      entry.status === "awaiting_input";
                    const entryRunning = [
                      "running",
                      "compacting",
                      "starting",
                    ].includes(entry.status ?? "");
                    return (
                      <button
                        type="button"
                        className={`mobile-session-option${selected ? " selected" : ""}`}
                        key={entry.sessionId}
                        onClick={() => {
                          select(entry.sessionId, entry.projectId);
                          setMobileSessionPicker(false);
                        }}
                      >
                        <span
                          className={`mobile-session-option-status${entryAwaitingAnswer ? " awaiting-input" : entryRunning ? " running" : ""}`}
                        />
                        <span className="mobile-session-option-copy">
                          <strong>{entry.title || t("newSession")}</strong>
                          <small>
                            {entryProject?.name ?? "rpi"}
                            {entryRunning &&
                              ` · ${t(entry.status === "compacting" ? "compacting" : "running")}`}
                          </small>
                        </span>
                        <SessionAnswerBadge
                          session={entry}
                          language={language}
                        />
                        <SessionIssueBadge
                          session={entry}
                          language={language}
                        />
                        {selected && <Check size={15} />}
                      </button>
                    );
                  })
                ) : (
                  <p className="mobile-session-empty">
                    {t("noMatchingSessions")}
                  </p>
                )}
              </div>
            </section>
          </div>
        )}

        {!liveOnly && interrupted && !recoveryNoticeDismissed && (
          <div className="notice-banner">
            <AlertTriangle size={14} />
            <span title={t("interruptedRun")}>{t("interruptedRun")}</span>
            <button
              type="button"
              className="icon-button"
              aria-label={t("dismiss")}
              title={t("dismiss")}
              onClick={() => setRecoveryNoticeDismissed(true)}
            >
              <X size={14} aria-hidden="true" />
            </button>
          </div>
        )}

        {!liveOnly && thinkingPreferenceFailures[sessionId] && (
          <div className="error-banner" role="alert">
            <AlertTriangle size={14} aria-hidden="true" />
            <span className="banner-text">
              {language === "zh"
                ? `未能应用记住的思考深度 ${thinkingPreferenceFailures[sessionId]}。请在运行时设置中选择可用档位后再发送；偏好已保留，也可改用默认档位。`
                : `Could not apply remembered thinking level ${thinkingPreferenceFailures[sessionId]}. Select an available level in Runtime settings before sending. The preference is kept; or switch to the default level.`}
            </span>
            <button
              className="banner-action"
              onClick={() => {
                setPanel("settings");
              }}
            >
              {language === "zh" ? "运行时设置" : "Runtime settings"}
            </button>
            <button
              className="banner-action"
              onClick={() =>
                resetThinkingPreference(projectRef.current, sessionId)
              }
            >
              {language === "zh" ? "改用默认档位" : "Use default level"}
            </button>
            <button
              type="button"
              className="icon-button"
              aria-label={t("dismiss")}
              title={t("dismiss")}
              onClick={() =>
                dismissRuntimeFailure(setThinkingPreferenceFailures, sessionId)
              }
            >
              <X size={14} aria-hidden="true" />
            </button>
          </div>
        )}
        {!liveOnly && modelPreferenceFailures[sessionId] && (
          <div className="error-banner" role="alert">
            <AlertTriangle size={14} aria-hidden="true" />
            <span className="banner-text">
              {language === "zh"
                ? `未能应用记住的模型 ${modelPreferenceFailures[sessionId]}。请在运行时设置中选择可用模型后再发送；偏好已保留，也可改用原生默认模型。`
                : `Could not apply remembered model ${modelPreferenceFailures[sessionId]}. Select an available model in Runtime settings before sending. The preference is kept; or switch to the native default model.`}
            </span>
            <button
              className="banner-action"
              onClick={() => {
                setPanel("settings");
              }}
            >
              {language === "zh" ? "运行时设置" : "Runtime settings"}
            </button>
            <button
              className="banner-action"
              onClick={() =>
                resetModelPreference(projectRef.current, sessionId)
              }
            >
              {language === "zh" ? "改用原生默认模型" : "Use native default"}
            </button>
            <button
              type="button"
              className="icon-button"
              aria-label={t("dismiss")}
              title={t("dismiss")}
              onClick={() =>
                dismissRuntimeFailure(setModelPreferenceFailures, sessionId)
              }
            >
              <X size={14} aria-hidden="true" />
            </button>
          </div>
        )}
        {connectionFailed && !connectionNoticeDismissed && (
          <div className="error-banner">
            <AlertTriangle size={14} aria-hidden="true" />
            <span
              className="banner-text"
              title={connectionError || t("connectionFailed")}
              role={connectionError ? "alert" : undefined}
            >
              {connectionError || t("connectionFailed")}
            </span>
            <div className="banner-controls">
              <button
                type="button"
                className="banner-action"
                onClick={retryConnection}
              >
                {t("retryConnection")}
              </button>
              <button
                type="button"
                className="icon-button"
                aria-label={t("dismiss")}
                title={t("dismiss")}
                onClick={() => setConnectionNoticeDismissed(true)}
              >
                <X size={14} aria-hidden="true" />
              </button>
            </div>
          </div>
        )}
        {error && (
          <div className="error-banner" role="alert">
            <AlertTriangle size={14} aria-hidden="true" />
            <span className="banner-text" title={error}>
              {error}
            </span>
            <button
              type="button"
              className="icon-button"
              aria-label={t("dismiss")}
              title={t("dismiss")}
              onClick={() => setError("")}
            >
              <X size={14} aria-hidden="true" />
            </button>
          </div>
        )}

        <main className="main-content chat-layout">
          <div
            className={`conversation-column ${!historical.active && !hasTranscriptRows && !loadingSession && !creatingSession ? "empty-conversation" : ""}`}
          >
            <div className="transcript-frame">
              <div
                className="transcript"
                ref={transcriptRef}
                data-history-window={historical.active ? "true" : undefined}
                data-live-tail={
                  !historical.active && hasTranscriptRows ? "true" : undefined
                }
                aria-busy={historical.active && historical.loading}
                onClickCapture={(event) => {
                  if (
                    !(event.target instanceof Element) ||
                    !event.target.closest(
                      ".tool-card > summary, .message-attachment > summary",
                    )
                  )
                    return;
                  // Opening details is a reading action, not a request to follow
                  // output growth to the bottom. Capture before the native toggle.
                  followingRef.current = false;
                  setFollowing(false);
                  rememberTranscriptPosition();
                }}
                onScroll={(event) => {
                  const node = event.currentTarget;
                  if (!blockScanFrame.current)
                    blockScanFrame.current = requestAnimationFrame(() => {
                      blockScanFrame.current = 0;
                      scanBlocks();
                    });
                  blockActivity.current = performance.now();
                  if (historical.active) {
                    followingRef.current = false;
                    setFollowing(false);
                    rememberTranscriptPosition();
                    if (
                      !historical.loading &&
                      historical.hasMoreBefore &&
                      node.scrollTop <= 24
                    )
                      historical.earlier();
                    else if (
                      !historical.loading &&
                      historical.hasMoreAfter &&
                      node.scrollHeight - node.scrollTop - node.clientHeight <= 24
                    )
                      historical.later();
                    return;
                  }
                  const nearBottom =
                    node.scrollHeight - node.scrollTop - node.clientHeight < 80;
                  followingRef.current = nearBottom;
                  setFollowing(nearBottom);
                  rememberTranscriptPosition();
                  if (node.scrollTop > 160) {
                    autoEarlierCursor.current = null;
                    autoEarlierRetries.current.clear();
                    if (retryEarlierTimer.current !== null) {
                      window.clearTimeout(retryEarlierTimer.current);
                      retryEarlierTimer.current = null;
                    }
                  } else if (
                    !nearBottom &&
                    !loadingSession &&
                    !connectionFailed &&
                    !loadingEarlier
                  ) {
                    const latestFirstId = firstIdRef.current;
                    const cursor = `${navigationRevision.current}:${sessionId}:${latestFirstId}`;
                    if (autoEarlierCursor.current !== cursor)
                      void loadEarlier(true, "transcript", latestFirstId);
                  }
                }}
              >
                <div className="message-list">
                  {historical.active && (
                    <div className="history-window-status">
                      {historical.loading && (
                        <p role="status">{t("loadingEarlierMessages")}</p>
                      )}
                      {historical.error && (
                        <p role="alert">
                          {historical.error}{" "}
                          <button type="button" onClick={historical.retry}>
                            {t("historyContextRetry")}
                          </button>
                        </p>
                      )}
                      {historical.page && !historical.rows.length && (
                        <p>{t("historyContextEmpty")}</p>
                      )}
                    </div>
                  )}
                  {!historical.active && hasMore && (
                    <div className="load-earlier" aria-busy={loadingEarlier}>
                      <button
                        type="button"
                        aria-label={t("loadEarlier")}
                        title={
                          loadingEarlier
                            ? t("loadingEarlierMessages")
                            : t("scrollForEarlier")
                        }
                        onClick={() => {
                          autoEarlierCursor.current = null;
                          autoEarlierRetries.current.clear();
                          void loadEarlier();
                        }}
                        disabled={loadingEarlier}
                      >
                        <Loader2
                          size={13}
                          className={loadingEarlier ? "spin" : undefined}
                        />
                        <span aria-hidden={loadingEarlier || undefined}>
                          {loadingEarlier
                            ? t("loadingEarlierMessages")
                            : t("loadEarlier")}
                        </span>
                      </button>
                      {loadingEarlier && (
                        <span className="sr-only" role="status">
                          {t("loadingEarlierMessages")}
                        </span>
                      )}
                    </div>
                  )}

                  {loadingSession && rows.length === 0 && (
                    <div
                      className="session-loading"
                      role="status"
                      aria-label={t("loadingConversation")}
                    >
                      <span className="sr-only">
                        {t("loadingConversation")}
                      </span>
                      <div className="session-skeleton" aria-hidden="true">
                        <div className="skeleton-message skeleton-assistant">
                          <div className="skeleton-heading">
                            <span className="skeleton-avatar" />
                            <span className="skeleton-line skeleton-name" />
                          </div>
                          <div className="skeleton-body">
                            <span className="skeleton-line skeleton-wide" />
                            <span className="skeleton-line skeleton-medium" />
                            <span className="skeleton-line skeleton-short" />
                          </div>
                        </div>
                        <div className="skeleton-message skeleton-user">
                          <div className="skeleton-heading">
                            <span className="skeleton-line skeleton-user-name" />
                            <span className="skeleton-avatar" />
                          </div>
                          <div className="skeleton-user-bubble">
                            <span className="skeleton-line skeleton-medium" />
                          </div>
                        </div>
                        <div className="skeleton-message skeleton-assistant">
                          <div className="skeleton-heading">
                            <span className="skeleton-avatar" />
                            <span className="skeleton-line skeleton-name" />
                          </div>
                          <div className="skeleton-body">
                            <span className="skeleton-line skeleton-wide" />
                            <span className="skeleton-line skeleton-wide" />
                            <span className="skeleton-line skeleton-medium" />
                          </div>
                        </div>
                      </div>
                    </div>
                  )}

                  {!historical.active &&
                    !hasTranscriptRows &&
                    !loadingSession &&
                    !creatingSession &&
                    (liveOnly ? (
                      <div className="welcome">
                        {missingDesktopSession !== null ? (
                          <p role="alert">
                            {t("desktopSessionMissing", {
                              id: missingDesktopSession,
                            })}
                          </p>
                        ) : (
                          <p>
                            {t(
                              sessionId
                                ? "emptyDesktopTranscript"
                                : "selectDesktopSession",
                            )}
                          </p>
                        )}
                      </div>
                    ) : (
                      <div className="welcome">
                        <div className="welcome-symbol">
                          <Mark large />
                          <span>{project?.name ?? "rpi workspace"}</span>
                        </div>
                        <h2>{t("welcomeTitle")}</h2>
                        <p>{t("welcomeDescription")}</p>
                        {!sessionId && (
                          <button
                            className="start-project-chat"
                            disabled={creatingSession}
                            onClick={() => void createSession()}
                          >
                            {creatingSession ? (
                              <Loader2 className="spin" size={15} />
                            ) : (
                              <ArrowUp size={15} />
                            )}
                            {language === "zh"
                              ? "在此项目中开始会话"
                              : "Start a chat in this project"}
                          </button>
                        )}
                        <div className="suggestions">
                          <button
                            onClick={() =>
                              updateDraft(t("explainProjectPrompt"))
                            }
                          >
                            <Sparkles size={17} /> {t("explainProject")}
                          </button>
                          <button
                            onClick={() =>
                              updateDraft(t("reviewChangesPrompt"))
                            }
                          >
                            <Code2 size={17} /> {t("reviewChanges")}
                          </button>
                          <button
                            onClick={() => updateDraft(t("findTodoPrompt"))}
                          >
                            <Bot size={17} /> {t("findTodo")}
                          </button>
                        </div>
                      </div>
                    ))}

                  <ProjectImageContext.Provider value={workspace.images ? project : undefined}>
                    <ToolProgramProvider
                      key={`${streamBinding}:${historical.active}:${historical.target?.entryId ?? ""}:${historical.page?.firstId ?? ""}`}
                      sessionId={sessionId}
                      enabled={workspace.toolStreams && !loadingSession && !connectionFailed}
                    >
                      {renderedBlocks.map((block) => {
                        if (releasedBlocks.has(block.cursor))
                          return (
                            <button
                              key={block.cursor}
                              type="button"
                              className="history-block-collapsed"
                              data-block-top={block.cursor}
                              onClick={() => expandBlock(block.cursor)}
                              aria-label={t("historyBlockExpand")}
                              title={t("historyBlockExpand")}
                            >
                              <span aria-hidden="true">···</span>
                            </button>
                          );
                        return block.rows.map((row, index) => {
                        // A historical window may begin mid-run, without all run
                        // boundaries. Keep every update visible instead of folding
                        // separate executions into an apparently current todo card.
                        const group = historical.active
                          ? undefined
                          : todoGroups.get(row.id);
                        const toolGroup = toolGroups.groups.get(row.id);
                        const foldedTool = toolGroups.folded.has(row.id);
                        return (
                          <div
                            className={`transcript-row${flashRowId === row.id ? " transcript-row-flash" : ""}`}
                            data-transcript-row={row.id}
                            data-block-top={
                              index === 0 ? block.cursor : undefined
                            }
                            key={row.id}
                          >
                            {group !== null && !foldedTool && (
                              <RowView
                                row={group?.latest ?? row}
                                todoHistory={group?.previous}
                                groupedTools={toolGroup}
                                language={language}
                                onSpeak={workspace.speech ? speakMessage : undefined}
                                readingRowId={readingRowId}
                                onFork={
                                  !actions.has("fork") || visiblePreview
                                    ? undefined
                                    : onForkRow
                                }
                                forkPending={forkPending}
                                onEdit={
                                  liveReady &&
                                  actions.has("history_mutation") &&
                                  hostSupports("navigate") &&
                                  row.entryId !== undefined &&
                                  row.entryId === editablePromptEntryId
                                    ? onEditRow
                                    : undefined
                                }
                                editPending={busy || mutationPending}
                                onRewind={
                                  visiblePreview ||
                                  !actions.has("history_mutation")
                                    ? undefined
                                    : onRewindRow
                                }
                                rewindPending={mutationPending}
                                assistantStreamRevision={
                                  assistantStreamRevision
                                }
                                thinkingStreaming={
                                  !historical.active &&
                                  streamingAssistant.current !== null &&
                                  row.id.startsWith(
                                    `${streamingAssistant.current}:`,
                                  )
                                }
                                onLoadColdImage={loadColdImage}
                                coldImagePending={
                                  coldImageLoading === row.id
                                }
                              />
                            )}
                            {workspace.toolStreams && group !== null && !foldedTool &&
                              row.kind === "tool" &&
                              parentToolCallId(row) && (
                                <ToolProgramChildren
                                  rootCallId={parentToolCallId(row)!}
                                  rootToolName={row.name}
                                  language={language}
                                />
                              )}
                            {runFooters.get(row.id)?.map((timing) => (
                              <RunElapsed
                                key={timing.runId}
                                timing={timing}
                                language={language}
                              />
                            ))}
                          </div>
                        );
                      });
                      })}
                    </ToolProgramProvider>
                    {visibleBufferedAssistant?.rows.map((row) => (
                      <div className="transcript-row" key={row.id}>
                        <RowView
                          row={row}
                          language={language}
                          thinkingStreaming={row.id.startsWith(
                            `${visibleBufferedAssistant.streamingPrefix ?? ""}:`,
                          )}
                        />
                      </div>
                    ))}
                  </ProjectImageContext.Provider>

                  {hasTranscriptRows &&
                    (editingPrompt ? (
                      <button
                        type="button"
                        className="working-indicator working-indicator-action"
                        onClick={cancelPromptEdit}
                        title={t("cancelEditPrompt")}
                      >
                        <SquarePen size={14} aria-hidden="true" />{" "}
                        {t("editingPrompt")}
                        <X size={11} aria-hidden="true" />
                      </button>
                    ) : (
                      !historical.active &&
                      busy && (
                        <div className="working-indicator">
                          <Loader2 size={14} className="spin" />{" "}
                          {dialog
                            ? t("waitingForAnswer")
                            : t(activeCompacting ? "compacting" : "waiting")}
                        </div>
                      )
                    ))}
                </div>
              </div>
              {timelineOpen && (!loadingSession || rows.length > 0) && (
                <ConversationTimeline
                  key={`${sessionId}:${connectionRevision}:${navigationRevision.current}`}
                  sessionId={sessionId}
                  nativeQueries={nativeMessageQueries}
                  snapshotLeafId={leafId}
                  onHistoryNavigate={(target) => {
                    followingRef.current = false;
                    setFollowing(false);
                    continueEarlier.current = null;
                    historyPositionedRevision.current = -1;
                    historical.open(target);
                  }}
                  rows={displayedRows}
                  transcript={transcriptRef}
                  language={language}
                  hasMore={hasMore}
                  historyCursor={firstId}
                  transcriptAutoBlocked={
                    failedEarlierCursor.current ===
                    `${navigationRevision.current}:${sessionId}:${firstId}`
                  }
                  loadingEarlier={
                    loadingEarlier || loadingSession || mutationPending
                  }
                  onLoadEarlier={() => loadEarlier(false, "timeline")}
                  onNavigate={(target) => {
                    if (historical.active && historical.loading)
                      historical.cancelPending();
                    // Scrubbing to the first tick is navigation, not a transcript
                    // paging gesture. The timeline owns its bounded edge load.
                    autoEarlierCursor.current = `${navigationRevision.current}:${sessionId}:${firstId}`;
                    continueEarlier.current = null;
                    alignTranscriptRow(target);
                  }}
                  onNavigateLoaded={(rowId) => {
                    autoEarlierCursor.current = `${navigationRevision.current}:${sessionId}:${firstId}`;
                    continueEarlier.current = null;
                    const block = blocks.find((candidate) =>
                      candidate.rows.some((row) => row.id === rowId),
                    );
                    if (block && releasedBlocks.has(block.cursor))
                      expandBlock(block.cursor);
                    pendingRowReveal.current = rowId;
                    const existing = Array.from(
                      transcriptRef.current?.querySelectorAll<HTMLElement>("[data-transcript-row]") ?? [],
                    ).find((element) => element.dataset.transcriptRow === rowId);
                    if (existing) {
                      pendingRowReveal.current = null;
                      alignTranscriptRow(existing);
                    }
                  }}
                />
              )}
            </div>
            {(historical.active || (!following && rows.length > 0)) && (
              <button
                type="button"
                className="jump-to-bottom"
                aria-label={t("jumpToBottom")}
                onClick={() => {
                  historical.close();
                  followingRef.current = true;
                  setFollowing(true);
                  if (!historical.active)
                    transcriptRef.current?.scrollTo({
                      top: transcriptRef.current.scrollHeight,
                      behavior: "smooth",
                    });
                  // History and live are different bounded windows, not adjacent
                  // rows. The viewport hook aligns the committed live DOM below.
                }}
              >
                <ArrowDown size={14} aria-hidden="true" />
                <span>{t("jumpToBottom")}</span>
              </button>
            )}

            {desktopComposerReady && (
              <form className="composer-area" onSubmit={submitDesktopPrompt}>
                <div
                  className={`composer${hasExtensionDock ? " has-dock" : ""}`}
                >
                  <ComposerDock />
                  <textarea
                    ref={textareaGrow}
                    rows={1}
                    value={draft}
                    onChange={(event) =>
                      updateDraft(event.target.value, sessionId)
                    }
                    placeholder={t("sendPlaceholder")}
                    aria-label={t("sendPlaceholder")}
                    readOnly={desktopSending}
                  />
                  <div className="composer-footer">
                    <div className="composer-controls">
                      <button
                        type="submit"
                        className="send-button"
                        aria-label={t("send")}
                        title={t("send")}
                        disabled={desktopSending || !draft.trim()}
                      >
                        {desktopSending ? (
                          <Loader2
                            size={17}
                            className="spin"
                            aria-hidden="true"
                          />
                        ) : (
                          <ArrowUp size={17} aria-hidden="true" />
                        )}
                      </button>
                    </div>
                  </div>
                  {renderComposerMetrics()}
                </div>
              </form>
            )}
            {workspace.composer && <form
              className={`composer-area${dialog ? " composer-area-answering" : ""}`}
              onSubmit={submit}
            >
              {/* The pending question covers the composer's own box instead of
                  stacking above it: the column keeps its height, the answer box
                  appears where the user already types, and nothing has to be
                  paged or scrolled to reach it. The composer stays mounted (its
                  draft, attachments and pending state survive) and is simply
                  painted over until the question is answered. */}
              {dialog && (
                <DialogDock
                  key={dialog.requestId}
                  dialog={dialog}
                  answer={dialogAnswer}
                  busy={dialogBusy}
                  language={language}
                  onAnswer={setDialogAnswer}
                  onSubmit={(value) => void answerDialog(value)}
                  onCancel={() => void answerDialog(null, true)}
                />
              )}
              {slashMatches.length > 0 && (
                <div className="slash-menu">
                  {slashMatches.map((command) => (
                    <button
                      type="button"
                      key={command.name}
                      className="slash-item"
                      disabled={
                        !command.enabled ||
                        (!liveReady && !LOCAL_SLASH_COMMANDS.has(command.name))
                      }
                      onClick={() => void runSlash(command.name)}
                    >
                      <code>{command.usage}</code>
                      <span className="muted">{command.hint}</span>
                    </button>
                  ))}
                </div>
              )}
              {pendingQueueItems.length > 0 && (
                <div
                  className={`composer-queue-panel${queueOpen ? " is-open" : ""}`}
                  aria-label={t("queue")}
                >
                  <button
                    type="button"
                    className="composer-queue-heading"
                    aria-label={t(queueOpen ? "closeQueue" : "viewQueue")}
                    aria-expanded={queueOpen}
                    onClick={() => setQueueOpen((value) => !value)}
                  >
                    <span>
                      <ListTodo size={13} aria-hidden="true" />
                      <em>{pendingQueueItems.length}</em>
                      {!queueOpen && pendingQueueItems[0]?.text && (
                        <span className="composer-queue-preview">
                          {pendingQueueItems[0].text}
                        </span>
                      )}
                    </span>
                    <ChevronDown size={14} aria-hidden="true" />
                  </button>
                  <div className="composer-queue-list">
                    {pendingQueueItems.map((item) => (
                      <div className="composer-queue-item" key={item.entryId}>
                        <span>{item.text || t("nonTextMessage")}</span>
                        {isEditableQueueItem(item) && renderQueueActions(item)}
                      </div>
                    ))}
                  </div>
                </div>
              )}
              {attachments.length > 0 && (
                <div
                  className="composer-attachments"
                  aria-label={t("attachedFiles")}
                >
                  {attachments.map((file) => (
                    <AttachmentCard
                      key={file.path}
                      {...file}
                      language={language}
                      onRemove={() => removeAttachment(file.path)}
                    />
                  ))}
                </div>
              )}
              <div
                className={`composer${dropping ? " composer-dropping" : ""}${hasExtensionDock && !dialog ? " has-dock" : ""}`}
                onDragEnter={onComposerDragEnter}
                onDragOver={onComposerDragOver}
                onDragLeave={onComposerDragLeave}
                onDrop={onComposerDrop}
              >
                {!dialog && <ComposerDock />}
                <input
                  ref={fileInputRef}
                  type="file"
                  multiple
                  hidden
                  onChange={(event) => {
                    const files = Array.from(event.currentTarget.files ?? []);
                    // Reset before uploading so cancellation and selecting the
                    // identical file again always produce a fresh change event.
                    event.currentTarget.value = "";
                    void uploadFiles(files);
                  }}
                />
                {dropping && (
                  <div className="composer-drop-hint" aria-hidden="true">
                    <Paperclip size={14} />
                    <span>{t("dropFilesHere")}</span>
                  </div>
                )}
                <textarea
                  ref={(node) => {
                    composerInputRef.current = node;
                    textareaGrow(node);
                  }}
                  rows={1}
                  value={draft}
                  readOnly={Boolean(visiblePreview)}
                  onPointerDown={(event) => {
                    // Only an explicit pointer tap on the composer asks for
                    // keyboard focus; dock buttons and voice flows never do.
                    composerExplicitFocus.current =
                      event.pointerType === "mouse"
                        ? event.button === 0
                        : true;
                  }}
                  onFocus={(event) => {
                    // Only an explicit tap / keyboard edit may focus the mobile
                    // composer and show its caret / soft keyboard; implicit
                    // WebView focus on draft writes is rejected.
                    if (
                      !composerExplicitFocus.current &&
                      isMobileViewport() &&
                      window.matchMedia("(max-width: 760px)").matches
                    ) {
                      event.currentTarget.blur();
                      return;
                    }
                    // Keep subsequent keystrokes / caret movement allowed.
                    composerExplicitFocus.current = true;
                  }}
                  onMouseDown={() => {
                    composerExplicitFocus.current = true;
                  }}
                  onPaste={(event) => {
                    if (visiblePreview || !sessionId || !projectId) return;
                    const clipboard = event.clipboardData;
                    const files = Array.from(clipboard.files);
                    // Some browsers expose clipboard files only through items.
                    if (!files.length) {
                      for (const item of Array.from(clipboard.items)) {
                        if (item.kind !== "file") continue;
                        const file = item.getAsFile();
                        if (file) files.push(file);
                      }
                    }
                    // A pasted `file://` URL or local path is text, not an
                    // upload. Prefer the browser's native text paste so the
                    // current selection is replaced normally; providers that
                    // expose only a path File get an explicit text insert.
                    if (!files.length) return;
                    const pathFiles = files.filter(isPathLikePastedFile);
                    if (pathFiles.length) {
                      const text = clipboard.getData("text/plain");
                      if (!text) {
                        event.preventDefault();
                        const insert = pathFiles
                          .map((file) => file.name)
                          .join("\n");
                        const start = event.currentTarget.selectionStart;
                        const end = event.currentTarget.selectionEnd;
                        updateDraft(
                          draft.slice(0, start) + insert + draft.slice(end),
                          sessionId,
                        );
                      }
                      const realFiles = files.filter(
                        (file) => !isPathLikePastedFile(file),
                      );
                      if (realFiles.length) void uploadFiles(realFiles);
                      return;
                    }
                    event.preventDefault();
                    void uploadFiles(files);
                  }}
                  onChange={(event) => {
                    // User typing / IME changes on the composer are explicit;
                    // programmatic voice/polish writes do not fire onChange.
                    composerExplicitFocus.current = true;
                    updateDraft(event.target.value, sessionId);
                  }}
                  onCompositionStart={() => {
                    composerComposing.current = true;
                  }}
                  onCompositionEnd={() => {
                    composerComposing.current = false;
                  }}
                  onBlur={() => {
                    composerComposing.current = false;
                    composerShiftEnter.current = false;
                  }}
                  onKeyUp={(event) => {
                    composerShiftEnter.current = event.shiftKey;
                  }}
                  onKeyDown={(event) => {
                    // Keyboard focus / typing on the composer is explicit.
                    composerExplicitFocus.current = true;
                    composerShiftEnter.current = event.shiftKey;
                    if (
                      event.key !== "Enter" ||
                      event.shiftKey ||
                      // Touch keyboards have no Shift; Enter inserts a newline.
                      isMobileViewport() ||
                      composerComposing.current ||
                      event.nativeEvent.isComposing ||
                      event.nativeEvent.keyCode === 229
                    ) {
                      return;
                    }
                    event.preventDefault();
                    void submit();
                  }}
                  placeholder={t("sendPlaceholder")}
                  disabled={!sessionId}
                  aria-label={t("sendPlaceholder")}
                  aria-keyshortcuts="Shift+Enter"
                  // Tell soft keyboards this field takes newlines; a "send"
                  // hint makes long-press Enter send instead of breaking lines.
                  enterKeyHint={isMobileViewport() ? "enter" : undefined}
                />
                <div className="composer-footer">
                  <div className="composer-options">
                    <div className="composer-attachment-control">
                      <button
                        type="button"
                        className="composer-attach"
                        aria-label={t("attachFiles")}
                        title={
                          uploadPercent === null
                            ? t(uploading ? "uploading" : "attachFiles")
                            : `${t("uploading")} ${uploadPercent}%`
                        }
                        disabled={
                          Boolean(visiblePreview) ||
                          !sessionId ||
                          !projectId ||
                          uploading
                        }
                        onClick={() => fileInputRef.current?.click()}
                      >
                        {uploading && uploadPercent === null ? (
                          <Loader2 className="spin" size={14} aria-hidden="true" />
                        ) : (
                          <Paperclip size={14} aria-hidden="true" />
                        )}
                      </button>
                      {uploading && (
                        <span
                          className={uploadPercent === null ? "sr-only" : "composer-upload-ring"}
                          role="progressbar"
                          aria-label={t("uploading")}
                          aria-valuenow={uploadPercent ?? undefined}
                          style={
                            uploadPercent === null
                              ? undefined
                              : ({ "--upload-progress": `${uploadPercent}%` } as CSSProperties)
                          }
                        />
                      )}
                    </div>
                    <div className="composer-runtime-controls">
                      {supported.has("set_model") && (
                        <ModelPicker
                          language={language}
                          runtime={runtime}
                          modelName={composerRuntimeLabels.modelName}
                          models={models}
                          supported={supported}
                          pending={modelPending}
                          onSelect={(entry) => void selectModel(entry)}
                          onRuntime={() => {
                            setWorkbenchOpen(false);
                            setPanel("settings");
                          }}
                        />
                      )}
                      {supported.has("set_thinking_level") && (
                        <ThinkingPicker
                          language={language}
                          runtime={runtime}
                          displayLevel={composerRuntimeLabels.thinkingLevel}
                          levels={levels}
                          supported={supported}
                          pending={thinkingPending}
                          onSelect={(level) => void selectThinkingLevel(level)}
                        />
                      )}
                    </div>
                    {queueEditId && (
                      <button
                        type="button"
                        className="composer-queue-editing"
                        onClick={cancelQueueEdit}
                        title={t("cancelQueueEdit")}
                      >
                        {t("editQueued")} <X size={11} />
                      </button>
                    )}
                  </div>
                  <div className="composer-controls">
                    <button
                      // Never `submit`: an implicit form submit turns a soft
                      // keyboard's Enter into "send" on some Android IMEs, which
                      // makes long-press-for-newline impossible. The button and
                      // the desktop Enter handler both call `submit()` instead.
                      type="button"
                      className={`send-button${pendingComposerAction === "stop" || (!pendingComposerAction && composerStopping) ? " composer-action-stop" : pendingComposerAction === "continue" || (!pendingComposerAction && composerContinue) ? " composer-action-continue" : ""}${pendingComposerAction ? " composer-action-pending" : ""}`}
                      aria-label={composerActionLabel}
                      title={composerActionLabel}
                      disabled={!composerReady}
                      onClick={
                        composerStopping
                          ? () => void abort()
                          : () => void submit()
                      }
                      aria-busy={pendingComposerAction !== null}
                    >
                      {pendingComposerAction ? (
                        <span
                          className="composer-action-progress"
                          aria-hidden="true"
                        >
                          {pendingComposerAction === "stop" ? (
                            <span className="stop-indicator" />
                          ) : pendingComposerAction === "continue" ? (
                            <Play size={15} aria-hidden="true" />
                          ) : (
                            <ArrowUp size={15} />
                          )}
                        </span>
                      ) : composerStopping ? (
                        <span className="stop-indicator" aria-hidden="true" />
                      ) : composerContinue ? (
                        <Play size={17} aria-hidden="true" />
                      ) : (
                        <ArrowUp size={17} />
                      )}
                    </button>
                  </div>
                </div>
                {renderComposerMetrics()}
              </div>
            </form>}
          </div>

          {(panel || (workbenchOpen && project && actions.has("files"))) && (
            <Splitter
              label={t("resizeWorkbench")}
              value={workbenchWidth}
              min={300}
              max={900}
              reverse
              onChange={setWorkbenchWidth}
            />
          )}
          {workbenchOpen && project && actions.has("files") && !panel && (
            <Workbench
              key={project.id}
              project={project}
              language={language}
              tick={settleTick}
              sessionId={sessionId}
              onClose={() => setWorkbenchOpen(false)}
              onPreview={(file) => setLinkedPreview(file)}
            />
          )}
          {panel === "settings" && sessionId && (
            <RuntimePanel
              key={`${sessionId}:${navigationRevision.current}`}
              language={language}
              sessionId={sessionId}
              supported={supported}
              canAuth={actions.has("provider_auth")}
              runtime={runtime}
              onOAuth={(provider, done) => void startOAuth(provider, done)}
              onModelSelected={onModelSelected}
              onThinkingSelected={(level) =>
                recordThinkingSelected(
                  projectRef.current,
                  sessionId,
                  level,
                  navigationRevision.current,
                )
              }
              preference={readModelPreference(projectId)}
              onDefaultModelPreference={(model) => {
                // Setting the default is a pure preference write: it never
                // touches the current session's runtime.
                const previous = readModelPreference(projectRef.current);
                writeModelPreference(projectRef.current, {
                  provider: model?.provider,
                  modelId: model?.id,
                  ...(previous?.thinkingLevel
                    ? { thinkingLevel: previous.thinkingLevel }
                    : {}),
                });
                setModelPreferenceRevision((value) => value + 1);
              }}
              onDefaultThinkingPreference={(level) => {
                const previous = readModelPreference(projectRef.current);
                writeModelPreference(projectRef.current, {
                  ...(previous?.provider && previous.modelId
                    ? { provider: previous.provider, modelId: previous.modelId }
                    : {}),
                  thinkingLevel: level ?? undefined,
                });
                setModelPreferenceRevision((value) => value + 1);
              }}
              onRestoreNativeDefaults={() =>
                restoreNativeDefaults(projectRef.current, sessionId)
              }
              onChange={setRuntime}
              onError={setError}
              onClose={() => setPanel(false)}
            />
          )}

          {panel === "details" && sessionId && (
            <SessionDetailsPanel
              key={`${sessionId}:${navigationRevision.current}`}
              language={language}
              onClose={() => setPanel(false)}
            >
              {!workspace.resources ? (
                <p>{t("workspaceResourcesUnavailable")}</p>
              ) : project ? (
                <ResourcePanel
                  key={`${sessionId}:${navigationRevision.current}`}
                  project={project}
                  sessionId={sessionId}
                  language={language}
                  supported={supported}
                />
              ) : null}
            </SessionDetailsPanel>
          )}

        </main>
      </section>
    </div>
  );
}

/**
 * A live native question replaces the composer instead of stacking above it or
 * covering the window: the card is painted in the composer's own slot, so the
 * transcript never reflows and the answer box appears where the user already
 * types. The card never pages and never scrolls as a whole. It has exactly
 * three shapes — single choice, multiple choice and free text — and every
 * question card carries one free-text answer beside its short option list.
 */
function DialogDock({
  dialog,
  answer,
  busy,
  language,
  onAnswer,
  onSubmit,
  onCancel,
}: {
  dialog: UiDialog;
  answer: string;
  busy: boolean;
  language: Language;
  onAnswer: (value: string) => void;
  onSubmit: (value: unknown) => void;
  onCancel: () => void;
}) {
  const t = (key: Parameters<typeof translate>[1]) => translate(language, key);
  const ui = dialog.ui;
  const options = ui.options ?? [];
  const permission = ui.purpose === "permission";
  const choice = options.length > 0;
  const multiple = !permission && choice && !!ui.allowMultiple;
  const comment = !permission && choice && !!ui.allowComment;
  // Every question card keeps one free-text answer beside its options, so the
  // answer the caller did not anticipate always exists. That is the point of
  // reducing the card set to three shapes: single choice + fill-in, multiple
  // choice + fill-in, and fill-in alone. A legacy `allowFreeform: false` is
  // ignored — the tool caps the list instead of closing the card. A permission
  // approval is not a question and never takes text.
  const showText = !permission;
  // A permission approval is one click, not a form: the choice is the whole
  // answer. Every question confirms with Submit, so a question card always has
  // the same two actions whether it offers a list, free text, or both.
  const clickSubmits = permission && choice;
  const [selected, setSelected] = useState<number[]>([]);
  // Every plugin reads a choice by its option title (`dialogs::answer` and the
  // TUI/ACP bridges reject anything else), so `permission`/`value` stay display
  // metadata here and never travel back as the answer.
  const chosen = (index: number) =>
    options[index].title ?? options[index].value ?? String(index);
  const text = showText ? answer.trim() : "";
  const picked = selected.map((index) => String(chosen(index)));
  const canSubmit = permission
    ? selected.length === 1
    : choice
      ? selected.length > 0 || !!text
      : !!text;
  /**
   * One native answer object for every shape. The host validates it against the
   * dialog's own options, so a typed answer travels as a value (a selector may
   * only carry `text` when the dialog allows a comment) and a comment travels
   * as `text` beside the picked titles.
   */
  const submit = (only?: number) => {
    if (busy) return;
    if (only !== undefined) {
      onSubmit({ values: [String(chosen(only))] });
      return;
    }
    if (!choice) {
      if (text) onSubmit({ values: [answer], text: answer });
      return;
    }
    if (comment) {
      if (!picked.length && !text) return;
      onSubmit({
        values: picked.length ? picked : [answer],
        ...(text ? { text: answer } : {}),
      });
      return;
    }
    if (!text) {
      if (picked.length) onSubmit({ values: picked });
      return;
    }
    onSubmit({ values: picked.length ? [...picked, answer] : [answer] });
  };
  const timer = useDialogCountdown(dialog);
  return (
    <div
      className="dialog-card"
      role="dialog"
      aria-modal="false"
      aria-labelledby="native-dialog-title"
    >
      <div className="dialog-heading">
        <strong>
          {permission ? t("permission") : t("question")}
          {ui.header && (
            <span className="dialog-header-label">{ui.header}</span>
          )}
        </strong>
        <div className="dialog-heading-actions">
          {timer && (
            <span
              className={`dialog-countdown${timer.remaining <= 10 ? " dialog-countdown-urgent" : ""}`}
              // Announced only once it starts running out, so a screen reader is
              // not read the same number every second.
              role={timer.remaining <= 10 ? "timer" : undefined}
              aria-live={timer.remaining <= 10 ? "polite" : "off"}
              title={t("dialogTimeoutHint")}
            >
              <Timer size={13} aria-hidden="true" />
              {t("dialogTimeoutLeft")}
              {formatCountdown(timer.remaining)}
            </span>
          )}
          <button
            type="button"
            className="icon-button"
            onClick={onCancel}
            aria-label={t("closeDialog")}
          >
            <X size={16} aria-hidden="true" />
          </button>
        </div>
      </div>
      <div className="dialog-body">
        <h2 id="native-dialog-title">
          {ui.question ?? ui.message ?? t("question")}
        </h2>
        {/* `message` carries the detail a plugin cannot put in the question: the
            permission gate's exact command, or a confirmation summary. */}
        {ui.message && ui.question && ui.message !== ui.question && (
          <pre className="dialog-context">{ui.message}</pre>
        )}
        {ui.context && <div className="dialog-context">{ui.context}</div>}
        {choice && (
          <div
            className="dialog-options"
            role={multiple ? "group" : "radiogroup"}
            aria-label={t("askChoices")}
          >
            {options.map((option, index) => {
              const pressed = selected.includes(index);
              return (
                <button
                  type="button"
                  key={`${option.title ?? "option"}-${index}`}
                  disabled={busy}
                  aria-pressed={pressed}
                  onClick={() => {
                    if (clickSubmits) {
                      setSelected([index]);
                      submit(index);
                      return;
                    }
                    setSelected((previous) =>
                      previous.includes(index)
                        ? previous.filter((item) => item !== index)
                        : multiple
                          ? [...previous, index]
                          : [index],
                    );
                    // One answer, not two: picking a choice replaces a typed
                    // alternative. A comment stays, because it qualifies the
                    // choice instead of replacing it.
                    if (!multiple && !comment && answer) onAnswer("");
                  }}
                >
                  <span className="dialog-option-mark" aria-hidden="true">
                    {pressed && <Check size={12} />}
                  </span>
                  <span>
                    {option.title ?? String(option.value)}
                    {option.description && <small>{option.description}</small>}
                  </span>
                </button>
              );
            })}
          </div>
        )}
        {showText && (
          <div className="dialog-answer-row">
            <label htmlFor="dialog-answer">
              {choice ? t("answerOrCustom") : t("answer")}
            </label>
            <textarea
              id="dialog-answer"
              value={answer}
              onChange={(event) => {
                onAnswer(event.target.value);
                // A picked option and a typed answer are one answer, not two:
                // typing replaces a single selection instead of contradicting
                // it. Multiple choice keeps both and sends them together.
                if (!multiple && !comment && event.target.value.trim())
                  setSelected([]);
              }}
              autoFocus={!choice}
              rows={1}
              placeholder={ui.suggest ?? t("answerPlaceholder")}
              // Enter sends and Shift+Enter breaks the line, matching the
              // composer. Touch keyboards keep the newline: they have no Shift,
              // so Enter is the only way to write a second line there.
              onKeyDown={(event) => {
                if (
                  event.key !== "Enter" ||
                  event.shiftKey ||
                  isMobileViewport() ||
                  event.nativeEvent.isComposing ||
                  event.nativeEvent.keyCode === 229
                )
                  return;
                event.preventDefault();
                submit();
              }}
              aria-keyshortcuts="Shift+Enter"
            />
          </div>
        )}
      </div>
      {!clickSubmits && (
        <div className="dialog-actions">
          <button type="button" onClick={onCancel} disabled={busy}>
            {t("cancel")}
          </button>
          <button
            type="button"
            className="primary"
            disabled={busy || !canSubmit}
            onClick={() => submit()}
          >
            {t("submit")}
          </button>
        </div>
      )}
    </div>
  );
}

/**
 * Seconds left on the plugin's own deadline, or `null` when the request has
 * none. Counting starts when this browser sees the request, which is also when
 * the plugin starts its clock. The number is a reading aid, never the
 * authority: the plugin closes the request when its own deadline expires, so a
 * reload that restarts this display cannot extend a question's life.
 */
function useDialogCountdown(dialog: UiDialog) {
  const seconds = dialog.ui.timeout ?? dialog.timeout ?? 0;
  const started = useRef(Date.now());
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!seconds) return;
    return startVisibleInterval(1000, () => setNow(Date.now()));
  }, [seconds]);
  if (!seconds) return null;
  const remaining = Math.max(
    0,
    seconds - Math.floor((now - started.current) / 1000),
  );
  return { remaining, total: seconds };
}

function formatCountdown(seconds: number) {
  const minutes = Math.floor(seconds / 60);
  return `${minutes}:${String(seconds % 60).padStart(2, "0")}`;
}

function groupModels(models: ModelDescriptor[]): [string, ModelDescriptor[]][] {
  const order: string[] = [];
  const map = new Map<string, ModelDescriptor[]>();
  for (const model of models) {
    const list = map.get(model.provider);
    if (list) list.push(model);
    else {
      order.push(model.provider);
      map.set(model.provider, [model]);
    }
  }
  return order.map((provider) => [provider, map.get(provider) ?? []]);
}

function Dropdown({
  label,
  className,
  disabled = false,
  align = "start",
  trigger,
  children,
}: {
  label: string;
  className?: string;
  disabled?: boolean;
  align?: "start" | "end";
  trigger: ReactNode;
  children: ReactNode;
}) {
  const [open, setOpen] = useState(false);
  const anchor = useRef<HTMLDivElement | null>(null);
  const popover = useRef<HTMLDivElement | null>(null);
  const [position, setPosition] = useState({ top: 0, left: 0, width: 220 });
  useEffect(() => {
    if (!open) return;
    const closeOnPointer = (event: PointerEvent) => {
      const target = event.target as Element;
      if (
        !target.closest("[data-dropdown]") &&
        !target.closest(".dropdown-popover")
      )
        setOpen(false);
    };
    const closeOnEscape = (event: KeyboardEvent) => {
      if (event.key === "Escape") setOpen(false);
    };
    const closeOnScroll = () => setOpen(false);
    document.addEventListener("pointerdown", closeOnPointer);
    document.addEventListener("keydown", closeOnEscape);
    window.addEventListener("resize", closeOnScroll);
    return () => {
      document.removeEventListener("pointerdown", closeOnPointer);
      document.removeEventListener("keydown", closeOnEscape);
      window.removeEventListener("resize", closeOnScroll);
    };
  }, [open]);
  useEffect(() => {
    if (!open) return;
    const frame = requestAnimationFrame(() => {
      const box = anchor.current?.getBoundingClientRect();
      const menu = popover.current;
      if (!box || !menu) return;
      const width = Math.max(box.width, 224);
      const height = menu.getBoundingClientRect().height;
      const viewportBottom = window.innerHeight - 8;
      const below = box.bottom + 6;
      const top =
        below + height <= viewportBottom
          ? below
          : Math.max(8, box.top - height - 6);
      const left = align === "end" ? box.right - width : box.left;
      setPosition({
        top: Math.min(top, Math.max(8, viewportBottom - height)),
        left: Math.max(8, Math.min(left, window.innerWidth - width - 8)),
        width,
      });
    });
    return () => cancelAnimationFrame(frame);
  }, [align, open]);
  function toggle() {
    if (!open && anchor.current) {
      const box = anchor.current.getBoundingClientRect();
      const width = Math.max(box.width, 224);
      const left = align === "end" ? box.right - width : box.left;
      setPosition({
        top: Math.max(8, Math.min(box.bottom + 6, window.innerHeight - 220)),
        left: Math.max(8, Math.min(left, window.innerWidth - width - 8)),
        width,
      });
    }
    setOpen((value) => !value);
  }
  return (
    <div className="dropdown-anchor" data-dropdown ref={anchor}>
      <button
        type="button"
        className={className}
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-label={label}
        title={label}
        disabled={disabled}
        onClick={toggle}
      >
        {trigger}
      </button>
      {open &&
        createPortal(
          <div
            ref={popover}
            className="dropdown-popover"
            role="listbox"
            aria-label={label}
            onClick={(event) => {
              if ((event.target as Element).closest('[role="option"]')) {
                setOpen(false);
              }
            }}
            style={{
              position: "fixed",
              top: position.top,
              left: position.left,
              width: position.width,
            }}
          >
            {children}
          </div>,
          document.body,
        )}
    </div>
  );
}

function ModelPicker({
  language,
  runtime,
  modelName,
  models,
  supported,
  pending,
  className = "composer-model",
  icon,
  onSelect,
  onRuntime,
}: {
  language: Language;
  runtime: RuntimeState | null;
  modelName?: string;
  models: ModelDescriptor[];
  supported: Set<string>;
  pending: boolean;
  className?: string;
  icon?: ReactNode;
  onSelect: (model: ModelDescriptor) => void;
  onRuntime?: () => void;
}) {
  const t = (key: MessageKey) => translate(language, key);
  const currentKey = runtime?.modelId
    ? modelKey({ id: runtime.modelId, provider: runtime.provider })
    : "";
  return (
    <Dropdown
      label={t("chooseModel")}
      className={className}
      disabled={!supported.has("set_model") || pending || models.length === 0}
      trigger={
        <>
          {icon}
          <span>{modelName ?? t("model")}</span>
          <ChevronDown size={11} />
        </>
      }
    >
      {onRuntime && (
        <button
          type="button"
          role="option"
          aria-selected={false}
          aria-label={t("runtimeSettings")}
          className="dropdown-item slim-model-runtime"
          onClick={onRuntime}
        >
          <span className="slim-model-runtime-label">
            <SlidersHorizontal size={14} aria-hidden="true" />
            {t("runtimeSettings")}
          </span>
          <span className="slim-model-runtime-hint">
            {language === "zh" ? "默认模型与工具" : "Defaults & tools"}
          </span>
        </button>
      )}
      {models.length === 0 ? (
        <p className="dropdown-empty muted">{t("noModels")}</p>
      ) : (
        groupModels(models).map(([provider, entries]) => (
          <div className="dropdown-group" key={provider}>
            <div className="dropdown-group-label">{provider}</div>
            {entries.map((entry) => {
              const key = modelKey(entry);
              const selected = key === currentKey;
              return (
                <button
                  key={key}
                  role="option"
                  aria-selected={selected}
                  className="dropdown-item"
                  onClick={() => onSelect(entry)}
                >
                  <span>{entry.name}</span>
                  {selected && <Check size={13} />}
                </button>
              );
            })}
          </div>
        ))
      )}
    </Dropdown>
  );
}

function ThinkingPicker({
  language,
  runtime,
  displayLevel,
  levels,
  supported,
  pending,
  className = "composer-thinking",
  icon,
  onSelect,
}: {
  language: Language;
  runtime: RuntimeState | null;
  displayLevel?: string | null;
  levels: string[];
  supported: Set<string>;
  pending: boolean;
  className?: string;
  icon?: ReactNode;
  onSelect: (level: string) => void;
}) {
  const t = (key: MessageKey) => translate(language, key);
  const current = normalizeLevel(runtime?.thinkingLevel);
  const labelLevel = normalizeLevel(displayLevel);
  return (
    <Dropdown
      label={t("chooseThinking")}
      className={className}
      disabled={
        !supported.has("set_thinking_level") || pending || levels.length === 0
      }
      trigger={
        <>
          {icon}
          <span>
            {labelLevel ? valueLabel(language, labelLevel) : t("thinkingLevel")}
          </span>
          <ChevronDown size={11} />
        </>
      }
    >
      {levels.length === 0 ? (
        <p className="dropdown-empty muted">{t("noModels")}</p>
      ) : (
        levels.map((level) => {
          const selected = level === current;
          return (
            <button
              key={level}
              role="option"
              aria-selected={selected}
              className="dropdown-item"
              onClick={() => onSelect(level)}
            >
              <span>{valueLabel(language, level)}</span>
              {selected && <Check size={13} />}
            </button>
          );
        })
      )}
    </Dropdown>
  );
}

function ImagePreview({
  image,
  language,
}: {
  image: ImageBlock;
  language: Language;
}) {
  const project = useContext(ProjectImageContext);
  const source = projectImageSource(
    image.url ??
      (image.data
        ? image.data.startsWith("data:")
          ? image.data
          : `data:${image.mimeType || "image/png"};base64,${image.data}`
        : ""),
    project,
  );
  const isSafeImage =
    source.startsWith("data:image/") ||
    source.startsWith("/") ||
    source.startsWith("https://") ||
    source.startsWith("http://");
  if (
    !source ||
    !isSafeImage ||
    (image.mimeType && !image.mimeType.startsWith("image/"))
  )
    return null;
  return (
    <figure className="transcript-image">
      <ZoomableImage src={source} alt={image.alt ?? ""} language={language} />
    </figure>
  );
}

function ImageColdEntry({
  row,
  language,
  onLoad,
  pending,
}: {
  row: Extract<Row, { kind: "image" }>;
  language: Language;
  onLoad?: (row: Extract<Row, { kind: "image" }>) => void;
  pending?: boolean;
}) {
  const t = (key: MessageKey) => translate(language, key);
  return (
    <figure className="transcript-image image-cold">
      <button
        type="button"
        className="image-cold-entry"
        onClick={() => void onLoad?.(row)}
        disabled={pending || !onLoad}
        aria-label={t("imageColdLoad")}
        title={t("imageColdLoad")}
      >
        {pending ? (
          <Loader2 size={14} className="spin" aria-hidden="true" />
        ) : (
          <Image size={14} aria-hidden="true" />
        )}
      </button>
    </figure>
  );
}

const RowView = memo(function RowView({
  row,
  language,
  todoHistory,
  groupedTools,
  onSpeak,
  readingRowId,
  onFork,
  onEdit,
  editPending,
  forkPending,
  onRewind,
  rewindPending,
  assistantStreamRevision,
  thinkingStreaming,
  onLoadColdImage,
  coldImagePending,
}: {
  row: Row;
  language: Language;
  todoHistory?: ToolRow[];
  groupedTools?: ToolRow[];
  onSpeak?: (rowId: string, text: string) => void;
  readingRowId?: string | null;
  onFork?: (entryId: string) => void;
  onEdit?: (row: Extract<Row, { kind: "text" }>) => void;
  editPending?: boolean;
  forkPending?: boolean;
  onRewind?: (entryId: string) => void;
  rewindPending?: boolean;
  /** Changes when a streaming assistant turn starts or ends. */
  assistantStreamRevision?: number;
  thinkingStreaming?: boolean;
  onLoadColdImage?: (row: Extract<Row, { kind: "image" }>) => void;
  coldImagePending?: boolean;
}) {
  const t = (key: MessageKey) => translate(language, key);
  if (row.kind === "boundary") return null;
  if (row.kind === "note") {
    if (row.goalWait)
      return <GoalWaitNotice wait={row.goalWait} language={language} />;
    if (row.goalDispatch) {
      const { label, title } = row.goalDispatch;
      return (
        <details className="thinking-row goal-dispatch-notice">
          <summary>
            <Target size={13} aria-hidden="true" />
            <span>{t(label)}</span>
            {title && <span className="goal-dispatch-title">{title}</span>}
            <ChevronDown
              size={13}
              className="goal-dispatch-chevron"
              aria-hidden="true"
            />
          </summary>
          <div className="prose goal-dispatch-detail">{row.text}</div>
        </details>
      );
    }
    const values = row.translation?.values;
    const isRunStatus =
      row.translation?.key === "liveRun" ||
      row.translation?.key === "restoredRun";
    if (isHiddenCompletionNote(row)) return null;
    return (
      <p className={`transcript-note muted${isRunStatus ? " run-status" : ""}`}>
        {row.translation
          ? translate(
              language,
              row.translation.key,
              values?.outcome
                ? {
                    ...values,
                    outcome: valueLabel(language, String(values.outcome)),
                    ...(values.aborted
                      ? {
                          aborted: ` · ${valueLabel(language, String(values.aborted))}`,
                        }
                      : {}),
                  }
                : values,
            )
          : row.text}
      </p>
    );
  }

  if (row.kind === "image") {
    if (row.released || (!row.image.url && !row.image.data))
      return (
        <ImageColdEntry
          row={row}
          language={language}
          onLoad={onLoadColdImage}
          pending={coldImagePending}
        />
      );
    return <ImagePreview image={row.image} language={language} />;
  }
  if (row.kind === "thinking") {
    // Thinking stays collapsed while it streams; an opened row follows new
    // text and keeps long output scrollable in place.
    if (thinkingStreaming)
      return <StreamingThinkingRow text={row.text} language={language} t={t} />;
    return <ThinkingRow text={row.text} language={language} t={t} />;
  }

  if (row.kind === "tool")
    return (
      <ToolRowView
        row={row}
        language={language}
        todoHistory={todoHistory}
        groupedTools={groupedTools}
      />
    );

  return (
    <MessageRow
      row={row}
      language={language}
      onSpeak={onSpeak}
      reading={readingRowId === row.id}
      onFork={onFork}
      onEdit={onEdit}
      editPending={editPending}
      forkPending={forkPending}
      onRewind={onRewind}
      rewindPending={rewindPending}
      streaming={thinkingStreaming}
      streamKey={`${row.id}:${assistantStreamRevision ?? 0}`}
    />
  );
});

function ThinkingRow({
  text,
  language,
  t,
}: {
  text: string;
  language: Language;
  t: (key: MessageKey) => string;
}) {
  const [open, setOpen] = useState(false);
  return (
    <details
      className="thinking-row"
      open={open}
      onToggle={(event) => setOpen(event.currentTarget.open)}
    >
      <summary>
        <Sparkles size={13} /> {t("thinking")}
      </summary>
      {open ? <MarkdownBody text={text} language={language} /> : null}
    </details>
  );
}

function StreamingThinkingRow({
  text,
  language,
  t,
}: {
  text: string;
  language: Language;
  t: (key: MessageKey) => string;
}) {
  const viewportRef = useRef<HTMLDivElement>(null);
  const detailsRef = useRef<HTMLDetailsElement>(null);
  const followingRef = useRef(true);
  // Streamed text updates the closed row in place without forcing it open.
  // An expanded row follows new text at the bottom unless the reader scrolled
  // up; returning to the bottom resumes following.
  useLayoutEffect(() => {
    const node = viewportRef.current;
    if (!detailsRef.current?.open || !node || !followingRef.current) return;
    node.scrollTop = node.scrollHeight;
  }, [text]);
  return (
    <details ref={detailsRef} className="thinking-row thinking-row-streaming">
      <summary>
        <Sparkles size={13} /> {t("thinking")}
      </summary>
      <div
        ref={viewportRef}
        className="thinking-row-viewport"
        onScroll={(event) => {
          const node = event.currentTarget;
          followingRef.current =
            node.scrollHeight - node.scrollTop - node.clientHeight < 24;
        }}
      >
        <MarkdownBody text={text} language={language} />
      </div>
    </details>
  );
}

function ToolRowView({
  row,
  language,
  todoHistory,
  groupedTools,
  nested = false,
}: {
  row: ToolRow;
  language: Language;
  todoHistory?: ToolRow[];
  groupedTools?: ToolRow[];
  /** Rendered inside a grouped card; keep its detail block flush. */
  nested?: boolean;
}) {
  const expansion = useToolExpansion();
  const [historyOpen, setHistoryOpen] = useState(false);
  const t = (key: MessageKey) => translate(language, key);
  const history = todoHistory?.length ? (
    <details
      className="todo-history"
      open={historyOpen}
      onToggle={(event) => setHistoryOpen(event.currentTarget.open)}
    >
      <summary>
        {translate(language, "todoEarlierUpdates", {
          count: todoHistory.length,
        })}
      </summary>
      {todoHistory.map((previous) => (
        <ToolRowView key={previous.id} row={previous} language={language} />
      ))}
    </details>
  ) : null;
  const grouped = groupedTools?.length ? true : null;
  const delegation =
    isDelegationTool(row.name) && !row.images?.length
      ? delegationInfo(row.args, row.result)
      : null;
  if (delegation)
    return (
      <DelegationCard
        expansion={expansion}
        row={row}
        info={delegation}
        language={language}
        timing={
          row.timing && <ToolElapsed timing={row.timing} language={language} />
        }
      />
    );
  const ask = isAskTool(row.name) ? askInfo(row.args, row.result) : null;
  if (ask)
    return (
      <AskCard
        expansion={expansion}
        row={row}
        info={ask}
        language={language}
        timing={
          row.timing && <ToolElapsed timing={row.timing} language={language} />
        }
      />
    );
  const plan = isPlanTool(row.name) ? planInfo(row.args, row.result) : null;
  if (plan)
    return (
      <PlanCard
        expansion={expansion}
        row={row}
        plan={plan}
        language={language}
      />
    );
  const todos = isTodoTool(row.name) ? todoInfo(row.result) : null;
  if (todos)
    return (
      <TodoCard
        expansion={expansion}
        row={row}
        todo={todos}
        language={language}
        history={history}
      />
    );
  if (grouped)
    return (
      <GroupedToolCard
        expansion={expansion}
        row={row}
        members={groupedTools!}
        language={language}
      />
    );
  if (isShellTool(row.name))
    return (
      <ShellCard
        expansion={expansion}
        row={row}
        language={language}
        nested={nested}
      />
    );
  const edits = editInfo(row.name, row.args);
  if (edits)
    return (
      <EditCard
        expansion={expansion}
        row={row}
        edits={edits}
        language={language}
      />
    );
  const resultKind = toolResultSummaryKind(row.name);
  const resultMetadata = row.status === "done" && resultKind
    ? toolResultMetadata(row.name, resultKind, row.result)
    : undefined;
  const formatMetadata = (metadata: NonNullable<typeof resultMetadata>) => {
    if (metadata.key === "toolHttpStatus")
      return translate(language, metadata.key, { code: metadata.code });
    const key = metadata.count !== 1
      ? metadata.key
      : metadata.key === "toolEntryCount" ? "toolSingleEntry" : "toolSingleMatch";
    return translate(language, key, { count: metadata.count });
  };
  const extension = extensionToolPresentation(row.name);
  const resultRecord = row.result && typeof row.result === "object" && !Array.isArray(row.result)
    ? row.result as Record<string, unknown>
    : undefined;
  const envelope = Array.isArray(resultRecord?.content);
  const resultDetails = extension?.group && envelope ? resultRecord?.details : undefined;
  const resultText = (
    resultKind || (extension && envelope)
      ? readOutput(row.result)
      : typeof row.result === "string"
        ? row.result
        : extension && row.result != null && !row.images?.length
          ? safeJson(row.result)
          : null
  );
  const formattedJson = resultText ? formattedToolJson(resultText) : undefined;
  const isRead = fileToolKind(row.name) === "read";
  const readResultText =
    isRead && row.status !== "error" ? readOutput(row.result) : null;
  const readPath = isRead ? pathOfArgs(row.args) : "";
  const toolName = row.name.trim().toLowerCase().replace(/^functions\./, "");
  const grep = row.status === "done" && (toolName === "grep" || toolName === "rg") && resultText && !formattedJson
    ? parseGrepOutput(resultText)
    : null;
  const grepPattern = grep && row.args && typeof row.args === "object" && "pattern" in row.args
    ? row.args.pattern
    : undefined;
  const readRange = readResultText && toolName === "read" ? nativeReadRange(row.args, readResultText) : undefined;
  const showReadImages =
    isRead && row.status !== "error" && !!row.images?.length;
  const filename = readPath.split(/[\\/]/).pop();
  const images = row.images?.map((image, index) => (
    <ImagePreview
      key={`${row.id}-image-${index}`}
      image={showReadImages && !image.alt ? { ...image, alt: filename } : image}
      language={language}
    />
  ));
  const summary = row.presentation
    ? { summaryLabel: row.presentation, target: "" }
    : toolSummary(row.name, row.args, row.status, language);
  const outputHeading = (resultKind === "search" ? "toolMatches" : resultKind === "directory" ? "toolDirectoryContents" : resultKind === "page" ? "toolPageExcerpt" : undefined) ??
    (formattedJson ? "toolStructuredOutput" : "output");
  return (
    <>
      <ToolDisclosure
        expansion={expansion}
        toolName={row.name}
        {...summary}
        className={nested ? "nested-tool-card" : ""}
        targetIsPath={Boolean(fileToolKind(row.name) && readPath)}
        status={row.status}
        language={language}
        meta={resultMetadata && formatMetadata(resultMetadata)}
        timing={
          row.timing && <ToolElapsed timing={row.timing} language={language} />
        }
      >
        <div className="tool-detail">
          <NativeToolBlocks blocks={row.presentationBlocks} />
          {!showReadImages && (
            readResultText !== null ? (
              <ReadCode path={readPath} text={readResultText} range={readRange} language={language} />
            ) : (
              <ToolOutputPane title={t(outputHeading)}>
                {resultText !== null && resultText.trim() ? (
                  grep ? (
                    <GrepResult result={grep} query={typeof grepPattern === "string" ? grepPattern : ""} />
                  ) : formattedJson && extension ? (
                    <StructuredToolResult text={formattedJson} language={language} />
                  ) : !formattedJson && isMarkdownText(resultText) ? (
                    <MarkdownBody text={resultText} language={language} />
                  ) : (
                    <pre className="tool-result-pre">{formattedJson ?? resultText}</pre>
                  )
                ) : resultText === null && row.result !== undefined &&
                    (!extension || !envelope || (!row.images?.length && resultDetails == null)) ? (
                  <pre>{safeJson(row.result)}</pre>
                ) : !images?.length && (
                  <pre className="muted">{t("noOutput")}</pre>
                )}
                {images}
              </ToolOutputPane>
            )
          )}
          {resultDetails != null && (
            <ToolDetailDisclosure label={t("toolResultDetails")}>
              <pre className="tool-arguments">{safeJson(resultDetails)}</pre>
            </ToolDetailDisclosure>
          )}
          {row.args !== undefined && (
            <ToolDetailDisclosure
              label={t("toolCallArguments")}
            >
              <pre className="tool-arguments">{safeJson(row.args)}</pre>
            </ToolDetailDisclosure>
          )}
          {history}
        </div>
      </ToolDisclosure>
      {showReadImages && (
        <div className="read-image-previews">
          {images}
          {readResultText?.trim() && (
            <p className="read-image-caption">{readResultText}</p>
          )}
        </div>
      )}
    </>
  );
}

function MessageRow({
  row,
  language,
  onSpeak,
  reading,
  onFork,
  onEdit,
  editPending = false,
  forkPending,
  onRewind,
  rewindPending,
  streaming = false,
  streamKey = "",
}: {
  row: Extract<Row, { kind: "text" }>;
  language: Language;
  onSpeak?: (rowId: string, text: string) => void;
  reading?: boolean;
  onFork?: (entryId: string) => void;
  onEdit?: (row: Extract<Row, { kind: "text" }>) => void;
  /** The host cannot rewind right now (a run is active or a mutation is pending). */
  editPending?: boolean;
  forkPending?: boolean;
  onRewind?: (entryId: string) => void;
  rewindPending?: boolean;
  streaming?: boolean;
  streamKey?: string;
}) {
  const t = (key: MessageKey) => translate(language, key);
  const [copiedMarkdown, setCopiedMarkdown] = useState(false);
  const [copyMarkdownFailed, setCopyMarkdownFailed] = useState(false);
  const copyLabel = t(
    copiedMarkdown
      ? "copied"
      : copyMarkdownFailed
        ? "copyFailed"
        : row.role === "user"
          ? "copyPrompt"
          : "copyMarkdown",
  );

  async function copyMarkdown() {
    const copied = await writeClipboardText(row.text);
    setCopiedMarkdown(copied);
    setCopyMarkdownFailed(!copied);
    window.setTimeout(() => {
      setCopiedMarkdown(false);
      setCopyMarkdownFailed(false);
    }, 1600);
  }

  return (
    <article className={`message ${row.role}`}>
      <div className="message-heading">
        {row.role === "assistant" && <Mark />}
        <strong>{row.role === "assistant" ? "rpi" : t("you")}</strong>
      </div>
      <div className="message-body">
        {row.role === "assistant" ? (
          <MarkdownBody
            key={streaming ? streamKey : undefined}
            text={row.text}
            language={language}
            streaming={streaming}
          />
        ) : (
          <UserMessageBody text={row.text} language={language} />
        )}
      </div>
      <div className="message-actions">
        <button
          type="button"
          className="message-copy message-copy-markdown message-action-icon"
          onClick={() => void copyMarkdown()}
          aria-label={copyLabel}
          title={copyLabel}
        >
          {copiedMarkdown ? <Check size={14} /> : <Copy size={14} />}
        </button>
        {row.role === "user" && onEdit && (
          <button
            type="button"
            className="message-copy message-copy-markdown message-action-icon message-edit"
            // Editing rewinds the branch to this prompt's parent and re-sends
            // it, so it needs a native entry and a known branch point.
            disabled={!row.entryId || row.parentId === undefined || editPending}
            onClick={() => onEdit(row)}
            aria-label={t("editPrompt")}
            title={
              row.parentId === undefined
                ? t("editPromptUnavailable")
                : t("editPrompt")
            }
          >
            <SquarePen size={14} />
          </button>
        )}
        {(row.role === "assistant" || onFork) && (
          <button
            type="button"
            className="message-copy message-copy-markdown message-action-icon"
            disabled={!row.entryId || forkPending || !onFork}
            onClick={() => row.entryId && onFork?.(row.entryId)}
            aria-label={t("forkHere")}
            title={t("forkHere")}
          >
            <GitBranch size={14} />
          </button>
        )}
        {(row.role === "assistant" || (row.role === "user" && row.entryId)) &&
          onRewind && (
            <button
              type="button"
              className="message-copy message-copy-markdown message-action-icon"
              disabled={!row.entryId || rewindPending}
              onClick={() => row.entryId && onRewind(row.entryId)}
              aria-label={t("rewindHere")}
              title={t("rewindHere")}
            >
              <RotateCcw size={14} />
            </button>
          )}
        {row.role === "assistant" && (
          <button
            type="button"
            className="message-copy message-copy-markdown message-action-icon"
            disabled={streaming && !reading}
            onClick={() => onSpeak?.(row.id, row.text)}
            aria-label={reading ? t("stopReading") : t("readAloud")}
            title={
              streaming && !reading
                ? t("readAloudWhenReady")
                : t(reading ? "stopReading" : "readAloud")
            }
          >
            {reading ? <VolumeX size={14} /> : <Volume2 size={14} />}
          </button>
        )}
      </div>
    </article>
  );
}

const extensionGroupLabels = {
  office: "toolGroupOffice",
  workflow: "toolGroupWorkflow",
  connection: "toolGroupConnection",
  messaging: "toolGroupMessaging",
  diagnostics: "toolGroupDiagnostics",
} as const satisfies Record<ExtensionToolGroup, MessageKey>;

function groupedExtensionSummary(tools: ToolRow[], language: Language) {
  const counts = new Map<ExtensionToolGroup, number>();
  for (const tool of tools) {
    const group = extensionToolPresentation(tool.name)?.group;
    if (group) counts.set(group, (counts.get(group) ?? 0) + 1);
  }
  return [...counts]
    .map(([group, count]) =>
      translate(language, extensionGroupLabels[group], { count }),
    )
    .join(" · ");
}

function GroupedToolCard({
  expansion,
  row,
  members,
  language,
}: {
  expansion: ToolExpansion;
  row: ToolRow;
  members: ToolRow[];
  language: Language;
}) {
  const t = (key: MessageKey, values?: Record<string, string | number>) =>
    translate(language, key, values);
  const all = [row, ...members];
  const command = isShellTool(row.name)
    ? shellCommand(row.args).command
    : "";
  const secondary =
    groupedExtensionSummary(all, language) ||
    (command
      ? t("toolRunCommand")
      : toolSummary(row.name, row.args, row.status, language).action);
  // The run's own clock: a live member keeps ticking, finished members add up.
  const running = all.find((member) => member.timing?.running)?.timing;
  const timing =
    running ??
    (all.some((member) => member.timing)
      ? {
          elapsedMs: all.reduce(
            (total, member) => total + elapsedMs(member.timing ?? ZERO_TIMING),
            0,
          ),
          running: false,
          receivedAt: 0,
        }
      : undefined);
  // Every member keeps its own disclosure inside the group, so expanding the
  // group never hides a call's arguments or result behind its neighbours.
  return (
    <ToolDisclosure
      expansion={expansion}
      toolName={row.name}
      className="grouped-tool-card"
      status={row.status}
      language={language}
      summaryLabel={t("toolProcessDone", { count: all.length })}
      target={secondary}
      targetIsProse
      timing={timing && <ToolElapsed timing={timing} language={language} />}
    >
      <div className="tool-detail grouped-tool-detail">
        <ol className="grouped-tools">
          {all.map((member) => (
            <li key={member.id} className="grouped-tool-item">
              <ToolRowView row={member} language={language} nested />
            </li>
          ))}
        </ol>
      </div>
    </ToolDisclosure>
  );
}

function PlanCard({
  expansion,
  row,
  plan,
  language,
}: {
  expansion: ToolExpansion;
  row: ToolRow;
  plan: PlanInfo;
  language: Language;
}) {
  const t = (key: MessageKey, values?: Record<string, string | number>) =>
    translate(language, key, values);
  const dag = plan.nodes.length > 0;
  return (
    <ToolDisclosure
      expansion={expansion}
      toolName={row.name}
      className="plan-card"
      status={row.status}
      language={language}
      meta={
        dag
          ? t("planNodesDone", {
              done: plan.done,
              total: plan.nodes.length,
            })
          : plan.active
            ? t("planActive")
            : t("planDone")
      }
      timing={
        row.timing && <ToolElapsed timing={row.timing} language={language} />
      }
    >
      <div className="tool-detail plan-detail">
        {plan.outline.length > 0 && !dag && (
          <ol className="plan-outline">
            {plan.outline.map((step, index) => (
              <li key={`${index}-${step.slice(0, 16)}`}>
                <span className="plan-outline-index">{index + 1}</span>
                <span>{step}</span>
              </li>
            ))}
          </ol>
        )}
        {dag && (
          <ol className="plan-dag">
            {plan.nodes.map((node) => (
              <li
                key={node.id}
                className={`plan-dag-node plan-dag-${node.status}`}
              >
                <span
                  className="plan-dag-status"
                  title={valueLabel(language, node.status)}
                >
                  {node.status === "running" ? (
                    <Loader2 size={12} className="spin" aria-hidden="true" />
                  ) : node.status === "done" ? (
                    <Check size={12} aria-hidden="true" />
                  ) : node.status === "failed" ? (
                    <AlertTriangle size={12} aria-hidden="true" />
                  ) : (
                    <span className="plan-dag-mark" aria-hidden="true" />
                  )}
                  <span className="sr-only">
                    {valueLabel(language, node.status)}
                  </span>
                </span>
                <span className="plan-dag-body">
                  <code className="plan-dag-id">{node.id}</code>
                  {node.task && (
                    <span className="plan-dag-task" title={node.task}>
                      {node.task}
                    </span>
                  )}
                  {node.deps.length > 0 && (
                    <span className="plan-dag-deps">
                      <span className="sr-only">{t("planNodeDeps")}</span>
                      {node.deps.map((dep) => (
                        <code key={dep} className="plan-dag-dep">
                          {dep}
                        </code>
                      ))}
                    </span>
                  )}
                  {node.status === "failed" && node.result && (
                    <span className="plan-dag-result">{node.result}</span>
                  )}
                </span>
              </li>
            ))}
          </ol>
        )}
        {!dag && <MarkdownBody text={plan.plan} language={language} />}
      </div>
    </ToolDisclosure>
  );
}

function TodoCard({
  expansion,
  row,
  todo,
  language,
  history,
}: {
  expansion: ToolExpansion;
  row: ToolRow;
  todo: TodoInfo;
  language: Language;
  history?: ReactNode;
}) {
  const t = (key: MessageKey, values?: Record<string, string | number>) =>
    translate(language, key, values);
  const { items, done, total } = todo;
  return (
    <ToolDisclosure
      expansion={expansion}
      toolName={row.name}
      className="todo-card"
      status={row.status}
      doneLabel={t("todoCallDone")}
      language={language}
      meta={t("todoDone", { done, total })}
      timing={
        row.timing && <ToolElapsed timing={row.timing} language={language} />
      }
    >
      <div className="tool-detail todo-detail">
        {items.length > 0 && items.length < total && (
          <p className="muted todo-scope">
            {t("todoListed", { shown: items.length, total })}
          </p>
        )}
        {items.length === 0 && (
          <p
            className={`muted ${total > 0 ? "todo-summary-only" : "todo-empty"}`}
          >
            {t(total > 0 ? "todoSummaryOnly" : "todoEmpty")}
          </p>
        )}
        {items.length > 0 && (
          <ul className="todo-list">
            {items.map((item, index) => (
              <li
                key={`${index}-${item.text.slice(0, 16)}`}
                className={
                  item.done ? "done" : item.inProgress ? "in-progress" : ""
                }
              >
                <span className="todo-check" aria-hidden="true">
                  {item.done ? (
                    <Check size={12} />
                  ) : item.inProgress ? (
                    <Loader2 size={12} className="spin" />
                  ) : null}
                </span>
                <span>
                  <span className="sr-only">
                    {t(
                      item.done
                        ? "todoCompleted"
                        : item.inProgress
                          ? "todoInProgress"
                          : "todoPending",
                    )}
                    {": "}
                  </span>
                  {item.text}
                </span>
              </li>
            ))}
          </ul>
        )}
        {history}
      </div>
    </ToolDisclosure>
  );
}

function editLines(text: string): string[] {
  return text ? text.replace(/\r\n/g, "\n").replace(/\n$/, "").split("\n") : [];
}

function EditCard({
  expansion,
  row,
  edits,
  language,
}: {
  expansion: ToolExpansion;
  row: ToolRow;
  edits: EditInfo;
  language: Language;
}) {
  const t = (key: MessageKey, values?: Record<string, string | number>) =>
    translate(language, key, values);
  const added = edits.edits.reduce(
    (n, edit) => n + editLines(edit.newText).length,
    0,
  );
  const removed = edits.edits.reduce(
    (n, edit) => n + editLines(edit.oldText).length,
    0,
  );
  const summary = toolSummary(row.name, row.args, row.status, language);
  return (
    <ToolDisclosure
      expansion={expansion}
      toolName={row.name}
      {...summary}
      status={row.status}
      language={language}
      className="edit-card"
      targetClassName="edit-summary-path"
      meta={
        <span className="edit-count">
          <span className="add">+{added}</span>
          <span className="remove">−{removed}</span>
        </span>
      }
      timing={
        row.timing && <ToolElapsed timing={row.timing} language={language} />
      }
    >
      <div className="tool-detail edit-detail">
        {edits.path && <div className="edit-path">{edits.path}</div>}
        <div className="edit-content">
          <div className="edit-content-heading">
            <span className="edit-content-label">{t("editDiff")}</span>
            <span className="edit-content-count">
              {t(edits.edits.length === 1 ? "editChange" : "editChanges", {
                count: edits.edits.length,
              })}
            </span>
          </div>
          <div className="edit-content-body">
            {edits.edits.map((edit, index) => {
              const oldLines = editLines(edit.oldText);
              const newLines = editLines(edit.newText);
              return (
                <div
                  className="edit-hunk"
                  key={`${index}-${edit.oldText.slice(0, 12)}-${edit.newText.slice(0, 12)}`}
                >
                  {oldLines.map((line, lineIndex) => (
                    <div className="edit-line remove" key={`o-${lineIndex}`}>
                      <span className="edit-marker" aria-hidden="true">
                        -
                      </span>
                      <code>{line || " "}</code>
                    </div>
                  ))}
                  {newLines.map((line, lineIndex) => (
                    <div className="edit-line add" key={`n-${lineIndex}`}>
                      <span className="edit-marker" aria-hidden="true">
                        +
                      </span>
                      <code>{line || " "}</code>
                    </div>
                  ))}
                </div>
              );
            })}
            {row.result !== undefined && (
              <pre className="edit-result">
                {typeof row.result === "string"
                  ? row.result
                  : safeJson(row.result)}
              </pre>
            )}
          </div>
        </div>
      </div>
    </ToolDisclosure>
  );
}

function ShellCard({
  expansion,
  row,
  language,
  nested = false,
}: {
  expansion: ToolExpansion;
  row: ToolRow;
  language: Language;
  nested?: boolean;
}) {
  const t = (key: MessageKey) => translate(language, key);
  const { command, description, meta } = shellCommand(row.args);
  const { output, exitCode, stderr } = shellResult(row.result);
  const testFailure = row.status === "error" ? playwrightFailure(output) : undefined;
  const metaParts = [
    meta,
    exitCode === undefined ? "" : "exit " + exitCode,
    stderr ? "stderr" : "",
  ].filter(Boolean);
  const [copied, setCopied] = useState(false);
  const [copyFailed, setCopyFailed] = useState(false);
  useEffect(() => {
    if (!copied && !copyFailed) return;
    const timer = window.setTimeout(() => {
      setCopied(false);
      setCopyFailed(false);
    }, 1600);
    return () => window.clearTimeout(timer);
  }, [copied, copyFailed]);
  async function copyCommand() {
    if (!command) return;
    const success = await writeClipboardText(command);
    setCopied(success);
    setCopyFailed(!success);
  }
  return (
    <ToolDisclosure
      expansion={expansion}
      toolName={row.name}
      className={`shell-card${nested ? " nested-tool-card" : ""}`}
      status={row.status}
      language={language}
      target={command || row.name}
      targetClassName="shell-command"
      meta={testFailure
        ? translate(language, "shellTestsFailed", { count: testFailure.count })
        : exitCode !== undefined && exitCode !== 0 ? `exit ${exitCode}` : undefined}
      timing={
        row.timing && <ToolElapsed timing={row.timing} language={language} />
      }
    >
      <div className="tool-detail shell-detail">
        <div className="shell-window">
          <div className="shell-command-heading">
            {command ? (
              <div className="shell-command-text">
                <ShellCommand command={command} language={language} />
              </div>
            ) : (
              <span className="shell-title">{row.name}</span>
            )}
            {command && (
              <button
                type="button"
                className="shell-copy"
                aria-label={t(copied ? "copied" : copyFailed ? "copyFailed" : "copyCommand")}
                title={t(copied ? "copied" : copyFailed ? "copyFailed" : "copyCommand")}
                onClick={() => void copyCommand()}
              >
                {copied ? <Check size={12} aria-hidden="true" /> : <Copy size={12} aria-hidden="true" />}
              </button>
            )}
            {(description || metaParts.length > 0) && (
              <div className="shell-command-context">
                {description && <span className="shell-description">{description}</span>}
                {metaParts.length > 0 && (
                  <span className="shell-meta">{metaParts.join(" · ")}</span>
                )}
              </div>
            )}
          </div>
          <div className="shell-body">
            {testFailure ? (
              <>
                <ShellTestFailure result={testFailure} language={language} />
                <ToolDetailDisclosure label={t("shellTerminalOutput")} className="shell-full-output">
                  <pre className="shell-output">{output}</pre>
                </ToolDetailDisclosure>
              </>
            ) : output ? (
              <pre className="shell-output">{output}</pre>
            ) : (
              <pre className="shell-empty muted">
                {t(row.status === "pending" ? "toolWaitingToStart" : row.status === "running" ? "toolWaitingForOutput" : "noOutput")}
              </pre>
            )}
          </div>
        </div>
      </div>
    </ToolDisclosure>
  );
}

function ToolElapsed({
  timing,
  language,
}: {
  timing: ToolTiming;
  language: Language;
}) {
  const [, tick] = useState(0);
  useEffect(() => {
    if (!timing.running) return;
    return startVisibleInterval(100, () => tick((value) => value + 1));
  }, [timing]);
  const duration = formatToolDuration(timing);
  return (
    <span
      className="tool-elapsed"
      aria-label={translate(language, "toolElapsed", { duration })}
    >
      {duration}
    </span>
  );
}

function RuntimePanel({
  language,
  sessionId,
  supported,
  canAuth,
  runtime,
  onChange,
  onError,
  onModelSelected,
  onThinkingSelected,
  preference,
  onDefaultModelPreference,
  onDefaultThinkingPreference,
  onRestoreNativeDefaults,
  onOAuth,
  onClose,
}: {
  language: Language;
  sessionId: string;
  supported: Set<string>;
  canAuth: boolean;
  runtime: RuntimeState | null;
  onChange: (value: RuntimeState) => void;
  onError: (message: string) => void;
  onModelSelected: ModelSelected;
  onThinkingSelected: (level: string) => void;
  preference: ModelPreference | null;
  onDefaultModelPreference: (
    model: { provider: string; id: string } | null,
  ) => void;
  onDefaultThinkingPreference: (level: string | null) => void;
  onRestoreNativeDefaults: () => void;
  onOAuth?: ProviderOAuth;
  onClose: () => void;
}) {
  const zh = language === "zh";
  const t = (key: MessageKey, values?: Record<string, string | number>) =>
    translate(language, key, values);
  const [models, setModels] = useState<ModelDescriptor[]>([]);
  const [levels, setLevels] = useState<string[]>([]);
  const [catalog, setCatalog] = useState<ToolCatalog | null>(null);
  const [providersOpen, setProvidersOpen] = useState(false);
  const [pending, setPending] = useState("");
  const mounted = useRef(true);
  const settingsRevision = useRef(0);
  const settingsSession = useRef(sessionId);
  settingsSession.current = sessionId;
  useEffect(() => {
    mounted.current = true;
    settingsRevision.current++;
    setPending("");
    setModels([]);
    setLevels([]);
    setCatalog(null);
    return () => {
      mounted.current = false;
      settingsRevision.current++;
    };
  }, [sessionId]);

  useEffect(() => {
    let cancelled = false;
    setLevels([]);
    setCatalog(null);
    void (async () => {
      try {
        const jobs: Promise<void>[] = [];
        if (supported.has("get_available_models"))
          jobs.push(
            api.models(sessionId).then((data) => {
              if (!cancelled) setModels(data.models ?? []);
            }),
          );
        if (supported.has("get_available_thinking_levels"))
          jobs.push(
            api.thinkingLevels(sessionId).then((data) => {
              if (!cancelled) setLevels(data.levels ?? []);
            }),
          );
        if (supported.has("get_available_tools"))
          jobs.push(
            api.tools(sessionId).then((data) => {
              if (!cancelled) setCatalog(data);
            }),
          );
        await Promise.all(jobs);
      } catch (cause) {
        if (!cancelled) onError(errorText(cause));
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [onError, sessionId, supported, runtime?.modelId, runtime?.provider]);

  async function run(
    label: string,
    action: () => Promise<RuntimeState | void>,
    applied?: (state: RuntimeState | void) => void,
  ) {
    setPending(label);
    const revision = settingsRevision.current;
    const current = () =>
      mounted.current &&
      settingsSession.current === sessionId &&
      settingsRevision.current === revision;
    try {
      const next = await action();
      if (current()) {
        applied?.(next);
        if (next) onChange(next);
      }
    } catch (cause) {
      if (current()) onError(errorText(cause));
    } finally {
      if (current()) setPending("");
    }
  }

  const model = models.find(
    (entry) =>
      entry.id === runtime?.modelId && entry.provider === runtime?.provider,
  );
  const level = normalizeLevel(runtime?.thinkingLevel);
  const active = new Set(
    catalog?.effectiveActiveTools ??
      catalog?.activeTools ??
      runtime?.activeTools ??
      [],
  );
  const heading = (
    <div className="panel-heading">
      <h2>{t("runtimeAndContext")}</h2>
      <button
        className="icon-button"
        onClick={onClose}
        aria-label={t("closePanel")}
        title={t("closePanel")}
      >
        <X size={15} />
      </button>
    </div>
  );

  if (providersOpen)
    return (
      <aside className="inspector">
        {heading}
        <ProviderManager
          sessionId={sessionId}
          language={language}
          supported={supported}
          canAuth={canAuth}
          runtime={runtime}
          onModelSelected={onModelSelected}
          onChange={onChange}
          onOAuth={onOAuth}
          onBack={() => setProvidersOpen(false)}
        />
      </aside>
    );

  return (
    <aside className="inspector">
      {heading}
      <button
        type="button"
        className="provider-manager-entry"
        disabled={pending !== ""}
        onClick={() => setProvidersOpen(true)}
      >
        <ShieldCheck size={14} aria-hidden="true" />{" "}
        {zh ? "管理供应商" : "Manage providers"}
      </button>

      <h3 className="panel-heading">{zh ? "本会话" : "This session"}</h3>
      <label htmlFor="model">{zh ? "模型" : "Model"}</label>
      <MenuSelect
        label={zh ? "模型" : "Model"}
        value={
          runtime?.modelId
            ? modelKey({ id: runtime.modelId, provider: runtime.provider })
            : ""
        }
        disabled={
          !supported.has("set_model") || pending !== "" || models.length === 0
        }
        onChange={(value) => {
          const next = models.find((entry) => modelKey(entry) === value);
          if (!next) return;
          const remember = onModelSelected(next);
          void run("model", async () => {
            await commandData(sessionId, "set_model", {
              modelId: next.id,
              provider: next.provider,
            });
            if (!remember()) return;
            return api.runtimeState(sessionId);
          });
        }}
        options={[
          { value: "", label: "—" },
          ...models.map((entry) => ({
            value: modelKey(entry),
            label: `${entry.name} (${entry.provider})`,
          })),
        ]}
      />
      {model?.contextWindow ? (
        <p className="muted">
          {t("context")} {Math.round(model.contextWindow / 1000)}k
        </p>
      ) : null}

      <label htmlFor="thinking">{zh ? "思考深度" : "Thinking level"}</label>
      <MenuSelect
        label={zh ? "思考深度" : "Thinking level"}
        value={level}
        disabled={
          !supported.has("set_thinking_level") ||
          pending !== "" ||
          levels.length === 0
        }
        onChange={(next) =>
          void run("thinking", async () => {
            await commandData(sessionId, "set_thinking_level", { level: next });
            onThinkingSelected(next);
            return api.runtimeState(sessionId);
          })
        }
        options={[
          { value: "", label: "—" },
          ...levels.map((entry) => ({
            value: entry,
            label: valueLabel(language, entry),
          })),
        ]}
      />
      <p className="muted">
        {zh
          ? "成功选择的思考深度会在此浏览器中按项目记住，仅用于未来新会话；已有会话不变。"
          : "Successful thinking level choices are remembered in this browser per project for future new sessions only; existing sessions are unchanged."}
        {preference?.thinkingLevel ? (
          <> {valueLabel(language, preference.thinkingLevel)}</>
        ) : null}
      </p>

      <h3 className="panel-heading">
        {zh ? "新会话默认值" : "New-session defaults"}
      </h3>
      <p className="muted">
        {zh
          ? "默认模型与思考深度只作用于未来新会话，已有会话保持不变。"
          : "The default model and thinking level apply to future new sessions only; existing sessions are unchanged."}
      </p>
      <label htmlFor="default-model">{zh ? "默认模型" : "Default model"}</label>
      <MenuSelect
        label={zh ? "默认模型" : "Default model"}
        value={
          preference?.provider && preference.modelId
            ? modelKey({
                id: preference.modelId,
                provider: preference.provider,
              })
            : ""
        }
        disabled={pending !== "" || models.length === 0}
        onChange={(value) => {
          const next = models.find((entry) => modelKey(entry) === value);
          onDefaultModelPreference(
            next ? { provider: next.provider, id: next.id } : null,
          );
        }}
        options={[
          { value: "", label: zh ? "原生默认" : "Native default" },
          ...models.map((entry) => ({
            value: modelKey(entry),
            label: `${entry.name} (${entry.provider})`,
          })),
        ]}
      />
      <label htmlFor="default-thinking">
        {zh ? "默认思考深度" : "Default thinking level"}
      </label>
      <MenuSelect
        label={zh ? "默认思考深度" : "Default thinking level"}
        value={normalizeLevel(preference?.thinkingLevel)}
        disabled={pending !== "" || levels.length === 0}
        onChange={(next) =>
          onDefaultThinkingPreference(next ? normalizeLevel(next) : null)
        }
        options={[
          { value: "", label: zh ? "默认档位" : "Default level" },
          ...levels.map((entry) => ({
            value: entry,
            label: valueLabel(language, entry),
          })),
        ]}
      />
      <p className="muted">
        {preference?.provider && preference.modelId
          ? `${preference.provider}/${preference.modelId}`
          : zh
            ? "新会话将使用原生默认模型。"
            : "New sessions start with the native default model."}
        {preference?.thinkingLevel
          ? ` · ${valueLabel(language, preference.thinkingLevel)}`
          : ""}
      </p>
      <button
        type="button"
        disabled={
          !preference?.provider &&
          !preference?.modelId &&
          !preference?.thinkingLevel
        }
        onClick={onRestoreNativeDefaults}
      >
        {zh
          ? "恢复原生默认值（仅影响未来新会话）"
          : "Restore native defaults (future sessions only)"}
      </button>

      <h3 className="panel-heading">{zh ? "启用的工具" : "Active tools"}</h3>
      {catalog ? (
        <div className="tool-stack">
          {(catalog.selectableTools ?? catalog.tools).map((tool) => (
            <label key={tool} className="stat-row">
              <span>{tool}</span>
              <input
                type="checkbox"
                checked={active.has(tool)}
                disabled={
                  !supported.has("set_active_tools") ||
                  catalog.toolsEditable === false ||
                  (catalog.toolRevision !== undefined &&
                    active.size === 1 &&
                    active.has(tool)) ||
                  pending !== ""
                }
                onChange={(event) => {
                  const next = new Set(active);
                  if (event.target.checked) next.add(tool);
                  else next.delete(tool);
                  const revision = settingsRevision.current;
                  void run("tools", async () => {
                    try {
                      await commandData(sessionId, "set_active_tools", {
                        tools: [...next],
                        expectedToolRevision: catalog.toolRevision,
                      });
                    } finally {
                      // A rejected write may mean another client replaced a tool.
                      if (
                        mounted.current &&
                        settingsRevision.current === revision
                      ) {
                        const fresh = await api.tools(sessionId);
                        if (
                          mounted.current &&
                          settingsRevision.current === revision
                        )
                          setCatalog(fresh);
                      }
                    }
                    return api.runtimeState(sessionId);
                  });
                }}
              />
            </label>
          ))}
        </div>
      ) : (
        <p className="muted">{t("noToolCatalog")}</p>
      )}
      {pending && (
        <p className="muted">
          <Loader2 size={12} className="spin" /> {t("applying")}
        </p>
      )}
    </aside>
  );
}

/**
 * The session details sheet: a read-only answer to "what is this session
 * running with?" — installed resources per scope and the instruction files
 * composed into its system prompt. It owns only the heading and the close
 * button; the body is passed in as children.
 *
 * Usage, model, history, queue, provider auth and diagnostics are not shown
 * here. Their state and loaders still live in `App`; runtime settings and the
 * running session remain their homes.
 */
function SessionDetailsPanel({
  language,
  onClose,
  children,
}: {
  language: Language;
  onClose: () => void;
  children: ReactNode;
}) {
  const t = (key: MessageKey) => translate(language, key);
  return (
    <aside className="inspector">
      <div className="panel-heading">
        <h2>{t("sessionDetails")}</h2>
        <button
          className="icon-button"
          onClick={onClose}
          aria-label={t("closePanel")}
          title={t("closePanel")}
        >
          <X size={15} />
        </button>
      </div>
      {children}
    </aside>
  );
}
