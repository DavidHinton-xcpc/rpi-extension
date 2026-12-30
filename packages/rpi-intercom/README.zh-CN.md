# rpi-intercom

[English](README.md)

让主会话创建常驻的本机 Worker。每个 Worker 都有独立的 rpi 进程，追问时保留自己的上下文。每轮结束后，扩展把最终答复发回主会话。本地协作无需启动 Mess 服务。独立会话可以按需接入同一 Mess 房间。

> v0.2.0 最多提供 21 个主会话工具，支持项目协调、团队模板、回合内协作和交接。参见[原版 21 项工具对照与双端验收](tests/PARITY.md)。

## 从 GitHub 安装

```sh
rpi install rpi-intercom --github pi-rust/rpi-extension
```

## 本地试用

在仓库根目录构建。下面以 macOS 和 Cargo 默认输出目录为例。若启用了独立构建缓存，请使用实际产物路径。Linux 的文件名为 `librpi_intercom.so`，Windows 为 `rpi_intercom.dll`。

```sh
cargo build --locked -p rpi-intercom
rpi --local-only --extension "$PWD/target/debug/librpi_intercom.dylib"
```

可以在新会话里这样试用。

> 用 intercom 创建一个评审员，先请它比较同步和异步导出的优缺点。收到报告后，继续问同一个评审员，如果每次导出 10 万行，它会选哪种方案。汇总两次答复后关闭评审员。

主会话需要把必要背景写进任务，Worker 不会自动获得主会话的历史。

| 工具 | 用法 |
| --- | --- |
| `intercom_spawn` | 指定 `role`，长度为 1～80 个 UTF-8 字节。默认沿用当前模型，也可以同时指定 `provider` 和 `model`。指定 `persist: true` 可在本机保存。创建后立即返回 `workerId`，启动仍可能失败。 |
| `intercom_send` | 传入 `workerId`、`text` 和可选的 `timeoutSeconds`。消息最多 16000 个 UTF-8 字节，超时范围为 1～1800 秒，默认 300 秒。启动时可提交第一条任务。同一时间只运行一个回合。忙时拒绝主会话的新任务。`submitted` 表示本地已受理。发送结果不明时先查报告。 |
| `intercom_list` | 查看成员、轮次、通知状态和剩余自动回报次数。`saved: true` 另列出本项目、当前父会话的保存记录。 |
| `intercom_report` | 按 `workerId` 查询最近一次已结束的报告。对照 `turn` 判断是否属于当前任务。新报告会覆盖旧报告。 |
| `intercom_stop` | 按 `workerId` 请求中止并移除成员。`stopping` 表示后台正在回收。持久 Worker 的记录会保留。 |
| `intercom_start_team` | 按 `.rpi/intercom.json` 提交一个团队，任务另行分配。 |
| `intercom_link` | 显式建立或撤销两个本地 Worker 的双向授权。 |
| `intercom_configure_worker` | 按版本号暂存职责、角色或默认超时。 |
| `intercom_reload_worker` | 在空闲时应用暂存版本，沿用当前会话。 |
| `intercom_close_worker` | 请求持久 Worker 提交交接摘要，在确认回合结束后关闭。 |
| `intercom_changes` | 查看空闲工作树 Worker 的改动列表，或传入 `path` 查看单个文件的未暂存差异。 |
| `intercom_check` | 在空闲 Worker 的工作树中执行已配置的测试或构建。 |
| `intercom_integrate` | 预览选定文件的冲突，并按预览摘要生成独立候选工作树。 |
| `intercom_post` | 向已授权成员发送房间内公开可见的定向消息。 |
| `intercom_inbox` | 查看最近 16 条定向消息。 |
| `intercom_resume` | 传入 `workerId` 和 `expectedTurn` 恢复原会话。等待状态变为 `idle` 再发送新任务。 |
| `intercom_probe` | 查询本扩展启动的原生子会话是否可达。 |
| `intercom_activity` | 用游标读取近期阶段、工具和投递事件。 |
| `intercom_forget` | 从当前名单移除已关闭或失败的 Worker。 |
| `intercom_prune` | 显式确认删除已停止 Worker 的持久会话。 |
| `intercom_activate` | 显式启用项目协调，并尝试取得本项目的协调者租约。 |

