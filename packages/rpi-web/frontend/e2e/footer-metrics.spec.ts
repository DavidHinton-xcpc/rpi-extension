import { expect, test } from "@playwright/test";
import {
  DEFAULT_FOOTER_METRICS,
  FOOTER_METRICS,
  FOOTER_METRIC_LABELS,
  FOOTER_METRICS_STORAGE_KEY,
  LEGACY_FOOTER_METRICS_STORAGE_KEY,
  footerMetricsStorageKey,
  normalizeFooterMetrics,
} from "../src/footerMetrics";

// Pure helpers: the browser-local preference that decides which composer
// readouts are shown. Native values stay untouched.

test("only known readouts survive, in canonical order and without duplicates", () => {
  expect(
    normalizeFooterMetrics(["cached", "cache", "output", "input", "cached"]),
  ).toEqual(["input", "output", "cached", "cache"]);
  // An unknown or legacy value cannot add a readout the footer cannot render.
  expect(normalizeFooterMetrics(["cache", "tokens"])).toEqual(["cache"]);
  // Hiding every readout is a real choice, not a reset to the default.
  expect(normalizeFooterMetrics([])).toEqual([]);
  // A malformed record falls back to the full default row, which is the
  // historical one: cache hit, context and session work.
  expect(normalizeFooterMetrics("cache")).toEqual(["cache", "context", "work"]);
  expect(normalizeFooterMetrics(null)).toEqual(["cache", "context", "work"]);
});

test("a stored record cannot add an unknown readout or lose the canonical order", () => {
  // A record written by an older build may name a readout this build cannot
  // render; it must be dropped instead of reaching the footer as a blank span.
  expect(normalizeFooterMetrics(["work", "context", "cache"])).toEqual([
    "cache",
    "context",
    "work",
  ]);
  expect(normalizeFooterMetrics(["work"])).toEqual(["work"]);
  expect(normalizeFooterMetrics(["context", "cost"])).toEqual(["context"]);
  // Non-string members are ignored rather than coerced.
  expect(normalizeFooterMetrics([1, null, "cache"])).toEqual(["cache"]);
});

test("the storage key is the one the composer reads", () => {
  // The UI test asserts the persisted record by key; keep them one constant.
  expect(FOOTER_METRICS_STORAGE_KEY).toBe("rpi-web-footer-metrics:v2:%2F");
});

test("each mount path gets its own record, never the legacy shared key", () => {
  // New builds always write a path-scoped key. The legacy shared key is only
  // read once for migration, so an older node still running on the same origin
  // cannot clobber the new preference.
  expect(FOOTER_METRICS_STORAGE_KEY).not.toBe(
    LEGACY_FOOTER_METRICS_STORAGE_KEY,
  );
  expect(footerMetricsStorageKey("/")).toBe(FOOTER_METRICS_STORAGE_KEY);
  expect(footerMetricsStorageKey("")).toBe(FOOTER_METRICS_STORAGE_KEY);
  const local = footerMetricsStorageKey("/local/");
  expect(local).not.toBe(FOOTER_METRICS_STORAGE_KEY);
  expect(local).not.toBe(LEGACY_FOOTER_METRICS_STORAGE_KEY);
  expect(local).toBe(footerMetricsStorageKey("/local"));
  expect(local).not.toBe(footerMetricsStorageKey("/local2/"));
  // The mount path, not only the last segment, is part of the identity.
  expect(footerMetricsStorageKey("/team/a/")).not.toBe(
    footerMetricsStorageKey("/team/b/"),
  );
});

test("TTFT and tokens/s are known readouts that stay out of the default row", () => {
  // A stored preference naming the timing readouts survives a reload, in
  // canonical order after the run count.
  expect(normalizeFooterMetrics(["tbt", "ttft", "cache"])).toEqual([
    "cache",
    "ttft",
    "tbt",
  ]);
  expect(normalizeFooterMetrics(["ttft"])).toEqual(["ttft"]);
  // They are opt-in: a fresh profile and a malformed record keep the
  // historical row, because both read "—" until a model has streamed here.
  expect(normalizeFooterMetrics(null)).toEqual(["cache", "context", "work"]);
  expect(DEFAULT_FOOTER_METRICS).not.toContain("ttft");
  expect(DEFAULT_FOOTER_METRICS).not.toContain("tbt");
  // Every readout has a label pair the footer can render.
  for (const metric of FOOTER_METRICS) {
    expect(FOOTER_METRIC_LABELS[metric].label).toBeTruthy();
  }
});
