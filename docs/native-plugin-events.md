# Todo progress in Run Stats

The preview builds of `rpi-todo` and `rpi-run-stats` support a one-way
`todo.changed` event. An acknowledged Todo change sends only `completed` and
`total`. Reads, unchanged operations and failed writes send nothing. The
notification is best effort. A missing or slow listener cannot undo a Todo
commit. `/todos` still reads the authoritative branch state.

Use a checkout of pi-rust with `rpi_plugin_sdk::plugin_events`. The standard
workspace stays on the published SDK and does not enable this preview. From
the rpi-extension root, build in a fresh directory outside either workspace.

```sh
scratch=$(mktemp -d "${TMPDIR%/}/rpi-events.XXXXXX")
python3 tools/build-plugin-events.py ../pi-rust "$scratch/build"
cd ../pi-rust
RPI_EVENT_PLUGIN_DIR="$scratch/build/target/debug" cargo test -p rpi-cli --test native_plugin_events -- --nocapture
```

For interactive use, load both built libraries with `--extension` in the
matching CLI. Grant the following route under the user agent directory in
`plugin-events.json`, replacing both examples with the canonical paths to
the built libraries. The library suffix depends on the platform.

```json
[
  {
    "from": "/opt/rpi/plugins/librpi_todo.dylib",
    "to": "/opt/rpi/plugins/librpi_run_stats.dylib",
    "topic": "todo.changed"
  }
]
```

Use `/reload`, run `/stats on` and change a task. The footer shows the latest
reported `Todo: completed/total` on its next refresh. `/stats todos` reads the
same counters while the monitor is hidden. No initial state or old event is
replayed. To revoke, remove the route and reload. The user grant follows
those paths across projects and binary upgrades. Protect the install directory.
Exact resource profiles and shared Host sessions do not activate this channel.
