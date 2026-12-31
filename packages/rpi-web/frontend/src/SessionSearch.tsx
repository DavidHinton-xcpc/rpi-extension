import { useEffect, useMemo, useRef, useState } from "react";
import { Check, MoreHorizontal, Search, X } from "lucide-react";
import type { Project, SessionSummary } from "./api";
import { translate, type Language } from "./i18n";
import {
  SessionMenuItems,
  SessionMenuPortal,
  sessionMenuAvailable,
  type MenuAnchor,
  type SessionMenuActions,
} from "./SessionMenu";

/**
 * Chat search: finds *sessions* across projects, not messages inside the open
 * conversation.
 *
 * Settings has always advertised "Search chats — Ctrl / ⌘ K", but the only
 * search shipped was message search scoped to one conversation and the shortcut
 * was never bound. This is the missing cross-session entry point: one query
 * over session titles, project names and tags. Message search remains a
 * separate feature (Ctrl / ⌘ F).
 *
 * Every result row carries the same session actions menu as the project tree
 * (see `SessionMenuItems`), so management does not require closing the search
 * and finding the chat again.
 */
export function SessionSearch({
  language,
  sessions,
  projects,
  activeSessionId,
  canManage,
  canClone,
  actions,
  onSelect,
  onClose,
}: {
  language: Language;
  sessions: SessionSummary[];
  projects: Project[];
  activeSessionId: string;
  canManage: boolean;
  canClone: boolean;
  actions: SessionMenuActions;
  onSelect: (session: SessionSummary) => void;
  onClose: () => void;
}) {
  const [query, setQuery] = useState("");
  const [index, setIndex] = useState(0);
  // `null` while closed; `{sessionId, anchor}` while one row's menu is open.
  const [menu, setMenu] = useState<{
    sessionId: string;
    anchor: MenuAnchor;
  } | null>(null);
  const input = useRef<HTMLInputElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const box = useRef<HTMLDivElement>(null);

  const results = useMemo(() => {
    const q = query.trim().toLowerCase();
    const rows = sessions
      .filter((session) => !session.deleting)
      .map((session) => ({
        session,
        project:
          projects.find((project) => project.id === session.projectId)?.name ??
          "",
      }));
    if (!q) {
      return [...rows]
        .sort((a, b) => b.session.updatedAt - a.session.updatedAt)
        .slice(0, 8);
    }
    return rows
      .filter(({ session, project }) =>
        [session.title ?? "", project, ...(session.tags ?? [])]
          .join(" ")
          .toLowerCase()
          .includes(q),
      )
      .sort((a, b) => b.session.updatedAt - a.session.updatedAt);
  }, [projects, query, sessions]);

  useEffect(() => {
    input.current?.focus();
    input.current?.select();
  }, []);

  useEffect(() => {
    setIndex(0);
  }, [query]);

  // A query change can drop the row whose menu is open; close it rather than
  // keep a popover anchored to a row that no longer exists.
  const menuSessionId = menu?.sessionId ?? "";
  useEffect(() => {
    if (
      menuSessionId &&
      !results.some(({ session }) => session.sessionId === menuSessionId)
    )
      setMenu(null);
  }, [menuSessionId, results]);

  useEffect(() => {
    list.current
      ?.querySelector<HTMLElement>(`[data-index="${index}"]`)
      ?.scrollIntoView({ block: "nearest" });
  }, [index]);

  // Escape / outside click close the window; the trigger button stops its own
  // pointer event so clicking it again is a normal toggle rather than
  // close-then-reopen. The menu is portalled to the body, so it is excluded
  // from the outside-click test explicitly.
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      // One Escape closes the menu first, then the window: dismissing a
      // management popover should not also throw away the search query.
      if (menu) {
        setMenu(null);
        return;
      }
      onClose();
    };
    const onPointerDown = (event: PointerEvent) => {
      const target = event.target as Element;
      if (box.current?.contains(target)) return;
      if (target.closest(".slim-chat-search-trigger")) return;
      if (target.closest(".session-context-menu")) return;
      if (menu) {
        setMenu(null);
        return;
      }
      onClose();
    };
    document.addEventListener("keydown", onKeyDown);
    document.addEventListener("pointerdown", onPointerDown);
    return () => {
      document.removeEventListener("keydown", onKeyDown);
      document.removeEventListener("pointerdown", onPointerDown);
    };
  }, [menu, onClose]);

  function commit(hit: SessionSummary | undefined) {
    if (!hit) return;
    onSelect(hit);
    onClose();
  }

  return (
    <div
      ref={box}
      id="sidebar-chat-search"
      className="slim-chat-search"
      role="dialog"
      aria-modal="false"
      aria-label={translate(language, "searchChats")}
    >
      <div className="slim-chat-search-field">
        <Search size={14} aria-hidden="true" />
        <input
          ref={input}
          value={query}
          onChange={(event) => setQuery(event.target.value)}
          placeholder={translate(language, "chatSearchPlaceholder")}
          aria-label={translate(language, "searchChats")}
          onKeyDown={(event) => {
            // IME candidate windows own Enter/arrow keys while composing;
            // committing a session from a half-typed Chinese word is a bug.
            if (event.nativeEvent.isComposing || event.keyCode === 229)
              return;
            if (event.key === "Escape") {
              event.preventDefault();
              // The open menu owns the first Escape; the window closes on the
              // next one, through the document listener.
              if (menu) setMenu(null);
              else onClose();
            }
            if (event.key === "ArrowDown") {
              event.preventDefault();
              setIndex((value) => Math.min(results.length - 1, value + 1));
            }
            if (event.key === "ArrowUp") {
              event.preventDefault();
              setIndex((value) => Math.max(0, value - 1));
            }
            if (event.key === "Enter") {
              event.preventDefault();
              commit(results[index]?.session);
            }
          }}
        />
        <button
          type="button"
          className="icon-button"
          aria-label={translate(language, "closePanel")}
          onClick={onClose}
        >
          <X size={14} />
        </button>
      </div>

      <div
        className="slim-chat-search-list"
        ref={list}
        role="list"
        aria-label={translate(language, "searchChats")}
      >
        {results.length === 0 && (
          <p className="slim-chat-search-empty">
            {translate(language, "chatSearchEmpty")}
          </p>
        )}
        {results.map(({ session, project }, position) => {
          const title = session.title || translate(language, "newSession");
          const running = ["running", "starting"].includes(session.status);
          const manageable = sessionMenuAvailable(session, canManage, canClone);
          const open = menu?.sessionId === session.sessionId;
          return (
            <div
              key={session.sessionId}
              role="listitem"
              className={`slim-chat-search-row${position === index ? " selected" : ""}`}
              data-index={position}
              // A pointer over the whole row (not just the option button) moves
              // the keyboard cursor, so the row under the cursor is the one the
              // menu trigger and Enter act on.
              onMouseMove={() => setIndex(position)}
            >
              <button
                type="button"
                aria-current={position === index ? "true" : undefined}
                className="slim-chat-search-option"
                onClick={() => commit(session)}
              >
                <span className="slim-chat-search-copy">
                  <strong>{title}</strong>
                  <small>
                    {project}
                    {session.archived &&
                      ` · ${translate(language, "archived")}`}
                    {running && ` · ${translate(language, "running")}`}
                  </small>
                </span>
                {(session.tags ?? []).slice(0, 2).map((tag) => (
                  <span className="slim-chat-search-tag" key={tag}>
                    {tag}
                  </span>
                ))}
                {session.sessionId === activeSessionId && (
                  <Check size={13} aria-hidden="true" />
                )}
              </button>
              {manageable && (
                <button
                  type="button"
                  className="icon-button slim-chat-search-menu-trigger"
                  aria-label={`${translate(language, "sessionActions")}: ${title}`}
                  aria-expanded={open}
                  aria-haspopup="menu"
                  onClick={(event) => {
                    if (open) {
                      setMenu(null);
                      return;
                    }
                    const row = event.currentTarget.closest(
                      ".slim-chat-search-row",
                    );
                    const rowBox = row?.getBoundingClientRect();
                    // Hang the menu off the row's right edge: the row is inside
                    // the search window, so anchoring to the trigger alone
                    // could push the menu past the window edge.
                    const trigger = event.currentTarget.getBoundingClientRect();
                    setMenu({
                      sessionId: session.sessionId,
                      anchor: {
                        top: rowBox?.top ?? trigger.top,
                        bottom: rowBox?.bottom ?? trigger.bottom,
                        left: (rowBox?.right ?? trigger.right) + 4,
                      },
                    });
                  }}
                >
                  <MoreHorizontal size={14} />
                </button>
              )}
              {open && menu && (
                <SessionMenuPortal open anchor={menu.anchor} label={title}>
                  <SessionMenuItems
                    session={session}
                    language={language}
                    canManage={canManage}
                    canClone={canClone}
                    onClose={() => setMenu(null)}
                    actions={actions}
                  />
                </SessionMenuPortal>
              )}
            </div>
          );
        })}
      </div>

      <p className="slim-chat-search-foot">
        {query.trim()
          ? translate(language, "chatSearchMatches", {
              count: results.length,
            })
          : translate(language, "chatSearchRecent")}
        <span aria-hidden="true"> · </span>
        <kbd>↑</kbd>
        <kbd>↓</kbd>
        <span aria-hidden="true"> </span>
        <kbd>Enter</kbd>
      </p>
    </div>
  );
}
