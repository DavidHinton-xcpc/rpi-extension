import { useEffect, useRef, useState } from "react";
import { RefreshCw } from "lucide-react";
import { api, commandData, type Project, type ResourceCatalog } from "./api";
import { translate, type Language, type MessageKey } from "./i18n";

type Scope = "global" | "project";

type CatalogState = {
  data?: ResourceCatalog;
  error?: string;
  loading: boolean;
};

/** Reply of the native `get_context_files` read (exact v1). */
type ContextFilesReply = {
  version?: number;
  files?: { path: string; order?: number }[];
};

type ContextFilesState =
  | { status: "unsupported" }
  | { status: "loading" }
  | { status: "error"; message: string }
  | { status: "ready"; files: string[] };

/**
 * Display label for one provenance path, derived only from the file name.
 *
 * The host deliberately reports no role (an explicit `--append-system-prompt
 * <file>` is indistinguishable from a discovered one by anything but its
 * name), so this is a label for the well-known files and an honest "file"
 * for everything else — never a guess at how the path was selected.
 */
function contextFileKind(path: string): MessageKey {
  const name = path.slice(path.lastIndexOf("/") + 1);
  if (/^AGENTS(\.override)?\.md$/i.test(name) || /^CLAUDE\.md$/i.test(name))
    return "contextFileAgents";
  if (/^SYSTEM\.md$/i.test(name)) return "contextFileSystem";
  if (/^APPEND_SYSTEM\.md$/i.test(name)) return "contextFileAppend";
  return "contextFileOther";
}

/**
 * Read-only view of what the session's native host actually runs with:
 * installed resources per scope (the native `rpi resource list` output) and
 * the instruction files that were composed into this session's system prompt.
 *
 * Headings start at `h3`: the owning panel owns the single `h2`.
 */
export function ResourcePanel({
  project,
  sessionId,
  language,
  supported,
}: {
  project: Project;
  sessionId: string;
  language: Language;
  supported: Set<string>;
}) {
  const t = (key: MessageKey, values?: Record<string, string | number>) =>
    translate(language, key, values);
  const [catalogs, setCatalogs] = useState<Record<Scope, CatalogState>>({
    global: { loading: true },
    project: { loading: true },
  });
  const [contextFiles, setContextFiles] = useState<ContextFilesState>(() =>
    supported.has("get_context_files")
      ? { status: "loading" }
      : { status: "unsupported" },
  );
  const controller = useRef<AbortController | null>(null);

  const load = (target: AbortController) => {
    for (const scope of ["global", "project"] as const) {
      setCatalogs((previous) => ({
        ...previous,
        [scope]: { ...previous[scope], loading: true, error: undefined },
      }));
      void api
        .resources(project.id, scope, target.signal)
        .then((data) => {
          if (target.signal.aborted) return;
          setCatalogs((previous) => ({
            ...previous,
            [scope]: { data, loading: false },
          }));
        })
        .catch((cause) => {
          if (target.signal.aborted) return;
          setCatalogs((previous) => ({
            ...previous,
            [scope]: {
              loading: false,
              error: cause instanceof Error ? cause.message : String(cause),
            },
          }));
        });
    }
    if (!supported.has("get_context_files")) return;
    setContextFiles({ status: "loading" });
    void commandData<ContextFilesReply>(
      sessionId,
      "get_context_files",
      {},
      target.signal,
    )
      .then((reply) => {
        if (target.signal.aborted) return;
        const files = [...(reply.files ?? [])]
          .sort((a, b) => (a.order ?? 0) - (b.order ?? 0))
          .map((file) => file.path);
        setContextFiles({ status: "ready", files });
      })
      .catch((cause) => {
        if (target.signal.aborted) return;
        setContextFiles({
          status: "error",
          message: cause instanceof Error ? cause.message : String(cause),
        });
      });
  };

  useEffect(() => {
    const current = new AbortController();
    controller.current = current;
    load(current);
    return () => {
      current.abort();
      if (controller.current === current) controller.current = null;
    };
    // `supported` is a Set that App memoizes per capability reply; reading
    // `.has` inside `load` keeps it out of the dependency list without hiding
    // a capability change, which remounts the panel via its `key`.
  }, [project.id, sessionId]);

  const refresh = () => {
    controller.current?.abort();
    const next = new AbortController();
    controller.current = next;
    load(next);
  };

  return (
    <div className="resource-panel">
      <p className="muted resource-hint">
        <span>
          {t("resourcesRestartHint")}{" "}
          <button
            type="button"
            className="text-button"
            aria-label={t("refreshResources")}
            title={t("refreshResources")}
            onClick={refresh}
          >
            <RefreshCw size={12} /> {t("refresh")}
          </button>
        </span>
      </p>
      {(["global", "project"] as const).map((scope) => (
        <section className="resource-scope" key={scope}>
          <h3 className="panel-heading">
            {t(scope === "global" ? "resourceGlobal" : "resourceProject")}
          </h3>
          <CatalogView state={catalogs[scope]} language={language} />
        </section>
      ))}
      {contextFiles.status !== "unsupported" && (
        <section className="resource-scope" data-testid="context-files">
          <h3 className="panel-heading">{t("contextFilesTitle")}</h3>
          <ContextFilesView state={contextFiles} language={language} />
        </section>
      )}
    </div>
  );
}

