# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.1.7](https://github.com/pi-rust/rpi-extension/compare/rpi-mcp-core-v0.1.6...rpi-mcp-core-v0.1.7) - 2026-12-22

### Added

- *(mcp)* support MCP 2026-07-28 on stdio and Streamable HTTP ([#506](https://github.com/pi-rust/rpi-extension/pull/506))

### Other

- Recheck MCP policy at dispatch and retire automatic connections on permission loss
- Expose opt-in MCP tools through CodeMode and verify native QuickJS isolation
- Discover opted-in MCP servers, reconcile configuration and recover catalogs without replay
- Expose deferred MCP tools through run-scoped search and publish catalog deltas atomically
- Track managed MCP catalogs and require the original connection for direct calls

## [0.1.6](https://github.com/pi-rust/rpi-extension/compare/rpi-mcp-core-v0.1.5...rpi-mcp-core-v0.1.6) - 2026-12-07

### Fixed

- *(mcp)* omit absent notification params ([#400](https://github.com/pi-rust/rpi-extension/pull/400))

## [0.1.5](https://github.com/pi-rust/rpi-extension/compare/rpi-mcp-core-v0.1.4...rpi-mcp-core-v0.1.5) - 2026-12-04

### Other

- refresh bilingual crate READMEs and complete the extension catalog ([#336](https://github.com/pi-rust/rpi-extension/pull/336))

## [0.1.4](https://github.com/pi-rust/rpi-extension/compare/rpi-mcp-core-v0.1.3...rpi-mcp-core-v0.1.4) - 2026-11-29

### Fixed

- *(mcp)* bound probe cleanup and normalize schema targets ([#140](https://github.com/pi-rust/rpi-extension/pull/140))
- *(mcp)* complete compact discovery and schema lifecycle ([#139](https://github.com/pi-rust/rpi-extension/pull/139))

## [0.1.3](https://github.com/pi-rust/rpi-extension/compare/rpi-mcp-core-v0.1.2...rpi-mcp-core-v0.1.3) - 2026-11-28

### Fixed

- *(mcp-adapter)* discover config and compact tool catalogs ([#131](https://github.com/pi-rust/rpi-extension/pull/131))

## [0.1.2](https://github.com/pi-rust/rpi-extension/compare/rpi-mcp-core-v0.1.1...rpi-mcp-core-v0.1.2) - 2026-11-27

### Other

- *(release)* prepare workspace-wide SDK 0.31.0 release ([#124](https://github.com/pi-rust/rpi-extension/pull/124))

## [0.1.1](https://github.com/pi-rust/rpi-package/compare/rpi-mcp-core-v0.1.0...rpi-mcp-core-v0.1.1) - 2026-11-02

### Added

- *(extcore)* own exact session resource lifecycle and recovery

## [0.1.0](https://github.com/pi-rust/rpi-package/releases/tag/rpi-mcp-core-v0.1.0) - 2026-11-01

### Added

- *(acp)* bridge session-scoped Streamable HTTP MCP tools
- *(acp)* bridge per-session stdio MCP tools through extcore

### Other

- *(mcp)* extract caller-owned ABI-free runtime