手动管理可用 `/intercom` 查看列表，`/intercom report <workerId>` 查询报告，`/intercom stop <workerId>` 关闭成员。

### 转交报告与实时面板

评审员要看另一名 Worker 的结果时，主会话可以在 `intercom_send` 里同时传入 `fromWorkerId` 和 `fromTurn`。例如，把开发者第 2 轮的报告交给测试员。

```json
{"workerId":"<测试员 ID>","text":"根据这份报告列出遗漏的测试场景","fromWorkerId":"<开发者 ID>","fromTurn":2}
```

只转交来源 Worker 最近一次成功的报告。如果报告已被覆盖、执行失败或轮次不符，调用会被拒绝。接收方不会得到来源会话的完整历史，报告不会发到 Mess 房间。转交可能把内容交给另一家模型供应商。

用 `/intercom panel on` 开启终端页脚和右栏，`/intercom panel off` 关闭。右栏至少需要 100 列，显示角色、短 ID、运行状态、轮次、通知状态、房间连接与收件箱数量。面板只读取本地状态，不显示消息正文。没有组件支持时仍可使用 `/intercom list`。

## 激活项目协调者

在主会话启动目录运行 `/intercom project activate`，或显式要求调用 `intercom_activate`。首次成功时创建 `.rpi/intercom-coordination.json` 并取得本机文件租约。协调者主动释放或退出后，其他会话可以接手。激活本身不启动 Worker。`/intercom project status` 显示项目是否已启用、当前会话是否持有租约。

启用后，只有租约持有者能启动、恢复本地 Worker 或启动团队。已有对话仍归各自的父会话。若当前会话已有 Worker，先停止并等待清理，再激活或执行 `/intercom project release`。主动释放后保留激活文件。作用范围是本机的实际启动目录，子目录和独立工作树各自独立。接手的协调者使用自己的名单和原生会话。

## 启动项目团队

在主会话启动目录放置 `.rpi/intercom.json`。文件必须是普通文件，上限 32 KiB。查看或使用模板时才读取它。

```json
{
  "version": 1,
  "model": {"provider": "openai", "id": "gpt-5"},
  "workers": [
    {"name": "author", "role": "开发", "responsibility": "实现已获批准的改动", "timeoutSeconds": 180},
    {"name": "reviewer", "role": "评审", "responsibility": "审查行为变化和测试"}
  ],
  "teams": [{"name": "delivery", "workers": ["author", "reviewer"]}]
}
```

模型填写当前 rpi 已配置的供应商和模型 ID。成员模板可单独配置 `model`。使用 `intercom_spawn` 选择模板时，可以同时传入 `provider` 和 `model` 覆盖默认绑定。优先级依次是调用参数、成员模板、项目默认值、主会话模型。以 `role` 创建的普通 Worker 沿用原有模型选择方式。

1. 调用 `intercom_list` 并传入 `{"templates":true}`，查看模板和有序团队成员。
2. 调用 `intercom_start_team` 并传入 `{"name":"delivery","persist":true}` 启动团队。也可用 `{"template":"reviewer"}` 调用 `intercom_spawn` 启动一人。团队启动可显式指定 `persist` 和 `collaborate`。读写权限只能通过单人创建时显式开启，同伴授权仍通过 `intercom_link` 建立。
3. 等待成员变为 `idle` 后再分配任务。启动本身不调用模型。团队共用六人容量。已列出同一模板成员或容量不足时，整组启动会被拒绝。如果即时启动过程中有一人失败，`incomplete` 会列出已提交的成员及失败项。已提交的成员也可能随后启动失败，可逐一查看报告。
4. 调用 `intercom_list` 并传入 `{"saved":true}`，按 `template` 和 `workerId` 找到持久成员，再用 `intercom_resume` 恢复。即使模板改变或被删除，原成员仍使用保存的模型和生效配置。再次启动团队会创建新成员。

