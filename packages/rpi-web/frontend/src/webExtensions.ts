/**
 * Runtime loader for optional rpi-web UI extensions.
 *
 * The host advertises installed extensions in `/api/v1/capabilities` as
 * `webExtensions: [{name, ui, ...}]`. This loader imports each extension's
 * entry script once and provides a thin, non-breaking composer bridge. With no
 * extension installed, nothing is fetched or executed.
 */

import { detectLanguage, translate } from "./i18n";

export interface WebExtensionDescriptor {
  name?: string;
  ui?: string;
  apiPrefix?: string;
  capabilities?: string[];
}

interface ComposerBridge {
  getElement: () => HTMLTextAreaElement | null;
  getDraft: () => string;
  setDraft: (value: string) => void;
  isDisabled: () => boolean;
  isMobile: () => boolean;
  note: (message: string) => void;
}

interface WebExtensionHost {
  register: (composer: ComposerBridge) => (() => void) | Promise<() => void>;
}

declare global {
  interface Window {
    __RPI_VOICE_INPUT__?: WebExtensionHost;
  }
}

const loaded = new Set<string>();
const retries = new Map<string, number>();

function entryUrl(ui: string, name?: string): string {
  const path = ui.split(/[?#]/, 1)[0];
  const prefix = name ? `/extensions/${name}/` : "/extensions/";
  const url = new URL(ui, window.location.origin);
  const parts = path.slice(prefix.length).split("/");
  if (
    !path.startsWith(prefix) ||
    !url.pathname.startsWith(prefix) ||
    /[%:\\]/.test(path) ||
    parts.some((part) => !part || part === "." || part === "..")
  ) {
    throw new Error("Invalid extension UI path");
  }
  // A fresh fragment bypasses cached module failures without changing the request.
  const retry = retries.get(ui);
  if (retry) url.hash += `#retry-${retry}`;
  return url.href;
}

export async function loadWebExtensions(
  extensions: WebExtensionDescriptor[] | undefined,
  getElement: () => HTMLTextAreaElement | null,
  getDraft: () => string,
  setDraft: (value: string) => void,
  note: (message: string) => void,
): Promise<void> {
  if (!extensions?.length) return;
  for (const ext of extensions) {
    const ui = ext?.ui;
    if (typeof ui !== "string" || !ui || loaded.has(ui)) continue;
    const name = ext.name || ui.split(/[?#]/, 1)[0];
    loaded.add(ui);
    try {
      // A module script's load event also fires on evaluation errors.
      const entry = entryUrl(ui, ext.name);
      await import(/* @vite-ignore */ entry);
      if (ext.name === "rpi-voice-input") {
        const host = window.__RPI_VOICE_INPUT__;
        if (!host)
          throw new Error("Voice input registration bridge is missing");
        await host.register({
          getElement,
          getDraft,
          setDraft,
          isDisabled: () =>
            Boolean(
              document.querySelector(
                "dialog[open], .dialog-card, .composer-queue-editing",
              ),
            ),
          isMobile: () => window.matchMedia("(max-width: 760px)").matches,
          note,
        });
      }
      retries.delete(ui);
    } catch (cause) {
      loaded.delete(ui);
      retries.set(ui, (retries.get(ui) ?? 0) + 1);
      console.warn(`[rpi-web] Plugin ${name} UI failed to load (${ui})`, cause);
      note(translate(detectLanguage(), "extensionUiFailed", { name }));
    }
  }
}
