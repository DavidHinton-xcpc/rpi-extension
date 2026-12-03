# rpi-abi-test-support

[简体中文](README.zh-CN.md)

Private Rust library for building mock host registration tables in extension
tests. It is excluded from the main Cargo workspace and tied to the same
published `rpi-plugin-sdk` version as the workspace. [Manifest](Cargo.toml)

Implement `ToolRegistration` and use `tool_registrar::<YourRegistrar>()` as the
mock `PluginApi` tool registration callback. The callback consumes the three
SDK-owned schema strings with the plugin-supplied deallocator, copies them
into a `ToolSchema` and passes it to the fixture with the execute, poll,
cancel and destroy callbacks. The fixture can inspect registration and drive
those callbacks through the SDK types. [Registrar implementation](src/lib.rs)

The repository uses the helper as a path dev-dependency in Office, Goal,
Orchestrator and MCP adapter tests. The Office workflow exercises it through
the consumer crate from the workspace root.

```sh
cargo test --locked -p rpi-office
```

The helper supplies a test registration callback. Production registration,
loading libraries and managing plugin lifecycles remain the native host's
responsibility. The helper's behavior is exercised by consumer tests.
[Office fixture](../../packages/rpi-office/tests/support/mod.rs) · [Office workflow](../../.github/workflows/office-checks.yml) · [Goal reload tests](../../packages/rpi-goal/tests/reload.rs) · [Orchestrator registration tests](../../packages/rpi-orchestrator/src/registration_tests.rs) · [MCP registration isolation tests](../../packages/rpi-mcp-adapter/tests/registration_isolation.rs)
