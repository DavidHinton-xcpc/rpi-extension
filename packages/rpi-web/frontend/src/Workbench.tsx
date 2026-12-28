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
import { isMarkdownPath } from "./projectBase";
import {
  downloadErrorMessage,
  downloadProjectFileAsBlob,
  downloadsUseBlob,
  projectDownloadName,
  projectDownloadUrl,
} from "./projectDownload";
import {
  absoluteProjectPath,
  isAbsoluteFilePath,
  isUploadRelative,
} from "./projectPaths";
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
  /** Session context for a Related row, so downloads can verify the record. */
  relatedSession?: string;
};
function viewKey(view: View) {
  // relatedSession is download context, not file identity: opening a file
  // from Related after viewing it from Files reuses the same open tab.
  return `${view.mode}:${view.staged}:${view.root ?? ""}:${view.path}`;
}
/**
 * Browser uploads under `.rpi/uploads/<uuid>-…` are already guarded by the
 * upload-only download boundary. Related-row session context is for paths
 * outside the browsable roots, so omitting it for uploads keeps attachment
 * downloads working when the path was only mentioned in a user message.
 */
function relatedDownloadSession(view: View) {
  return isUploadRelative(view.path) ? undefined : view.relatedSession;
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
      sessionId: relatedDownloadSession(view),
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
    // Related rows are shortcuts to the same file view as the Files and
    // Changes tabs: even a path the server initially classifies as hidden or
    // outside is opened through the shared preview so the user sees the
    // backend's refusal and still gets the download action when allowed.
    // Deduplicate by resolved view so the same file under two spellings is
    // listed only once.
    const rows = new Map<string, View>();
    for (const file of files) {
      let relative = file.relative ?? file.path;
      let link: ProjectFileLink | null = null;
      if (file.scope) {
        if (["project", "worktree", "readRoot", "upload"].includes(file.scope))
          link = { path: relative, ...(file.root ? { root: file.root } : {}) };
      } else {
        // A backend older than the `scope` field reports only paths. Fall
        // back to the client resolver those versions used, so a mixed-version
        // deployment keeps opening the files it can.
        link = projectFileLink(file.path, project);
        if (link) relative = link.path;
      }
      const sessionContext =
        sessionId && file.scope !== "upload"
          ? { relatedSession: sessionId }
          : {};
      const view: View = link
        ? {
            path: link.path,
            mode: "file",
            staged: false,
            ...(link.root ? { root: link.root } : {}),
            ...sessionContext,
          }
        : {
            // Hidden or outside paths cannot be addressed by a project-relative
            // view. Open the recorded path through the same shared source view
            // so the user sees the backend's refusal or download response
            // instead of an unexplained clipboard action.
            path: isAbsoluteFilePath(file.path)
              ? file.path
              : absoluteProjectPath(file.root ?? project.path, relative) ||
                relative,
            mode: "file",
            staged: false,
            ...(file.root ? { root: file.root } : {}),
            ...sessionContext,
          };
      const key = viewKey(view);
      if (!rows.has(key)) rows.set(key, view);
    }
    return [...rows.values()];
  }
  const relatedViews = relatedRows(related);
  /**
   * Every recorded path is listed as an actionable shortcut, with the same
   * selection, preview and download behavior as the Files and Changes tabs.
   * Paths the server refuses to read show that error in the source view
   * instead of silently turning the row into a clipboard action.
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
          ) : relatedViews.length === 0 ? (
            <p className="workbench-empty">
              {zh
                ? "此会话还没有文件工具记录"
                : "This session has no file tool records yet"}
            </p>
          ) : (
            <>
              {relatedViews.map((view) => {
                const name = attachmentName(view.path);
                const title =
                  view.root &&
                  !view.path.startsWith("/") &&
                  !/^[a-z]:[\\/]/i.test(view.path)
                    ? `${view.root}:${view.path}`
                    : view.path;
                return (
                  <div
                    key={viewKey(view)}
                    className={`workspace-file-row ${active && viewKey(active) === viewKey(view) ? "selected" : ""}`}
                    title={title}
                  >
                    <button
                      type="button"
                      className="workspace-file-open"
                      onClick={() =>
                        isRichPreviewPath(view.path)
                          ? onPreview?.({
                              path: view.path,
                              root: view.root,
                              sessionId: view.relatedSession,
                            })
                          : open(view)
                      }
                      title={title}
                    >
                      <FileCode2 size={14} />
                      <span>{name}</span>
                    </button>
                  </div>
                );
              })}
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
            {relatedViews.length > 0 && (
              <span className="count">{relatedViews.length}</span>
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
                href={projectDownloadUrl(
                  project.id,
                  active.path,
                  active.root,
                  relatedDownloadSession(active),
                )}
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
