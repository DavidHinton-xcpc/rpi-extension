/**
 * Runtime loader for optional rpi-web UI extensions.
 *
 * The host advertises installed extensions in `/api/v1/capabilities` as
 * `webExtensions: [{name, ui, ...}]`. Each module may export
 * `register(host: ExtensionHostBridge)` to claim UI slots, settings sections
 * and toolbar buttons. The host owns every container, style and density; an
 * extension never edits host CSS or mounts into host-owned DOM containers.
 *
 * With no extension installed, nothing is fetched or executed. A broken
 * optional extension never breaks the Web workspace.
 */

import { detectLanguage, translate } from "./i18n";
import {
  createExtensionHost,
  type ExtensionHostBridge,
  type ExtensionRegister,
} from "./extensionHost";

export interface WebExtensionDescriptor {
  name?: string;
  title?: string;
  version?: string;
  ui?: string;
  apiPrefix?: string;
  capabilities?: string[];
}

export interface ExtensionBridgeInput {
  getElement: () => HTMLTextAreaElement | null;
  getDraft: () => string;
  setDraft: (value: string) => void;
  isDisabled: () => boolean;
  isMobile: () => boolean;
  note: (message: string) => void;
}

interface LegacyVoiceHost {
  register: (
    bridge: ExtensionBridgeInput,
  ) => (() => void) | Promise<() => void>;
}

interface ExtensionModule {
  register?: ExtensionRegister;
}

declare global {
  interface Window {
    /** Legacy v1 bridge kept for an already-installed rpi-voice-input bundle. */
    __RPI_VOICE_INPUT__?: LegacyVoiceHost;
    /** Generic per-extension registration published by module bundles. */
    __RPI_WEB_EXTENSIONS__?: Record<string, { register: ExtensionRegister }>;
  }
}

const loaded = new Set<string>();
const retries = new Map<string, number>();
const hosts = new Map<string, ExtensionHostBridge>();
let hostVersion = 0;
const hostListeners = new Set<() => void>();

export interface ExtensionRegistrySnapshot {
  version: number;
  hosts: ExtensionHostBridge[];
}

let hostSnapshot: ExtensionRegistrySnapshot = {
  version: hostVersion,
  hosts: [],
};

function publishHosts() {
  hostVersion += 1;
  hostSnapshot = { version: hostVersion, hosts: [...hosts.values()] };
  hostListeners.forEach((listener) => listener());
}

export function subscribeExtensionHosts(listener: () => void) {
  hostListeners.add(listener);
  return () => hostListeners.delete(listener);
}

export function getExtensionHostsSnapshot() {
  return hostSnapshot;
}

export function getExtensionPreferences() {
  try {
    const raw = localStorage.getItem("rpi-extension-preferences");
    const parsed = raw ? (JSON.parse(raw) as Record<string, unknown>) : {};
    return parsed && typeof parsed === "object" ? parsed : {};
  } catch {
    return {};
  }
}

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
  bridge: ExtensionBridgeInput,
): Promise<void> {
  if (!extensions?.length) return;
  for (const ext of extensions) {
    const ui = ext?.ui;
    if (typeof ui !== "string" || !ui || loaded.has(ui)) continue;
    const name = ext.name || ui.split(/[?#]/, 1)[0];
    loaded.add(ui);
    try {
      const entry = entryUrl(ui, ext.name);
      const module = (await import(/* @vite-ignore */ entry)) as ExtensionModule;
      const register =
        typeof module.register === "function"
          ? module.register
          : window.__RPI_WEB_EXTENSIONS__?.[name]?.register;
      if (typeof register === "function") {
        const host = createExtensionHost(
          {
            name,
            title: ext.title,
            version: ext.version,
            apiPrefix: ext.apiPrefix,
          },
          bridge,
        );
        hosts.set(name, host);
        publishHosts();
        await register(host);
      } else if (ext.name === "rpi-voice-input") {
        if (!window.__RPI_VOICE_INPUT__)
          throw new Error("Voice input registration bridge is missing");
        // Bundles built as an app (no exported register()) fall back to the
        // window bridge. Pass the full host bridge so the plugin still claims
        // slots through the host instead of mounting into .composer-options.
        const host = createExtensionHost(
          {
            name,
            title: ext.title,
            version: ext.version,
            apiPrefix: ext.apiPrefix,
          },
          bridge,
        );
        hosts.set(name, host);
        publishHosts();
        await window.__RPI_VOICE_INPUT__.register(host);
      }
      retries.delete(ui);
    } catch (cause) {
      loaded.delete(ui);
      retries.set(ui, (retries.get(ui) ?? 0) + 1);
      console.warn(`[rpi-web] Plugin ${name} UI failed to load (${ui})`, cause);
      hosts.delete(name);
      publishHosts();
      bridge.note(translate(detectLanguage(), "extensionUiFailed", { name }));
    }
  }
}
