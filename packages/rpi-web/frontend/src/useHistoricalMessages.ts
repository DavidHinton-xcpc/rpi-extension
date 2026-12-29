import { useCallback, useLayoutEffect, useMemo, useRef, useState } from "react";
import { api, type MessageWindowPage } from "./api";
import { rowsFromMessages, type Row } from "./transcript";

export type HistoryTarget = { entryId: string; leafId: string };
type Cursor = { anchorId: string } | { beforeId: string } | { afterId: string };
type LoadedPage = {
  direction: "anchor" | "before" | "after";
  page: MessageWindowPage;
};
type WindowState = {
  scope: string;
  target: HistoryTarget;
  cursor: Cursor;
  pages: LoadedPage[];
  nextBeforeId: string | null;
  nextAfterId: string | null;
  loading: boolean;
  error: string;
  revision: number;
};

const PAGE_SIZE = 48;

/** Rebuild a single-order transcript from bounded pages. Earlier pages are
 * prepended in reverse load order, later pages appended in load order. */
function mergeRows(pages: LoadedPage[]): Row[] {
  const anchor = pages.filter(entry => entry.direction === "anchor");
  const before = pages.filter(entry => entry.direction === "before").reverse();
  const after = pages.filter(entry => entry.direction === "after");
  const rows: Row[] = [];
  const seen = new Set<string>();
  for (const entry of [...before, ...anchor, ...after]) {
    for (const row of rowsFromMessages(entry.page.messages)) {
      if (seen.has(row.id)) continue;
      seen.add(row.id);
      rows.push(row);
    }
  }
  return rows;
}

/** A contiguous window anchored at the selected message. Pages from both
 * edges are appended to the same reading surface, so the reader can scroll
 * through continuous context instead of paging one fixed window at a time.
 * Live rows and their SSE cursor stay independent. */
export function useHistoricalMessages(sessionId: string, scope: string) {
  const [state, setState] = useState<WindowState | null>(null);
  const binding = useRef(scope);
  binding.current = scope;
  const request = useRef<AbortController | null>(null);
  useLayoutEffect(() => () => {
    request.current?.abort();
    request.current = null;
  }, [scope]);

  const load = useCallback(async (target: HistoryTarget, cursor: Cursor) => {
    // Keep a single in-flight bounded query while still allowing a newer
    // selection to cancel it and start from a fresh anchor.
    if (request.current) return false;
    const controller = new AbortController();
    request.current = controller;
    const direction: LoadedPage["direction"] =
      "anchorId" in cursor ? "anchor" : "beforeId" in cursor ? "before" : "after";
    const current = () => !controller.signal.aborted && request.current === controller && binding.current === scope;
    setState(previous => {
      const keep = previous?.scope === scope && previous.target.entryId === target.entryId && previous.target.leafId === target.leafId;
      return {
        scope, target, cursor,
        pages: keep ? previous.pages : [],
        nextBeforeId: keep ? previous.nextBeforeId : null,
        nextAfterId: keep ? previous.nextAfterId : null,
        loading: true, error: "",
        revision: keep ? previous.revision : (previous?.revision ?? 0) + 1,
      };
    });
    try {
      const page = await api.messageWindow(sessionId, { ...cursor, leafId: target.leafId, limit: PAGE_SIZE }, controller.signal);
      if (!current()) return;
      setState(previous => {
        if (previous?.scope !== scope || previous.target.entryId !== target.entryId || previous.target.leafId !== target.leafId) return previous;
        const pages = [...previous.pages, { direction, page }];
        return {
          ...previous,
          cursor,
          pages,
          nextBeforeId: direction === "after"
            ? previous.nextBeforeId
            : page.hasMoreBefore ? page.nextBeforeId : null,
          nextAfterId: direction === "before"
            ? previous.nextAfterId
            : page.hasMoreAfter ? page.nextAfterId : null,
          loading: false, error: "",
          revision: previous.revision + 1,
        };
      });
    } catch (cause) {
      if (current()) setState(previous => previous?.scope === scope ? {
        ...previous, loading: false, error: cause instanceof Error ? cause.message : String(cause),
      } : previous);
      return true;
    } finally {
      if (request.current === controller) request.current = null;
    }
  }, [sessionId, scope]);
  const close = useCallback(() => {
    request.current?.abort();
    request.current = null;
    setState(null);
  }, []);
  const selected = state?.scope === scope ? state : null;
  // Never slice rendered rows: a message can expand into several rows, and
  // slicing from the end can cut away the selected user message itself.
  const selectedPages = selected?.pages;
  const rows = useMemo(
    () => (selectedPages ? mergeRows(selectedPages) : []),
    [selectedPages],
  );
  const pages = selected?.pages ?? [];
  const page = [...pages].reverse().find(entry => entry.direction === "anchor")?.page ?? pages.at(-1)?.page ?? null;
  return {
    active: Boolean(selected), rows,
    page,
    pages,
    nextBeforeId: selected?.nextBeforeId ?? null,
    nextAfterId: selected?.nextAfterId ?? null,
    cursor: selected?.cursor,
    target: selected?.target,
    loading: selected?.loading ?? false,
    error: selected?.error ?? "",
    revision: selected?.revision ?? 0,
    hasMoreBefore: Boolean(selected?.nextBeforeId),
    hasMoreAfter: Boolean(selected?.nextAfterId),
    open: (target: HistoryTarget) => {
      if (selected?.target.entryId === target.entryId && selected.target.leafId === target.leafId) return;
      request.current?.abort();
      request.current = null;
      void load(target, { anchorId: target.entryId });
    },
    retry: () => { if (selected && !request.current) void load(selected.target, selected.cursor); },
    earlier: () => {
      if (selected?.nextBeforeId && !request.current && !selected.loading)
        void load(selected.target, { beforeId: selected.nextBeforeId });
    },
    later: () => {
      if (selected?.nextAfterId && !request.current && !selected.loading)
        void load(selected.target, { afterId: selected.nextAfterId });
    },
    cancelPending: () => {
      request.current?.abort();
      request.current = null;
      setState(previous => previous?.scope === scope ? { ...previous, loading: false, error: "" } : previous);
    },
    close,
  };
}
