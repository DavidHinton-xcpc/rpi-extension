# Live Todo commands preview

With the optional command build, the first 64 tasks on the current branch
can each publish a read-only shortcut. `/todo-0` or `/todo-0 show` reads task 0.
`/todo-0 status` shows only its status. The menu and `/help` show the ID and
status. The task body stays out of the command catalog.

## Build and verify

Use a companion pi-rust checkout containing `rpi_plugin_sdk::live_commands`.
The ordinary workspace build stays on the published SDK. From rpi-extension,
run the following for the combined service, event and command smoke test.

```sh
scratch=$(mktemp -d "${TMPDIR%/}/rpi-commands.XXXXXX")
cargo build --locked --manifest-path ../pi-rust/Cargo.toml -p rpi-cli
python3 tools/build-plugin-events.py ../pi-rust "$scratch/build" --services --commands
python3 tools/test-plugin-services.py ../pi-rust/target/debug/rpi "$scratch/build/target/debug" --commands
```

For just the Todo shortcuts, `--commands` works without `--services`. Load
that Todo library with `--extension`. In the user agent directory, put its
canonical absolute path in `plugin-commands.json` with the `todo-` prefix.

```json
[
  {"plugin":"/opt/rpi/plugins/librpi_todo.dylib","prefix":"todo-"}
]
```

Run `/reload` and then `/todos` to refresh the branch. Task mutations and
restores update the shortcuts without a reload. `prune` and `clear` remove
corresponding names. The service and event routes each need their own grant.
A missing grant or full catalog never rolls back a Todo commit. `/todos`
continues to work when dynamic commands are unavailable.

The prefix grant follows the installation path across projects. Remove the
grant and reload to revoke. Shared hosts and exact resource sessions leave
live publication disabled. RPC clients should echo the `liveCommandId` from
`get_commands` in `execute_command` when using a previously selected command.
