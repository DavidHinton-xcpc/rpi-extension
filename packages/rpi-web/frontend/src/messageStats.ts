import { roleOf, type ContextUsage, type RuntimeState } from "./api";

function usageNumber(value: unknown, keys: string[]): number {
  if (!value || typeof value !== "object") return 0;
  const record = value as Record<string, unknown>;
  for (const key of keys) {
    const candidate = record[key];
    if (typeof candidate === "number" && Number.isFinite(candidate)) {
      return candidate;
    }
  }
  return 0;
}

/** Native message usage keeps cache reads/writes separate from uncached input. */
export function latestMessageStats(
  messages: unknown[],
): RuntimeState["stats"] | null {
  for (const message of [...messages].reverse()) {
    if (!message || typeof message !== "object") continue;
    if (roleOf(message) !== "assistant") continue;
    const usage = (message as Record<string, unknown>).usage;
    const input = usageNumber(usage, ["input", "inputTokens", "promptTokens"]);
    const output = usageNumber(usage, [
      "output",
      "outputTokens",
      "completionTokens",
    ]);
    const cached = usageNumber(usage, ["cacheRead", "cachedTokens"]);
    const written = usageNumber(usage, ["cacheWrite"]);
    const total =
      usageNumber(usage, ["totalTokens"]) || input + output + cached + written;
    if (total <= 0) continue;
    const cost = (usage as Record<string, unknown>).cost;
    return {
      messageCount: 1,
      inputTokens: input + cached + written,
      outputTokens: output,
      cachedTokens: cached,
      uncachedTokens: input + written,
      totalTokens: total,
      cacheHitRatio: null,
      costTotal: typeof cost === "number" ? cost : usageNumber(cost, ["total"]),
    };
  }
  return null;
}

/**
 * Reported output tokens of one assistant message, or null when the message
 * carries no usable usage. The footer timing readout divides this by the
 * streamed time to get tokens per second.
 */
export function messageOutputTokens(message: unknown): number | null {
  if (!message || typeof message !== "object") return null;
  if (roleOf(message) !== "assistant") return null;
  const usage = (message as Record<string, unknown>).usage;
  const output = usageNumber(usage, [
    "output",
    "outputTokens",
    "completionTokens",
  ]);
  return output > 0 ? output : null;
}

/**
 * Hosts without a native context estimate still expose per-message usage, so
 * the footer reads the last assistant message instead of showing "—".
 * `totalTokens` is the context size the provider actually served
 * (mirrors calculateContextTokens); a per-message estimate cannot know the
 * compaction configuration, so the readout is flagged as estimated and only a
 * known window yields a percent.
 */
export function messageContext(
  stats: RuntimeState["stats"] | null,
  window: number | null,
): ContextUsage | null {
  if (!stats) return null;
  const tokens = typeof stats.totalTokens === "number" ? stats.totalTokens : 0;
  if (tokens <= 0) return null;
  if (!window || window <= 0) return null;
  return {
    tokens,
    window,
    // The fallback engages only when compaction is unknown; threshold tracks
    // the window so the bar never renders the "full" compaction state.
    threshold: window,
    percent: Math.min(100, Math.round((tokens / window) * 100)),
    reserveTokens: 0,
    keepRecentTokens: 0,
    compactionEnabled: false,
    estimated: true,
    trailingTokens: 0,
  };
}

/**
 * Merge a freshly read `get_state` into the runtime state the page already has.
 *
 * The initial open read runs once per connection and must not undo a newer
 * settlement read that landed while it was in flight, so `settlementGeneration`
 * lets the caller reject that case before calling this. Everything else here
 * is field policy:
 *
 * - A missing or `null` field means "this host did not answer that key"; the
 *   previous value stays.
 * - `context` is a point-in-time estimate, not a preference. A value left over
 *   from an earlier read is never newer than the one just read, so the read
 *   always wins. Leaving it to the "missing only" rule froze the footer meter.
 */
export function mergeRuntimeRead(
  previous: RuntimeState | null,
  read: RuntimeState,
): RuntimeState {
  if (!previous) return read;
  const merged: RuntimeState = { ...previous };
  for (const key of Object.keys(read) as Array<keyof RuntimeState>) {
    const observed = read[key];
    if (observed === undefined || observed === null) continue;
    if (key !== "context" && merged[key] !== undefined) continue;
    (merged as unknown as Record<string, unknown>)[key] = observed;
  }
  return merged;
}
