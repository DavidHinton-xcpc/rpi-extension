# Local Crossterm patch

Both the native and extension workspaces build against this copy of
[crossterm 0.27.0](https://github.com/crossterm-rs/crossterm/tree/9a6d740ed52c23c3ebaa3d24841d4a441817e160).
The crates.io archive has SHA-256
`f476fe445d41c9e991fd07515a6f463074b782242ccf4a5b7b1d1012e70824df`.
The import retains the library sources and MIT license, normalizes whitespace,
and omits examples and their development dependencies.

## Why this patch exists

A single Unix terminal read may contain Esc followed by an ESC-prefixed
shortcut, arrow key or bracketed paste. Upstream consumes two initial ESC
bytes as one key. The shared parser in `src/event/source/unix.rs` emits the
pending Esc and lets the next byte start its own event. This applies only to
a pending bare Esc. Both the mio and use-dev-tty backends use this parser.
It adds no timer and leaves the bytes inside a bracketed paste intact.
The `use-dev-tty` reader also distinguishes nonblocking `WouldBlock` from
EOF and reports a terminal hangup after buffered keys have been delivered.
This stops the input thread when the terminal disappears without a signal.

The remaining changes declare upstream diagnostic cfg names, remove redundant
parentheses and restrict a test-only filter to test builds.

Each workspace root patches crates.io so its terminal widgets and input
reader share one KeyEvent type. Build from the workspace root to pick up
this patch. Cargo does not propagate a dependency's workspace patches to
downstream projects or crates.io installs.

## Checking or removing the patch

Run these tests from the workspace root on Unix. The library is excluded
from the workspace and has its own test dependency resolution.

```sh
cargo test --manifest-path vendor/crossterm/Cargo.toml --lib
cargo test --manifest-path vendor/crossterm/Cargo.toml --lib --features use-dev-tty
```

Keep both copies in sync. Once upstream preserves both events, remove the
workspace patches and exclusions, update both lockfiles and run the
rpi-extension PTY tests for double Esc and the picker-to-search paste.
