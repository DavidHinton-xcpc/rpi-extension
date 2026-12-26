// Shared conversion between the Settings UI's percentage trigger and the
// native `compaction.reserveTokens` setting. Compaction fires when context
// usage exceeds `window - reserveTokens`; expressing that as a percentage of
// the model context window keeps the value usable across models with different
// window sizes (e.g. 200K vs 1M).

export const COMPACTION_DEFAULT_PERCENT = 88;
export const COMPACTION_MIN_PERCENT = 50;
export const COMPACTION_MAX_PERCENT = 99;
export const COMPACTION_DEFAULT_KEEP_RECENT_TOKENS = 20_000;

export interface CompactionSettings {
  enabled: boolean;
  /** Tokens left unused in the context window when compaction triggers. */
  reserveTokens: number;
  keepRecentTokens: number;
}

export const DEFAULT_COMPACTION_SETTINGS: CompactionSettings = {
  enabled: true,
  reserveTokens: 16_384,
  keepRecentTokens: COMPACTION_DEFAULT_KEEP_RECENT_TOKENS,
};

export const COMPACTION_PERCENT_OPTIONS = [
  50, 60, 70, 75, 80, 85, 88, 90, 95, 99,
] as const satisfies readonly number[];

export function clampCompactionPercent(value: unknown): number {
  const number = typeof value === "number" ? value : Number(value);
  if (!Number.isFinite(number)) return COMPACTION_DEFAULT_PERCENT;
  return Math.min(
    COMPACTION_MAX_PERCENT,
    Math.max(COMPACTION_MIN_PERCENT, Math.round(number)),
  );
}

export function compactionPercentOptions(percent: number): number[] {
  const normalized = clampCompactionPercent(percent);
  if (COMPACTION_PERCENT_OPTIONS.some((option) => option === normalized))
    return [...COMPACTION_PERCENT_OPTIONS];
  return [...COMPACTION_PERCENT_OPTIONS, normalized].sort(
    (left, right) => left - right,
  );
}

/** Convert a percentage of the context window into `reserveTokens`. */
export function percentToReserveTokens(
  percent: number,
  window: number,
): number {
  if (!Number.isFinite(window) || window <= 0) {
    return DEFAULT_COMPACTION_SETTINGS.reserveTokens;
  }
  const clamped = clampCompactionPercent(percent);
  return Math.max(0, Math.round((window * (100 - clamped)) / 100));
}

/** Recover the trigger percentage from `reserveTokens` and the active window. */
export function reserveTokensToPercent(
  reserveTokens: number,
  window: number,
): number {
  if (!Number.isFinite(window) || window <= 0) {
    return COMPACTION_DEFAULT_PERCENT;
  }
  return clampCompactionPercent(((window - reserveTokens) / window) * 100);
}

export function normalizeCompactionSettings(
  value: unknown,
): CompactionSettings | null {
  if (!value || typeof value !== "object") return null;
  const raw = value as Record<string, unknown>;
  const enabled =
    typeof raw.enabled === "boolean"
      ? raw.enabled
      : DEFAULT_COMPACTION_SETTINGS.enabled;
  const reserveTokens =
    typeof raw.reserveTokens === "number" && Number.isFinite(raw.reserveTokens)
      ? Math.max(0, Math.round(raw.reserveTokens))
      : DEFAULT_COMPACTION_SETTINGS.reserveTokens;
  const keepRecentTokens =
    typeof raw.keepRecentTokens === "number" &&
    Number.isFinite(raw.keepRecentTokens)
      ? Math.max(0, Math.round(raw.keepRecentTokens))
      : DEFAULT_COMPACTION_SETTINGS.keepRecentTokens;
  return { enabled, reserveTokens, keepRecentTokens };
}
