/**
 * Clipboard write with a fallback for insecure origins and embedded webviews.
 *
 * `navigator.clipboard` is undefined outside a secure context, and async
 * clipboard permission is frequently denied in desktop app webviews. Copy
 * actions must still work and report success/failure to the user, so keep one
 * helper that tries the modern API, then a hidden textarea with `execCommand`.
 */
export async function writeClipboardText(text: string): Promise<boolean> {
  if (navigator.clipboard?.writeText) {
    try {
      await navigator.clipboard.writeText(text);
      return true;
    } catch {
      // Permission denied / transient failure: try the legacy path below.
    }
  }

  const textarea = document.createElement("textarea");
  textarea.value = text;
  textarea.setAttribute("readonly", "");
  textarea.style.position = "fixed";
  textarea.style.top = "0";
  textarea.style.left = "-9999px";
  textarea.style.opacity = "0";
  document.body.appendChild(textarea);
  try {
    textarea.focus({ preventScroll: true });
    textarea.select();
    textarea.setSelectionRange(0, text.length);
    return document.execCommand("copy");
  } catch {
    return false;
  } finally {
    textarea.remove();
  }
}
