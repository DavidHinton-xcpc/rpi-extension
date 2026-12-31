import { useState, type ReactNode } from "react";
import {
  BookOpen,
  Check,
  ChevronRight,
  CircleAlert,
  Clock,
  FilePlus2,
  FileSearch,
  FileText,
  FolderOpen,
  Globe,
  Loader2,
  MessageCircleQuestion,
  Pencil,
  Search,
  Terminal,
  Wrench,
  type LucideIcon,
} from "lucide-react";
import { translate, type Language } from "./i18n";
import {
  extensionToolPresentation,
  extensionToolTarget,
  toolArgumentRecord,
} from "./extensionToolPresentation";
import { isShellTool, type ToolStatus } from "./transcript";

const toolIcons = new Map<string, LucideIcon>([
  ["ask", MessageCircleQuestion],
  ["cat", FileText],
  ["apply_patch", Pencil],
  ["fetch", Globe],
  ["file_search", FileSearch],
  ["find", FileSearch],
  ["glob", FileSearch],
  ["grep", Search],
  ["http_get", Globe],
  ["list", FolderOpen],
  ["list_directory", FolderOpen],
  ["list_files", FolderOpen],
  ["ls", FolderOpen],
  ["open_url", Globe],
  ["read", FileText],
  ["read_file", FileText],
  ["readfile", FileText],
  ["rg", Search],
  ["search_files", FileSearch],
  ["web_fetch", Globe],
  ["web_search", Globe],
  ["write", FilePlus2],
  ["write_file", FilePlus2],
  ["writefile", FilePlus2],
]);

function iconForTool(name: string) {
  const tool = name
    .trim()
    .toLowerCase()
    .replace(/^functions\./, "");
  if (isShellTool(tool)) return Terminal;
  return extensionToolPresentation(tool)?.icon ?? toolIcons.get(tool) ?? Wrench;
}

export function useToolExpansion() {
  // Failure stays visible in the row label instead of forcing the detail open.
  const [open, setOpen] = useState(false);
  return { open, setOpen };
}

export type ToolExpansion = ReturnType<typeof useToolExpansion>;

/** One compact, keyboard-accessible activity row, with a single detail toggle. */
export function ToolDisclosure({
  expansion,
  toolName,
  summaryLabel,
  target,
  status,
  doneLabel,
  skillName,
  language,
  className = "",
  targetClassName = "",
  targetIsPath = false,
  targetIsProse = false,
  toolIcon,
  timing,
  meta,
  runningIndicator,
  children,
}: {
  expansion: ToolExpansion;
  toolName: string;
  /** Declared for existing callers; the summary shows `toolName`. */
  action?: string;
  /** Overrides the summary's display name (e.g. a grouped tool process). */
  summaryLabel?: string;
  target?: string;
  status: ToolStatus;
  doneLabel?: string;
  skillName?: string;
  language: Language;
  className?: string;
  targetClassName?: string;
  targetIsPath?: boolean;
  targetIsProse?: boolean;
  toolIcon?: LucideIcon;
  timing?: ReactNode;
  meta?: ReactNode;
  runningIndicator?: ReactNode;
  children: ReactNode;
}) {
  const { open, setOpen } = expansion;
  const displayName =
    summaryLabel ?? (skillName ? `skills:${skillName}` : toolName);
  const Icon = toolIcon ?? (skillName ? BookOpen : iconForTool(toolName));
  const targetText = target?.replace(/\s+/g, " ").trim();
  const label =
    status === "done" && doneLabel
      ? doneLabel
      : translate(
          language,
          status === "running"
            ? "toolRunning"
            : status === "pending"
              ? "toolPending"
              : status === "error"
                ? "toolError"
                : "toolDone",
        );
  const stateText =
    status === "running"
      ? translate(language, "toolRowRunning")
      : status === "pending"
        ? translate(language, "toolRowPending")
        : label;
  const customIndicator = status === "running" && runningIndicator;
  return (
    <details
      className={`tool-card tool-${status} ${status === "error" ? "failed" : ""} ${className}`}
      open={open}
      onToggle={(event) => setOpen(event.currentTarget.open)}
    >
      <summary>
        <span className="tool-status" title={label}>
          <Icon size={14} aria-hidden="true" />
          <span className="sr-only">{label}</span>
        </span>
        <span className="tool-summary-text">
          <span
            className="tool-action"
            title={skillName ? toolName : displayName}
          >
            {displayName}
          </span>
          {targetText && (
            <code
              className={`tool-target ${targetClassName}${targetIsPath ? " tool-path-target" : ""}${targetIsProse ? " tool-prose-target" : ""}`}
              title={target}
            >
              {targetIsPath ? <bdi dir="ltr">{targetText}</bdi> : targetText}
            </code>
          )}
        </span>
        <span className="tool-summary-facts">
          {meta != null && meta !== false && (
            <span className="tool-summary-meta">{meta}</span>
          )}
          {timing}
          {customIndicator ? (
            <span className="tool-row-state">{customIndicator}</span>
          ) : (
            <span className="tool-row-state" aria-hidden="true">
              {status === "running" && (
                <Loader2
                  size={12}
                  className="tool-state spin"
                  aria-hidden="true"
                />
              )}
              {status === "pending" && (
                <Clock size={12} className="tool-state" aria-hidden="true" />
              )}
              {status === "error" && (
                <CircleAlert
                  size={12}
                  className="tool-state"
                  aria-hidden="true"
                />
              )}
              {status === "done" && (
                <Check
                  size={12}
                  className="tool-success-mark"
                  aria-hidden="true"
                />
              )}
              {status !== "done" && (
                <span className="tool-status-text">{stateText}</span>
              )}
            </span>
          )}
        </span>
        <ChevronRight size={14} className="tool-chevron" aria-hidden="true" />
      </summary>
      {/* Collapsed cards stay summary-only: tool output is heavy and rarely
          read, so mounting it eagerly taxes every input and scroll event on
          long sessions. Expansion is a low-frequency user action. */}
      {open ? children : null}
    </details>
  );
}