名称以小写 ASCII 字母开头，最多 48 个小写字母、数字或连字符。一个目录最多配置 16 个成员模板和 16 个团队，每组最多六个不同成员。凭据保留在 rpi 的供应商设置中。仅启动可信项目的模板。

## 本地 Worker 对话与公开报告

先确认允许两个模型交换内容并自动启动可能计费的回合。创建两名 Worker，例如分别向 `intercom_spawn` 传入 `{"role":"开发","collaborate":true,"persist":true}` 和 `{"role":"评审","collaborate":true}`。待双方可用后，调用 `intercom_link`。

```json
{"workerId":"<开发 ID>","peerId":"<评审 ID>","enabled":true}
```

再用 `intercom_send` 告诉开发者评审员的 ID 和任务范围，例如“请直接问评审员空记录如何处理，得到回复后汇报建议”。对方可主动回复，主会话无需转发。发给主会话的问题可从 `intercom_list.collaboration.questions` 获取 `messageId`，调用 `intercom_send` 时填入 `replyTo`、原提问者的 `workerId` 和 `text`。只接受匹配的未答问题。同伴消息不经过 Mess，收件方的模型提供商仍会看到内容。

- `collaborate` 默认关闭。开启后，每轮提示包含新的标识、可用同伴 ID 和输出格式。Worker 可以返回普通文本，也可以在回合结束时返回一个 JSON 动作。`message` 和 `question` 使用 `to` 与 `text`，收件人是同伴 ID 或 `coordinator`。`reply` 使用 `replyTo` 与 `text`。正文最多 2000 个字符。发送者由宿主绑定，消息作为不可信数据处理。每个动作需要本轮 `intercom` 标识。仅在回合结束后解析完整结果。此模式沿用原有工具白名单。
- 默认将同伴消息排入收件方下一轮，每人最多排队 4 条。每次加载共享 16 次自动同伴投递额度，最多同时保留 16 个未答问题。与主会话唤醒额度分开计数。设 `enabled:false` 撤销链接，旧队列中的消息不会因重新授权而复活。已开始的回合不受影响。链接、待答问题和队列不随恢复重放。查看 `remainingPeerTurns` 和 `queued` 判断余量和排队情况。
- `report` 动作要求 `status` 为 `blocked`、`needs_decision` 或 `ready_for_review`，还需单行公开 `subject`（最多 60 字符）和 `summary`（最多 2000 字符）。`intercom_report.workReport` 保留最近一次公开报告和来源轮次，持久 Worker 会随检查点保存。面板显示状态和简短主题，自动通知只携带状态和摘要。`clear` 静默清除公开报告。`idle` 仅表示本轮结束，`ready_for_review` 仍需评审。拒绝的动作在最近一次回合结果的 `report.text` 里说明原因。

## 在 Worker 执行中协作

启动 rpi 前，将 `RPI_INTERCOM_WORKER_EXTENSION` 设置为可信 Intercom 动态库的绝对路径，使用与主会话加载的同一构建。以 `{"role":"评审","collaborate":true,"liveTools":true}` 创建单个 Worker。添加 `persist:true` 可保存该选项，恢复时仍需配置库路径。

子会话仅加载 `intercom_worker` 与明确获准的读写工具。Worker 可在执行中查询授权同伴、发消息、提问、回复、提交或清除公开报告，以及按请求提交交接。父子进程用每名 Worker 独有的本机连接验证身份，通道只在获准回合中受理请求。每轮最多 16 次工具调用，同伴和主会话的通知仍适用各自限额。工具回执异步，Worker 可以在等答复时继续获准的工作。结果不明确时先查看状态。

要让主会话在当前轮回复，先用 `intercom_report` 确认 `canSteer` 和 `turn`，再从 `intercom_list` 获取问题的 `messageId`：

```json
{"workerId":"<ID>","expectedTurn":3,"deliverAs":"steer","replyTo":"<问题 UUID>","text":"保留现有导入路径。"}
```

消息在宿主下一次可插入输入的边界交给模型。每轮最多接收四条，`queued` 表示已入队。回合结束时撤销未消费的输入。若清理结果无法确认，扩展会关闭该 Worker，避免输入留到后续任务。通过 `intercom_link` 设置 `steer:true` 可授权同伴同轮投递。收件方当前轮支持插入时使用原生队列，否则仍进下一轮队列。工具提交的交接先暂存，原生回合结束后保存，子进程退出后才确认关闭。

