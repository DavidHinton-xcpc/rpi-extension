/**
 * Touch taps must not leave a latched `:hover` or `:active` highlight on the
 * tapped control. WebKit/Android WebView can keep CSS `:hover` on a row after
 * the finger lifts, leaving a grey press residue on collapsed project or tool
 * rows until the user taps elsewhere.
 *
 * Clear pseudo-state residue by blurring the touched control and toggling a
 * short-lived `rpi-touch-press` class that suppresses only `:hover`/`:active`
 * paint inside that control's subtree (see touchPress.css). Unlike a
 * document-wide `!important` override, this never repaints unrelated layers
 * such as translucent sidebars, modal backdrops or dialogs.
 */
const PRESS_CLEAR_MS = 80;

export function installTouchPressReset(): () => void {
  const pressed = new Set<HTMLElement>();
  let clearTimer: number | undefined;

  const controlFor = (target: EventTarget | null) => {
    if (!(target instanceof Element)) return null;
    return target.closest<HTMLElement>(
      'button, a[href], summary, [tabindex]:not([tabindex="-1"])',
    );
  };

  const clear = () => {
    window.clearTimeout(clearTimer);
    clearTimer = undefined;
    for (const control of pressed) control.classList.remove("rpi-touch-press");
    pressed.clear();
  };

  const scheduleClear = () => {
    window.clearTimeout(clearTimer);
    clearTimer = window.setTimeout(clear, PRESS_CLEAR_MS);
  };

  const mark = (target: EventTarget | null) => {
    const control = controlFor(target);
    if (!control) return;
    clear();
    pressed.add(control);
    control.classList.add("rpi-touch-press");
    scheduleClear();
  };

  const pointerdown = (event: PointerEvent) => {
    if (event.pointerType === "touch") mark(event.target);
  };

  const touchstart = (event: TouchEvent) => {
    // Legacy WebViews that do not emit PointerEvents still get touch detection.
    if (typeof PointerEvent === "undefined") mark(event.target);
  };

  const release = (event: Event) => {
    if (!(event instanceof PointerEvent) && !(event instanceof MouseEvent))
      return;
    // Compatibility mouse events synthesized after a touch have
    // pointerType="" (MouseEvent), so do not use them to reject touch taps.
    if (event instanceof PointerEvent && event.pointerType !== "touch") return;
    const control = controlFor(event.target) ?? [...pressed].at(-1);
    if (control) control.blur();
    if (pressed.size > 0) scheduleClear();
  };

  // Clear on the compatibility click/pointerup that follows a tap, and keep a
  // short fallback for touch gestures that never synthesize a click.
  document.addEventListener("touchstart", touchstart, {
    passive: true,
    capture: true,
  });
  document.addEventListener("pointerdown", pointerdown, true);
  document.addEventListener("pointerup", release, true);
  document.addEventListener("pointercancel", clear, true);
  document.addEventListener("click", release, true);

  return () => {
    clear();
    document.removeEventListener("touchstart", touchstart, true);
    document.removeEventListener("pointerdown", pointerdown, true);
    document.removeEventListener("pointerup", release, true);
    document.removeEventListener("pointercancel", clear, true);
    document.removeEventListener("click", release, true);
  };
}
