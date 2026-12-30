// Browser-local preference for automatic session archival. Native session
// metadata stays the source of truth; this module only stores the UI choice.
import { BULK_METADATA_MAX_SESSIONS } from "./api";
export interface SessionAutoArchivePreference {
  enabled: boolean;
  days: number;
}

const LEGACY_STORAGE_KEY = "rpi-session-auto-archive";
const STORAGE_KEY_PREFIX = `${LEGACY_STORAGE_KEY}:v2:`;

let fallback = new Map<string, SessionAutoArchivePreference>();
let unpersisted = new Set<string>();

/**
 * The preference lives under the workspace mount path, not one origin-wide
 * key: nodes sharing one browser origin (a root workspace at `/` and a
 * reverse-proxied node at `/local/`) must not overwrite each other's archive
 * window. An older build on the same origin still writes the legacy shared
 * key, which is only read once for migration and then left alone.
 */
export function autoArchiveStorageKey(pathname: string): string {
  let mount = pathname.trim();
  if (!mount.startsWith("/")) mount = `/${mount}`;
  mount = mount.replace(/\/+$/, "") || "/";
  return `${STORAGE_KEY_PREFIX}${encodeURIComponent(mount)}`;
}

const DEFAULT_PREFERENCE: SessionAutoArchivePreference = {
  enabled: true,
  days: 15,
};
export const MIN_SESSION_AUTO_ARCHIVE_DAYS = 1;
export const MAX_SESSION_AUTO_ARCHIVE_DAYS = 90;
/** Fixed choices exposed by the Settings selector. */
export const SESSION_AUTO_ARCHIVE_DAYS = [
  1, 7, 14, 30, 90,
] as const satisfies readonly number[];

/**
 * Choices a selector should show for `days`.
 *
 * A stored value that is not one of the fixed choices (an older preference, or
 * a value written before the selector existed) stays exactly as it is and is
 * offered as an extra option. Rounding it to a fixed choice would either lie
 * about the window that the sweep actually uses or silently change it.
 */
export function sessionAutoArchiveOptions(days: number): number[] {
  const normalized = normalizeSessionAutoArchiveDays(days);
  if (SESSION_AUTO_ARCHIVE_DAYS.some((option) => option === normalized))
    return [...SESSION_AUTO_ARCHIVE_DAYS];
  return [...SESSION_AUTO_ARCHIVE_DAYS, normalized].sort(
    (left, right) => left - right,
  );
}
export const SESSION_AUTO_ARCHIVE_STORAGE_KEY = autoArchiveStorageKey("/");

export function normalizeSessionAutoArchiveDays(value: unknown): number {
  const days = typeof value === "number" ? value : Number(value);
  if (!Number.isFinite(days)) return DEFAULT_PREFERENCE.days;
  return Math.min(
    MAX_SESSION_AUTO_ARCHIVE_DAYS,
    Math.max(MIN_SESSION_AUTO_ARCHIVE_DAYS, Math.round(days)),
  );
}

export function readSessionAutoArchivePreference(): SessionAutoArchivePreference {
  const storageKey = autoArchiveStorageKey(location.pathname);
  if (unpersisted.has(storageKey))
    return fallback.get(storageKey) ?? DEFAULT_PREFERENCE;
  try {
    const raw = localStorage.getItem(storageKey);
    if (raw !== null) {
      const value = JSON.parse(raw) as Record<string, unknown> | null;
      if (value && typeof value === "object") {
        const preference = normalizePreference(value);
        if (preference) {
          fallback.set(storageKey, preference);
          return preference;
        }
      }
    }
    // Older builds (before per-mount keys) stored one shared record. Copy it
    // once so this mount keeps its own window, then leave the old key
    // alone: a still-running older node on the same origin writes it with
    // its own choice, which must not revert a newer mount's window.
    const legacyRaw = localStorage.getItem(LEGACY_STORAGE_KEY);
    if (legacyRaw !== null) {
      const value = JSON.parse(legacyRaw) as Record<string, unknown> | null;
      const preference =
        value && typeof value === "object" ? normalizePreference(value) : null;
      if (preference) {
        fallback.set(storageKey, preference);
        try {
          localStorage.setItem(storageKey, JSON.stringify(preference));
        } catch {
          unpersisted.add(storageKey);
        }
        return preference;
      }
    }
  } catch {
    return fallback.get(storageKey) ?? DEFAULT_PREFERENCE;
  }
  return DEFAULT_PREFERENCE;
}

/**
 * A stored record is only a preference when it carries at least one choice
 * the sweep would act on; an empty or malformed record falls back to the
 * default window instead of disabling archiving silently.
 */
function normalizePreference(value: Record<string, unknown>): SessionAutoArchivePreference | null {
  const enabled = typeof value.enabled === "boolean" ? value.enabled : null;
  const days = normalizeSessionAutoArchiveDays(value.days);
  if (enabled === null && days === DEFAULT_PREFERENCE.days) return null;
  return { enabled: enabled ?? DEFAULT_PREFERENCE.enabled, days };
}

export function writeSessionAutoArchivePreference(
  value: SessionAutoArchivePreference,
) {
  const storageKey = autoArchiveStorageKey(location.pathname);
  const next = {
    enabled: value.enabled,
    days: normalizeSessionAutoArchiveDays(value.days),
  };
  fallback.set(storageKey, next);
  try {
    localStorage.setItem(storageKey, JSON.stringify(next));
    unpersisted.delete(storageKey);
  } catch {
    unpersisted.add(storageKey);
  }
}

export interface StaleSessionCandidate {
  sessionId: string;
  archived?: boolean;
  deleting?: boolean;
  status?: string;
  lastTurnEndedAt?: number | null;
  updatedAt?: number;
}

export function staleSessionIds(
  sessions: StaleSessionCandidate[],
  options: {
    days: number;
    now: number;
    protectedIds?: Iterable<string>;
  },
): string[] {
  const protectedSet = new Set(options.protectedIds ?? []);
  const ageMs = normalizeSessionAutoArchiveDays(options.days) * 86_400_000;
  return sessions
    .filter((session) => {
      if (
        session.archived ||
        session.deleting ||
        protectedSet.has(session.sessionId)
      )
        return false;
      if (
        ["running", "compacting", "starting", "awaiting_input"].includes(
          session.status ?? "",
        )
      )
        return false;
      // A run settlement is authoritative when present. Older registries,
      // pre-settlement chats and interrupted runs can have no settlement time;
      // their last activity is the only usable idle signal. Never let a newer
      // activity timestamp keep an already-expired settlement from archiving.
      const ended = session.lastTurnEndedAt;
      const activity =
        typeof ended === "number" && Number.isFinite(ended)
          ? ended
          : session.updatedAt;
      return (
        typeof activity === "number" &&
        Number.isFinite(activity) &&
        activity <= options.now - ageMs
      );
    })
    .map((session) => session.sessionId);
}

/**
 * Bulk metadata batches the running service accepts, resolved from its
 * capabilities so a server-side ceiling change cannot silently strand the
 * sweep. Older services omit the field; the mirrored default chunks
 * conservatively below any current ceiling.
 */
export function bulkMetadataSessionLimit(
  capabilities: { limits?: { bulkMetadataSessionLimit?: unknown } } | null | undefined,
): number {
  const raw = capabilities?.limits?.bulkMetadataSessionLimit;
  const value = typeof raw === "number" ? raw : Number(raw);
  return Number.isFinite(value) && value >= 1 ? Math.floor(value) : BULK_METADATA_MAX_SESSIONS;
}