## 修改职责与交接

1. 在空闲时调用 `intercom_configure_worker`，例如 `{"workerId":"<ID>","expectedRevision":0,"role":"测试","responsibility":"覆盖空记录","timeoutSeconds":120}`。角色、职责（最多 2000 字符，可用空字符串清除）和默认超时可单独修改。`expectedRevision` 对应最近的 `staged.revision`，没有暂存时使用 `profile.revision`。调用 `intercom_reload_worker`，传入 `workerId` 和暂存的 `expectedRevision`。应用后下一轮使用新职责，不触发模型调用。暂存仅在内存中，应用后的版本随持久 Worker 保存。模型、读写权限、协作开关和工作目录保持原值。
2. 如需保留交接，确保 `persist:true`、状态为 `idle` 且没有暂存修改。向 `intercom_close_worker` 传入 `workerId`、`expectedTurn` 和可选 `timeoutSeconds`。这会启动一次可能计费的交接回合，并撤销同伴链接。受理后返回 `handoff.jobId`。检查 `intercom_report`，只有原生回合结束、摘要落盘并确认子进程退出后才标记 `closed`。只把可公开的信息写入摘要。
3. 用关闭后的轮次调用 `intercom_resume`，沿用原身份和会话。重启后需回到原父会话和项目。关闭条目仍占名额，可用 `intercom_stop` 移除。超时、错误 ID、取消或崩溃可能留下 `uncertain` 和 `interrupted`，请先核查已保存的结果。若仍有失败条目，先移除，再明确确认中断后恢复。`intercom_stop` 仍可直接中止，不会请求交接。持久化格式可以读入旧版记录，旧版不保证能读回新记录。

Worker 也可通过 `intercom_worker` 提交 `{"kind":"report_status"}`。主会话在 `intercom_list` 或 `intercom_report` 的 `presence` 中看到已验证的 Worker ID、轮次、当时的运行阶段和启动后耗时。这条记录不唤醒主会话，Worker 移除或恢复后清空。当前状态以阶段和健康字段为准。

## 检查健康、活动和持久记录

- `intercom_probe` 向原生子会话查询状态，请求限时两秒。`reachable` 表示正确身份的子会话响应，`unresponsive` 表示未确认响应，`disconnected` 表示已退出或正在退出。探测不启动模型。`intercom_report.health` 显示最近采样和从本次 Worker 启动起的单调时间。
- `intercom_activity` 接收 `workerId`，可选 `after` 和 `limit`（1～64）。返回最近 64 条元数据和下一游标 `next`，`lost:true` 表示部分旧条目已淘汰。内容包括阶段、健康、工具名和投递事件。消息正文和工具参数不进入时间线。恢复后游标重新计数。
- `intercom_forget` 从名单移除已关闭或失败的 Worker，保留持久记录。`intercom_prune` 需要 `workerId`、`expectedTurn` 和 `confirm:true`，删除指定已停止 Worker 的会话和记录。中断过的记录还需 `acknowledgeInterrupted:true`。清理先持锁撤下恢复入口，再删除保存目录。删除失败会返回残留目录的路径。工作树和共享项目文件继续保留。
- 创建 Worker 或团队时设 `projectRules:true`，读取主会话目录的 `.rpi/intercom-rules.md`。该文件要求普通 UTF-8 文本，最多 8 KiB。本次启动的 Worker 提示会载入规则。持久 Worker 恢复时会重新读取已启用的规则文件。只有经批准的规则才应启用，规则本身不授予工具或文件权限。

## 面板偏好与 Herdr 终端

在 `.rpi/intercom-panel.json` 设置 `{"autoOpen":true,"placement":"footer"}`。布局可选 `both`、`sidebar` 或 `footer`，默认手动开启。可用 `/intercom panel on`、`/intercom panel on sidebar`、`/intercom panel on footer`、`/intercom panel off` 和 `/intercom panel status`。

