import { useEffect, useRef, type CSSProperties, type MouseEvent } from "react";
import {
  resolveComposerDock,
  useExtensionStore,
  type RegisteredSettingsSection,
  type RegisteredSlot,
  type RegisteredToolbar,
} from "./extensionHost";

/** Host-owned slot 6: opens the Extensions settings dialog. */
export function ComposerDock({
  onOpenExtensions,
}: {
  onOpenExtensions: () => void;
}) {
  const store = useExtensionStore();
  const { visible, folded, usedCount, hasDock } = resolveComposerDock(store);
  if (!hasDock) return null;
  const cells = Math.max(1, visible.length + (folded.length ? 1 : 0) + 1);
  return (
    <div
      className="composer-dock e1"
      role="group"
      aria-label={`Plugin dock (${usedCount} of 6 slots)`}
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
      <button
        type="button"
        className="composer-dock-button composer-dock-settings"
        data-slot="composer-6"
        aria-label="Extension settings"
        title="Extension settings"
        onClick={onOpenExtensions}
      >
        <svg
          width="13"
          height="13"
          viewBox="0 0 24 24"
          fill="none"
          stroke="currentColor"
          strokeWidth="2"
          strokeLinecap="round"
          strokeLinejoin="round"
          aria-hidden="true"
        >
          <circle cx="12" cy="12" r="3" />
          <path d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z" />
        </svg>
      </button>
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
          <section key={name} className="extension-settings-group">
            <div className="extension-settings-group-head">
              <strong>{ext.title || name}</strong>
              {ext.version && <span>v{ext.version}</span>}
            </div>
            {own.map((section) => (
              <ExtensionSettingsCard key={section.key} section={section} />
            ))}
          </section>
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

