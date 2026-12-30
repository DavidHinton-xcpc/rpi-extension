# rpi-package-smoke

[简体中文](README.zh-CN.md)

Integration test crate that loads built extension libraries in-process through
the `pi-rust` extension loader. It is excluded from the main Cargo workspace
and has its own lockfile. Its path dependencies require a sibling `pi-rust`
checkout containing `rpi-agent`, `rpi-extensions` and `rpi-plugin-sdk`.
[Manifest](Cargo.toml)

## Running the smoke task

Run `task smoke` from the repository root. It builds release artifacts, runs
the Python staging tests and recreates `target/smoke-plugins` with the current
workspace's built `cdylib` targets. The task obtains the release directory
from Cargo metadata, sets `RPI_SMOKE_PLUGIN_DIR` to the staged directory and
supplies fixture paths for todo, plan, run stats, voice and MCP. It runs the
ignored Rust tests serially because several plugins use process-global state.
[Taskfile](../../Taskfile.yml) · [Staging script](stage_plugins.py) · [Staging tests](test_stage_plugins.py)

For an isolated loader check after staging the release libraries, point Cargo
at this crate's manifest from the workspace root. Use the staged directory to
keep libraries from earlier builds out of the exact tool-set assertion.
The test-only `PATH` includes a CodeGraph stub for registration. It fails if
invoked and does not create an index.

```sh
PATH="$PWD/tools/rpi-package-smoke/fixtures:$PATH" \
RPI_IM_MESSAGE_TOOLS=1 \
RPI_SMOKE_PLUGIN_DIR="$PWD/target/smoke-plugins" \
  cargo test --manifest-path tools/rpi-package-smoke/Cargo.toml \
  release_plugins_load_and_execute -- --ignored --test-threads=1
```

## Fixture coverage

The loader test checks the loaded library count and tool names, and calls
`delegate_task` through `PluginToolAdapter`. Focused tests exercise individual
plugin APIs, including MCP via `RPI_MCP_DLL` and `RPI_FAKE_MCP_SERVER`. Tests
that need unset fixture variables return early. The optional Playwright probes
require `RPI_REAL_MCP_CONFIG`, which `task smoke` leaves to the caller. The
voice command/event test uses `RPI_VOICE_DLL` and runs in the regular test set
outside the task's `--ignored` selection. These checks exercise built libraries
against the checkout's loader. Package-level native CLI tests provide separate
coverage of the executable and its startup behavior. [Loader and voice tests](src/lib.rs) · [Fixture lookup](src/fixtures.rs) · [MCP tests](src/mcp_smoke.rs)

Use loopback model and trace endpoints to check the optional IM tool, absence of RPC and Langfuse tools and continued automatic tracing.

```sh
cargo build --locked -p rpi-server -p rpi-im-message -p rpi-langfuse
python3 tools/rpi-package-smoke/verify-management-tools.py --rpi /absolute/path/to/rpi --libraries target/debug
```

Verify print and RPC tool selection, dialog answers and cancellation, and both delegation paths with an isolated local model. The script loads the specified build in a temporary profile.

```sh
cargo build --locked -p rpi-ask-user -p rpi-goal -p rpi-intercom -p rpi-optchat -p rpi-orchestrator -p rpi-subagents
python3 tools/rpi-package-smoke/verify-child-tools.py --rpi /absolute/path/to/rpi --libraries target/debug
```
