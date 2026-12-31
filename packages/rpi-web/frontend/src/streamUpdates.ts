/**
 * Frame-coalesced application of streamed assistant updates.
 *
 * A live assistant turn emits one `message_update` per token, and each frame
 * carries the whole accumulated message. Applying every frame re-projects the
 * transcript and re-renders every row, which is what makes typing, scrolling
 * and streaming feel sluggish on a long session.
 *
 * This scheduler keeps only the newest frame per assistant message and applies
 * the queued entries once per animation frame. Any other event flushes the
 * queue first, so the native event order is preserved. Entries recorded for a
 * session that is no longer active are dropped: a frame scheduled before
 * navigation must not paint into the new session.
 */

export interface CoalescedUpdate<TEvent> {
  event: TEvent;
  seq: number;
  sessionId: string;
}

export interface UpdateScheduler<TEvent> {
  /** Queue the newest frame for `key`, scheduling a flush if none is pending. */
  queue(key: string, event: TEvent, seq: number): void;
  /** Apply everything queued now; called before any non-streamed event. */
  flush(): void;
  /** Drop queued frames and cancel a pending flush (sign-out, teardown). */
  discard(): void;
}

export function createUpdateScheduler<TEvent>(options: {
  /** The session whose frames may still be applied. */
  activeSessionId(): string;
  apply(event: TEvent, seq: number): void;
  /** Injectable for tests; defaults to the page's animation frame. */
  schedule?(callback: () => void): number;
  cancel?(handle: number): void;
}): UpdateScheduler<TEvent> {
  const schedule =
    options.schedule ??
    ((callback: () => void) => requestAnimationFrame(callback));
  const cancel = options.cancel ?? ((handle: number) => cancelAnimationFrame(handle));
  const pending = new Map<string, CoalescedUpdate<TEvent>>();
  let handle = 0;

  const flush = () => {
    handle = 0;
    if (!pending.size) return;
    const entries = [...pending.values()];
    pending.clear();
    for (const entry of entries)
      if (entry.sessionId === options.activeSessionId())
        options.apply(entry.event, entry.seq);
  };

  return {
    queue(key, event, seq) {
      pending.set(key, { event, seq, sessionId: options.activeSessionId() });
      if (handle) return;
      handle = schedule(flush);
    },
    flush() {
      if (handle) {
        cancel(handle);
        handle = 0;
      }
      flush();
    },
    discard() {
      pending.clear();
      if (handle) {
        cancel(handle);
        handle = 0;
      }
    },
  };
}
