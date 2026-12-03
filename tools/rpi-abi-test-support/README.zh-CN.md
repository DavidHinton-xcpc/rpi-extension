# rpi-abi-test-support

[English](README.md)

供扩展测试构建模拟原生宿主注册表的私有 Rust 库。使用与工作区相同版本的 `rpi-plugin-sdk` 类型。Office、Goal、Orchestrator 和 MCP Adapter 将其作为开发依赖。

实现 `ToolRegistration`，用 `tool_registrar::<YourRegistrar>()` 作为模拟 `PluginApi` 的工具注册回调。辅助库读取宿主回调接收的 schema 字符串，由插件提供的释放函数归还，再把 `ToolSchema` 和执行、轮询、取消、销毁回调传给夹具。测试可以检查声明的参数并使用 SDK 类型驱动回调。

生产宿主仍负责加载库和管理插件生命周期。可通过使用该库的 crate 验证注册逻辑。

```sh
cargo test --locked -p rpi-office
```

[辅助库](src/lib.rs) · [Office 夹具](../../packages/rpi-office/tests/support/mod.rs)