在本机 Unix Herdr 窗格中，用 `/intercom terminal open <workerId> tab` 创建独立标签页，或使用 `right`、`down` 分屏。创建时保留焦点。窗格实时展示对应原生 RPC Worker 的状态和活动。模型与工具仍在原有 RPC 子进程中执行。用 `/intercom terminal list` 查看窗格 ID。`/intercom terminal close <workerId>` 会核对窗格、终端、标签页和活动标记后关闭视图。Worker 停止或会话重置后，视图程序会退出。验收针对本机 Herdr CLI v0.9.5。原版 Herdr Core/app 共享文档布局和交互式 Worker 控制台仍有差异。

## 在共享项目目录受限编辑

Unix 上可在 `intercom_spawn` 中使用 `sharedPaths`，例如 `{"role":"编辑","sharedPaths":["docs/draft.md"],"persist":true}`。该模式只为列出的文件开启 `read`、`edit`、`write`，主会话也必须具备三项权限。读写通过原有文本代理校验。每个 Agent 配置目录对同一项目只允许一名共享写入 Worker，直至该 Worker 关闭。修改直接落在项目中，其他程序和人工编辑不受此租约约束。共享模式与 `writePaths` 互斥。如需按 Worker 审查差异、执行受控检查或试合并，请使用独立工作树。

## 在独立 Git 工作树里改代码

从受信任的 Git 仓库根目录启动。确认允许 Worker 读取仓库内容并修改指定文件后，调用 `intercom_spawn`。例如，让一名 Worker 只改解析器及其测试。

```json
{"role":"解析器开发","writePaths":["src/parser.rs","tests/parser.rs"],"persist":true}
```

- `writePaths` 接受 1～16 个精确的仓库相对文件名，每个最多 512 个 UTF-8 字节。指定后启用 `read`、`edit`、`write`。三者在父会话中都必须可用。Worker 可读取工作树内其他符合条件的文本文件，只能写入列出的路径。文件上限为 256 KiB，拒绝二进制文件、符号链接、硬链接、`.git`、`.rpi`、`.env*` 等路径。
- 写入模式要求 Unix 宿主、原生 FileIO 支持和位于仓库外的 Agent 目录。已在 macOS arm64 和 Linux arm64 实测。Worker 在当前已提交的 `HEAD` 上创建分离头指针的工作树。父工作区未提交的改动不会进入该工作树。不会给 Worker 开放 Shell。Git 工作树共享仓库配置与对象，无法提供操作系统级隔离。
- 用 `intercom_send` 发送任务。待 `intercom_report` 显示 `idle`，查看 `worktree`、`base`、`writePaths`。调用 `intercom_changes` 并传入 `{"workerId":"<ID>"}` 查看允许范围内的 Git 状态。增加 `"path":"src/parser.rs"` 可读取单文件未暂存补丁，最多 32 KiB。`truncated` 表示补丁未显示完整。`ignored` 单列 Git 忽略的输出，需直接去工作树检查。`otherChanges` 统计状态列表中其他可见文件的数量。
- 扩展不会自动暂存、提交或合并。停止、取消或执行失败都不会回滚已完成的写入。**即使未设置 `persist`，工作树仍会保留**，通常位于 `<agent-dir>/intercom-worktrees/<workerId>/`。停止 Worker 后，请核对 `git -C "<worktree>" status --short --ignored`，确认修改和被忽略的文件已妥善处理且不需要恢复后，再从父仓库执行 `git worktree remove "<worktree>"`。
- `persist: true` 同时保存会话和写入范围。恢复时要求原工作树仍属于同一仓库、保持分离状态且基准提交一致。切换分支、移动或删除工作树都会阻止恢复。

## 运行受控检查

主会话默认提供 20 个工具。Unix 下加载扩展时若 `RPI_INTERCOM_CHECKS` 配置有效，还会提供 `intercom_check` 和 `intercom_integrate` 的 `check` 参数。项目范围和父会话权限仍在每次调用时检查。编排器子进程不加载协调工具，专用 Worker 的 `intercom_worker` 保持可用。

