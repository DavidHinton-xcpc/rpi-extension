# Changelog

## [Unreleased]

## [0.24.7](https://github.com/pi-rust/rpi-extension/compare/rpi-tui-v0.24.6...rpi-tui-v0.24.7) - 2026-12-31

### Fixed

- Keep short commands and reads on the Tidy summary line. Longer calls open automatically and stay visible long enough to read before folding.
- Separate tool groups from notices, keep `/tidy` feedback from splitting a group, and dim the update hint in regular mode.

## [0.24.6](https://github.com/pi-rust/rpi-extension/compare/rpi-tui-v0.24.5...rpi-tui-v0.24.6) - 2026-12-31

### Added

- Enable optional tool grouping with `/tidy on` or **Tidy mode** in `/settings`. Use `/tidy` to check the setting and `/tidy off` to restore individual cards. The default is off.
- Expand groups and individual calls in fullscreen, search folded results, and see per-tool counts in live summaries. Running tools, questions, errors and file changes stay visible.

### Fixed

- Keep mouse selections stable across tool updates and preserve tool arguments at transcript page boundaries.

## [0.24.5](https://github.com/pi-rust/rpi-extension/compare/rpi-tui-v0.24.4...rpi-tui-v0.24.5) - 2026-12-31

### Changed

- Show collapsed tool statistics and live run summaries, restore update notices, forward `--exclude-skills`, and restore the cursor below the footer on exit. Use the shared host for eligible local sessions.
