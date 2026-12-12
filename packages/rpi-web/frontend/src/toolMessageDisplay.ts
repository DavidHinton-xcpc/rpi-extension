// Browser-local preference controlling how tool messages appear in the
// transcript. This is presentation only: native rows and IDs stay intact.

export type ToolMessageDisplay = "grouped" | "flat";

const STORAGE_KEY = "rpi-web-tool-message-display";
// Adjacent tool calls collapse into one row by default, matching WorkrPi.
// "flat" stays one card per call and is what a stored preference can select.
const DEFAULT_PREFERENCE: ToolMessageDisplay = "grouped";

let fallback: ToolMessageDisplay | null = null;
let unpersisted = false;

export function normalizeToolMessageDisplay(
  value: unknown,
): ToolMessageDisplay {
  return value === "grouped" || value === "flat" ? value : DEFAULT_PREFERENCE;
}

export function readToolMessageDisplay(): ToolMessageDisplay {
  if (unpersisted) return fallback ?? DEFAULT_PREFERENCE;
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    return raw === null ? DEFAULT_PREFERENCE : normalizeToolMessageDisplay(raw);
  } catch {
    return fallback ?? DEFAULT_PREFERENCE;
  }
}

export function writeToolMessageDisplay(value: ToolMessageDisplay) {
  const next = normalizeToolMessageDisplay(value);
  fallback = next;
  try {
    localStorage.setItem(STORAGE_KEY, next);
    unpersisted = false;
  } catch {
    unpersisted = true;
  }
}

export const TOOL_MESSAGE_DISPLAY_STORAGE_KEY = STORAGE_KEY;
