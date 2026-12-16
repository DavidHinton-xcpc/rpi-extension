# Pi Intercom behavioral comparison / Pi Intercom 行为对照

The reference is [Pi Intercom 0.15.2](https://github.com/mbundgaard/pi-intercom/blob/d918e95053e49fefb0e928cacd7dd07849db28f5/src/index.ts). The native implementation has [21 parent tools](../src/plugin.rs). Both adapters consume [the same inputs and 14 expected observations](matrix.json). Matching the observations verifies the specified outcomes only. It does not establish wire, API or terminal compatibility.

原版固定为 `d918e95053e49fefb0e928cacd7dd07849db28f5`。两端使用同一份输入和 14 项预期观察值。下表按原版 21 个工具逐项记录。工具名均省略 `intercom_`。双端表示共享断言覆盖部分行为，单端表示只有原生回归，未覆盖表示没有共同验收。

| Reference / 原版 | Native / 原生入口 | Evidence / 验收范围 | Difference / 差异 |
| --- | --- | --- | --- |
| `activate` | `activate`, `/intercom project` | 单端 / native | 原生使用本机租约选出协调者，名单仍由父会话持有 / Local lease elects a coordinator, rosters remain session-owned |
| `configure_models` | `.rpi/intercom.json` templates | 单端 / native | 模板有项目和成员默认值，通过文件配置，无协调者模型切换 / File-based defaults for template workers |
| `create_worker` | `spawn` | 单端 / native | 原生直接启动 RPC 子进程 / No anonymous launcher registration |
| `configure_worker` | `configure_worker` | 双端 / stagedBeforeReload | 暂存版本保存在内存 / Staged profile is in memory, no port or branch edits |
| `reload_worker` | `reload_worker` | 双端 / passiveReload, busyReloadRejected | 忙时原版会清除已加载职责，原生保留旧版 / Native retains the active profile on refusal |
| `send` | `send`, `link`, `intercom_worker` | 双端 / unconfiguredPeerRejected, busyRecipientGotQuestion, answerReturned, coordinatorGotQuestion | 原版按名字投递。原生按 ID 关联回复，同伴同轮需链接授权，其他走下一轮 / Linked peers may explicitly enable live steering |
| `worker_status` | `list`, `report`, `probe`, `activity` | 单端 / native | 单 Worker RPC 探测及游标活动 / Per-worker RPC health and paged activity |
| `list` | `list` | 单端 / native | 按父会话和项目隔离 / Scoped live roster and optional saved entries |
| `request_status` | `probe` | 单端 / native | 向实际子会话查询 / Probes the owned native child |
| `report_work` | `intercom_worker` or settled `report` / `clear` | 双端 / reportedStatuses, subjectInNotification, clearNotified | 原生可在回合内通过工具提交，清除后为 null / Original stores a clear tombstone |
| `report_status` | `intercom_worker` with `kind: report_status` | 单端 / native | 已授权 Worker 在当前回合静默上报，由父会话保留最新观测 / Active authorized Workers publish a silent observation to their parent |
| `stop_worker` | `stop` | 单端 / native | 原版禁用，原生可取消 / Native cancellation is active |
| `close_worker` | `close_worker` | 双端 / prematureClose, duplicateClosedTwice | 原版重复请求复用任务，原生拒绝重复且验证 RPC 退出 / Native refuses duplicates and confirms child shutdown |
| `report_handoff` | worker tool or settled handoff | 双端 / handoffRetained | 原生核对任务 ID 和回合结束 / Native validates job ID and settlement, no pane proof |
| `resume_worker` | `resume` | 双端 / sameWorkerResumed | 原版用模拟启动器，原生校验真实记录和权限 / Native reopens the actual transcript after parent restart |
| `remove_worker` | `forget`, `prune` | 单端 / native | 名单移除与显式清理分开 / Separate roster removal and saved data cleanup |
| `open_monitor` | `/intercom panel on`, `terminal open` | 单端 / native | 侧栏或本机 Herdr 活动视图 / Sidebar or local Herdr Worker activity view |
| `close_monitor` | `/intercom panel off`, `terminal close` | 单端 / native | 只关闭已验证活动视图 / Closes only the verified owned view |
| `configure_monitor` | `.rpi/intercom-panel.json` | 单端 / native | 从项目文件选择侧栏、页脚与自动开启 / Project sidebar, footer and auto-open preferences |
| `configure_workspace` | `spawn` with `writePaths` or `sharedPaths` | 单端 / native | Unix 逐 Worker 受限文件范围 / Unix per-worker file scope |
| `set_multiplexer` | `/intercom terminal open` placement | 单端 / native | 本机 Herdr 活动视图保留原生 RPC 启动器 / Worker launcher stays native RPC |

## Reproduce / 复现

Use a separate upstream checkout, Node 22.23.5 and Python 3.11+. Run from the extension workspace root. `git checkout --detach` below affects only the new temporary clone. The example uses macOS. Use the filenames in [the installation guide](../README.md) on other platforms.

从本仓库根目录执行。原版使用独立临时副本。以下示例适用于 macOS，其他平台请参阅[中文安装说明](../README.zh-CN.md)调整文件名。

```sh
work=$(mktemp -d "${TMPDIR%/}/intercom-compare.XXXXXX")
git clone https://github.com/mbundgaard/pi-intercom.git "$work/ref"
git -C "$work/ref" checkout --detach d918e95053e49fefb0e928cacd7dd07849db28f5
(cd "$work/ref" && npm ci --ignore-scripts --no-audit --no-fund && ./node_modules/.bin/tsc)
node packages/rpi-intercom/tests/reference.mjs "$work/ref"
cargo build --locked --release -p rpi-intercom -p rpi-mess
python3 -Bu packages/rpi-intercom/tests/installed.py \
  --rpi "$(command -v rpi)" \
  --extension "${CARGO_TARGET_DIR:-target}/release/librpi_intercom.dylib" \
  --mess "${CARGO_TARGET_DIR:-target}/release/rpi-mess" --rounds 20
```

- [Reference](reference.mjs) runs the real upstream `Intercom`, configuration, reports, loopback transport and handoff workflow. The host, worktree validation, identity, launch and pane close are fixtures. No real Pi or Herdr application is exercised.
- [Native](collaboration.py) runs inside [the installed RPC suite](native.py) with the real rpi CLI and a loopback model. It additionally checks wrong reply recipients, single-use replies, queue limits, unlink/relink, permission escalation, wrong handoff IDs, interruption and timeout. This validates deterministic routing and persistence, not a particular model's probability of emitting valid JSON.
- Local verification used Node 22.23.5 and rpi 1.1.1 on macOS arm64. Both adapters met all 14 expected observations. The GitHub workflow runs the reference job on Linux and the native suite on Linux, macOS and Windows. Unix-only checks and integration are skipped on Windows.

本机在 macOS arm64、Node 22.23.5 和 rpi 1.1.1 下验证，两端均满足 14 项预期。原版实际运行上游 Runtime、配置、回环通信、报告及交接逻辑，宿主、工作树校验、启动器和 Herdr 关闭使用测试替身。原生端使用真实 CLI 和本地模拟模型。原版适配器的 Herdr 仍使用测试替身。跨实现互通和外部模型遵循 JSON 格式的概率未纳入测试。原生新增的 `changes`、`check`、`integrate` 及 Mess `post`、`inbox` 由原生套件单独覆盖。

The native-only [live tool suite](live_tools.py) checks that questions and reports are visible before settlement, a correlated coordinator answer arrives in the same Worker turn, and a tool-authored handoff closes only after settlement. The shared 14 observations still exercise the original common behaviors.

## Native regression coverage / 原生专项验收

| Behavior / 行为 | Assertion / 断言 | Fixture / 依据 |
| --- | --- | --- |
| Authorized peer steering / 授权同伴同轮投递 | The recipient consumes the linked peer input before its original turn settles / 收件方在原回合结束前收到授权消息 | [live_tools.py](live_tools.py) |
| Health and activity / 健康与活动 | Active RPC reports reachable, a closed child reports disconnected, and activity cursors track retention / 运行中可达，关闭后失联，活动游标反映有界保留 | [live_tools.py](live_tools.py), [worker.rs](../src/worker.rs) |
| Project rules, roster and cleanup / 项目规则、名单与清理 | The Worker prompt contains the rules, forgetting retains recovery, and pruning requires the correct saved turn and confirmation / 规则进入提示，遗忘保留恢复记录，清理校验保存轮次和确认 | [teams.py](teams.py), [live_tools.py](live_tools.py) |
| Shared path editing / 共享目录受限编辑 | Unix reads and writes stay in the declared file scope across recovery, with a single shared writer / Unix 恢复后仍按文件清单读写，同项目执行单写入租约 | [shared.py](shared.py) |
| Panel preferences / 面板偏好 | Project configuration chooses auto-open and component placement / 项目文件决定自动开启与组件布局 | [panel.rs](../src/panel.rs) |
| Herdr terminal layout / Herdr 终端布局 | A real local v0.9.5 server opens a dedicated tab and both splits, displays activity and refuses closure after the pane label changes / 真实服务验证独立标签、两种分屏、活动渲染及窗格所有权保护 | [herdr_live.py](herdr_live.py) |
| Project coordination / 项目协调 | Two real native sessions race to activate, exactly one wins, and the lease can be claimed after release or shutdown / 两个原生会话同时激活时只有一个成功，主动释放或退出后可重新申领 | [coordination.py](coordination.py) |
| Worker presence / Worker 状态上报 | Status appears before settlement, stays silent, and clears on resume / 回合内可见，静默上报，恢复时清除 | [live_tools.py](live_tools.py) |
