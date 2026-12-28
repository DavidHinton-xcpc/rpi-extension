/**
 * Touch taps must leave no pressed, hover, or focused residue on the activated
 * control. WebKit/Android WebView may latch `:hover` on the tapped row and keep
 * focus, `:focus-visible` and `:focus-within` row highlights until the user
 * taps elsewhere, making a collapsed folder or tool row look permanently
 * pressed after expanding and collapsing it again.
 *
 * On touch, suppress `:hover` completely (see touchPress.css): CSS `:hover`
 * rules are the persistent highlight, so pointer-device hover stays intact.
 * This module additionally blurs controls activated by a touch pointer after
 * the browser has applied its own focus. Blur from both pointerup and the
 * compatibility click, because WebViews differ on which synthesized event
 * applies focus. Mouse and keyboard focus on unrelated elements is untouched;
 * an intentional focus change made by a click handler (for example, focusing
 * the composer) is also kept.
 */
export function installTouchFocusReset(): () => void {
  const touched = new Set<HTMLElement>();
  let clearTimer: number | undefined;

  const controlFor = (target: EventTarget | null) => {
    if (!(target instanceof Element)) return null;
    return target.closest<HTMLElement>(
      'button, a[href], summary, [tabindex]:not([tabindex="-1"])',
    );
  };

  const remember = (event: PointerEvent) => {
    if (event.pointerType !== "touch") return;
    const control = controlFor(event.target);
    if (!control) return;
    touched.add(control);
    window.clearTimeout(clearTimer);
  };

  const blurTouched = (eventTarget: EventTarget | null) => {
    requestAnimationFrame(() => {
      for (const control of touched) {
        const active = document.activeElement;
        const target = controlFor(eventTarget);
        // Click handlers that focus a text input intentionally keep focus.
        if (
          active instanceof HTMLInputElement ||
          active instanceof HTMLTextAreaElement ||
          (target !== control &&
            target instanceof HTMLElement &&
            control.contains(target))
        )
          continue;
        if (active === control || active === document.body) control.blur();
        else if (active instanceof HTMLElement && control.contains(active))
          active.blur();
      }
    });
  };

  const pointerup = (event: PointerEvent) => {
    if (event.pointerType !== "touch") return;
    blurTouched(event.target);
    // A tap that becomes a scroll never produces click; release the tracked
    // control after the compatibility mouse/click sequence.
    clearTimer = window.setTimeout(() => {
      touched.clear();
    }, 100);
  };

  const click = (event: MouseEvent) => {
    blurTouched(event.target);
    window.clearTimeout(clearTimer);
    clearTimer = window.setTimeout(() => {
      touched.clear();
    }, 0);
  };

  // A keyboard action can refocus the tapped control before the next paint.
  // Retire the touch immediately so its queued blur cannot steal that focus.
  const clearTouch = () => {
    window.clearTimeout(clearTimer);
    touched.clear();
  };

  document.addEventListener("pointerdown", remember, true);
  document.addEventListener("pointerup", pointerup, true);
  document.addEventListener("pointercancel", clearTouch, true);
  document.addEventListener("keydown", clearTouch, true);
  document.addEventListener("click", click, true);

  return () => {
    clearTouch();
    document.removeEventListener("keydown", clearTouch, true);
    document.removeEventListener("pointerdown", remember, true);
    document.removeEventListener("pointerup", pointerup, true);
    document.removeEventListener("pointercancel", clearTouch, true);
    document.removeEventListener("click", click, true);
  };
}
