import {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type CSSProperties,
  type ReactNode,
} from "react";
import { createPortal } from "react-dom";
import {
  Archive,
  ArchiveRestore,
  CheckSquare,
  Copy,
  Pin,
  PinOff,
  SquarePen,
  Tag,
  X,
} from "lucide-react";
import type { SessionSummary } from "./api";
import { translate, type Language, type MessageKey } from "./i18n";

/** Every action a session row menu can invoke; the owner supplies the meaning. */
export interface SessionMenuActions {
  onClone: (session: SessionSummary) => void;
  onMultiSelect: (session: SessionSummary) => void;
  onRename: (session: SessionSummary) => void;
  onEditTags?: (session: SessionSummary) => void;
  onPin: (session: SessionSummary, pinned: boolean) => void;
  onArchive: (session: SessionSummary, archived: boolean) => void;
  onDelete: (session: SessionSummary) => void;
}

/**
 * Which menu a session row gets.
 *
 * An active chat offers its full management set. An archived chat is closed to
 * the host: renaming, tagging, pinning, multi-select and cloning are rejected or
 * meaningless for it, so its menu is limited to restoring it and deleting it for
 * good. Both the project tree and the chat search classify rows through this one
 * rule, so the same chat never shows two different menus.
 */
export function sessionMenuKind(
  session: Pick<SessionSummary, "archived">,
): "active" | "archived" {
  return session.archived ? "archived" : "active";
}

/**
 * Whether a row has any menu at all. Cloning is the only action an archived row
 * would inherit from a permission without `session_organization`, and cloned
 * chats are not offered there, so a clone-only user gets no trigger.
 */
export function sessionMenuAvailable(
  session: Pick<SessionSummary, "archived">,
  canManage: boolean,
  canClone: boolean,
): boolean {
  return canManage || (canClone && sessionMenuKind(session) === "active");
}

/**
 * The items of a session menu, shared by the project tree, the recent list and
 * the chat search. The caller renders the popover chrome (position, portal,
 * `role="menu"`), so each surface keeps its own anchoring.
 */
export function SessionMenuItems({
  session,
  language,
  canManage,
  canClone,
  onClose,
  actions,
}: {
  session: SessionSummary;
  language: Language;
  canManage: boolean;
  canClone: boolean;
  onClose: () => void;
  actions: SessionMenuActions;
}) {
  const t = (key: MessageKey) => translate(language, key);
  const run = (action: (session: SessionSummary) => void) => () => {
    onClose();
    action(session);
  };
  const archived = sessionMenuKind(session) === "archived";
  // Archiving is what makes a chat archived, so an archived menu cannot offer
  // it again; restoring and permanent deletion are the only valid actions there.
  // A pending deletion keeps its retry item, because restoring a chat mid-deletion
  // would fail anyway and the retry must stay reachable.
  if (archived)
    return (
      <>
        {canManage && !session.deleting && (
          <button
            role="menuitem"
            onClick={() => {
              onClose();
              actions.onArchive(session, false);
            }}
          >
            <ArchiveRestore size={14} />
            {t("restoreChat")}
          </button>
        )}
        {canManage && (
          <button role="menuitem" onClick={run(actions.onDelete)}>
            <X size={14} />
            {session.deleting
              ? t("retryPermanentDeletion")
              : t("deletePermanently")}
          </button>
        )}
      </>
    );
  return (
    <>
      {canClone && (
        <button role="menuitem" onClick={run(actions.onClone)}>
          <Copy size={14} />
          {t("clone")}
        </button>
      )}
      {canManage && (
        <>
          <button
            role="menuitem"
            onClick={() => {
              onClose();
              actions.onMultiSelect(session);
            }}
          >
            <CheckSquare size={14} />
            {t("multiSelect")}
          </button>
          <button role="menuitem" onClick={run(actions.onRename)}>
            <SquarePen size={14} />
            {t("rename")}
          </button>
          {actions.onEditTags && <button role="menuitem" onClick={run(actions.onEditTags)}>
            <Tag size={14} />
            {t("editTags")}
          </button>}
          <button
            role="menuitem"
            onClick={() => {
              onClose();
              actions.onPin(session, !session.pinned);
            }}
          >
            {session.pinned ? <PinOff size={14} /> : <Pin size={14} />}
            {session.pinned ? t("unpin") : t("pin")}
          </button>
          <button
            role="menuitem"
            onClick={() => {
              onClose();
              actions.onArchive(session, true);
            }}
          >
            <Archive size={14} />
            {t("archive")}
          </button>
          <button role="menuitem" onClick={run(actions.onDelete)}>
            <X size={14} />
            {session.deleting
              ? t("retryPermanentDeletion")
              : t("deletePermanently")}
          </button>
        </>
      )}
    </>
  );
}

