// Reset the cadence on return to the foreground and refresh immediately.
export function startVisibleInterval(
  milliseconds: number,
  tick: () => void,
) {
  let interval: number | undefined;
  const stop = () => {
    window.clearInterval(interval);
    interval = undefined;
  };
  const start = () => {
    interval = window.setInterval(() => {
      if (!document.hidden) tick();
    }, milliseconds);
  };
  const onVisibilityChange = () => {
    if (document.hidden) {
      stop();
    } else if (interval === undefined) {
      start();
      tick();
    }
  };
  if (!document.hidden) start();
  document.addEventListener("visibilitychange", onVisibilityChange);
  return () => {
    stop();
    document.removeEventListener("visibilitychange", onVisibilityChange);
  };
}
