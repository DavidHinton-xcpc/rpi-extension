import type { MessageKey } from "./i18n";

type FooterMetricLabels = { label: MessageKey; shortLabel?: MessageKey };

export const FOOTER_METRICS = [
  "input",
  "output",
  "cached",
  "cache",
  "context",
  "work",
  "total",
  "tools",
  "runs",
  "ttft",
  "tbt",
] as const;
export type FooterMetric = (typeof FOOTER_METRICS)[number];

export const FOOTER_METRIC_LABELS: Record<FooterMetric, FooterMetricLabels> = {
  input: { label: "inputTokens", shortLabel: "footerInputSymbol" },
  output: { label: "outputTokens", shortLabel: "footerOutputSymbol" },
  cached: { label: "cachedTokens", shortLabel: "footerCachedSymbol" },
  cache: { label: "cacheHit", shortLabel: "footerCacheSymbol" },
  context: { label: "context", shortLabel: "footerContextSymbol" },
  work: { label: "sessionWork", shortLabel: "footerWorkSymbol" },
  total: { label: "footerTotal", shortLabel: "footerTotalSymbol" },
  tools: { label: "footerLoadedToolCalls", shortLabel: "footerToolsSymbol" },
  runs: { label: "footerRunCount", shortLabel: "footerRuns" },
  ttft: { label: "footerTimeToFirstToken", shortLabel: "footerTTFT" },
  tbt: { label: "footerTokensPerSecond", shortLabel: "footerTBT" },
};

/** Symbols shown in the footer; the settings list uses `label` (symbol + meaning). */
export const FOOTER_METRIC_SYMBOLS: Record<FooterMetric, string> = {
  input: "↓",
  output: "↑",
  cached: "▤",
  cache: "◈",
  context: "◫",
  work: "⏲",
  total: "Σ",
  tools: "⚒",
  runs: "⟳",
  ttft: "⏱",
  tbt: "⚡",
};

export type FooterMetricPreference = FooterMetric[];

const STORAGE_KEY = "rpi-web-footer-metrics";
// Cache hit and context are cheap reads the page already has. Session work is
// the readout the footer shipped with and users read as "how long did this
// session take": keep it in the default row, but let a stored preference hide
// it or any other readout. The timing readouts stay opt-in: they are only
// meaningful once a model has streamed in this page, so they would otherwise
// show a dash in every fresh session.
export const DEFAULT_FOOTER_METRICS = ["cache", "context", "work"] as const;
export const FOOTER_METRICS_STORAGE_KEY = STORAGE_KEY;

let fallback: FooterMetricPreference | null = null;
let unpersisted = false;

function isMetric(value: unknown): value is FooterMetric {
  return (
    typeof value === "string" &&
    (FOOTER_METRICS as readonly string[]).includes(value)
  );
}

/**
 * Keep only known metrics, in the canonical order, without duplicates.
 *
 * An empty selection is valid and means "no readouts"; the footer still keeps
 * its details jump, so this never hides the only way into the runtime panel.
 */
export function normalizeFooterMetrics(value: unknown): FooterMetricPreference {
  if (!Array.isArray(value)) return [...DEFAULT_FOOTER_METRICS];
  const wanted = new Set(value.filter(isMetric));
  return FOOTER_METRICS.filter((metric) => wanted.has(metric));
}

export function readFooterMetricPreference(): FooterMetricPreference {
  if (unpersisted) return fallback ?? [...DEFAULT_FOOTER_METRICS];
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (raw === null) return [...DEFAULT_FOOTER_METRICS];
    const parsed: unknown = JSON.parse(raw);
    const metrics = normalizeFooterMetrics(parsed);
    fallback = metrics;
    return metrics;
  } catch {
    return fallback ?? [...DEFAULT_FOOTER_METRICS];
  }
}

export function writeFooterMetricPreference(metrics: FooterMetricPreference) {
  const normalized = normalizeFooterMetrics(metrics);
  fallback = normalized;
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(normalized));
    unpersisted = false;
  } catch {
    unpersisted = true;
    /* Optional preference: the footer keeps its default readouts. */
  }
}
