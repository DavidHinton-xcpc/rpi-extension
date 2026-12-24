import {
  BookOpen,
  Braces,
  ChartNoAxesColumn,
  ClipboardList,
  FileSpreadsheet,
  FileText,
  Globe,
  History,
  ListChecks,
  ListTodo,
  MessageCircleQuestion,
  MessagesSquare,
  Network,
  Pencil,
  Plug,
  Presentation,
  Search,
  SearchCode,
  Server,
  ShieldCheck,
  Target,
  Terminal,
  Workflow,
  type LucideIcon,
} from "lucide-react";

export type ExtensionToolGroup =
  "office" | "workflow" | "connection" | "messaging" | "diagnostics";

type Presentation = {
  icon: LucideIcon;
  group?: ExtensionToolGroup;
  /** Each slot shows the first populated argument, evaluated left to right. */
  target?: readonly (readonly string[])[];
};

const tools: Readonly<Partial<Record<string, Presentation>>> = {
  ask_user: { icon: MessageCircleQuestion, target: [["question"]] },
  background: {
    icon: Terminal,
    group: "workflow",
    target: [["label", "command"]],
  },
  code_lens: {
    icon: SearchCode,
    group: "diagnostics",
    target: [["check"], ["cwd"]],
  },
  codemode: { icon: Braces, group: "workflow", target: [["action"]] },
  delegate_task: { icon: Network, target: [["task"], ["role"]] },
  dispatch: { icon: Workflow, target: [["action"]] },
  docs: { icon: BookOpen, target: [["topic"], ["query"]] },
  durable: {
    icon: ClipboardList,
    group: "workflow",
    target: [["action"], ["name", "step", "item", "runId"]],
  },
  edit: { icon: Pencil, target: [["path"]] },
  goal: { icon: Target, group: "workflow", target: [["action"], ["title"]] },
  goal_blocked: { icon: Target, group: "workflow", target: [["reason"]] },
  goal_complete: { icon: Target, group: "workflow", target: [["summary"]] },
  goal_wait: { icon: Target, group: "workflow", target: [["reason"]] },
  host: {
    icon: Server,
    group: "connection",
    target: [["command.op"], ["command.agent_id", "command.profile"]],
  },
  im_message_server: {
    icon: MessagesSquare,
    group: "messaging",
    target: [["action"], ["profile", "conversationId", "serverId"]],
  },
  jobs: { icon: Terminal, group: "workflow", target: [["action"], ["jobId"]] },
  langfuse_prompt: {
    icon: ChartNoAxesColumn,
    group: "diagnostics",
    target: [["action"], ["name"]],
  },
  langfuse_score: {
    icon: ChartNoAxesColumn,
    group: "diagnostics",
    target: [["action"], ["name", "traceId"]],
  },
  langfuse_trace: {
    icon: ChartNoAxesColumn,
    group: "diagnostics",
    target: [["action"], ["id"]],
  },
  mcp_request: { icon: Plug, group: "connection", target: [["method"]] },
  mcp_call: { icon: Plug, group: "connection", target: [["server"], ["tool"]] },
  mcp_list: {
    icon: Plug,
    group: "connection",
    target: [["action"], ["server"]],
  },
  mcp_resource: {
    icon: Plug,
    group: "connection",
    target: [["action"], ["server"], ["uri"]],
  },
  mcp_forget: {
    icon: Plug,
    group: "connection",
    target: [["server"], ["tool"]],
  },
  mess_read: { icon: MessagesSquare, group: "messaging", target: [["room"]] },
  mess_send: { icon: MessagesSquare, group: "messaging", target: [["room"]] },
  office_list_documents: {
    icon: FileText,
    group: "office",
    target: [["host"]],
  },
  permissions: {
    icon: ShieldCheck,
    group: "connection",
    target: [["action"], ["tool", "effect"]],
  },
  plan: { icon: ListChecks, group: "workflow", target: [["action"]] },
  plan_mode_start: {
    icon: ListChecks,
    group: "workflow",
    target: [["request"]],
  },
  plan_mode_complete: { icon: ListChecks, group: "workflow" },
  program: {
    icon: Workflow,
    group: "workflow",
    target: [["action", "description"]],
  },
  rpc_server: {
    icon: Server,
    group: "connection",
    target: [["action"], ["id"]],
  },
  rpc_client: {
    icon: Plug,
    group: "connection",
    target: [["method"], ["serverId"]],
  },
  search: { icon: Search, target: [["text", "query", "pattern"]] },
  subagent: { icon: Network, target: [["task"], ["role"]] },
  todo: {
    icon: ListTodo,
    group: "workflow",
    target: [["action"], ["text", "id"]],
  },
  webfetch: { icon: Globe, target: [["url"]] },
  websearch: { icon: Globe, target: [["query"]] },
  workflow: {
    icon: Workflow,
    group: "workflow",
    target: [["action"], ["id", "definition.title", "template.id"]],
  },
  zoom: { icon: History, target: [["id"], ["n"]] },
};

