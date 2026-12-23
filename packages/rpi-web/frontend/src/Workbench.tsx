import {
  useEffect,
  useRef,
  useState,
  type MouseEvent,
  type PointerEvent,
} from "react";
import {
  ChevronRight,
  ChevronUp,
  Download,
  Eye,
  FileCode2,
  Files,
  Folder,
  GitBranch,
  GitCompareArrows,
  Loader2,
  RefreshCw,
  X,
} from "lucide-react";
import {
  api,
  type ChangedFile,
  type FileEntry,
  type GitStatus,
  type Project,
  type RelatedFile,
  type RelatedFilesTruncation,
} from "./api";
import { projectFileLink, type ProjectFileLink } from "./messageLinks";
import type { Language } from "./i18n";
import { attachmentName } from "./attachments";
import { writeClipboardText } from "./clipboard";
import { isMarkdownPath } from "./projectBase";
import {
  downloadErrorMessage,
  downloadProjectFileAsBlob,
  downloadsUseBlob,
  projectDownloadName,
  projectDownloadUrl,
} from "./projectDownload";
import { isRichPreviewPath } from "./projectFileKind";

export function useStoredNumber(
  key: string,
  initial: number,
  min: number,
  max: number,
) {
  const [value, setValue] = useState(() => {
    try {
      const saved = localStorage.getItem(key);
      const parsed = saved === null ? initial : Number(saved);
      return Number.isFinite(parsed)
        ? Math.max(min, Math.min(max, parsed))
        : initial;
    } catch {
      return initial;
    }
  });
  useEffect(() => {
    try {
      localStorage.setItem(key, String(value));
    } catch {
      /* optional preference */
    }
  }, [key, value]);
  return [value, setValue] as const;
}

export function Splitter({
  label,
  value,
  min,
  max,
  reverse = false,
  onChange,
}: {
  label: string;
  value: number;
  min: number;
  max: number;
  reverse?: boolean;
  onChange: (value: number) => void;
}) {
  const drag = useRef<{ x: number; value: number } | null>(null);
  function start(event: PointerEvent<HTMLDivElement>) {
    if (event.button !== 0) return;
    drag.current = { x: event.clientX, value };
    event.currentTarget.setPointerCapture(event.pointerId);
  }
  return (
    <div
      className="workspace-splitter"
      role="separator"
      aria-label={label}
      aria-orientation="vertical"
      aria-valuenow={Math.round(value)}
      aria-valuemin={min}
      aria-valuemax={max}
      tabIndex={0}
      onPointerDown={start}
      onPointerMove={(event) => {
        if (drag.current)
          onChange(
            Math.max(
              min,
              Math.min(
                max,
                drag.current.value +
                  (event.clientX - drag.current.x) * (reverse ? -1 : 1),
              ),
            ),
          );
      }}
      onPointerUp={() => {
        drag.current = null;
      }}
      onPointerCancel={() => {
        drag.current = null;
      }}
      onLostPointerCapture={() => {
        drag.current = null;
      }}
      onKeyDown={(event) => {
        if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
        event.preventDefault();
        onChange(
          Math.max(
            min,
            Math.min(
              max,
              value +
                (event.key === "ArrowRight" ? 20 : -20) * (reverse ? -1 : 1),
            ),
          ),
        );
      }}
    />
  );
}

type View = {
  path: string;
  mode: "file" | "diff";
  staged: boolean;
  /** Root that owns `path` (worktree or read root); omitted for the project root. */
  root?: string;
};
function viewKey(view: View) {
  return `${view.mode}:${view.staged}:${view.root ?? ""}:${view.path}`;
}

