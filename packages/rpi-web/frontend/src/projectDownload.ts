import { api, ApiError } from "./api";
import { isIosDevice } from "./installApp";

/** Direct attachment URL for a project file (or a linked worktree root). */
export function projectDownloadUrl(
  projectId: string,
  path: string,
  root?: string,
  sessionId?: string,
) {
  const query = new URLSearchParams({ path });
  if (root) query.set("root", root);
  if (sessionId) query.set("sessionId", sessionId);
  return `/api/v1/projects/${encodeURIComponent(projectId)}/download?${query}`;
}

/** Name the browser should suggest for a project-relative path. */
export function projectDownloadName(path: string) {
  return path.split("/").pop() || "download";
}

/**
 * iPadOS Safari mis-decodes non-ASCII `Content-Disposition` filenames when the
 * attachment is saved through Files. A blob response has no
 * `Content-Disposition`, so WebKit falls back to the anchor's Unicode
 * `download` name instead. Other clients (including Android WebView's
 * DownloadManager) need the direct attachment URL, so only iOS/iPadOS uses
 * this path.
 */
export function downloadsUseBlob() {
  return isIosDevice();
}

/**
 * Fetch an attachment and hand it to the browser as a named blob download.
 * Use only when `downloadsUseBlob()` is true.
 */
export async function downloadProjectFileAsBlob(
  projectId: string,
  path: string,
  options: {
    root?: string;
    sessionId?: string;
    fileName?: string;
    signal?: AbortSignal;
  } = {},
) {
  const blob = await api.download(projectId, path, {
    root: options.root,
    sessionId: options.sessionId,
    signal: options.signal,
  });
  const url = URL.createObjectURL(blob);
  const link = document.createElement("a");
  link.href = url;
  link.download = options.fileName ?? projectDownloadName(path);
  link.rel = "noopener";
  link.style.display = "none";
  document.body.append(link);
  link.click();
  link.remove();
  // WebKit starts reading the blob after the click returns.
  window.setTimeout(() => URL.revokeObjectURL(url), 60_000);
}

/** User-facing text for a failed blob download. */
export function downloadErrorMessage(error: unknown, zh: boolean) {
  if (error instanceof ApiError && error.code === "route-missing")
    return zh
      ? "当前服务版本不支持下载"
      : "This service version cannot download files";
  const detail = error instanceof Error ? error.message : String(error);
  return zh ? `下载失败：${detail}` : `Download failed: ${detail}`;
}
