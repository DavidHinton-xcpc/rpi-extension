/**
 * Generic host API for optional rpi-web UI extensions.
 *
 * Extensions never edit host CSS or inject controls into host containers.
 * They register:
 *  - composer slots (composer-1..4; overflow folds into slot 5, slot 6 is the
 *    host-owned Extensions settings button),
 *  - settings sections rendered inside the host Settings dialog,
 *  - toolbar buttons (pinned + overflow handled by the host).
 *
 * The host owns layout, density, theme and focus styles. Extension scripts
 * only receive a button/container element and attach behaviour.
 */

import { useSyncExternalStore } from "react";

export type ComposerSlotId =
  | "composer-1"
  | "composer-2"
  | "composer-3"
  | "composer-4";

export interface SlotRegistration {
  /** Preferred slot among composer-1..4; omitted entries fill the next free. */
  slot?: ComposerSlotId;
  /** Stable id unique inside the registering extension. */
  id?: string;
  title: string;
  /** Lower order sorts first (defaults to registration order). */
  order?: number;
  /** Fill the host button (icon) and attach listeners; return a cleanup. */
  mount: (button: HTMLButtonElement) => void | (() => void);
}

export interface SettingsSectionRegistration {
  id: string;
  title: string;
  description?: string;
  order?: number;
  /** Render the plugin settings form into the host-owned container. */
  render: (container: HTMLElement) => void | (() => void);
}

export interface ToolbarRegistration {
  id: string;
  title: string;
  /** Inline SVG markup for the button icon. */
  icon: string;
  order?: number;
  onPress: () => void;
}

export interface RegisteredSlot extends SlotRegistration {
  key: string;
  extension: string;
  id: string;
  order: number;
}

export interface RegisteredSettingsSection extends SettingsSectionRegistration {
  key: string;
  extension: string;
  order: number;
}

export interface RegisteredToolbar extends ToolbarRegistration {
  key: string;
  extension: string;
  order: number;
}

export interface ExtensionStoreSnapshot {
  version: number;
  slots: RegisteredSlot[];
  settings: RegisteredSettingsSection[];
  toolbar: RegisteredToolbar[];
}

export type ExtensionRegister = (
  host: ExtensionHostBridge,
) =>
  | void
  | (() => void)
  | Promise<void | (() => void)>;

declare global {
  interface Window {
    __RPI_WEB_EXTENSIONS__?: Record<string, { register: ExtensionRegister }>;
  }
}

export interface ExtensionHostBridge {
  apiVersion: 1;
  name: string;
  title?: string;
  version?: string;
  apiPrefix?: string;
  getElement: () => HTMLTextAreaElement | null;
  getDraft: () => string;
  setDraft: (value: string) => void;
  isDisabled: () => boolean;
  isMobile: () => boolean;
  note: (message: string) => void;
  registerSlot: (registration: SlotRegistration) => () => void;
  registerSettingsSection: (
    registration: SettingsSectionRegistration,
  ) => () => void;
  registerToolbar: (registration: ToolbarRegistration) => () => void;
}

let version = 0;
let slots: RegisteredSlot[] = [];
let settings: RegisteredSettingsSection[] = [];
let toolbar: RegisteredToolbar[] = [];
let snapshot: ExtensionStoreSnapshot = { version, slots, settings, toolbar };
const listeners = new Set<() => void>();
let sequence = 0;

function publish() {
  version += 1;
  snapshot = {
    version,
    slots: slots.slice(),
    settings: settings.slice(),
    toolbar: toolbar.slice(),
  };
  listeners.forEach((listener) => listener());
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

function getSnapshot() {
  return snapshot;
}

export function useExtensionStore(): ExtensionStoreSnapshot {
  return useSyncExternalStore(subscribe, getSnapshot, getSnapshot);
}

function addSlot(extension: string, registration: SlotRegistration) {
  const key = `${extension}:${registration.id ?? `slot-${++sequence}`}`;
  if (slots.some((slot) => slot.key === key)) return () => {};
  const entry: RegisteredSlot = {
    ...registration,
    key,
    extension,
    id: registration.id ?? key,
    order: registration.order ?? slots.length,
  };
  slots = [...slots, entry];
  publish();
  return () => {
    if (!slots.some((slot) => slot.key === key)) return;
    slots = slots.filter((slot) => slot.key !== key);
    publish();
  };
}

function addSettingsSection(
  extension: string,
  registration: SettingsSectionRegistration,
) {
  const key = `${extension}:${registration.id}`;
  if (settings.some((section) => section.key === key)) return () => {};
  const entry: RegisteredSettingsSection = {
    ...registration,
    key,
    extension,
    order: registration.order ?? settings.length,
  };
  settings = [...settings, entry];
  publish();
  return () => {
    if (!settings.some((section) => section.key === key)) return;
    settings = settings.filter((section) => section.key !== key);
    publish();
  };
}

function addToolbar(extension: string, registration: ToolbarRegistration) {
  const key = `${extension}:${registration.id}`;
  if (toolbar.some((item) => item.key === key)) return () => {};
  const entry: RegisteredToolbar = {
    ...registration,
    key,
    extension,
    order: registration.order ?? toolbar.length,
  };
  toolbar = [...toolbar, entry];
  publish();
  return () => {
    if (!toolbar.some((item) => item.key === key)) return;
    toolbar = toolbar.filter((item) => item.key !== key);
    publish();
  };
}

export function createExtensionHost(
  extension: {
    name: string;
    title?: string;
    version?: string;
    apiPrefix?: string;
  },
  bridge: Pick<
    ExtensionHostBridge,
    "getElement" | "getDraft" | "setDraft" | "isDisabled" | "isMobile" | "note"
  >,
): ExtensionHostBridge {
  return {
    apiVersion: 1,
    ...extension,
    ...bridge,
    registerSlot: (registration) => addSlot(extension.name, registration),
    registerSettingsSection: (registration) =>
      addSettingsSection(extension.name, registration),
    registerToolbar: (registration) => addToolbar(extension.name, registration),
  };
}

/**
 * Split registered composer slots into visible slots (1..4), folded overflow
 * (slot 5) and the fixed host Extensions settings button (slot 6).
 */
export function resolveComposerDock(snapshot: ExtensionStoreSnapshot) {
  const sorted = snapshot.slots.slice().sort((a, b) => {
    const slotIndex = (slot?: ComposerSlotId) =>
      slot ? Number(slot.slice(-1)) - 1 : 99;
    return (
      slotIndex(a.slot) - slotIndex(b.slot) ||
      a.order - b.order ||
      a.key.localeCompare(b.key)
    );
  });
  const visible: RegisteredSlot[] = [];
  const folded: RegisteredSlot[] = [];
  for (const entry of sorted) {
    const wanted = entry.slot ? Number(entry.slot.slice(-1)) - 1 : visible.length;
    if (visible.length >= 4 || visible[wanted]) folded.push(entry);
    else visible.push(entry);
  }
  const usedCount =
    visible.length + (folded.length ? 1 : 0) + (sorted.length ? 1 : 0);
  return { visible, folded, usedCount, hasDock: sorted.length > 0 };
}