/**
 * Where a row menu hangs from, in viewport coordinates: its bottom edge to open
 * below, its top edge to flip above, and its right edge for the left position so
 * the menu opens beside the row instead of being squeezed into the sidebar.
 */
export type MenuAnchor = { top: number; bottom: number; left: number };

/** Gap between the anchor edge and the menu. */
export const MENU_GAP = 4;
const MENU_PADDING = 8;

/** Distance from the window's top edge to a menu of `height`. */
function menuTop(anchor: MenuAnchor, height: number, viewportHeight: number) {
  const below = anchor.bottom + MENU_GAP;
  const above = anchor.top - MENU_GAP - height;
  if (below + height <= viewportHeight - MENU_PADDING) return below;
  if (above >= MENU_PADDING) return above;
  // Neither side has room, so clamp the top into the window and let the menu
  // scroll internally rather than render items past the edge.
  return Math.max(
    MENU_PADDING,
    Math.min(below, viewportHeight - MENU_PADDING - height),
  );
}

/** Distance from the window's left edge to a menu of `width`. */
function menuLeft(anchor: MenuAnchor, width: number, viewportWidth: number) {
  return Math.max(
    MENU_PADDING,
    Math.min(anchor.left, viewportWidth - MENU_PADDING - width),
  );
}

/**
 * A menu is measured before it is shown; until then it must not paint at the
 * provisional top-left corner.
 */
const hiddenMenuStyle: CSSProperties = { visibility: "hidden" };

/**
 * Place an open row menu fully inside the viewport.
 *
 * A guessed offset cannot work: a row near the bottom of the sidebar leaves less
 * room below its trigger than the menu is tall, and a `window.innerHeight - 150`
 * clamp pushes the last items past the window edge, where they cannot be
 * clicked. Measuring the menu after mount lets it flip above the row instead, so
 * its baseline follows the row rather than the viewport. A menu taller than the
 * window is capped and scrolls inside itself, so no action becomes unreachable.
 */
export function useMenu(open: boolean, anchor: MenuAnchor | null) {
  const revision = useViewportRevision(open);
  const element = useRef<HTMLDivElement>(null);
  const [style, setStyle] = useState<CSSProperties | null>(null);
  useLayoutEffect(() => {
    const menu = open ? element.current : null;
    if (!anchor || !menu) {
      setStyle(null);
      return;
    }
    // `scrollHeight` reports the whole content even while `max-height` clips it,
    // so a window that grows back also lets the menu grow back instead of being
    // measured at its previous, smaller cap.
    const borders = menu.offsetHeight - menu.clientHeight;
    const contentHeight = menu.scrollHeight + borders;
    const maxHeight = Math.max(0, window.innerHeight - MENU_PADDING * 2);
    const height = Math.min(contentHeight, maxHeight);
    setStyle({
      top: menuTop(anchor, height, window.innerHeight),
      left: menuLeft(anchor, menu.offsetWidth, window.innerWidth),
      maxHeight,
    });
  }, [anchor, open, revision]);
  return { ref: element, style: style ?? hiddenMenuStyle };
}

/**
 * Keep an open menu's position current while the window is resized; otherwise a
 * shrink after opening would leave the menu outside the new viewport.
 */
function useViewportRevision(active: boolean) {
  const [revision, setRevision] = useState(0);
  useEffect(() => {
    if (!active) return;
    const bump = () => setRevision((value) => value + 1);
    window.addEventListener("resize", bump);
    return () => window.removeEventListener("resize", bump);
  }, [active]);
  return revision;
}

/**
 * A row menu portalled to the body and clamped into the viewport, for surfaces
 * that are themselves floating windows (the chat search). Without the portal the
 * menu would be clipped by the search window's own overflow.
 */
export function SessionMenuPortal({
  open,
  anchor,
  label,
  children,
}: {
  open: boolean;
  anchor: MenuAnchor;
  label: string;
  children: ReactNode;
}) {
  const menu = useMenu(open, anchor);
  return createPortal(
    <div
      ref={menu.ref}
      className="session-context-menu"
      role="menu"
      aria-label={label}
      style={menu.style}
    >
      {children}
    </div>,
    document.body,
  );
}