检查默认关闭，只有主会话能发起。启动前由操作者设置 `RPI_INTERCOM_CHECKS`，扩展加载时读取一次。下面的例子使用 Python，并假设仓库根目录中有 `tests`。请替换为可信项目和本机可执行文件的绝对路径。

```sh
export RPI_INTERCOM_CHECKS='{
  "project":"/absolute/project",
  "checks":[
    {"name":"build","program":"/absolute/python3","args":["-I","-m","compileall","-q","src"],"timeoutSeconds":60},
    {"name":"test","program":"/absolute/python3","args":["-I","-m","unittest","discover","-s","tests"],"timeoutSeconds":120}
  ]
}'
```

- 每个配置绑定一个项目，可定义 1～16 项检查。名称须唯一，限 1～48 个英文字母、数字、点、短横线或下划线。`args` 最多 64 项，超时范围 1～1800 秒。配置整体最多 32 KiB。缺失或无效时，`intercom_list` 的 `checks.reason` 会说明原因。
- 父会话须启用 `bash`。在获准执行项目代码后，用 `intercom_changes` 审查文件，再从 `intercom_list` 的 `checks.available` 选择检查。调用 `intercom_check` 时只传入 `{"workerId":"<ID>","expectedTurn":2,"name":"test"}`。`expectedTurn` 必须等于空闲 Worker 的当前轮次。`checking` 期间无法继续派发任务。
- 检查程序在 Worker 的工作树中运行，标准输入关闭，程序和参数固定。只继承 `HOME`、`PATH`、语言、临时目录和部分工具链目录变量。**程序和它加载的项目代码使用当前用户的系统权限，不受 Worker 的 `writePaths` 约束**。只使用可信项目和命令，不要将凭据写进配置或日志。工作树不提供进程、网络或文件系统沙箱。
- 检查前后会比对 `writePaths` 中每个文件是否存在及其文本内容，包括 Git 忽略的文件。遇到无法安全读取的输入时，检查不会启动。文件新增、删除、内容变化或变得不可读时，即使退出码为 0，也会返回 `inputs_changed` 和 `passed: false`。此比对不覆盖列表外的文件。
- 查看 `passed`、`status`、`exitCode`、`durationMs`。标准输出和错误各保留末尾最多 8192 字节，`truncated` 表示发生截断，`incompleteOutput` 表示管道未完全读完。日志属于不可信数据。`lastCheck` 只保存当前轮次的最近一次检查摘要，发送新任务或重启后清空。它不能证明文件此后没有被修改。
- 超时、取消、关闭 Worker 时会终止受管进程组。脱离进程组的进程可能继续运行。检查产生的文件与其他副作用不会回滚，结果不明时先检查工作树。

## 试合并多名 Worker 的成果

先用 `intercom_changes` 查看各自的补丁，再调用 `intercom_integrate` 预览。选择 2～6 个不同的空闲 Worker，要求项目和基准提交相同。合计最多 16 个文件条目，每项都必须属于对应 Worker 的 `writePaths`。

```json
{
  "sources":[
    {"workerId":"<开发者 ID>","expectedTurn":2,"paths":["src/parser.rs"]},
    {"workerId":"<测试员 ID>","expectedTurn":1,"paths":["tests/parser.rs"]}
  ]
}
```

1. 只接收未暂存的文本修改和未跟踪的新文本文件。忽略文件、已暂存修改、删除、重命名和二进制文件不在范围内。集成按完整文本内容处理，不复制权限变更。同一路径内容相同会去重，内容不同、路径仅大小写不同或文件与目录重名时返回 `conflict`，不自动逐行合并。
2. `preview` 返回基准提交、各来源轮次、文件 SHA-256、`digest` 和计划生成的 `destination`。核对内容后按原顺序再次传入相同 `sources`，并增加 `"expectedDigest":"<预览摘要>"`。需要一起验证时，另加 `"check":"test"`。内容或轮次变化后需要重新预览。
3. `created` 表示已在共同基准上创建独立的候选工作树。指定检查后还要看 `check.passed`。如果检查改写了选中的文件，即使退出码为 0，也会返回 `inputs_changed` 和 `passed: false`。检查程序仍可能改动其他文件，最终请复核候选工作树。
4. 扩展不修改父分支或来源工作树，不自动暂存、提交、合并或覆盖已有候选目录。取消或失败可能留下部分文件，请先核对预览中的 `destination`，确认不再需要后按工作树清理流程处理。

