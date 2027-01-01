/**
 * Footer timing readouts: time to first token (TTFT) and the generation rate
 * the model sustained afterwards.
 *
 * The web client only sees the native event stream, not provider sockets, so
 * both readouts are measured from the moment events reach this page:
 *
 * - TTFT runs from the `agent_start` of the run (the prompt is accepted and
 *   provider request is on its way) to the first assistant frame carrying
 *   non-empty output (text, thinking or tool-call content). Empty provider
 *   `message_start` frames do not count, because Anthropic/OpenAI can emit
 *   them before the first output chunk arrives. TTFT is measured once per
 *   run; later requests in a tool loop keep the first value.
 * - The rate is output tokens per second of generation, excluding TTFT. Web
 *   uses the observed output-chunk span and a short rolling window of recent
 *   request samples (median / P50) so a backlog of late frames dumped in one
 *   second cannot pretend the model generated at an impossible speed. When
 *   the stream does not carry per-chunk output, it falls back to the reported
 *   usage divided by the span from first output to `message_end`.
 *
 * The displayed results are kept per session in browser storage, so each
 * session keeps its own readouts and a session without a measurement shows
 * empty dashes. A later streamed run in that session replaces its value.
 */

const STORAGE_KEY_PREFIX = "rpi-web-footer-timing:v2:";
const MAX_SAMPLE_WINDOW_MS = 30_000;
const MAX_RATE_HISTORY = 8;
const MAX_RECENT_CHUNKS = 48;
const MAX_CHUNK_GAP_MS = 10_000;
const MIN_CHUNK_DELTA_MS = 10;
const MIN_CHUNK_SPAN_MS = 1_000;
const MIN_RATE_SAMPLES = 2;

export function footerTimingStorageKey(sessionId: string): string {
  return `${STORAGE_KEY_PREFIX}${encodeURIComponent(sessionId)}`;
}

export interface FooterTiming {
  /** Milliseconds from run start to the run's first assistant output, or null. */
  ttftMs: number | null;
  /** Robust output tokens per second of recent requests, excluding TTFT, or null. */
  tokensPerSecond: number | null;
}

/**
 * One native frame forwarded to the timing clock. Only the fields the
 * clock reads are typed; any other event type is ignored so the caller can
 * hand over every frame without filtering.
 */
export interface FooterTimingEvent {
  type: string;
  at: number;
  /** `operation_accepted` only: the accepted command, e.g. "compact". */
  command?: unknown;
  role?: string | undefined;
  message?: unknown;
  outputTokens?: number | null;
}

export type FooterTimingClock = FooterTiming & {
  /** Run start observed on this page; cleared when the run settles. */
  runStartedAt: number | null;
  /** First assistant output chunk of the current request, once seen. */
  firstOutputAt: number | null;
  /** Last observed output chunk of the current request. */
  lastOutputAt: number | null;
  /** Recent output-chunk arrival times for the current request. */
  recentChunkAt: number[];
  /** The previous run settled, so the next first output starts a new TTFT. */
  runWasSettled: boolean;
  /** Recent per-request rates, used for a median that resists burst spikes. */
  rateSamples: number[];
};

export const EMPTY_FOOTER_TIMING: FooterTiming = {
  ttftMs: null,
  tokensPerSecond: null,
};

export const EMPTY_FOOTER_TIMING_CLOCK: FooterTimingClock = {
  ...EMPTY_FOOTER_TIMING,
  runStartedAt: null,
  firstOutputAt: null,
  lastOutputAt: null,
  recentChunkAt: [],
  runWasSettled: false,
  rateSamples: [],
};

function isAssistant(role: string | undefined) {
  return role === "assistant";
}

function validMeasurement(value: unknown): value is number {
  return typeof value === "number" && Number.isFinite(value) && value >= 0;
}

function median(values: number[]): number {
  const sorted = [...values].sort((a, b) => a - b);
  const middle = Math.floor(sorted.length / 2);
  return sorted.length % 2 === 0
    ? (sorted[middle - 1] + sorted[middle]) / 2
    : sorted[middle];
}

/**
 * True when an assistant frame carries new, non-empty model output. Providers
 * can emit an empty `message_start` before the first real text, thinking or
 * tool-call chunk; that empty frame must not start TTFT or the rate window.
 */
