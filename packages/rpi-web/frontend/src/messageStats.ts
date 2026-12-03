import type { RuntimeState } from "./api";
import { roleOf } from "./api";

/** Native message usage keeps cache reads/writes separate from uncached input. */
export function latestMessageStats(
  messages: unknown[],
): RuntimeState["stats"] {
  for (const message of [...messages].reverse()) {
    if (!message || typeof message !== "object") continue;
    if (roleOf(message) !== "assistant") continue;
    const usage = (message as Record<string, unknown>).usage;
    const input = usageNumber(usage, [
      "input",
      "inputTokens",
      "promptTokens",
    ]);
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

function usageNumber(usage: unknown, keys: string[]): number {
  if (!usage || typeof usage !== "object") return 0;
  const record = usage as Record<string, unknown>;
  for (const key of keys) {
    const value = record[key];
    if (typeof value === "number" && Number.isFinite(value)) return value;
  }
  return 0;
}