export function Workbench({
  project,
  language,
  tick,
  onClose,
  sessionId,
  onPreview,
}: {
  project: Project;
  language: Language;
  tick: number;
  onClose: () => void;
  /** Live session whose tool records feed the related-files tab. */
  sessionId?: string | null;
  /** Opens the shared file preview for a project-resolved link. */
  onPreview?: (file: ProjectFileLink) => void;
}) {
  const zh = language === "zh";
  const [tab, setTab] = useState<"files" | "changes" | "related">("files");
  const [directory, setDirectory] = useState("");
  const [entries, setEntries] = useState<FileEntry[]>([]);
  const [git, setGit] = useState<GitStatus | null>(null);
  const [gitError, setGitError] = useState("");
  const [listError, setListError] = useState("");
  const [related, setRelated] = useState<RelatedFile[]>([]);
  const [relatedLoading, setRelatedLoading] = useState(false);
  const [relatedError, setRelatedError] = useState("");
  const [relatedTruncated, setRelatedTruncated] =
    useState<RelatedFilesTruncation | null>(null);
  const [copiedPath, setCopiedPath] = useState("");
  const [contentError, setContentError] = useState("");
  const [downloadError, setDownloadError] = useState("");
  const [loading, setLoading] = useState(false);
  const [listLoading, setListLoading] = useState(false);
  const [content, setContent] = useState("");
  const [views, setViews] = useState<View[]>([]);
  const [active, setActive] = useState<View | null>(null);
  const [refresh, setRefresh] = useState(0);

  useEffect(() => {
    let cancelled = false;
    setListLoading(true);
    setListError("");
    void api
      .files(project.id, directory)
      .then((data) => {
        if (!cancelled) setEntries(data.entries);
      })
      .catch((error: Error) => {
        if (!cancelled) {
          setEntries([]);
          setListError(error.message);
        }
      })
      .finally(() => {
        if (!cancelled) setListLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [project.id, directory, refresh, tick]);
  useEffect(() => {
    if (tab !== "related" || !sessionId) return;
    let cancelled = false;
    setRelatedLoading(true);
    setRelatedError("");
    void api
      .relatedFiles(project.id, sessionId)
      .then((data) => {
        if (!cancelled) {
          setRelated(data.files);
          setRelatedTruncated(
            data.truncated ? (data.truncatedReason ?? "files") : null,
          );
        }
      })
      .catch((error: Error) => {
        if (!cancelled) {
          setRelated([]);
          setRelatedError(error.message);
        }
      })
      .finally(() => {
        if (!cancelled) setRelatedLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [project.id, sessionId, tab, refresh, tick]);
  useEffect(() => {
    let cancelled = false;
    setGitError("");
    void api
      .gitStatus(project.id)
      .then((data) => {
        if (!cancelled) setGit(data);
      })
      .catch((error: Error) => {
        if (!cancelled) {
          setGit(null);
          setGitError(error.message);
        }
      });
    return () => {
      cancelled = true;
    };
  }, [project.id, refresh, tick]);
  useEffect(() => {
    if (!active) return;
    let cancelled = false;
    setLoading(true);
    setContent("");
    setContentError("");
    setDownloadError("");
    const job =
      active.mode === "file"
        ? api
            .file(project.id, active.path, { root: active.root })
            .then((data) => data.content)
        : api
            .diff(project.id, active.path, active.staged)
            .then((data) => data.patch);
    void job
      .then((text) => {
        if (!cancelled) setContent(text);
      })
      .catch((error: Error) => {
        if (!cancelled) setContentError(error.message);
      })
      .finally(() => {
        if (!cancelled) setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [project.id, active, refresh, tick]);

  /**
   * iPadOS Safari mis-decodes non-ASCII attachment names when saved through
   * Files, so fetch a blob there and let the anchor's `download` name win.
   * Other browsers and the Android WebView keep the direct attachment URL.
   */
  function download(event: MouseEvent<HTMLAnchorElement>, view: View) {
    if (
      !downloadsUseBlob() ||
      event.button !== 0 ||
      event.metaKey ||
      event.ctrlKey ||
      event.shiftKey ||
      event.altKey
    )
      return;
    event.preventDefault();
    setDownloadError("");
    void downloadProjectFileAsBlob(project.id, view.path, {
      root: view.root,
      fileName: projectDownloadName(view.path),
    }).catch((cause: unknown) =>
      setDownloadError(downloadErrorMessage(cause, zh)),
    );
  }
  function open(view: View) {
    setViews((current) =>
      current.some((item) => viewKey(item) === viewKey(view))
        ? current
        : [...current.slice(-7), view],
    );
    setActive(view);
  }
  function close(view: View) {
    const remaining = views.filter((item) => viewKey(item) !== viewKey(view));
    setViews(remaining);
    if (active && viewKey(active) === viewKey(view))
      setActive(remaining.at(-1) ?? null);
  }
  function changeGroup(files: ChangedFile[], staged: boolean) {
    return (
      files.length > 0 && (
        <section className="change-group">
          <h3>
            {staged
              ? zh
                ? "已暂存"
                : "Staged"
              : zh
                ? "工作区变更"
                : "Working changes"}{" "}
            <span>{files.length}</span>
          </h3>
          {files.map((file) => (
            <div
              key={file.path}
              className={`workspace-file-row ${active?.mode === "diff" && active.path === file.path && active.staged === staged ? "selected" : ""}`}
              title={
                file.originalPath
                  ? `${file.originalPath} → ${file.path}`
                  : file.path
              }
            >
              <button
                type="button"
                className="workspace-file-open"
                onClick={() => open({ path: file.path, mode: "diff", staged })}
                title={file.path}
              >
                <FileCode2 size={14} />
                <span>{file.path}</span>
              </button>
              <code className="git-status-label">{file.status.trim()}</code>
            </div>
          ))}
        </section>
      )
    );
  }
  function relatedRows(files: RelatedFile[]) {
    const rows = new Map<
      string,
      {
        key: string;
        link: ProjectFileLink | null;
        path: string;
        name: string;
        /** False when the server refuses to preview this path. */
        previewable: boolean;
      }
    >();
    for (const file of files) {
      // The server already classified every path against its browsable roots
      // (project, linked worktrees, extra read roots) and normalized the
      // relative spelling, so the client must not re-derive that decision:
      // a root the mock or an older backend never reported would otherwise
      // drop a row the server is willing to serve.
      let relative = file.relative ?? file.path;
      let link: ProjectFileLink | null = null;
      let previewable: boolean;
      if (file.scope) {
        previewable = ["project", "worktree", "readRoot", "upload"].includes(
          file.scope,
        );
        if (previewable)
          link = { path: relative, ...(file.root ? { root: file.root } : {}) };
      } else {
        // A backend older than the `scope` field reports only paths. Fall
        // back to the client resolver those versions used, so a mixed-version
        // deployment keeps opening the files it can.
        link = projectFileLink(file.path, project);
        previewable = link !== null;
        if (link) relative = link.path;
      }
      const key = `${link?.root ?? ""}:${link?.path ?? relative}`;
      if (rows.has(key)) continue;
      rows.set(key, {
        key,
        link,
        path: file.path,
        name: attachmentName(relative),
        previewable,
      });
    }
    return [...rows.values()];
  }
  const relatedLinks = relatedRows(related);
  /**
   * Related files are stable shortcuts to the files a session touched. Every
   * recorded path is listed: a path the server refuses to preview stays
   * visible as its own row so the user can copy it, instead of silently
   * vanishing and making an empty panel look like a session that touched
   * nothing.
   */
  const relatedPanel = (
    <>
      {!sessionId ? (
        <p className="workbench-empty">
          {zh
            ? "打开一个会话后，这里列出它在读写过的文件"
            : "Open a session to list the files it read or wrote"}
        </p>
      ) : (
        <>
          {relatedLoading ? (
            <p className="workbench-empty">
              <Loader2 className="spin" size={15} />
              {zh ? "加载中…" : "Loading…"}
            </p>
          ) : relatedError ? (
            <p className="workbench-error" role="alert">
              {relatedError}
            </p>
          ) : relatedLinks.length === 0 ? (
            <p className="workbench-empty">
              {zh
                ? "此会话还没有文件工具记录"
                : "This session has no file tool records yet"}
            </p>
          ) : (
            <>
              {relatedLinks.map(({ key, link, path, name, previewable }) => (
                <div
                  key={key}
                  className={`workspace-file-row ${previewable && active?.mode === "file" && active.path === link?.path && (active.root ?? "") === (link?.root ?? "") ? "selected" : ""}`}
                  title={
                    previewable
                      ? path
                      : `${path}\n${zh ? "不可预览，仅记录路径" : "Not previewable; path recorded only"}`
                  }
                >
                  <button
                    type="button"
                    className="workspace-file-open"
                    onClick={() => {
                      if (!previewable || !link) {
                        void writeClipboardText(path).then((ok) =>
                          setCopiedPath(ok ? path : ""),
                        );
                        return;
                      }
                      if (isRichPreviewPath(link.path)) {
                        onPreview?.(link);
                        return;
                      }
                      open({
                        path: link.path,
                        mode: "file",
                        staged: false,
                        root: link.root,
                      });
                    }}
                    title={
                      previewable
                        ? path
                        : `${path}\n${zh ? "不可预览，点击复制路径" : "Not previewable; click to copy the path"}`
                    }
                  >
                    <FileCode2 size={14} />
                    <span>{name}</span>
                    {!previewable && (
                      <span className="related-file-scope">
                        {zh ? "不可预览" : "not previewable"}
                      </span>
                    )}
                  </button>
                </div>
              ))}
              {copiedPath && (
                <p className="workbench-empty" role="status">
                  {zh
                    ? `已复制路径：${copiedPath}`
                    : `Copied path: ${copiedPath}`}
                </p>
              )}
              {relatedTruncated && (
                <p className="workbench-empty">
                  {relatedTruncated === "records"
                    ? zh
                      ? "只回溯了最近 2000 条记录，更早的文件调用未列入"
                      : "Only the last 2000 records were scanned; earlier file calls are not listed"
                    : zh
                      ? "仅显示最近触碰的 200 个文件"
                      : "Showing the 200 most recently touched files"}
                </p>
              )}
            </>
          )}
        </>
      )}
    </>
  );
  const lines = content.split("\n");
  if (lines.at(-1) === "") lines.pop();

  return (
    <aside
      className="workbench"
      aria-label={zh ? "项目文件与变更" : "Project files and changes"}
    >
      <div className="workbench-toolbar">
        <div
          className="workbench-tabs"
          role="tablist"
          aria-label={zh ? "项目视图" : "Project views"}
        >
          <button
            role="tab"
            aria-selected={tab === "files"}
            onClick={() => setTab("files")}
          >
            <Files size={14} />
            {zh ? "文件" : "Files"}
          </button>
          <button
            role="tab"
            aria-selected={tab === "changes"}
            onClick={() => setTab("changes")}
          >
            <GitCompareArrows size={14} />
            {zh ? "变更" : "Changes"}
            {git && git.files.length > 0 && (
              <span className="count">{git.files.length}</span>
            )}
          </button>
          <button
            role="tab"
            aria-selected={tab === "related"}
            onClick={() => setTab("related")}
          >
            <FileCode2 size={14} />
            {zh ? "相关文件" : "Related"}
            {relatedLinks.length > 0 && (
              <span className="count">{relatedLinks.length}</span>
            )}
          </button>
        </div>
        <button
          className="icon-button"
          aria-label={zh ? "刷新项目" : "Refresh project"}
          onClick={() => setRefresh((value) => value + 1)}
        >
          <RefreshCw size={14} />
        </button>
        <button
          className="icon-button"
          aria-label={zh ? "关闭项目面板" : "Close project panel"}
          onClick={onClose}
        >
          <X size={16} />
        </button>
      </div>
      <div className="workbench-project">
        <Folder size={14} />
        <strong title={project.path}>{project.name}</strong>
        {git?.branch && (
          <span>
            <GitBranch size={12} />
            {git.branch}
          </span>
        )}
      </div>
      <div
        className="workbench-browser"
        role="tabpanel"
        aria-label={
          tab === "files"
            ? zh
              ? "文件列表"
              : "File list"
            : tab === "related"
              ? zh
                ? "相关文件"
                : "Related files"
              : zh
                ? "变更列表"
                : "Change list"
        }
      >
        {tab === "files" ? (
          <>
            <div className="directory-breadcrumb">
              <button onClick={() => setDirectory("")} title={project.path}>
                {project.name}
              </button>
              {directory
                .split("/")
                .filter(Boolean)
                .map((name, index, parts) => (
                  <span key={index}>
                    <ChevronRight size={11} />
                    <button
                      onClick={() =>
                        setDirectory(parts.slice(0, index + 1).join("/"))
                      }
                    >
                      {name}
                    </button>
                  </span>
                ))}
            </div>
            {directory && (
              <button
                className="workspace-file-row parent-directory"
                onClick={() =>
                  setDirectory(directory.split("/").slice(0, -1).join("/"))
                }
              >
                <ChevronUp size={14} />
                <span>{zh ? "上一级" : "Parent directory"}</span>
              </button>
            )}
            {listLoading ? (
              <p className="workbench-empty">
                <Loader2 className="spin" size={15} />
                {zh ? "加载中…" : "Loading…"}
              </p>
            ) : listError ? (
              <p className="workbench-error" role="alert">
                {listError}
              </p>
            ) : entries.length === 0 ? (
              <p className="workbench-empty">
                {zh ? "此目录为空" : "This directory is empty"}
              </p>
            ) : (
              entries.map((entry) => (
                <div
                  key={entry.path}
                  className={`workspace-file-row ${active?.mode === "file" && active.path === entry.path ? "selected" : ""}`}
                  title={entry.path}
                >
                  <button
                    type="button"
                    className="workspace-file-open"
                    onClick={() =>
                      entry.kind === "directory"
                        ? setDirectory(entry.path)
                        : isRichPreviewPath(entry.path)
                          ? onPreview?.({ path: entry.path })
                          : open({
                              path: entry.path,
                              mode: "file",
                              staged: false,
                            })
                    }
                  >
                    {entry.kind === "directory" ? (
                      <Folder size={14} />
                    ) : (
                      <FileCode2 size={14} />
                    )}
                    <span>{entry.name}</span>
                    {entry.kind === "directory" && <ChevronRight size={12} />}
                  </button>
                </div>
              ))
            )}
          </>
        ) : tab === "related" ? (
          relatedPanel
        ) : gitError ? (
          <p className="workbench-error" role="alert">
            {gitError}
          </p>
        ) : !git ? (
          <p className="workbench-empty">
            {zh ? "读取 Git 状态…" : "Reading Git status…"}
          </p>
        ) : !git.isRepository ? (
          <p className="workbench-empty">
            {zh
              ? "此项目不是 Git 仓库"
              : "This project is not a Git repository"}
          </p>
        ) : git.files.length === 0 ? (
          <p className="workbench-empty">
            {zh ? "工作区没有未提交的变更" : "No uncommitted changes"}
          </p>
        ) : (
          <>
            {changeGroup(
              git.files.filter((file) => file.staged),
              true,
            )}
            {changeGroup(
              git.files.filter((file) => file.unstaged),
              false,
            )}
          </>
        )}
      </div>
      <div
        className="source-tabs"
        aria-label={zh ? "已打开的文件" : "Open files"}
      >
        {views.map((view) => (
          <div
            key={viewKey(view)}
            className={`source-tab ${active && viewKey(active) === viewKey(view) ? "selected" : ""}`}
          >
            <button onClick={() => setActive(view)} title={view.path}>
              {view.mode === "diff" ? (
                <GitCompareArrows size={12} />
              ) : (
                <FileCode2 size={12} />
              )}
              <span>{view.path.split("/").at(-1)}</span>
              {view.mode === "diff" && (
                <small>
                  {view.staged ? (zh ? "已暂存" : "staged") : "diff"}
                </small>
              )}
            </button>
            <button
              aria-label={`${zh ? "关闭" : "Close"} ${view.path}`}
              onClick={() => close(view)}
            >
              <X size={11} />
            </button>
          </div>
        ))}
      </div>
      {active ? (
        <>
          <div className="source-heading">
            <span title={active.path}>{active.path}</span>
            {active.mode === "file" && isMarkdownPath(active.path) && (
              <button
                type="button"
                className="source-rendered-view"
                onClick={() =>
                  onPreview?.({ path: active.path, root: active.root })
                }
              >
                <Eye size={14} aria-hidden="true" />
                {zh ? "预览排版" : "Rendered view"}
              </button>
            )}
            <div className="source-heading-actions">
              {active.mode === "diff" && <span>{zh ? "差异" : "Diff"}</span>}
              <span>{zh ? "只读" : "Read only"}</span>
              <a
                className="source-download"
                aria-label={`${zh ? "下载" : "Download"} ${active.path}`}
                href={projectDownloadUrl(project.id, active.path, active.root)}
                download={projectDownloadName(active.path)}
                rel="noopener"
                onClick={(event) => download(event, active)}
              >
                <Download size={14} aria-hidden="true" />
              </a>
            </div>
          </div>
          {downloadError && (
            <p className="workbench-error" role="alert">
              {downloadError}
            </p>
          )}
          <div
            className="source-preview"
            tabIndex={0}
            aria-label={zh ? "文件内容" : "File contents"}
          >
            {loading ? (
              <p className="workbench-empty">
                <Loader2 className="spin" size={16} />
                {zh ? "加载中…" : "Loading…"}
              </p>
            ) : contentError ? (
              <p className="workbench-error" role="alert">
                {contentError}
              </p>
            ) : !content ? (
              <p className="workbench-empty">
                {active.mode === "diff"
                  ? zh
                    ? "当前没有差异，文件可能已被更新"
                    : "No diff remains; the file may have changed"
                  : zh
                    ? "空文件"
                    : "Empty file"}
              </p>
            ) : (
              <pre
                className={
                  active.mode === "diff"
                    ? "source-code diff-code"
                    : "source-code"
                }
              >
                <code>
                  {lines.map((line, index) => (
                    <span
                      key={index}
                      className={`source-line ${active.mode === "diff" ? (line.startsWith("@@") ? "hunk" : line.startsWith("+") ? "added" : line.startsWith("-") ? "removed" : "") : ""}`}
                    >
                      <span className="line-number" aria-hidden="true">
                        {index + 1}
                      </span>
                      <span>{line || " "}</span>
                    </span>
                  ))}
                </code>
              </pre>
            )}
          </div>
        </>
      ) : (
        <div className="source-welcome">
          <FileCode2 size={32} strokeWidth={1.2} />
          <strong>{zh ? "在这里查看项目" : "Explore your project"}</strong>
          <p>
            {zh
              ? "选择文件预览内容，或查看 Agent 修改的代码差异。"
              : "Select a file to preview it, or review the agent’s code changes."}
          </p>
        </div>
      )}
    </aside>
  );
}
