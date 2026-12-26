/**
 * Runtime loader for optional rpi-web UI extensions.
 *
 * The host advertises installed extensions in `/api/v1/capabilities` as
 * `webExtensions: [{name, ui, ...}]`. This loader injects each extension's
 * entry script once and provides a thin, non-breaking composer bridge. With no
 * extension installed, nothing is fetched or executed.
 */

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
  register: (composer: ComposerBridge) => () => void;
}

declare global {
  interface Window {
    __RPI_VOICE_INPUT__?: WebExtensionHost;
  }
}

const loaded = new Set<string>();

export async function loadWebExtensions(
  extensions: WebExtensionDescriptor[] | undefined,
  getElement: () => HTMLTextAreaElement | null,
  getDraft: () => string,
  setDraft: (value: string) => void,
  note: (message: string) => void,
): Promise<void> {
  if (!extensions?.length) return;
  for (const ext of extensions) {
    const ui = ext.ui;
    if (!ui || !ui.startsWith("/extensions/") || loaded.has(ui)) continue;
    loaded.add(ui);
    try {
      await injectScript(ui);
      if (ext.name === "rpi-voice-input") {
        const host = window.__RPI_VOICE_INPUT__;
        if (host) {
          host.register({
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
      }
    } catch {
      // A broken optional extension must never break the Web workspace.
      loaded.delete(ui);
    }
  }
}

function injectScript(entry: string): Promise<void> {
  return new Promise((resolve, reject) => {
    const script = document.createElement("script");
    script.type = "module";
    script.src = entry;
    script.onload = () => resolve();
    script.onerror = () => reject(new Error(`failed to load ${entry}`));
    document.head.appendChild(script);
  });
}
