/**
 * Computed layout helpers for the composer textarea.
 * E1 starts at one line and grows up to six lines, then scrolls.
 */

import { useCallback, useEffect, useState } from "react";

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
  el.style.height = "auto";
  const next = Math.max(min, Math.min(max, el.scrollHeight));
  el.style.height = `${next}px`;
  el.style.overflowY = el.scrollHeight > max ? "auto" : "hidden";
}

/** Callback ref for the composer textarea; re-measures when `value` changes. */
export function useAutoGrowTextarea(value: string) {
  const [node, setNode] = useState<HTMLTextAreaElement | null>(null);
  const ref = useCallback((element: HTMLTextAreaElement | null) => {
    setNode(element);
  }, []);
  useEffect(() => {
    autoGrowTextarea(node);
  }, [node, value]);
  useEffect(() => {
    if (!node) return;
    autoGrowTextarea(node);
    const observer = new ResizeObserver(() => autoGrowTextarea(node));
    observer.observe(node);
    return () => observer.disconnect();
  }, [node]);
  return ref;
}
