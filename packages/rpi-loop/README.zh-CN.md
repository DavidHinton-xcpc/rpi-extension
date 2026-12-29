# rpi-loop

[English](README.md)

在运行中的 rpi 会话里定时执行提示词。从仓库根目录运行 `rpi dev-local --package rpi-loop`，即可用源码启动扩展。

```text
/loop 5m 检查部署并总结异常
/loop 检查 CI every 2 hours
/loop 检查 PR 有没有新评论
/loop list
/loop cancel 1
/loop cancel all
```

前置间隔支持 `s`、`m`、`h`、`d`，秒数向上取整到分钟。省略间隔时，每 10 分钟执行一次。单独输入 `/loop` 会列出任务，`/loop help` 显示用法。

任务在一个间隔后首次到期。会话忙时等当前运行结算，期间错过多个间隔只补跑一次。每个会话最多安排 50 个任务，最后一次到期时间在创建后的 30 天内。取消会停止后续调度，宿主已经接受的运行可以继续完成。

调度保存在当前会话内存里。关闭或重载扩展、切换会话或分支都会清除任务。提示词以文本发送给模型，包括以 `/` 开头的内容，沿用当前会话的工具和权限。

指令语法参考 [Claude Code `/loop`](https://code.claude.com/docs/en/scheduled-tasks)。