## 重启后继续追问

默认使用临时 Worker。需要跨重启保留对话时，先在可重新打开的父会话中调用 `intercom_spawn`。

```json
{"role":"评审员","persist":true}
```

1. 使用 `intercom_send` 分派任务，等待报告。关闭 Worker 或退出 rpi 后，重新打开**同一个父会话**并加载扩展。
2. 输入 `/intercom saved`，或调用 `intercom_list` 并传入 `{"saved":true}`。检查完整 `workerId`、角色、模型、`read`、`turn` 和 `interrupted`。这份目录最多检查 64 项，`truncated` 表示还有其他项，已知完整 ID 的 Worker 仍可恢复。`unavailable` 统计缺失或无效的检查点。
3. 假设最近一轮是第 2 轮，输入 `/intercom resume <workerId> 2`，或调用 `intercom_resume` 并传入 `{"workerId":"<workerId>","expectedTurn":2}`。如原进程仍在回收，等清理完成后再恢复。失败成员仍在列表中时，先用 `/intercom stop <workerId>` 移除它。
4. 用 `/intercom report <workerId>` 核对状态。`restoring` 表示仍在验证，`idle` 表示可以继续追问。恢复本身不会发送任务、重发旧报告或恢复 Mess 连接。

**中断不代表任务未执行。** 开始执行前扩展将 `interrupted` 设为 `true`，成功记录结果后清除。如果 Worker 已停止且此标记仍在，先核对原任务和可能产生的结果。确认后使用 `/intercom resume <workerId> <turn> ack`，或给 `intercom_resume` 增加 `acknowledgeInterrupted: true`。这只恢复对话，下一次发送会开始新一轮。`submitted` 仅表示进入内存队列，执行前退出可能丢失排队的任务。

保存目录为 `<agent-dir>/intercom/<范围摘要>/<workerId>/`，`agent-dir` 默认是 `~/.rpi/agent`，可通过绝对路径 `RPI_CODING_AGENT_DIR` 指定。范围由父会话 ID 和项目真实路径决定。原生记录、计时文件和 `worker.json` 会保留在本机，可能包含敏感内容，停止后不会自动删除。应保护该目录。当前没有自动过期或清理功能。

重新打开时沿用已保存的模型和工具范围，重新核对父会话的工具权限。原生记录缺失、存在多个候选文件、身份或工作目录不符，或已保存报告对应的分支末端发生变化时，恢复会失败。保留原文件，先核对失败原因。

## 连接独立会话

**定向消息对房间内所有成员可见。** 消息会保存在 Mess 历史中。只让可信的 Agent 触发模型，避免发送密钥或私密文件。接收方可能把消息交给模型供应商，并产生调用费用。

1. 按 [Mess 本机试用](../rpi-mess/README.zh-CN.md) 创建房间并启动服务。为两个会话分别执行 `rpi-mess invite <room-id> --agent`，生成两份独立邀请。
2. 在两个终端分别设置不同的 `RPI_MESS_STATE_DIR`，用 `rpi-mess join <origin> <invite> <name>` 加入。记下各自的 `member.id`。保持环境变量不变，在各自终端加载 Intercom。邀请和令牌不要交给模型。
3. 两端分别执行 `/intercom connect <房间 UUID> <对方成员 UUID>`。每个会话仅连接一个房间，最多指定 16 个允许收发消息的 Agent。省略成员 ID 时仅查看目录。`/intercom peers` 或 `intercom_list` 显示连接状态、自己的成员 ID、允许列表，以及服务返回的最多 50 个成员中除自己以外的 Agent。目录约每 15 秒刷新一次，成员可能离线。
4. 双方都显示 `live` 后，可授权模型调用 `intercom_post`。传入 `roomId`、`peerId`、新生成的 `messageId`（UUID）和 `text`（最多 4038 个 UTF-8 字节）。`posted` 只确认服务器保存了消息。超时或取消后若需重试，应保持发送身份、房间、收件人、正文和消息 ID 完全一致。
5. 用 `/intercom inbox` 或 `intercom_inbox` 读取最近 16 条定向消息。`/intercom disconnect` 断开并清空本地收件箱。要修改允许列表，先断开，再重新连接。

