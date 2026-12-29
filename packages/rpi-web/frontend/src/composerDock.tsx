import { useEffect, useRef, type CSSProperties, type MouseEvent } from "react";
import {
  resolveComposerDock,
  useExtensionStore,
  type RegisteredSettingsSection,
  type RegisteredSlot,
  type RegisteredToolbar,
} from "./extensionHost";

/** Host-owned composer dock for registered extension slots (1..4, folded 5). */
export function ComposerDock() {
  const store = useExtensionStore();
  const { visible, folded, usedCount, hasDock } = resolveComposerDock(store);
  if (!hasDock) return null;
  const cells = Math.max(1, visible.length + (folded.length ? 1 : 0));
  return (
    <div
      className="composer-dock e1"
      role="group"
      aria-label={`Plugin dock (${usedCount} of 5 slots)`}
      data-used={usedCount}
      data-cells={cells}
      style={
        {
          "--e-cell": usedCount <= 4 ? "34px" : "32px",
          "--e-gap": usedCount <= 3 ? "4px" : usedCount === 4 ? "3px" : "2px",
          "--e-cols": cells,
        } as CSSProperties
      }
    >
      {visible.map((slot) => (
        <HostSlot key={slot.key} slot={slot} />
      ))}
      {folded.length > 0 && (
        <details className="composer-dock-fold">
          <summary
            className="composer-dock-button"
            aria-label={`Folded plugins (${folded.length})`}
            title={`Folded plugins (${folded.length})`}
          >
            ⋯
          </summary>
          <div className="composer-dock-menu">
            {folded.map((slot) => (
              <HostSlot key={slot.key} slot={slot} menu />
            ))}
          </div>
        </details>
      )}
    </div>
  );
}

function HostSlot({
  slot,
  menu = false,
}: {
  slot: RegisteredSlot;
  menu?: boolean;
}) {
  const ref = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    const button = ref.current;
    if (!button) return;
    return slot.mount(button);
  }, [slot]);
  const stopSubmit = (event: MouseEvent<HTMLButtonElement>) => {
    // A slot inside the composer form must not become its implicit submit
    // button. The extension's own listener still receives the click.
    if (event.currentTarget.closest("form")) event.preventDefault();
  };
  return (
    <button
      ref={ref}
      type="button"
      className={`composer-dock-button${menu ? " composer-dock-menu-button" : ""}`}
      aria-label={slot.title}
      title={slot.title}
      data-extension={slot.extension}
      data-slot={slot.id}
      onClick={stopSubmit}
    />
  );
}

/** Extension settings sections rendered in the host Extensions dialog. */
export function ExtensionSettingsSections({
  extensions,
}: {
  extensions: Array<{
    name?: string;
    title?: string;
    version?: string;
    apiPrefix?: string;
  }>;
}) {
  const store = useExtensionStore();
  const sections = store.settings.slice().sort((a, b) => a.order - b.order);
  return (
    <div className="extension-settings-sections">
      {extensions.map((ext) => {
        const name =
          ext.name ||
          (ext.apiPrefix
            ? ext.apiPrefix.replace(/^\/api\/v1\/extensions\//, "")
            : "");
        if (!name) return null;
        const own = sections.filter((section) => section.extension === name);
        if (!own.length) return null;
        return (
          <details key={name} className="extension-settings-group">
            <summary className="extension-settings-group-head">
              <strong>{ext.title || name}</strong>
              {ext.version && <span>v{ext.version}</span>}
            </summary>
            {own.map((section) => (
              <ExtensionSettingsCard key={section.key} section={section} />
            ))}
          </details>
        );
      })}
      {sections.length === 0 && (
        <p className="extension-settings-empty">
          No plugin is installed yet.
        </p>
      )}
    </div>
  );
}

function ExtensionSettingsCard({
  section,
}: {
  section: RegisteredSettingsSection;
}) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const container = ref.current;
    if (!container) return;
    const cleanup = section.render(container);
    return () => {
      cleanup?.();
      container.replaceChildren();
    };
  }, [section]);
  return (
    <div
      className="extension-settings-card"
      data-extension={section.extension}
      data-section={section.id}
    >
      <div className="extension-settings-card-head">
        <h3>{section.title}</h3>
        {section.description && <p>{section.description}</p>}
      </div>
      <div ref={ref} />
    </div>
  );
}

/** Host-owned toolbar buttons registered by extensions: up to `capacity`
 *  icons are pinned inline, the rest live in the ⋯ popover. */
export function ExtensionToolbar({ capacity }: { capacity: number }) {
  const store = useExtensionStore();
  const sorted = store.toolbar.slice().sort((a, b) => a.order - b.order);
  const pinned = sorted.slice(0, capacity);
  const overflow = sorted.slice(capacity);
  if (!pinned.length) return null;
  return (
    <>
      {pinned.map((item) => (
        <ToolbarItem key={item.key} item={item} />
      ))}
      {overflow.length > 0 && (
        <details className="toolbar-extensions">
          <summary
            className="icon-button"
            aria-label={`More plugins (${overflow.length})`}
            title={`More plugins (${overflow.length})`}
          >
            ⋯
          </summary>
          <div className="toolbar-extensions-menu">
            {overflow.map((item) => (
              <ToolbarItem key={item.key} item={item} />
            ))}
          </div>
        </details>
      )}
    </>
  );
}

function ToolbarItem({ item }: { item: RegisteredToolbar }) {
  return (
    <button
      type="button"
      className="icon-button toolbar-extension"
      aria-label={item.title}
      title={item.title}
      onClick={item.onPress}
      dangerouslySetInnerHTML={{ __html: item.icon }}
    />
  );
}

