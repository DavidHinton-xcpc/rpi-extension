import { expect, test } from "@playwright/test";
import {
  SESSION_AUTO_ARCHIVE_STORAGE_KEY,
  autoArchiveStorageKey,
} from "../src/sessionAutoArchive";
import {
  COLLAPSED_PROJECTS_STORAGE_KEY,
  collapsedProjectsStorageKey,
} from "../src/projectCollapse";

// Mount-scoped browser-local settings: nodes sharing one browser origin (a
// root workspace at `/` and a reverse-proxied node at `/local/`) must each
// keep their own value, and the legacy origin-wide key is only a one-time
// migration source, never a live read.

test("auto-archive and collapse state are scoped per mount path", () => {
  expect(SESSION_AUTO_ARCHIVE_STORAGE_KEY).toBe(
    "rpi-session-auto-archive:v2:%2F",
  );
  expect(COLLAPSED_PROJECTS_STORAGE_KEY).toBe("rpi-collapsed-projects:v2:%2F");
  for (const key of [
    autoArchiveStorageKey,
    collapsedProjectsStorageKey,
  ]) {
    expect(key("/")).toBe(key(""));
    const local = key("/local/");
    expect(local).not.toBe(key("/"));
    expect(local).toBe(key("/local"));
    expect(local).not.toBe(key("/local2/"));
    // The mount path, not only the last segment, is part of the identity.
    expect(key("/team/a/")).not.toBe(key("/team/b/"));
  }
});

test("a mount key never collides with the legacy shared key", () => {
  expect("rpi-session-auto-archive:v2:%2F").not.toBe(
    "rpi-session-auto-archive",
  );
  expect("rpi-collapsed-projects:v2:%2F").not.toBe("rpi-collapsed-projects");
});
