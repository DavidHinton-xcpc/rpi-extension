/**
 * Computed layout helpers for the composer textarea.
 * E1 starts at one line and grows up to six lines, then scrolls.
 */

export const COMPOSER_MIN_LINES = 1;
export const COMPOSER_MAX_LINES = 6;

export function autoGrowTextarea(el: HTMLTextAreaElement | null) {
  if (!el) return;
  const style = getComputedStyle(el);
  const line = Number.parseFloat(style.lineHeight) || 24;
  const padding =
    (Number.parseFloat(style.paddingTop) || 0) +
    (Number.parseFloat(style.paddingBottom) || 0);
  const min = line * COMPOSER_MIN_LINES + padding;
  const max = line * COMPOSER_MAX_LINES + padding;
  // Cap the inline height at the line budget, but let a CSS `max-height` clamp
  // shorter viewports and soft keyboards further. The rendered box
  // (clientHeight) is then the truth: compare the content height against it so
  // even a draft that fits the six-line budget stays scrollable when a short
  // viewport clips it.
  el.style.height = "auto";
  const natural = Math.max(min, el.scrollHeight);
  const next = Math.min(natural, max);
  el.style.height = `${next}px`;
  el.style.overflowY = el.scrollHeight > el.clientHeight + 1 ? "auto" : "hidden";
}
