# rpi-orchestrator

[English](README.md)

将有界任务交给单独的 rpi 子进程，或按依赖顺序并行调度一组任务。子进程使用共享工作目录，委派任务中应明确文件归属、限制和验收方式。

宿主提供有效工具列表时，只有 `plan` 和 `dispatch` 同时可用才追加编排指引。即使设置了 `RPI_ORCHESTRATOR_GUIDE=1` 也遵守这一条件。单独启用的工具仍可正常调用。旧宿主未提供列表时，沿用原有的目标和环境变量设置。

编排器使用 `-p --no-session` 启动临时子进程。子进程排除 `subagent`、`plan`、`dispatch`、`delegate_task`、`ask_user` 和四个 `goal` 系列工具。Intercom 和 OptChat 也会在这类子进程中跳过注册。主会话的工具和审批规则保持不变。

## 单任务与依赖图

直接调用 `subagent` 可运行一个任务。

```json
{"task":"检查 packages/rpi-lens 的 README，报告与工具定义不符的参数","role":"reviewer","maxTurns":6,"timeoutSeconds":120}
```

使用 `plan` 的 `set` 定义节点，用 `deps` 写前置关系。每次 `dispatch` 只运行本波开始时已就绪的节点。新解锁节点在下一次调用时运行，失败节点的下游会被标记为跳过。检查结果后，以 `plan` 的 `update` 和 `reset` 重新启用需要重跑的节点。

`expectFile` 检查路径存在，`verify` 检查命令退出状态。子进程可能在达到轮数上限后正常退出，因此验收命令应能检查实际交付内容。依赖图保存在会话内存中。

[设计](DESIGN.md) · [协作边界](ARCHITECTURE.md)
