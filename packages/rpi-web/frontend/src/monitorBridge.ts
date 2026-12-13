/**
 * Android shell bridge for background run monitoring.
 *
 * The system WebView suspends this page once the app is backgrounded, so its
 * own event stream and completion toast cannot run. The native shell offers a
 * write-only `window.RpiMonitor` that keeps the session's event stream open
 * and posts a system notification when the run settles. The page only tells it
 * what to watch; it never hands over control of the session.
 */

/** The narrow surface the shell injects; absent in an ordinary browser tab. */
interface RpiMonitorShell {
  arm(payload: string): void;
  disarm(): void;
}

declare global {
  interface Window {
    RpiMonitor?: RpiMonitorShell;
  }
}

export type MonitorOutcome = "completed" | "failed";

export type MonitorSettlement = {
  sessionId: string;
  outcome: string;
  /** The bridge's event sequence of the settlement, when it carried one. */
  seq: number | null;
};

/** True when the page runs inside a shell that can watch sessions. */
function shell(): RpiMonitorShell | undefined {
  return typeof window !== "undefined" ? window.RpiMonitor : undefined;
}

export function monitorShellAvailable(): boolean {
  return shell() !== undefined;
}

/** Payload for `arm`; bounded and validated again on the native side. */
export function armPayload(input: {
  sessionId: string;
  after: number;
  title: string;
}): string {
  return JSON.stringify({
    sessionId: input.sessionId,
    after: Math.max(0, Math.floor(input.after)),
    title: input.title.slice(0, 160),
  });
}

/**
 * Tell the shell which session to watch while the page is suspended.
 * Called on every run boundary so the shell resumes from the newest event
 * the page has already applied.
 */
export function armMonitor(input: {
  sessionId: string;
  after: number;
  title: string;
}): void {
  try {
    shell()?.arm(armPayload(input));
  } catch {
    // A missing or broken shell leaves the page's own behaviour untouched.
  }
}

/** Stop watching; called when no run is in flight. */
export function disarmMonitor(): void {
  try {
    shell()?.disarm();
  } catch {
    /* see armMonitor */
  }
}

/** Read a `rpi:monitor` event's detail; `null` unless it is well-formed. */
export function monitorSettlement(detail: unknown): MonitorSettlement | null {
  if (detail === null || typeof detail !== "object") return null;
  const value = detail as Record<string, unknown>;
  if (typeof value.sessionId !== "string" || !value.sessionId) return null;
  if (typeof value.outcome !== "string" || !value.outcome) return null;
  const seq = value.seq;
  return {
    sessionId: value.sessionId,
    outcome: value.outcome,
    seq:
      typeof seq === "number" && Number.isSafeInteger(seq) && seq >= 0
        ? seq
        : null,
  };
}

/** Read a `rpi:open-session` event's detail; `null` unless well-formed. */
export function monitorOpenRequest(detail: unknown): string | null {
  if (detail === null || typeof detail !== "object") return null;
  const value = (detail as Record<string, unknown>).sessionId;
  return typeof value === "string" && /^[A-Za-z0-9_-]{1,128}$/.test(value)
    ? value
    : null;
}

/**
 * Whether a settlement the shell observed is new to this page.
 *
 * The page's own stream may have delivered the same `agent_settled` before it
 * was suspended, and the shell resumes from the page's cursor, so a duplicate
 * is possible. The sequence is authoritative when both sides have one.
 */
export function settlementIsNew(
  observed: MonitorSettlement,
  lastSettledSeq: number | null,
  seenKeys: Set<string>,
): boolean {
  const key = `${observed.sessionId}:${observed.seq ?? observed.outcome}`;
  if (seenKeys.has(key)) return false;
  if (
    observed.seq !== null &&
    lastSettledSeq !== null &&
    observed.seq <= lastSettledSeq
  )
    return false;
  seenKeys.add(key);
  return true;
}

/** Outcomes the page and the shell both treat as a failed run. */
export function isFailedSettlementOutcome(outcome: string): boolean {
  return ["failed", "error", "interrupted", "aborted", "stopped"].includes(
    outcome,
  );
}

/** Subscribe to shell events; returns the unsubscribe function. */
export function listenToMonitor(
  onSettlement: (settlement: MonitorSettlement) => void,
  onOpenSession: (sessionId: string) => void,
  target: EventTarget = window,
): () => void {
  const settled = (event: Event) => {
    const settlement = monitorSettlement((event as CustomEvent).detail);
    if (settlement) onSettlement(settlement);
  };
  const open = (event: Event) => {
    const sessionId = monitorOpenRequest((event as CustomEvent).detail);
    if (sessionId) onOpenSession(sessionId);
  };
  target.addEventListener("rpi:monitor", settled);
  target.addEventListener("rpi:open-session", open);
  return () => {
    target.removeEventListener("rpi:monitor", settled);
    target.removeEventListener("rpi:open-session", open);
  };
}
