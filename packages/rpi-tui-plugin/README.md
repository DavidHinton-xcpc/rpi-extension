# rpi-tui-plugin

Plugin TUI backend for rpi — 1:1 reproduction of the native interactive TUI, loaded as a cdylib extension.

Use with `--tui-backend rpi-tui-plugin`:

```bash
rpi --tui-backend rpi-tui-plugin
```

## Overview

This extension provides a plugin TUI backend that reproduces the native `rpi-cli` interactive TUI 1:1. The plugin is loaded as a cdylib when the user passes `--tui-backend rpi-tui-plugin`.

## Architecture

- **FFI boundary**: The host (`rpi-cli`) calls `tui_start` on a blocking thread; the plugin returns when the TUI session ends.
- **Callbacks**: The host provides a `HostTuiCallbacks` vtable for agent interaction (send prompt, abort, get state, etc.).
- **Rendering**: No FFI per frame — the plugin owns the crossterm terminal and `rpi-tui` render loop entirely.
- **Performance**: Memory zero increment vs native (cdylib loads into the same process); rendering overhead negligible (FFI only for commands/state queries).

## Status

The TUI backend ABI (`register_tui_backend` / `HostTuiCallbacks`) is tracked in pi-rust PR #580. Until it publishes, this package pins the fork branch of `rpi-tui` and `rpi-plugin-sdk`; a follow-up converts those to published crates.io versions.
