import { useCallback, useLayoutEffect, useRef, type RefObject } from "react";

type SavedAnchor = { rowId: string; offset: number };

function findRow(node: HTMLElement, rowId: string): HTMLElement | undefined {
  return Array.from(
    node.querySelectorAll<HTMLElement>("[data-transcript-row]"),
  ).find((row) => row.dataset.transcriptRow === rowId);
}

/** Keep a visible row fixed while older rows or late image sizes change above it. */
export function useTranscriptViewport(
  transcript: RefObject<HTMLDivElement | null>,
  following: RefObject<boolean>,
  revision: string,
  ready: boolean,
  content: unknown,
  status: string,
) {
  const anchor = useRef<SavedAnchor | null>(null);
  // Prepend commits queue native scroll events asynchronously. Those events
  // reflect the pre-restoration scrollTop, not a new reader gesture, and must
  // not overwrite the anchor we just restored.
  const restoringUntil = useRef(0);
  const latest = useRef({ transcript, following });
  latest.current = { transcript, following };

  const remember = useCallback((force = false) => {
    if (!force && performance.now() < restoringUntil.current) return;
    const node = latest.current.transcript.current;
    if (!node || (!force && latest.current.following.current)) {
      anchor.current = null;
      return;
    }
    const top = node.getBoundingClientRect().top;
    const rows = node.querySelectorAll<HTMLElement>("[data-transcript-row]");
    // Rows are in document order; avoid measuring every loaded row on each scroll.
    let left = 0;
    let right = rows.length;
    while (left < right) {
      const middle = (left + right) >>> 1;
      if (rows[middle].getBoundingClientRect().bottom <= top + 1)
        left = middle + 1;
      else right = middle;
    }
    const element = rows[left];
    anchor.current = element
      ? { rowId: element.dataset.transcriptRow!, offset: element.getBoundingClientRect().top - top }
      : null;
  }, []);

  const restore = useCallback(() => {
    const node = latest.current.transcript.current;
    if (!node) return;
    if (latest.current.following.current) {
      anchor.current = null;
      node.scrollTop = node.scrollHeight - node.clientHeight;
      return;
    }
    const saved = anchor.current;
    if (!saved) return;
    const element = findRow(node, saved.rowId);
    if (!element) return;
    const delta =
      element.getBoundingClientRect().top -
      node.getBoundingClientRect().top -
      saved.offset;
    if (Math.abs(delta) > 0.5) {
      restoringUntil.current = performance.now() + 120;
      node.scrollTop += delta;
    }
  }, []);

  // Pin an explicit anchor override for layout effects and ResizeObserver,
  // e.g. right after locating a row in an inline history window.
  const pin = useCallback((rowId: string, offset: number) => {
    anchor.current = { rowId, offset };
  }, []);

  useLayoutEffect(() => {
    anchor.current = null;
  }, [revision]);

  useLayoutEffect(restore, [restore, content, status]);

  useLayoutEffect(() => {
    const node = latest.current.transcript.current;
    const list = node?.querySelector(".message-list");
    if (!ready || !node || !list) return;
    // Prepending, images and composer panels can all change the visible tail.
    const observer = new ResizeObserver(restore);
    observer.observe(list);
    observer.observe(node);
    return () => observer.disconnect();
  }, [restore, revision, ready]);

  return [remember, pin] as const;
}
