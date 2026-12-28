import type { LucideIcon } from "lucide-react";
import {
  ArrowDown,
  ArrowUp,
  Database,
  Gauge,
  Hourglass,
  Layers,
  RefreshCw,
  Sigma,
  Timer,
  Wrench,
  Zap,
} from "lucide-react";
import type { FooterMetric } from "./footerMetrics";

/**
 * Grayscale Lucide line icons for the composer footer readouts.
 * Keeps the three early icons the user liked (cache hit, context, session work).
 * Icons are monochrome (`currentColor`) to match the surrounding footer text.
 */
export const FOOTER_METRIC_ICONS: Record<FooterMetric, LucideIcon> = {
  input: ArrowDown,
  output: ArrowUp,
  cached: Layers,
  cache: Database,
  context: Gauge,
  work: Timer,
  total: Sigma,
  tools: Wrench,
  runs: RefreshCw,
  ttft: Hourglass,
  tbt: Zap,
};