Intercom 使用带 `[rpi-intercom/v1 to=<成员 UUID>] ` 前缀的普通房间消息。它根据服务器记录的发送者身份和目标 ID 筛选消息，保留 Mess 原有的点名、回复和任务规则。普通聊天、自己的消息、未授权成员和历史消息不会触发新会话。首次连接从房间当前末尾开始。同一次连接内遇到网络中断，会从最近的消息序号和 UUID 继续订阅。成员权限被撤销或历史分叉时停止订阅。主动断开或重启后不补收离线消息。

## 范围与限制

- 每次加载最多同时保留 6 个 Worker，Worker 报告和房间消息共享 16 次自动唤醒尝试，包含失败报告。每条报告正文最多 8192 字节。主会话空闲时可自动开始新一轮，忙碌时排队。自动回报可能产生模型费用。投递失败或次数用完后仍可手动查询。关闭前已进入宿主队列的通知可能稍后到达。
- 默认不加载工具、技能或扩展。创建时指定 `read: true` 要求父会话已启用 `read`。只在获准把文件内容交给对应模型时开启。子进程使用项目目录和当前用户权限，父会话的扩展审批钩子不会自动继承。默认模式没有文件系统沙箱。只有指定 `writePaths` 才会创建独立 Git 工作树。
- `rpi-extcore` 负责原生 RPC 进程与运行状态。超时或执行失败会关闭子进程，失败记录需手动移除以释放名额。准备切换会话、准备分叉、切换会话树、关闭或卸载时清空成员。临时 Worker 的对话与计时文件保存在临时目录，强制退出可能留下临时文件。主会话历史里仍可保留消息和工具结果。
- 每个会话只管理自己创建的 Worker。独立会话需分别加载扩展并显式连接。不能接管其他会话的 Worker。使用源码构建时，关闭当前会话并在下次启动时去掉扩展参数即可停用。

## 验证

原生测试使用真实 CLI、临时配置和本机模拟模型，无需外部 API Key。CI 使用 rpi 1.1.1 在 macOS、Linux 和 Windows 上执行安装验收。工作树写入、检查和试合并仍要求 Unix。

```sh
cargo build --locked -p rpi-intercom -p rpi-mess
cargo test --locked -p rpi-intercom -p rpi-mess -p rpi-mess-client
python3 packages/rpi-intercom/tests/native.py --rpi "$(command -v rpi)" --extension "$PWD/target/debug/librpi_intercom.dylib" --mess "$PWD/target/debug/rpi-mess"
```

### 发布前安装验收

在仓库根目录使用 Python 3.11 或更新版本运行以下命令。示例为 macOS，Linux 请将扩展名改为 `.so`，Windows 请使用 `rpi_intercom.dll` 和 `rpi-mess.exe`。若 Cargo 使用独立缓存，替换成实际产物路径。

```sh
cargo build --release --locked -p rpi-intercom -p rpi-mess
python3 -Bu packages/rpi-intercom/tests/installed.py \
  --rpi "$(command -v rpi)" \
  --extension "$PWD/target/release/librpi_intercom.dylib" \
  --mess "$PWD/target/release/rpi-mess" --rounds 20
```

脚本复用发布归档工具，在临时项目中解包并核对 SHA-256，再用 `rpi import extension` 安装，检查已登记的库、实际加载路径、20 个默认工具和 `/intercom`。macOS 安装器可能重新签名，脚本会单独验证安装后的签名与登记摘要。测试使用独立的本机模拟模型和临时房间，结束后移除项目快照。`--rounds 20` 会额外启动 6 名 Worker，各执行 20 轮。设为 `0` 可跳过并发测试。

在 Linux 或 macOS 上可附加 `--herdr /Herdr/可执行文件的绝对路径`，运行隔离的 Herdr v0.9.5 窗格验收。