function CatalogView({
  state,
  language,
}: {
  state: CatalogState;
  language: Language;
}) {
  const t = (key: MessageKey) => translate(language, key);
  if (state.loading && !state.data)
    return <p className="muted">{t("loading")}</p>;
  if (state.error)
    return (
      <p className="muted resource-error" role="alert">
        {state.error}
      </p>
    );
  const rows = state.data?.data?.resources ?? [];
  if (!rows.length) return <p className="muted">{t("resourcesEmpty")}</p>;
  return (
    <ul className="resource-list">
      {rows.map((row, index) => (
        <li
          className="resource-item"
          key={row.identity ?? `${row.name}-${index}`}
        >
          <div className="resource-item-head">
            <strong>{row.name ?? row.identity ?? "—"}</strong>
            <span className="resource-kind">{row.kind ?? "—"}</span>
          </div>
          <div className="resource-item-meta">
            {row.version && <span>v{row.version}</span>}
            {row.inUse !== undefined && (
              <span>{t(row.inUse ? "resourceInUse" : "resourceNotInUse")}</span>
            )}
            {row.loaded !== null && row.loaded !== undefined && (
              <span>
                {t(row.loaded ? "resourceLoaded" : "resourceNotLoaded")}
              </span>
            )}
            {row.ownership && <span>{row.ownership}</span>}
          </div>
          {row.path && <code className="resource-path">{row.path}</code>}
          {row.diagnostics?.map((d, i) => (
            <small className="resource-diagnostic" key={i}>
              {d}
            </small>
          ))}
        </li>
      ))}
    </ul>
  );
}

/**
 * One row per provenance file, in host load order. Uses the same item
 * anatomy as the resource catalog (name, kind, path) so the two groups read
 * as one list rather than two widgets.
 */
function ContextFilesView({
  state,
  language,
}: {
  state: ContextFilesState;
  language: Language;
}) {
  const t = (key: MessageKey) => translate(language, key);
  if (state.status === "loading")
    return <p className="muted">{t("loading")}</p>;
  if (state.status === "error")
    return (
      <p className="muted resource-error" role="alert">
        {state.message}
      </p>
    );
  if (state.status !== "ready" || !state.files.length)
    return <p className="muted">{t("contextFilesEmpty")}</p>;
  return (
    <ul className="resource-list">
      {state.files.map((path: string, index: number) => {
        const name = path.slice(path.lastIndexOf("/") + 1);
        return (
          <li className="resource-item" key={`${path}-${index}`}>
            <div className="resource-item-head">
              <strong>{name || path}</strong>
              <span className="resource-kind">{t(contextFileKind(path))}</span>
            </div>
            <code className="resource-path">{path}</code>
          </li>
        );
      })}
    </ul>
  );
}
