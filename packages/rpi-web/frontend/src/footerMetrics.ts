import type { MessageKey } from "./i18n";

type FooterMetricLabels = { label: MessageKey };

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
  input: { label: "inputTokens" },
  output: { label: "outputTokens" },
  cached: { label: "cachedTokens" },
  cache: { label: "cacheHit" },
  context: { label: "context" },
  work: { label: "sessionWork" },
  total: { label: "footerTotal" },
  tools: { label: "footerLoadedToolCalls" },
  runs: { label: "footerRunCount" },
  ttft: { label: "footerTimeToFirstToken" },
  tbt: { label: "footerTokensPerSecond" },
};

export type FooterMetricPreference = FooterMetric[];

const LEGACY_STORAGE_KEY = "rpi-web-footer-metrics";
const STORAGE_KEY_PREFIX = `${LEGACY_STORAGE_KEY}:v2:`;
// Cache hit and context are cheap reads the page already has. Session work is
// the readout the footer shipped with and users read as "how long did this
// session take": keep it in the default row, but let a stored preference hide
// it or any other readout. The timing readouts are opt-in: they are only
// meaningful once a model has streamed. Their last value stays in browser
// storage per session, so each session keeps its own record and a session
// without one shows empty dashes; a later streamed run replaces it.
export const DEFAULT_FOOTER_METRICS = ["cache", "context", "work"] as const;
export const LEGACY_FOOTER_METRICS_STORAGE_KEY = LEGACY_STORAGE_KEY;

export function footerMetricsStorageKey(pathname: string): string {
  let mount = pathname.trim();
  if (!mount.startsWith("/")) mount = `/${mount}`;
  mount = mount.replace(/\/+$/, "") || "/";
  return `${STORAGE_KEY_PREFIX}${encodeURIComponent(mount)}`;
}

/** The root mount key; existing tests and callers use it as the default. */
export const FOOTER_METRICS_STORAGE_KEY = footerMetricsStorageKey("/");

const fallback = new Map<string, FooterMetricPreference>();
const unpersisted = new Set<string>();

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
  const storageKey = footerMetricsStorageKey(location.pathname);
  if (unpersisted.has(storageKey))
    return fallback.get(storageKey) ?? [...DEFAULT_FOOTER_METRICS];
  try {
    const raw = localStorage.getItem(storageKey);
    if (raw !== null) {
      const metrics = normalizeFooterMetrics(JSON.parse(raw));
      fallback.set(storageKey, metrics);
      return metrics;
    }
    // Older builds (before per-mount keys) stored one shared record. Copy it
    // once so the new key keeps its readout selection, then leave the old key
    // alone: a still-running older node on the same origin writes it with its
    // own smaller metric list, which must not erase newer readouts such as
    // TTFT and tokens/s.
    const legacyRaw = localStorage.getItem(LEGACY_STORAGE_KEY);
    if (legacyRaw !== null) {
      const metrics = normalizeFooterMetrics(JSON.parse(legacyRaw));
      fallback.set(storageKey, metrics);
      try {
        localStorage.setItem(storageKey, JSON.stringify(metrics));
      } catch {
        unpersisted.add(storageKey);
      }
      return metrics;
    }
  } catch {
    return fallback.get(storageKey) ?? [...DEFAULT_FOOTER_METRICS];
  }
  return [...DEFAULT_FOOTER_METRICS];
}

export function writeFooterMetricPreference(metrics: FooterMetricPreference) {
  const normalized = normalizeFooterMetrics(metrics);
  const storageKey = footerMetricsStorageKey(location.pathname);
  fallback.set(storageKey, normalized);
  try {
    localStorage.setItem(storageKey, JSON.stringify(normalized));
    unpersisted.delete(storageKey);
  } catch {
    unpersisted.add(storageKey);
    /* Optional preference: the footer keeps its default readouts. */
  }
}
