import type { MessageKey } from "./i18n";

type FooterMetricLabels = { label: MessageKey; shortLabel?: MessageKey };

export const FOOTER_METRICS = [
  "input",
  "output",
  "cached",
  "cache",
  "context",
  "total",
  "tools",
  "runs",
] as const;
export type FooterMetric = (typeof FOOTER_METRICS)[number];

export const FOOTER_METRIC_LABELS: Record<FooterMetric, FooterMetricLabels> = {
  input: { label: "inputTokens" },
  output: { label: "outputTokens" },
  cached: { label: "cachedTokens" },
  cache: { label: "cacheHit" },
  context: { label: "context" },
  total: { label: "totalTokens", shortLabel: "footerTotal" },
  tools: { label: "footerLoadedToolCalls", shortLabel: "toolCalls" },
  runs: { label: "footerRunCount", shortLabel: "footerRuns" },
};

export type FooterMetricPreference = FooterMetric[];

const STORAGE_KEY = "rpi-web-footer-metrics";
const DEFAULT_PREFERENCE: FooterMetricPreference = ["cache", "context"];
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
  if (!Array.isArray(value)) return [...DEFAULT_PREFERENCE];
  const wanted = new Set(value.filter(isMetric));
  return FOOTER_METRICS.filter((metric) => wanted.has(metric));
}

export function readFooterMetricPreference(): FooterMetricPreference {
  if (unpersisted) return fallback ?? [...DEFAULT_PREFERENCE];
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (raw === null) return [...DEFAULT_PREFERENCE];
    const parsed: unknown = JSON.parse(raw);
    const metrics = normalizeFooterMetrics(parsed);
    fallback = metrics;
    return metrics;
  } catch {
    return fallback ?? [...DEFAULT_PREFERENCE];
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
