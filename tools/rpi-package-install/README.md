# rpi-package-install

[简体中文](README.zh-CN.md)

Cross-platform workspace CLI for installing built extension libraries and
assembling release archives. It works with local artifacts. The release
workflow handles uploading assets, and the native `rpi install` command handles
package downloads.

## Workspace tasks

Run these tasks from the repository root. The Taskfile builds the required
artifacts before running the packaging commands.

| Task | Installer command and result |
| --- | --- |
| `task install` | `install` copies workspace release libraries into the extension directory |
| `task install-bundle ARCHIVE=/path/to/bundle` | `bundle --archive …` extracts and installs libraries from a local archive |
| `task pack` | `pack` stages the libraries, catalog, README and installer under `dist/rpi-packages-<platform>` and creates a ZIP or tar.gz archive |
| `task pack-stage` | `pack --no-archive` prepares the same staging directory |
| `task pack-acp` | `pack-acp` packages `rpi-acp-bridge` for the ACP Registry and prints archive metadata |
| `task pack-mcp` | `pack-mcp` packages `rpi-mcp-bridge` for MCP clients and prints an example client entry |

The release-assets workflow tests this crate, builds the locked release
workspace and runs `pack`, `pack-acp` and `pack-mcp`. [Taskfile](../../Taskfile.yml) · [Release assets workflow](../../.github/workflows/release-assets.yml)

You can call the CLI directly from the workspace root. The inspection below
requires already built release libraries.

```sh
cargo run --release --locked -p rpi-package-install -- --help
cargo run --release --locked -p rpi-package-install -- install --dry-run
cargo test --locked -p rpi-package-install
```

## Selecting source and destination

Workspace mode uses Cargo metadata to find the release directory and the
workspace's `cdylib` targets. `--source-dir` overrides the artifact directory.
The catalog defines the default selection, and missing selected artifacts fail
the operation. `--all` bypasses the catalog allowlist for `install` and `pack`.
`install` also supports repeated `--exclude` flags. [Package catalog](../../catalog/packages.json) · [Install implementation and tests](src/install.rs)

`install` and `bundle` accept `--target-dir`. The default is
`$RPI_CODING_AGENT_DIR/extensions` when the environment variable is set, or
`~/.rpi/agent/extensions` otherwise. `--dry-run` applies to `install`. Outside
the workspace, an unpacked bundle can use its bundled executable with
`install --source-dir .` from the extracted directory. This scans that
directory for libraries matching the current platform. [CLI dispatch](src/main.rs) · [Bundle implementation](src/pack.rs)
