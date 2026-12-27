/**
 * Footer timing readouts: time to first token (TTFT) and the generation rate
 * the model sustained afterwards.
 *
 * The web client only sees the native event stream, not provider sockets, so
 * both readouts are measured from the moment events reach this page:
 *
 * - TTFT runs from the `agent_start` of the run (the prompt is accepted and
 *   provider request is on its way) to the first assistant `message_start`
 *   (the host emits it after the provider's first chunk arrives). It therefore
 *   covers queueing, request upload and the provider's own first-token wait,
 *   which is exactly the delay a user feels before text appears. It is
 *   measured once per run; later requests in a tool loop keep the first value.
 * - The rate is the assistant `message_end` usage output divided by the time
 *   from that request's `message_start` to `message_end`, i.e. tokens per
 *   second after the first token: how fast the model streamed, independent of
 *   TTFT. Every request in the run updates it, so it shows the latest one.
 *
 * A run may contain several provider requests (tool calls); the rate matches
 * the native Run Stats panel, which also reports the latest request.
 */

export interface FooterTiming {
  /** Milliseconds from run start to the run's first assistant chunk, or null. */
  ttftMs: number | null;
  /** Output tokens per second of the latest request, excluding TTFT, or null. */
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
  outputTokens?: number | null;
}

export type FooterTimingClock = FooterTiming & {
  /** Run start observed on this page; cleared when the run settles. */
  runStartedAt: number | null;
  /** First assistant chunk of the current request, once seen. */
  firstChunkAt: number | null;
};

export const EMPTY_FOOTER_TIMING_CLOCK: FooterTimingClock = {
  ttftMs: null,
  tokensPerSecond: null,
  runStartedAt: null,
  firstChunkAt: null,
};

function isAssistant(role: string | undefined) {
  return role === "assistant";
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
    case "operation_accepted":
      if (previous.runStartedAt !== null) return previous;
      // Compaction is a host-side model call that is not the user's prompt.
      if (event.type === "operation_accepted" && event.command === "compact")
        return previous;
      // Tool rounds keep the run open; only a genuinely new run starts the
      // TTFT clock. A settled run always clears it, so this is a fresh start.
      return {
        ...previous,
        ttftMs: null,
        tokensPerSecond: null,
        runStartedAt: event.at,
        firstChunkAt: null,
      };
    case "agent_end":
    case "agent_settled":
      if (previous.runStartedAt === null) return previous;
      return { ...previous, runStartedAt: null, firstChunkAt: null };
    case "message_start": {
      if (!isAssistant(event.role) || previous.runStartedAt === null)
        return previous;
      if (previous.firstChunkAt !== null) return previous;
      // TTFT is the run's first-token wait only. A later request in the same
      // run has no visible dispatch frame (the web stream carries no
      // before_provider_request), so its first chunk cannot be told apart from
      // the tool round before it; that chunk only re-anchors the rate.
      const ttftMs =
        previous.ttftMs === null
          ? Math.max(0, event.at - previous.runStartedAt)
          : previous.ttftMs;
      return { ...previous, firstChunkAt: event.at, ttftMs };
    }
    case "message_end": {
      if (!isAssistant(event.role) || previous.firstChunkAt === null)
        return previous;
      const streamedMs = event.at - previous.firstChunkAt;
      const output = event.outputTokens;
      const tokensPerSecond =
        typeof output === "number" && output > 0 && streamedMs > 0
          ? (output * 1000) / streamedMs
          : null;
      // A tool-call round ends the request but not the run: the next request
      // measures its own rate and the next `message_start` re-anchors it.
      return { ...previous, tokensPerSecond, firstChunkAt: null };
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