export function hasAssistantOutput(message: unknown): boolean {
  if (!message || typeof message !== "object") return false;
  const record = message as Record<string, unknown>;
  if (!isAssistant(typeof record.role === "string" ? record.role : undefined))
    return false;
  const content = record.content;
  if (typeof content === "string") return content.trim().length > 0;
  if (!Array.isArray(content)) return false;
  return content.some((block) => {
    if (!block || typeof block !== "object") return false;
    const part = block as Record<string, unknown>;
    if (part.type === "text")
      return typeof part.text === "string" && part.text.trim().length > 0;
    if (part.type === "thinking")
      return (
        (typeof part.thinking === "string" &&
          part.thinking.trim().length > 0) ||
        (typeof part.text === "string" && part.text.trim().length > 0)
      );
    if (
      part.type === "toolCall" ||
      part.type === "tool_call" ||
      part.type === "toolUse"
    ) {
      return (
        (typeof part.name === "string" && part.name.trim().length > 0) ||
        (typeof part.arguments === "string" &&
          part.arguments.trim().length > 0) ||
        (typeof part.input === "string" && part.input.trim().length > 0) ||
        (part.arguments !== null &&
          typeof part.arguments === "object" &&
          Object.keys(part.arguments as Record<string, unknown>).length > 0) ||
        (part.input !== null &&
          typeof part.input === "object" &&
          Object.keys(part.input as Record<string, unknown>).length > 0)
      );
    }
    return false;
  });
}

/** Bounded rolling token output rate that resists delivery backlogs. */
function rateFromChunks(
  chunkAt: number[],
  endAt: number,
  output: number | null | undefined,
): number | null {
  if (chunkAt.length < 2 || typeof output !== "number" || output <= 0)
    return null;
  // Only use chunks inside a short window: idle gaps between tool calls must
  // not be mistaken for slow generation.
  const cutoff = endAt - MAX_SAMPLE_WINDOW_MS;
  let start = 0;
  while (start < chunkAt.length - 1 && chunkAt[start] < cutoff) start += 1;
  const window = chunkAt.slice(start);
  if (window.length < 2) return null;
  let elapsed = endAt - window[0];
  for (let i = 1; i < window.length; i += 1) {
    const gap = window[i] - window[i - 1];
    // A stalled connection followed by a burst is not a generation sample.
    if (gap > MAX_CHUNK_GAP_MS) return null;
  }
  if (elapsed < MIN_CHUNK_SPAN_MS) return null;
  // When many tokens arrive inside far fewer frames (or one backlogged dump),
  // the client cannot tell the true generation rate. Require at least ~1 ms of
  // observed stream per output token before reporting a rate.
  if (elapsed < output) return null;
  return (output * 1000) / elapsed;
}

/** Read this session's last completed measurement, dropping malformed values. */
export function readFooterTiming(sessionId: string): FooterTiming {
  if (!sessionId) return EMPTY_FOOTER_TIMING;
  try {
    const raw = localStorage.getItem(footerTimingStorageKey(sessionId));
    if (!raw) return EMPTY_FOOTER_TIMING;
    const value = JSON.parse(raw) as unknown;
    if (!value || typeof value !== "object" || Array.isArray(value))
      return EMPTY_FOOTER_TIMING;
    const record = value as Record<string, unknown>;
    const ttftMs = validMeasurement(record.ttftMs) ? record.ttftMs : null;
    const tokensPerSecond = validMeasurement(record.tokensPerSecond)
      ? record.tokensPerSecond
      : null;
    if (ttftMs === null && tokensPerSecond === null) return EMPTY_FOOTER_TIMING;
    return { ttftMs, tokensPerSecond };
  } catch {
    return EMPTY_FOOTER_TIMING;
  }
}

/** Store only the displayable results, never in-flight run anchors. */
export function writeFooterTiming(sessionId: string, timing: FooterTiming) {
  if (!sessionId) return;
  const key = footerTimingStorageKey(sessionId);
  if (timing.ttftMs === null && timing.tokensPerSecond === null) {
    try {
      localStorage.removeItem(key);
    } catch {
      /* Optional persistence. */
    }
    return;
  }
  try {
    localStorage.setItem(
      key,
      JSON.stringify({
        ttftMs: timing.ttftMs,
        tokensPerSecond: timing.tokensPerSecond,
      }),
    );
  } catch {
    /* Optional persistence: the current page still shows the measurement. */
  }
}

/**
 * Fold one native event into the timing clock. `previous` is never mutated;
 * the same object is returned when nothing changed so React can bail out.
 */
