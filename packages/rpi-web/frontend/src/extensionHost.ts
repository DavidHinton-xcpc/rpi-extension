/**
 * Generic host API for optional rpi-web UI extensions.
 *
 * Extensions never edit host CSS or inject controls into host containers.
 * They register:
 *  - composer slots (composer-1..4; overflow folds into slot 5),
 *  - settings sections rendered inside the host Settings dialog,
 *  - toolbar buttons (pinned + overflow handled by the host).
 *
 * The host owns layout, density, theme and focus styles. Extension scripts
 * only receive a button/container element and attach behaviour.
 */

import { useSyncExternalStore } from "react";
import type {
  ComposerSlotId,
  ExtensionHostBridge,
  ExtensionRegister,
  SettingsSectionRegistration,
  SlotRegistration,
  ToolbarRegistration,
} from "@rpi/web-extension-sdk";

export type {
  ComposerSlotId,
  ExtensionHostBridge,
  ExtensionRegister,
  SettingsSectionRegistration,
  SlotRegistration,
  ToolbarRegistration,
};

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
 * Split registered composer slots into visible slots (1..4) and folded
 * overflow (slot 5).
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
    const wanted = entry.slot
      ? Number(entry.slot.slice(-1)) - 1
      : visible.length;
    if (visible.length >= 4 || visible[wanted]) folded.push(entry);
    else visible.push(entry);
  }
  const usedCount = visible.length + (folded.length ? 1 : 0);
  return { visible, folded, usedCount, hasDock: sorted.length > 0 };
}
