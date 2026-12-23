/**
 * On touch devices, WebKit/Android WebView can latch CSS `:hover` on a tapped
 * row and keep it there after the finger lifts, leaving a grey press residue
 * on collapsed project or tool rows until the user taps elsewhere.
 *
 * Enable the `rpi-touch-input` class only for a real touch pointer so pointer
 * devices keep normal hover feedback. Hover styles are also gated behind
 * `@media (hover: hover)` in the stylesheets; this class lets us suppress
 * any hover/active residue on touch input without touching mouse behavior.
 */
export function installTouchPressReset(): () => void {
  const root = document.documentElement;

  const enable = () => root.classList.add("rpi-touch-input");

  const pointerdown = (event: PointerEvent) => {
    if (event.pointerType === "touch") {
      enable();
      return;
    }
    if (event.pointerType === "mouse" || event.pointerType === "pen") {
      // A hybrid device may switch back to a pointer; drop the touch-only
      // suppression so hover works again.
      root.classList.remove("rpi-touch-input");
    }
  };

  const touchstart = () => enable();

  // Legacy WebViews that do not emit PointerEvents still get touch detection.
  document.addEventListener("touchstart", touchstart, {
    passive: true,
    capture: true,
  });
  document.addEventListener("pointerdown", pointerdown, true);

  return () => {
    root.classList.remove("rpi-touch-input");
    document.removeEventListener("touchstart", touchstart, true);
    document.removeEventListener("pointerdown", pointerdown, true);
  };
}
