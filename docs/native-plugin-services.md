# Workflow to Todo service preview

`/workflow-todo <request-id> <text>` creates one task and returns its numeric
ID. This explicit command works through the CLI or RPC `execute_command`.
Existing model-facing Workflow definitions still run their tool steps through
ToolProgram. The regular workspace uses the published SDK and leaves this
preview disabled.

## Build and verify

From rpi-extension, point the build helper at a pi-rust checkout with the
`plugin_services` SDK. Use a fresh output directory.

```sh
scratch=$(mktemp -d "${TMPDIR%/}/rpi-services.XXXXXX")
cargo build --locked --manifest-path ../pi-rust/Cargo.toml -p rpi-cli
python3 tools/build-plugin-events.py ../pi-rust "$scratch/build" --services
python3 tools/test-plugin-services.py ../pi-rust/target/debug/rpi "$scratch/build/target/debug"
```

The smoke test uses an isolated temporary home and the real Workflow, Todo
and Run Stats libraries. It checks concurrent duplicate IDs, version and path
matching, reload, withdrawal and the independent event grant. No model is used.

## Grant access

Load the Workflow and Todo preview libraries with `--extension` and add one
route to `plugin-services.json` in your user agent directory. Replace the
example paths with the canonical absolute paths to the two installed files.

```json
[
  {
    "from": "/opt/rpi/plugins/librpi_workflow.dylib",
    "to": "/opt/rpi/plugins/librpi_todo.dylib",
    "service": "todo.create",
    "version": 1
  }
]
```

Grant access only to trusted install paths. This is a separate permission to
create tasks across projects using that agent home. It follows binary updates
at those paths and does not prompt per call. Restart or `/reload` to apply
changes. Remove the route and reload to revoke. Shared Host sessions and exact
resource profiles keep services disabled. The optional [Run Stats event
route](native-plugin-events.md) needs its own grant.

```text
/workflow-todo review-37 Check release notes
/todos
```

Task text is limited to 4096 UTF-8 bytes. Use a fresh ID of 1–96 ASCII letters,
digits, hyphens or underscores for each intended task. A successful reply has
`status: created` and a zero-based `id`. The provider confirms the same session,
branch leaf and last Todo snapshot before committing. Only the ID goes back to
Workflow. Run Stats can receive aggregate progress after commit.

The command waits up to five seconds. If the result is `unknown` or
`duplicate`, inspect `/todos` before issuing another request. The host retains
accepted IDs across plugin reloads on the same CLI binding, up to 4096 total.
A restart or independent process does not retain the duplicate guard.