export function reduceFooterTiming(
  previous: FooterTimingClock,
  event: FooterTimingEvent,
): FooterTimingClock {
  switch (event.type) {
    case "agent_start":
    case "operation_accepted": {
      if (previous.runStartedAt !== null) return previous;
      // Compaction is a host-side model call that is not the user's prompt.
      if (event.type === "operation_accepted" && event.command === "compact")
        return previous;
      // Tool rounds keep the run open; a settled run cleared the anchor, so
      // this is a fresh run. Keep the last readouts until this run actually
      // streams, so a stop, abort or provider failure does not erase them.
      return {
        ...previous,
        runStartedAt: event.at,
        firstOutputAt: null,
        lastOutputAt: null,
        recentChunkAt: [],
      };
    }
    case "agent_end":
    case "agent_settled":
      if (previous.runStartedAt === null) return previous;
      return {
        ...previous,
        runStartedAt: null,
        firstOutputAt: null,
        lastOutputAt: null,
        recentChunkAt: [],
        runWasSettled: true,
      };
    case "message_start":
    case "message_update": {
      if (previous.runStartedAt === null) return previous;
      if (!hasAssistantOutput(event.message)) return previous;
      const chunks =
        previous.lastOutputAt === null ||
        event.at - previous.lastOutputAt >= MIN_CHUNK_DELTA_MS
          ? [...previous.recentChunkAt, event.at].slice(-MAX_RECENT_CHUNKS)
          : previous.recentChunkAt;
      // TTFT is the run's first-token wait only. A later request in the same
      // run has no visible dispatch frame (the web stream carries no
      // before_provider_request), so its first chunk cannot be told apart from
      // the tool round before it; that chunk only re-anchors the rate. A fresh
      // run (after settlement) latches a new TTFT on its first output.
      const ttftMs =
        previous.firstOutputAt === null &&
        (previous.ttftMs === null || previous.runWasSettled)
          ? Math.max(0, event.at - previous.runStartedAt)
          : previous.ttftMs;
      return {
        ...previous,
        firstOutputAt: previous.firstOutputAt ?? event.at,
        lastOutputAt: Math.max(previous.lastOutputAt ?? event.at, event.at),
        recentChunkAt: chunks,
        ttftMs,
        runWasSettled: false,
      };
    }
    case "message_end": {
      if (!isAssistant(event.role) || previous.firstOutputAt === null)
        return previous;
      const output = event.outputTokens;
      const spanMs = event.at - previous.firstOutputAt;
      const chunkRate = rateFromChunks(
        previous.recentChunkAt,
        event.at,
        output,
      );
      // Legacy streams (or providers with few large frames) carry only the
      // terminal usage. Accept that fallback only when the span is plausible
      // for the reported token count; a backlogged dump is not a rate sample.
      const fallbackRate =
        typeof output === "number" &&
        output > 0 &&
        spanMs >= MIN_CHUNK_SPAN_MS &&
        spanMs >= output
          ? (output * 1000) / spanMs
          : null;
      const rate = chunkRate ?? fallbackRate;
      const rateSamples = Array.isArray(previous.rateSamples)
        ? previous.rateSamples
        : [];
      const nextRateSamples =
        rate === null
          ? rateSamples
          : [...rateSamples, rate].slice(-MAX_RATE_HISTORY);
      return {
        ...previous,
        tokensPerSecond:
          nextRateSamples.length >= MIN_RATE_SAMPLES
            ? median(nextRateSamples)
            : (nextRateSamples[0] ?? null),
        rateSamples: nextRateSamples,
        firstOutputAt: null,
        lastOutputAt: null,
        recentChunkAt: [],
      };
    }
    default:
      return previous;
  }
}

export function formatFooterTtft(ttftMs: number | null): string {
  if (ttftMs === null || !Number.isFinite(ttftMs) || ttftMs < 0) return "—";
  if (ttftMs < 1000) return `${Math.round(ttftMs)}ms`;
  if (ttftMs < 10_000) return `${(ttftMs / 1000).toFixed(1)}s`;
  if (ttftMs < 60_000) return `${Math.round(ttftMs / 1000)}s`;
  return `${Math.floor(ttftMs / 60_000)}m${Math.round((ttftMs % 60_000) / 1000)}s`;
}

export function formatFooterTokensPerSecond(rate: number | null): string {
  if (rate === null || !Number.isFinite(rate) || rate < 0) return "—";
  if (rate < 10) return `${rate.toFixed(1)}t/s`;
  if (rate < 1000) return `${Math.round(rate)}t/s`;
  return `${(rate / 1000).toFixed(1)}kt/s`;
}