const officeTarget = [
  ["action"],
  ["sheet"],
  [
    "range",
    "start_cell",
    "cell",
    "source_range",
    "snapshot_id",
    "slideIndex",
    "scope",
    "location",
    "query",
    "find",
    "name",
  ],
];
const families: readonly [string, Presentation][] = [
  [
    "codegraph_",
    {
      icon: SearchCode,
      group: "diagnostics",
      target: [
        ["symbol", "query", "path", "pattern"],
        ["file", "projectPath"],
      ],
    },
  ],
  [
    "office_excel_",
    { icon: FileSpreadsheet, group: "office", target: officeTarget },
  ],
  ["office_word_", { icon: FileText, group: "office", target: officeTarget }],
  [
    "office_powerpoint_",
    { icon: Presentation, group: "office", target: officeTarget },
  ],
  [
    "mcp__",
    {
      icon: Plug,
      group: "connection",
      target: [
        ["query", "pattern", "path", "file", "uri", "name", "action", "id"],
      ],
    },
  ],
];

export function extensionToolPresentation(name: string) {
  const tool = name
    .trim()
    .toLowerCase()
    .replace(/^functions\./, "");
  return (
    (Object.hasOwn(tools, tool) ? tools[tool] : undefined) ??
    families.find(([prefix]) => tool.startsWith(prefix))?.[1]
  );
}

export function toolArgumentRecord(
  args: unknown,
): Record<string, unknown> | undefined {
  if (typeof args === "string") {
    if (!args.trimStart().startsWith("{")) return;
    try {
      args = JSON.parse(args);
    } catch {
      return;
    }
  }
  return args && typeof args === "object" && !Array.isArray(args)
    ? (args as Record<string, unknown>)
    : undefined;
}

export function extensionToolTarget(
  presentation: Presentation | undefined,
  args: unknown,
) {
  if (!presentation?.target) return "";
  const record = toolArgumentRecord(args);
  if (!record) return "";
  return presentation.target
    .map((keys) => {
      for (const key of keys) {
        const value = key
          .split(".")
          .reduce<unknown>(
            (object, part) => toolArgumentRecord(object)?.[part],
            record,
          );
        if (typeof value === "number" && Number.isFinite(value))
          return String(value);
        if (typeof value === "string" && value.trim()) {
          const text = value.trim().replace(/\s+/g, " ");
          return text.length > 200 ? `${text.slice(0, 200)}…` : text;
        }
      }
      return "";
    })
    .filter(Boolean)
    .join(" · ");
}

/** Untrusted RPC data. Only plain, bounded labels and scalar summaries are shown. */
export function nativeToolPresentation(
  value: unknown,
  name: string,
  slot: "call" | "result",
) {
  const spec = toolArgumentRecord(value);
  const clean = (s: unknown, max: number): s is string =>
    typeof s === "string" && s.length <= max && !/[\p{Cc}\u2028-\u202e\u2066-\u2069]/u.test(s);
  if (
    !spec || spec.version !== 1 || spec.slot !== slot ||
    (spec.shell !== "default" && spec.shell !== "self") ||
    !clean(spec.label, 96) || !spec.label.trim() ||
    !Array.isArray(spec.fields) || spec.fields.length > 4
  ) return;
  const parts = [spec.label];
  for (const field of spec.fields) {
    if (!field || !clean(field.name, 48) || !clean(field.value, 320)) return;
    parts.push(`${field.name}=${field.value}`);
  }
  const text = parts.join("  ");
  return spec.shell === "self" ? `${text} [${name}]` : `${name} · ${text}`;
}
