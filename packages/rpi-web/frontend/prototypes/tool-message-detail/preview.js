import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server.browser";
import {
  BookOpen,
  Check,
  ChevronRight,
  CircleAlert,
  Clock,
  ClipboardList,
  FilePlus2,
  FileText,
  Globe,
  ListChecks,
  ListTodo,
  Loader2,
  MessageCircleQuestion,
  Network,
  Pencil,
  Search,
  Target,
  Terminal,
  Wrench,
} from "lucide-react";

const escape = (value) =>
  String(value).replace(
    /[&<>"']/g,
    (character) =>
      ({
        "&": "&amp;",
        "<": "&lt;",
        ">": "&gt;",
        '"': "&quot;",
        "'": "&#39;",
      })[character],
  );

function glyph(component, size, className) {
  return renderToStaticMarkup(
    createElement(component, { size, className, "aria-hidden": true }),
  );
}

// Same Lucide glyphs and sizes as ToolDisclosure for these sample calls.
const toolIcons = {
  rg: Search,
  read: FileText,
  edit: Pencil,
  bash: Terminal,
  delegate_task: Network,
  ask_user: MessageCircleQuestion,
  write: FilePlus2,
  todo: ListTodo,
  plan: ListChecks,
  docs: BookOpen,
  webfetch: Globe,
  goal: Target,
  durable: ClipboardList,
};
const statusIcons = {
  done: glyph(Check, 12),
  running: glyph(Loader2, 12, "tool-state spin"),
  pending: glyph(Clock, 12),
  error: glyph(CircleAlert, 12),
};
const disclosureChevron = glyph(ChevronRight, 14, "tool-chevron");
const states = {
  done: "已完成",
  running: "运行中",
  pending: "等待中",
  error: "失败",
};
const statusSymbol = (kind) => statusIcons[kind];
const state = (kind, label = states[kind]) =>
  `<span class="tool-state-label" data-kind="${kind}">${statusSymbol(kind)}${escape(label)}</span>`;
const rowState = (kind) =>
  `<span class="tool-state-label" data-kind="${kind}">${statusSymbol(kind)}<span class="sr-only">${states[kind]}</span></span>`;

function copyButton(value, label) {
  return `<button type="button" class="copy" data-copy="${escape(value)}" aria-label="${escape(label)}">${escape(label)}</button>`;
}

function pane(title, content, { meta, actions = "" } = {}) {
  return `<section class="pane">
    <header class="pane-heading">
      <div class="pane-label"><h3>${escape(title)}</h3>${meta ? `<span>${escape(meta)}</span>` : ""}</div>
      ${actions ? `<div class="pane-actions">${actions}</div>` : ""}
    </header>${content}</section>`;
}

function disclosure(label, content, className = "raw") {
  return `<details class="${className}"><summary><span class="chevron" aria-hidden="true"></span>${escape(label)}</summary>${content}</details>`;
}

function colorCode(line) {
  const tokens = line.split(
    /("[^"]*"|\b(?:const|return|if|true|false|null)\b)/g,
  );
  return tokens
    .map((token, index) => {
      const text = escape(token);
      if (index % 2 === 0) return text;
      return `<span class="${token.startsWith('"') ? "quote" : "kw"}">${text}</span>`;
    })
    .join("");
}

function codeLines(lines, diff = false) {
  return `<div class="code-scroll${diff ? " diff-scroll" : ""}" tabindex="0" aria-label="${diff ? "统一差异，可横向滚动" : "代码，可横向滚动"}">${lines
    .map(
      ({ old, next, line, text, kind = "" }) => `
    <div class="code-line ${kind}">
      ${diff ? `<span class="line-number" aria-label="${old ? `旧行 ${old}` : "无旧行"}">${old ?? ""}</span>` : ""}
      <span class="line-number" aria-label="${diff ? "新行" : "行"} ${next ?? line ?? ""}">${next ?? line ?? ""}</span>
      ${diff ? `<span class="line-sign" aria-hidden="true">${kind === "add" ? "+" : kind === "remove" ? "−" : ""}</span>` : ""}
      <code>${colorCode(text)}</code>
    </div>`,
    )
    .join("")}</div>`;
}

function filePane({ path, meta, lines, diff = false }) {
  const content = diff
    ? `<div class="diff-key"><span>旧行</span><span>新行</span><span aria-hidden="true"></span><span>统一差异</span></div>${codeLines(lines, true)}`
    : codeLines(lines);
  const copied = lines
    .map(({ kind, text }) =>
      diff
        ? `${kind === "add" ? "+" : kind === "remove" ? "-" : " "}${text}`
        : text,
    )
    .join("\n");
  const wrap =
    '<button type="button" class="copy wrap-button" aria-pressed="false">换行</button>';
  return pane(path, `<div class="code-frame">${content}</div>`, {
    meta,
    actions: wrap + copyButton(copied, diff ? "复制 Diff" : "复制代码"),
  });
}

function results(groups, query) {
  return `<div class="search-results">${groups
    .map(
      ({ path, hits, tool }) => `
    <section class="search-file">
      <header><h4>${escape(path)}</h4>${tool ? `<button type="button" class="copy" data-open-tool="${tool}">查看片段</button>` : ""}</header>
      <ul>${hits
        .map(
          ({ line, text }) =>
            `<li><span class="hit-line" aria-label="第 ${line} 行">${line}</span><code>${escape(
              text,
            )
              .split(escape(query))
              .join(`<mark>${escape(query)}</mark>`)}</code></li>`,
        )
        .join("")}</ul>
    </section>`,
    )
    .join("")}</div>`;
}

function checklist(items) {
  return `<ul class="list">${items.map(({ title, status, detail }) => `<li class="check-item ${status}">${state(status, "")}<div><strong>${escape(title)}</strong><span class="sr-only">${states[status]}</span>${detail ? `<p class="caption">${escape(detail)}</p>` : ""}</div></li>`).join("")}</ul>`;
}

function textResult(text, detail = "") {
  return `<div class="result-text"><p>${escape(text)}</p>${detail ? `<small>${escape(detail)}</small>` : ""}</div>`;
}

const filePath = "src/transcriptWindow.ts";
const query = "retainEarlierTranscript";
const patch = [
  { old: 44, next: 44, text: "  const recent = snapshot.messages;" },
  { old: 45, text: "  return toRows(recent);", kind: "remove" },
  {
    next: 45,
    text: "  const earlier = retainEarlierTranscript(cached, snapshot);",
    kind: "add",
  },
  { next: 46, text: "  return toRows([...earlier, ...recent]);", kind: "add" },
];
const readLines = [
  { line: 27, text: "function retainEarlierTranscript(cached, snapshot) {" },
  { line: 28, text: "  const firstId = snapshot.firstId;" },
  { line: 29, text: "  if (!firstId || !snapshot.hasMore) return [];" },
  {
    line: 30,
    text: "  const start = cached.findIndex((entry) => entry.id === firstId);",
  },
  { line: 31, text: "  return start > 0 ? cached.slice(0, start) : [];" },
  { line: 32, text: "}" },
];
const searchResults = [
  {
    path: "src/App.tsx",
    hits: [
      {
        line: 3911,
        text: "const retained = retainEarlierTranscript(previous, snapshot);",
      },
    ],
  },
  {
    path: filePath,
    tool: "read",
    hits: [
      { line: 27, text: readLines[0].text },
      { line: 45, text: patch[2].text },
    ],
  },
];
const delta =
  '<span class="delta" aria-label="新增 2 行，删除 1 行"><span class="add">+2</span><span class="remove">−1</span></span>';
const command = "npm run test:mobile";
const commandDirectory = "packages/rpi-web/frontend";
const checkLabel = "390 px 下保留已显示的历史";
const commandStates = {
  done: {
    label: "2 项通过",
    time: "4.20 s",
    check: "done",
    last: "✓ 390 px 下保留已显示的历史\n\n2 passed (4.2s)",
  },
  running: {
    label: "运行中",
    time: "2.60 s",
    check: "running",
    last: "… 正在检查 390 px 下的历史\n\n1 passed, 1 running",
  },
  error: {
    label: "1 项失败",
    time: "3.80 s",
    check: "error",
    last: "× 390 px 下保留已显示的历史\n  Expected 25 messages, received 13\n  e2e/session-recovery.spec.ts:38\n\n1 failed, 1 passed (3.8s)",
  },
};

function terminalOutput(phase) {
  const result = commandStates[phase];
  const log = `> ${command}\n\n✓ 同一分支的分页游标保持连续\n${result.last}`;
  const tests = checklist([
    { title: "同一分支的分页游标保持连续", status: "done" },
    { title: checkLabel, status: result.check },
  ]);
  const failure =
    phase === "error"
      ? `<div class="test-failure">
    <p>实时快照接管后少了 12 条消息。</p>
    <dl><div><dt>预期</dt><dd>25 条</dd></div><div><dt>实际</dt><dd>13 条</dd></div></dl>
    <code>e2e/session-recovery.spec.ts:38</code>
  </div>`
      : "";
  return pane(
    "测试结果",
    `<div class="test-result">${tests}${failure}</div>` +
      disclosure(
        "终端输出",
        `
    <div class="terminal-output">
      <div class="terminal-header"><code>${escape(commandDirectory)}</code>${copyButton(command, "复制命令")}${copyButton(log, "复制输出")}</div>
      <pre tabindex="0">${escape(log)}</pre>
    </div>`,
        "raw terminal-disclosure",
      ),
    { meta: result.label },
  );
}

const delegationTask = "复核快照接管和断线恢复";
const delegationUpdates = [
  { time: "0.60 s", percent: 18, text: "已定位会话快照和历史分页的交接入口。" },
  {
    time: "3.20 s",
    percent: 58,
    text: "同分支历史已核对，正在验证断线后续订。",
  },
  { time: "6.80 s", percent: 87, text: "重连回放检查通过，正在整理评审结论。" },
];

function delegationReport() {
  return pane(
    "评审结论",
    `<div class="report-body">
    <strong>历史窗口和重连恢复核对通过</strong>
    <ul><li>同一分支接上已加载历史，避免消息短暂消失。</li><li>切换分支时采用新快照，旧分页游标随之失效。</li></ul>
  </div>`,
    { meta: "reviewer · 3 轮" },
  );
}

function delegationHistory(updates) {
  return `<ol class="delegate-updates">${updates
    .map(
      ({ time, text }, index) => `
    <li${index === updates.length - 1 ? ' class="latest"' : ""}><time>${escape(time)}</time><span>${escape(text)}</span></li>
  `,
    )
    .join("")}</ol>`;
}

function delegationBody(status, updates) {
  if (status === "done") {
    return (
      delegationReport() + disclosure("进度记录", delegationHistory(updates))
    );
  }
  if (status === "pending") {
    return pane(
      "任务进度",
      '<div class="delegate-panel delegate-waiting">等待子任务启动</div>',
      { meta: "reviewer · 等待中" },
    );
  }
  const { percent } = updates.at(-1);
  return pane(
    "任务进度",
    `<div class="delegate-panel">
    <div class="delegate-estimate"><label for="delegate-progress">估算进度</label><strong>${percent}%</strong></div>
    <progress id="delegate-progress" class="delegate-meter" max="100" value="${percent}"></progress>
    ${delegationHistory(updates)}
  </div>`,
    { meta: "reviewer · 运行中" },
  );
}

const conversation = [
  {
    id: "rg",
    name: "rg",
    mono: true,
    title: query,
    metric: "3 处匹配",
    time: "0.08 s",
    body: pane("搜索结果", results(searchResults, query), {
      meta: "3 处匹配 · 2 个文件",
    }),
    args: { pattern: query, path: ["src", "e2e"] },
  },
  {
    id: "read",
    name: "read",
    path: filePath,
    metric: "第 27–32 行",
    time: "0.12 s",
    body: filePane({ path: filePath, meta: "第 27–32 行", lines: readLines }),
    args: { path: filePath, offset: 27, limit: 6 },
  },
  {
    id: "edit",
    name: "edit",
    path: filePath,
    metric: delta,
    richMetric: true,
    time: "0.24 s",
    body: filePane({
      path: filePath,
      meta: "新增 2 行 · 删除 1 行",
      lines: patch,
      diff: true,
    }),
    args: {
      path: filePath,
      oldText: "return toRows(recent);",
      newText: "return toRows([...earlier, ...recent]);",
    },
  },
  {
    id: "bash",
    name: "bash",
    mono: true,
    title: command,
    metric: "2 项通过",
    time: "4.20 s",
    body: terminalOutput("done"),
    args: { command, cwd: commandDirectory },
  },
  {
    id: "delegate",
    name: "delegate_task",
    title: delegationTask,
    metric: "报告已返回",
    time: "8.40 s",
    body: delegationReport(),
    args: { role: "reviewer", task: delegationTask, maxTurns: 6 },
  },
];

const library = [
  {
    id: "ask",
    name: "ask_user",
    title: "优先检查哪个屏幕宽度？",
    metric: "已回答",
    time: "2.10 s",
    body: pane(
      "用户答复",
      `<div class="answer-options" aria-label="用户选择 390 px">
      <span>320 px</span><strong>${statusIcons.done}390 px</strong><span>768 px</span>
    </div>`,
    ),
    args: {
      question: "优先检查哪个屏幕宽度？",
      options: ["320 px", "390 px", "768 px"],
    },
  },
  {
    id: "write",
    name: "write",
    path: "e2e/session-recovery.spec.ts",
    metric: "新文件 · 18 行",
    time: "0.20 s",
    body: filePane({
      path: "e2e/session-recovery.spec.ts",
      meta: "开头 3 行 / 共 18 行",
      lines: [
        { line: 1, text: 'import { test, expect } from "@playwright/test";' },
        {
          line: 2,
          text: 'test("preserves previously loaded history", async ({ page }) => {',
        },
        { line: 3, text: "  const width = 390;" },
      ],
    }),
    args: { path: "e2e/session-recovery.spec.ts" },
  },
  {
    id: "todo",
    name: "todo",
    title: "验证聊天历史加载",
    metric: "2 / 3 完成",
    time: "0.05 s",
    body: pane(
      "待办事项",
      checklist([
        { title: "复现快照切换时的缺失消息", status: "done" },
        { title: "验证手机窄屏下的历史保留", status: "done" },
        { title: "检查不同分支的历史恢复", status: "pending" },
      ]),
    ),
    args: { action: "list", includeDone: true },
  },
  {
    id: "plan",
    name: "plan",
    title: "修复快照接管",
    metric: "3 项计划",
    time: "0.06 s",
    body: pane(
      "执行计划",
      checklist([
        { title: "检查历史分页与快照边界", status: "done" },
        {
          title: "按消息 ID 保留旧窗口",
          status: "running",
          detail: "依赖上一项",
        },
        {
          title: "复测切换会话和 390 px 窄屏",
          status: "pending",
          detail: "等接管逻辑完成",
        },
      ]),
    ),
    args: { action: "show" },
  },
  {
    id: "docs",
    name: "docs",
    title: "会话和消息加载",
    context: "architecture",
    metric: "1 个相关段落",
    time: "0.11 s",
    body: pane(
      "文档摘录",
      textResult(
        "处理历史分页时，快照应携带订阅起点。客户端用该游标续订，避免在快照和实时流之间丢事件。",
        "Architecture · Session loading",
      ),
    ),
    args: { topic: "architecture", query: "session loading" },
  },
  {
    id: "webfetch",
    name: "webfetch",
    title: "CSS overflow-anchor",
    context: "developer.mozilla.org",
    metric: "HTTP 200",
    time: "0.41 s",
    body: pane(
      "网页摘要",
      textResult(
        "滚动锚定可以在视口外发生布局变化时调整滚动位置，减少正在阅读的内容跳动。",
      ),
      {
        meta: "developer.mozilla.org · HTTP 200",
        actions:
          '<a class="copy" href="https://developer.mozilla.org/docs/Web/CSS/overflow-anchor" target="_blank" rel="noopener noreferrer">查看原文 ↗</a>',
      },
    ),
    args: { url: "https://developer.mozilla.org/docs/Web/CSS/overflow-anchor" },
  },
  {
    id: "goal",
    name: "goal",
    title: "打开旧会话时保持阅读位置",
    metric: "进行中",
    time: "0.05 s",
    body: pane(
      "当前目标",
      textResult(
        "验证近期快照替换旧窗口后，已显示的历史与阅读位置都能保留。",
        "验收：已有历史的会话在手机和桌面上各验证一次。",
      ),
    ),
    args: { action: "show" },
  },
  {
    id: "durable",
    name: "durable",
    title: "会话加载回归",
    metric: "2 / 3 步完成",
    time: "0.07 s",
    body: pane(
      "流程检查点",
      checklist([
        { title: "准备短快照样本", status: "done" },
        { title: "验证历史窗口交接", status: "done" },
        { title: "复测断线重连", status: "pending" },
      ]),
    ),
    args: { action: "status" },
  },
  {
    id: "mcp",
    name: "mcp__browser__get_viewport",
    title: "读取浏览器视口",
    metric: "JSON",
    time: "0.18 s",
    body: pane(
      "结构化输出",
      `<dl class="result-fields"><div><dt>宽度</dt><dd>390 px</dd></div><div><dt>高度</dt><dd>844 px</dd></div><div><dt>像素比</dt><dd>3×</dd></div></dl>` +
        disclosure(
          "查看 JSON",
          '<pre tabindex="0">{\n  "width": 390,\n  "height": 844,\n  "deviceScaleFactor": 3\n}</pre>',
        ),
      {
        actions: copyButton(
          '{\n  "width": 390,\n  "height": 844,\n  "deviceScaleFactor": 3\n}',
          "复制 JSON",
        ),
      },
    ),
    args: { target: "active-page" },
  },
];

const preview = new URLSearchParams(location.search);
const showFailure = preview.get("view") === "failure";
const showDelegation = preview.get("view") === "delegation";
const initiallyOpen = new Set(
  showDelegation ? ["delegate"] : showFailure ? ["bash"] : ["rg", "edit"],
);

function raw(args) {
  return disclosure(
    "原始参数",
    `<pre tabindex="0">${escape(JSON.stringify(args, null, 2))}</pre>`,
  );
}

function card(item) {
  const target = item.path ?? item.title;
  const targetStyle = item.path
    ? " tool-path-target"
    : item.mono
      ? ""
      : " prose-target";
  const status = item.status ?? "done";
  return `<div class="transcript-row"><details class="tool tool-card tool-${status}" id="tool-${item.id}" data-state="${status}"${initiallyOpen.has(item.id) ? " open" : ""}>
    <summary>
      <span class="tool-status">${glyph(toolIcons[item.name] ?? Wrench, 14)}</span>
      <span class="tool-summary-text">
        <span class="tool-action" data-name-mode="native" title="${escape(item.name)}">${escape(item.name)}</span>
        <code class="tool-target${targetStyle}" title="${escape(target)}"><bdi dir="ltr">${escape(target)}</bdi></code>
      </span>
      <span class="tool-summary-facts">
        <span class="tool-summary-meta metric">${item.richMetric ? item.metric : escape(item.metric)}</span>
        <time class="tool-elapsed duration" aria-label="耗时 ${escape(item.time)}">${escape(item.time)}</time>
        <span class="tool-row-state">${rowState(status)}</span>
      </span>
      ${disclosureChevron}
    </summary>
    <div class="tool-detail tool-body"><div class="tool-content">${item.body}</div>${raw(item.args)}</div>
  </details></div>`;
}

document.querySelector("#thread-tools").innerHTML = conversation
  .map(card)
  .join("");
document.querySelector("#library-tools").innerHTML = library.map(card).join("");

const announcement = document.querySelector("#status");
const commandCard = document.querySelector("#tool-bash");
const phaseButtons = [...document.querySelectorAll("[data-phase]")];
function setCommandPhase(phase, reveal = false) {
  const { label, time } = commandStates[phase];
  for (const button of phaseButtons) {
    button.setAttribute("aria-pressed", String(button.dataset.phase === phase));
  }
  commandCard.classList.replace(
    `tool-${commandCard.dataset.state}`,
    `tool-${phase}`,
  );
  commandCard.dataset.state = phase;
  commandCard.querySelector(".metric").textContent = label;
  commandCard.querySelector(".tool-row-state").innerHTML = rowState(phase);
  const duration = commandCard.querySelector(".duration");
  duration.textContent = time;
  duration.setAttribute("aria-label", `耗时 ${time}`);
  commandCard.querySelector(".tool-content").innerHTML = terminalOutput(phase);
  commandCard.open = true;
  if (reveal) {
    commandCard.scrollIntoView({ block: "nearest" });
    announcement.textContent = `示例命令${label}`;
  }
}
function initDelegationPreview() {
  const tool = document.querySelector("#tool-delegate");
  const metric = tool.querySelector(".metric");
  const duration = tool.querySelector(".duration");
  const rowStatus = tool.querySelector(".tool-row-state");
  const content = tool.querySelector(".tool-content");
  const controls = phaseButtons[0].parentElement;
  controls.setAttribute("aria-label", "委派任务进度预览");
  controls.title = "切换示例委派任务状态";
  controls.innerHTML = `
    <button type="button" data-delegate-state="pending" aria-pressed="false">等待</button>
    <button type="button" data-delegate-state="running" aria-pressed="true">播放进度</button>
    <button type="button" data-delegate-state="done" aria-pressed="false">完成</button>`;
  const buttons = [...controls.querySelectorAll("button")];
  let timer;

  function render(status, count = 0) {
    const updates = delegationUpdates.slice(0, count);
    const update = updates.at(-1);
    const time = status === "done" ? "8.40 s" : (update?.time ?? "0.00 s");
    tool.classList.replace(`tool-${tool.dataset.state}`, `tool-${status}`);
    tool.dataset.state = status;
    const percent = update?.percent;
    metric.hidden = status === "running";
    metric.textContent = status === "done" ? "报告已返回" : "等待启动";
    duration.textContent = time;
    duration.setAttribute("aria-label", `耗时 ${time}`);
    rowStatus.innerHTML =
      status === "running"
        ? `<span class="delegate-progress-ring" role="progressbar" aria-label="子任务估算进度" aria-valuenow="${percent}" title="估算进度 ${percent}%" style="--delegate-fill: ${percent}%"><span aria-hidden="true">${percent}%</span></span>`
        : rowState(status);
    content.innerHTML = delegationBody(status, updates);
    for (const button of buttons) {
      button.setAttribute(
        "aria-pressed",
        String(button.dataset.delegateState === status),
      );
    }
  }

  function play(count = 1) {
    if (count > delegationUpdates.length) {
      render("done", delegationUpdates.length);
      announcement.textContent = "示例委派任务已完成，报告已返回";
      return;
    }
    render("running", count);
    timer = setTimeout(() => play(count + 1), 1300);
  }

  for (const button of buttons) {
    button.addEventListener("click", () => {
      clearTimeout(timer);
      const status = button.dataset.delegateState;
      tool.open = true;
      if (status === "running") play();
      else render(status, status === "done" ? delegationUpdates.length : 0);
      tool.scrollIntoView({ block: "nearest" });
    });
  }
  render("running", 2);
}

if (showDelegation) initDelegationPreview();
else {
  if (showFailure) setCommandPhase("error");
  for (const button of phaseButtons) {
    button.addEventListener("click", () =>
      setCommandPhase(button.dataset.phase, true),
    );
  }
}

const themeButton = document.querySelector("#theme");
function setTheme(dark) {
  document.documentElement.dataset.theme = dark ? "dark" : "light";
  themeButton.setAttribute("aria-pressed", String(dark));
  themeButton.querySelector(".icon").dataset.icon = dark ? "sun" : "moon";
  document.querySelector("#theme-label").textContent = dark ? "浅色" : "深色";
}
const theme = preview.get("theme");
setTheme(
  theme === "dark" ||
    (theme !== "light" && matchMedia("(prefers-color-scheme: dark)").matches),
);
themeButton.addEventListener("click", () =>
  setTheme(document.documentElement.dataset.theme !== "dark"),
);

const navigation = [...document.querySelectorAll(".navigation a")];
function updateNavigation() {
  const current = location.hash === "#library" ? "#library" : "#conversation";
  for (const link of navigation) {
    const selected = link.hash === current;
    link.classList.toggle("active", selected);
    if (selected) link.setAttribute("aria-current", "location");
    else link.removeAttribute("aria-current");
  }
}
window.addEventListener("hashchange", updateNavigation);
updateNavigation();

document.addEventListener("click", async (event) => {
  const button = event.target.closest("button");
  if (!button) return;
  if (button.classList.contains("wrap-button")) {
    const wrap = button.getAttribute("aria-pressed") !== "true";
    button.setAttribute("aria-pressed", String(wrap));
    button
      .closest(".pane")
      .querySelector(".code-scroll")
      .classList.toggle("wrap-lines", wrap);
    return;
  }
  if (button.dataset.openTool) {
    const tool = document.getElementById(`tool-${button.dataset.openTool}`);
    tool.open = true;
    tool.querySelector("summary").focus({ preventScroll: true });
    tool.scrollIntoView({ block: "nearest" });
    return;
  }
  if (button.dataset.copy === undefined) return;
  const caption = button.getAttribute("aria-label");
  let copied = false;
  try {
    await navigator.clipboard.writeText(button.dataset.copy);
    copied = true;
  } catch {
    const editor = document.createElement("textarea");
    editor.className = "sr-only";
    editor.value = button.dataset.copy;
    document.body.append(editor);
    editor.select();
    try {
      copied = document.execCommand("copy");
    } catch {
      copied = false;
    } finally {
      editor.remove();
      button.focus();
    }
  }
  button.textContent = copied ? "已复制" : "复制失败";
  announcement.textContent = button.textContent;
  setTimeout(() => {
    button.textContent = caption;
  }, 1600);
});
