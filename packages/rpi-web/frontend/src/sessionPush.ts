import { ApiError } from "./api";

const INVALIDATION_WINDOW_MS = 40;
const RETRY_DELAYS_MS = [500, 1500];
const RETRYABLE_HTTP_STATUSES = new Set([408, 429, 500, 502, 503, 504]);

export const SESSION_PUSH_EVENTS = ["sessions_changed", "queue_changed"] as const;

export function isPushInvalidation(event: MessageEvent<string>) {
  try {
    const data: unknown = JSON.parse(event.data);
    return data !== null && typeof data === "object" && !Array.isArray(data);
  } catch {
    return false;
  }
}

export function isRetryablePushRead(error: unknown) {
  if (error instanceof ApiError) return RETRYABLE_HTTP_STATUSES.has(error.status);
  return (
    error instanceof TypeError ||
    (error instanceof DOMException &&
      (error.name === "AbortError" || error.name === "TimeoutError"))
  );
}

export function coalesceRefresh(
  signal: AbortSignal,
  refresh: () => Promise<unknown>,
) {
  let timer: number | undefined;
  let reading = false;
  let dirty = false;
  let retry = 0;

  const schedule = (delay: number) => {
    if (signal.aborted || reading || timer !== undefined) return;
    timer = window.setTimeout(() => void read(), delay);
  };

  const invalidate = () => {
    if (signal.aborted) return;
    dirty = true;
    if (retry > 0) {
      window.clearTimeout(timer);
      timer = undefined;
      retry = 0;
    }
    schedule(INVALIDATION_WINDOW_MS);
  };

  async function read() {
    timer = undefined;
    if (signal.aborted) return;
    dirty = false;
    reading = true;
    let retryable = false;
    try {
      await refresh();
    } catch (error) {
      retryable = isRetryablePushRead(error);
    } finally {
      reading = false;
    }
    if (dirty) {
      schedule(INVALIDATION_WINDOW_MS);
    } else if (retryable && retry < RETRY_DELAYS_MS.length) {
      schedule(RETRY_DELAYS_MS[retry++]);
    } else {
      retry = 0;
    }
  }

  signal.addEventListener("abort", () => window.clearTimeout(timer), {
    once: true,
  });
  return invalidate;
}
