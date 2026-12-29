# rpi-loop

[中文说明](README.zh-CN.md)

Schedule recurring prompts in a live rpi session. From the workspace root, run `rpi dev-local --package rpi-loop` to try the extension from source.

```text
/loop 5m Check the deployment and summarize any failures
/loop Check CI every 2 hours
/loop Check for new PR comments
/loop list
/loop cancel 1
/loop cancel all
```

Use `s`, `m`, `h`, or `d` for a leading interval. Seconds round up to a whole minute. A prompt with no interval runs every 10 minutes. `/loop` with no arguments lists jobs, and `/loop help` shows the available commands.

The first run is due after one interval. A due job waits for the current run to settle, and missed ticks coalesce into one run. Each session can hold up to 50 jobs, with a final tick due within 30 days. Cancellation prevents future dispatches. Work the host has already accepted can finish normally.

Schedules live in memory with the loaded session. Close or reload the extension, or switch sessions or branches, to clear them. Scheduled prompts go to the model as text, including prompts that start with `/`. They use the session's normal tools and permissions.

The command syntax is based on [Claude Code’s `/loop`](https://code.claude.com/docs/en/scheduled-tasks).