export function ToolOutputPane({
  title,
  children,
  className = "",
  headingClassName,
}: {
  title: ReactNode;
  children: ReactNode;
  className?: string;
  headingClassName?: string;
}) {
  return (
    <section className={"tool-output-pane " + className}>
      <h4 className={headingClassName}>{title}</h4>
      <div className="tool-output-body">{children}</div>
    </section>
  );
}

export function ToolDetailDisclosure({
  label,
  children,
  className = "",
}: {
  label: string;
  children: ReactNode;
  className?: string;
}) {
  return (
    <details className={"tool-detail-disclosure " + className}>
      <summary>
        <ChevronRight size={12} aria-hidden="true" />
        {label}
      </summary>
      {children}
    </details>
  );
}

/** Presentation only: aliases do not change native tool names or arguments. */
export function toolSummary(
  name: string,
  args: unknown,
  status: ToolStatus,
  language: Language,
) {
  const record = toolArgumentRecord(args) ?? {};
  const field = (...keys: string[]) =>
    keys
      .map((key) => record[key])
      .find((v): v is string => typeof v === "string" && !!v.trim()) ?? "";
  const tool = name
    .trim()
    .toLowerCase()
    .replace(/^functions\./, "");
  const path = field("path", "filePath", "file_path", "directory");
  const extensionTarget = extensionToolTarget(
    extensionToolPresentation(tool),
    record,
  );
  const active = status === "running" || status === "pending";
  const t = (key: Parameters<typeof translate>[1]) => translate(language, key);
  if (["read", "read_file", "readfile", "cat"].includes(tool)) {
    // Only explicit SKILL.md reads identify a skill. Never infer one from output,
    // a directory argument, or a lower-priority path after a malformed field.
    const key = ["path", "filePath", "file_path"].find((key) =>
      Object.prototype.hasOwnProperty.call(record, key),
    );
    const skillPath = key === undefined ? undefined : record[key];
    if (typeof skillPath === "string") {
      const parts = skillPath.split(/[/\\]/);
      const skillName = parts.at(-2);
      if (
        parts.at(-1) === "SKILL.md" &&
        skillName?.trim() &&
        !/^(?:\.{1,2}|[a-z]:)$/i.test(skillName) &&
        !/[\r\n\0]/.test(skillName)
      )
        return { skillName, action: skillName, target: skillPath };
    }
    return {
      action: t(active ? "toolReading" : "toolRead"),
      target: path || name,
    };
  }
  if (
    [
      "grep",
      "glob",
      "find",
      "search",
      "search_files",
      "file_search",
      "rg",
      "websearch",
      "web_search",
    ].includes(tool)
  )
    return {
      action: t(active ? "toolSearching" : "toolSearched"),
      target:
        [field("query", "pattern", "glob", "search") || extensionTarget, path]
          .filter(Boolean)
          .join(" · ") || name,
    };
  if (["ls", "list", "list_files", "list_directory"].includes(tool))
    return {
      action: t(active ? "toolListing" : "toolListed"),
      target: path || name,
    };
  if (["write", "write_file", "writefile"].includes(tool))
    return {
      action: t(active ? "toolWriting" : "toolWrote"),
      target: path || name,
    };
  if (["edit", "apply_patch"].includes(tool))
    return {
      action: t(active ? "toolEditing" : "toolEdited"),
      target: path || name,
    };
  if (["fetch", "webfetch", "web_fetch", "http_get", "open_url"].includes(tool))
    return {
      action: t(active ? "toolFetching" : "toolFetched"),
      target: field("url") || name,
    };
  return {
    action: name,
    target:
      extensionTarget ||
      field(
        "description",
        "query",
        "path",
        "filePath",
        "url",
        "action",
        "name",
        "symbol",
        "method",
      ),
  };
}
