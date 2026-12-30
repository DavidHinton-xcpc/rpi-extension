/**
 * Browser-local project-tree collapse state. Like the other mount-scoped
 * preferences, it lives under the workspace mount path, not one origin-wide
 * key: nodes sharing one browser origin (a root workspace at `/` and a
 * reverse-proxied node at `/local/`) have separate project trees, and an
 * older build on the same origin must not overwrite a newer mount's state.
 */

const LEGACY_STORAGE_KEY = "rpi-collapsed-projects";
const STORAGE_KEY_PREFIX = `${LEGACY_STORAGE_KEY}:v2:`;

export function collapsedProjectsStorageKey(pathname: string): string {
  let mount = pathname.trim();
  if (!mount.startsWith("/")) mount = `/${mount}`;
  mount = mount.replace(/\/+$/, "") || "/";
  return `${STORAGE_KEY_PREFIX}${encodeURIComponent(mount)}`;
}

/** The root mount key; existing tests and callers use it as the default. */
export const COLLAPSED_PROJECTS_STORAGE_KEY = collapsedProjectsStorageKey("/");

export function readCollapsedProjects(): Set<string> {
  const storageKey = collapsedProjectsStorageKey(location.pathname);
  try {
    // Older builds (before per-mount keys) stored one shared record. Copy it
    // once so this mount keeps its own state, then leave the old key alone:
    // a still-running older node on the same origin writes it with its own
    // project tree, which must not overwrite a newer mount's collapse state.
    const raw = localStorage.getItem(storageKey);
    if (raw === null) {
      const legacyRaw = localStorage.getItem(LEGACY_STORAGE_KEY);
      if (legacyRaw === null) return new Set();
      const migrated = parseCollapsed(legacyRaw);
      if (migrated.size > 0) writeCollapsedProjects(migrated);
      return migrated;
    }
    return parseCollapsed(raw);
  } catch {
    return new Set();
  }
}

function parseCollapsed(raw: string): Set<string> {
  const parsed: unknown = JSON.parse(raw);
  if (!Array.isArray(parsed)) return new Set();
  return new Set(
    parsed.filter(
      (entry): entry is string => typeof entry === "string" && entry.length > 0,
    ),
  );
}

export function writeCollapsedProjects(collapsed: Set<string>): void {
  const storageKey = collapsedProjectsStorageKey(location.pathname);
  try {
    localStorage.setItem(storageKey, JSON.stringify([...collapsed]));
  } catch {
    /* optional browser persistence */
  }
}
