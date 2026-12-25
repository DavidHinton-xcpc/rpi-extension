import type { Project } from "./api";
import type { ProjectBase } from "./projectBase";
import {
  hiddenProjectComponent,
  isSiblingProjectPath,
  matchProjectRoot,
} from "./projectPaths";

export interface ProjectFileLink {
  path: string;
  /** Linked worktree the path belongs to; omitted for the project root. */
  root?: string;
  line?: number;
  endLine?: number;
  /**
   * Session whose Related-files list opened this preview. Forwarded only to
   * download requests so an out-of-root file the session touched can be
   * downloaded; never written to the address bar (`?file=…`).
   */
  sessionId?: string;
}

/**
 * Resolve `.`/`..` inside a base directory. `null` means the reference climbed
 * out of the project root, which the server would refuse anyway.
 */
function normalizeUnderBase(dir: string, path: string): string | null {
  const parts = dir.split("/").filter((part) => part && part !== ".");
  for (const part of path.split("/")) {
    if (!part || part === ".") continue;
    if (part === "..") {
      if (!parts.length) return null;
      parts.pop();
      continue;
    }
    parts.push(part);
  }
  return parts.length ? parts.join("/") : null;
}

/** Decode exactly once, and never turn a URL into an OS/shell navigation. */
export function projectFileLink(
  source: string,
  project?: Project,
  /** Directory of the file this link was written in, when known. */
  base?: ProjectBase,
): ProjectFileLink | null {
  if (!project || !source || /[\u0000-\u001f\u007f]/.test(source)) return null;
  let path: string;
  try {
    path = decodeURIComponent(source);
  } catch {
    return null;
  }
  if (/%[\da-f]{2}|[\u0000-\u001f\u007f]/i.test(path) || path !== path.trim())
    return null;
  const target = path.match(
    /(?:#L([1-9]\d*)(?:-L?([1-9]\d*))?|:([1-9]\d*)(?:-([1-9]\d*))?)$/,
  );
  const line = target ? Number(target[1] ?? target[3]) : undefined;
  const endLine = target ? Number(target[2] ?? target[4] ?? line) : undefined;
  if (
    line !== undefined &&
    (!Number.isSafeInteger(line) ||
      !Number.isSafeInteger(endLine) ||
      endLine! < line)
  )
    return null;
  if (target) path = path.slice(0, target.index);
  path = path.replace(/\\/g, "/");
  if (!path || path.startsWith("//") || /[?#]/.test(path)) return null;
  const windows = /^[a-z]:\//i.test(path);
  if (!windows && /^[a-z][a-z\d+.-]*:/i.test(path)) return null;
  // An absolute path names its own checkout: the project root, or one of its
  // linked worktrees (`git worktree add ../name`). Keep the matched root so a
  // preview reads that checkout instead of the same relative path in the main
  // one. Relative paths stay project-relative.
  let root: string | undefined;
  if (windows || path.startsWith("/")) {
    const match = matchProjectRoot(path, project);
    if (!match) return null;
    path = match.path;
    root = match.root;
  }
  if (root === undefined && base) {
    // A relative link inside a rendered file is relative to that file, not to
    // the project root: `sub/next.md` from `docs/notes.md` is `docs/sub/next.md`.
    const resolved = normalizeUnderBase(base.dir, path);
    if (!resolved) return null;
    path = resolved;
    root = base.root;
  }
  const parts = path.split("/");
  if (parts.some((part) => part === ".." || /[:]/.test(part))) return null;
  const components = parts.filter((part) => part && part !== ".");
  // The server refuses these outright, so do not advertise a preview button
  // that can only fail. The text still renders as plain code.
  if (
    components.some((name, index) =>
      hiddenProjectComponent(name, index, components),
    )
  )
    return null;
  path = components.join("/");
  if (!path || source.endsWith("/")) return null;
  return root ? { path, root, line, endLine } : { path, line, endLine };
}

/**
 * Inline code needs a recognizable path, not an arbitrary identifier.
 *
 * A bare filename (`message-links.spec.ts`) or a git ref (`origin/main`) has no
 * directory of its own, so joining it onto the project root invents a path the
 * agent never wrote. Both stay plain code; only `dir/.../name.ext` links.
 */
export function inlineFileLink(
  source: string,
  project?: Project,
  base?: ProjectBase,
): ProjectFileLink | null {
  const link = projectFileLink(source, project, base);
  if (!link) return null;
  // Judge the normalized path: a `:12`/`#L12` suffix must not hide the name.
  const name = link.path.split("/").pop() ?? "";
  // With a base, resolution always adds a directory; the *written* code still
  // has to name one, or a bare `next.md` would turn into a link.
  const directed = base ? source.includes("/") : link.path.includes("/");
  return directed && /\.[\p{L}\d_-]+$/u.test(name) ? link : null;
}

/**
 * A filesystem path the preview cannot open, normalized for display.
 *
 * `projectFileLink` returns `null` for both "not a path at all" (a bare
 * filename, a URL, a fragment) and "a real path outside every browsable
 * root". Only the second deserves an explanation: rendering it as plain text
 * silently makes the link look like it was never recognized.
 */
export function outsideFilePath(
  source: string,
  project?: Project,
): string | null {
  if (!project || !source || /[\u0000-\u001f\u007f]/.test(source)) return null;
  let path: string;
  try {
    path = decodeURIComponent(source);
  } catch {
    return null;
  }
  if (/%[\da-f]{2}/i.test(path) || path !== path.trim()) return null;
  path = path.replace(/\\/g, "/");
  const target = path.match(/(?::\d+(?:-\d+)?|#L\d+(?:-L?\d+)?)$/);
  if (target) path = path.slice(0, target.index);
  if (!path || path.startsWith("//") || /[?#]/.test(path)) return null;
  const windows = /^[a-z]:\//i.test(path);
  if (!windows && /^[a-z][a-z\d+.-]*:/i.test(path)) return null;
  // A relative path belongs to the project root, so it is never "outside".
  if (!windows && !path.startsWith("/")) return null;
  // A path the preview can open is handled by `projectFileLink`.
  if (matchProjectRoot(path, project)) return null;
  // A leading slash alone is also an ordinary site-relative URL
  // (`/should-not-navigate`, `/api/...`). Only treat it as a filesystem path
  // when it looks like one: a drive path, a sibling checkout, or a filename
  // with an extension. Otherwise let the browser link path handle it.
  const last = path.split("/").pop() ?? "";
  const fileLike = /\.[\p{L}\d_-]+$/u.test(last);
  if (
    windows ||
    isSiblingProjectPath(path, project.path) ||
    (path.startsWith("/") && fileLike)
  )
    return path;
  return null;
}

export function browserLink(source: string): "web" | "mail" | null {
  if (/[\u0000-\u0020\u007f\\]/.test(source)) return null;
  if (/^https?:\/\//i.test(source)) {
    try {
      return new URL(source).hostname ? "web" : null;
    } catch {
      return null;
    }
  }
  return /^mailto:[^?]+(?:\?.*)?$/i.test(source) ? "mail" : null;
}
