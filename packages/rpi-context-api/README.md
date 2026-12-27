# rpi-context-api

This is a Rust library, with no plugin registration, UI, SQLite connection or tracing endpoint. Consumers compile it into their own artifacts. Runtime state is scoped to a registration. Two dynamic libraries do not implicitly share Rust globals.

| Consumer | Input | Output |
| --- | --- | --- |
| `rpi-context` | Provider lifecycle events | Sanitized per-request summaries, optional indexed history and transient frames |
| `rpi-run-stats` | Numeric frames, or local events when no producer is available | Terminal footer and commands |
| `rpi-langfuse` | Shared usage parser and first-output predicate | Existing independently authorized traces and spans |
| Token Usage | WorkrPi snapshot, revision and bounded history APIs | Desktop views and filters |

`Live` timestamps use a monotonic clock. The transient v1 frame uses seconds for timing and a rolling 60-second window for RPM and TPM. The v1 request summary uses milliseconds, preserves missing measurements as null and never substitutes values retained for the footer. An observed request finishes at most once. A new request supersedes any unfinished one. A process/session-specific lock marks the producer lifetime, and a replaceable bounded JSON frame carries numeric counters. Consumers ignore a missing lock owner. No raw message or tool content belongs in these frames.
