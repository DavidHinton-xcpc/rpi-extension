# rpi-langfuse

[简体中文](README.zh-CN.md)

`rpi-context-api` supplies usage parsing and first-output detection for nonempty text, thinking and tool-call deltas. Trace and span identity, payload policy and transport stay local to the Langfuse integration. No collector database or snapshot is read.

Export native rpi session, model, tool, turn, and compaction observations to Langfuse. The native extension uses OTLP over HTTP JSON and sends the Langfuse v4 ingestion version header. It registers no model tools. Use the Langfuse console or SDK for scoring, prompt management and trace queries. The Rust functions `score`, `prompt` and `trace` have been removed.

## Install and configure tracing

```sh
rpi install rpi-langfuse --github pi-rust/rpi-extension
```

Set `LANGFUSE_PUBLIC_KEY` and `LANGFUSE_SECRET_KEY` for your project. `LANGFUSE_BASE_URL` selects the instance and defaults to `https://cloud.langfuse.com`. Alternatively configure `baseUrl`, `publicKey`, and `secretKey` directly in `.rpi/langfuse.json` or `~/.rpi/agent/langfuse.json`. Use an absolute `RPI_LANGFUSE_CONFIG` to select a file explicitly. Environment values take precedence. `LANGFUSE_TRACING_ENABLED=false` disables configuration loading for tracing.

Traces can contain prompts, model outputs, and tool data. Point the exporter at the intended project, keep credentials outside tool arguments, and review trace content before sharing it.

Run `cargo test --locked -p rpi-langfuse` for local tests. See the [Chinese troubleshooting guide](README.zh-CN.md#排障) for diagnostics.
