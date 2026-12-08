const SOCKET_OPEN_TIMEOUT_MS = 10_000;
const HIDDEN_GRACE_MS = 30_000;

type SessionEventStreamOptions = {
  sessionId?: string;
  eventEpoch?: string;
  useWebSocket: boolean;
  push?: boolean;
  getAfter?: () => number;
  signal: AbortSignal;
  events: readonly string[];
  onEvent: (event: MessageEvent<string>) => void;
  onOpen: () => void;
  onError: () => void;
};

function decodeSocketEvent(data: unknown): MessageEvent<string> | null {
  if (typeof data !== "string") return null;
  try {
    const frame = JSON.parse(data);
    if (
      typeof frame?.event !== "string" ||
      (frame.id !== undefined &&
        (!Number.isSafeInteger(frame.id) || frame.id < 0)) ||
      !frame.data ||
      typeof frame.data !== "object" ||
      Array.isArray(frame.data)
    )
      return null;
    return new MessageEvent(frame.event, {
      lastEventId: frame.id === undefined ? "" : String(frame.id),
      data: JSON.stringify(frame.data),
    });
  } catch {
    return null;
  }
}

export function openSessionEventStream(options: SessionEventStreamOptions) {
  const { signal } = options;
  const events = new Set(options.events);
  const canPark = options.useWebSocket || options.push;
  let preferSocket = options.useWebSocket;
  let socket: WebSocket | null = null;
  let source: EventSource | null = null;
  let openTimer: number | undefined;
  let hiddenTimer: number | undefined;
  let closed = false;

  const path = (endpoint: "events" | "socket") => {
    const query = new URLSearchParams();
    const base = options.sessionId
      ? `/api/v1/sessions/${encodeURIComponent(options.sessionId)}`
      : "/api/v1/live";
    if (options.getAfter) query.set("after", String(options.getAfter()));
    if (options.eventEpoch) query.set("eventEpoch", options.eventEpoch);
    if (options.push) query.set("push", "1");
    return `${base}/${endpoint}?${query}`;
  };

  const closeSocket = () => {
    window.clearTimeout(openTimer);
    const previous = socket;
    socket = null;
    previous?.close();
  };

  const disconnect = () => {
    closeSocket();
    const previous = source;
    source = null;
    previous?.close();
  };

  const close = () => {
    closed = true;
    signal.removeEventListener("abort", close);
    window.clearTimeout(hiddenTimer);
    document.removeEventListener("visibilitychange", onVisibility);
    disconnect();
  };

  const connectSse = () => {
    if (closed) return;
    preferSocket = false;
    closeSocket();
    const next = new EventSource(path("events"));
    source = next;
    next.onopen = () => {
      if (source === next) options.onOpen();
    };
    next.onerror = () => {
      if (source === next) options.onError();
    };
    for (const name of events)
      next.addEventListener(name, (event) => {
        if (source === next) options.onEvent(event as MessageEvent<string>);
      });
  };

  const connectSocket = () => {
    const url = new URL(path("socket"), window.location.origin);
    url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
    let next: WebSocket;
    try {
      next = new WebSocket(url);
    } catch {
      connectSse();
      return;
    }
    socket = next;
    const fallback = () => {
      if (socket === next) connectSse();
    };
    openTimer = window.setTimeout(fallback, SOCKET_OPEN_TIMEOUT_MS);
    next.onopen = () => {
      if (socket !== next) return;
      window.clearTimeout(openTimer);
      options.onOpen();
    };
    next.onclose = fallback;
    next.onerror = fallback;
    next.onmessage = ({ data }) => {
      if (socket !== next) return;
      const event = decodeSocketEvent(data);
      if (!event) fallback();
      else if (events.has(event.type)) options.onEvent(event);
    };
  };

  const connect = () => {
    if (preferSocket) connectSocket();
    else connectSse();
  };

  function onVisibility() {
    window.clearTimeout(hiddenTimer);
    if (closed || (source && !options.push)) return;
    if (document.hidden) {
      hiddenTimer = window.setTimeout(() => {
        if (!source || options.push) disconnect();
      }, HIDDEN_GRACE_MS);
    } else if (!socket && !source) {
      connect();
    }
  }

  if (!signal.aborted) {
    signal.addEventListener("abort", close, { once: true });
    if (canPark) document.addEventListener("visibilitychange", onVisibility);
    connect();
    if (canPark) onVisibility();
  }
  return { close };
}
