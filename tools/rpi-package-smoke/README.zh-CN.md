# rpi-package-smoke

[English](README.md)

进程内加载扩展动态库的集成测试 crate。依赖同级目录的 `pi-rust` 源码中的 Agent、扩展加载器和 SDK，有自己的 Cargo 锁文件。

## 执行测试

在仓库根目录运行 `task smoke`。任务会构建 release 库、准备 `target/smoke-plugins` 和组件夹具，再串行执行忽略测试，避免不同测试共享插件的进程全局状态。

产物准备好后，可以单独验证扩展加载、工具注册和委派调用。测试进程的 `PATH` 中包含仅用于注册检查的 CodeGraph 占位程序，若执行会报错退出，不会建立索引。

```sh
PATH="$PWD/tools/rpi-package-smoke/fixtures:$PATH" \
RPI_IM_MESSAGE_TOOLS=1 \
RPI_SMOKE_PLUGIN_DIR="$PWD/target/smoke-plugins"   cargo test --manifest-path tools/rpi-package-smoke/Cargo.toml   release_plugins_load_and_execute -- --ignored --test-threads=1
```

缺少指定夹具变量时，对应测试会提前返回。Playwright 检查还需提供 `RPI_REAL_MCP_CONFIG`。验证本机 rpi 命令行启动时，使用各 crate 的独立原生测试。

[Taskfile](../../Taskfile.yml) · [产物收集脚本](stage_plugins.py)

用本机模拟模型和追踪接收端验证 IM 工具按需开启、RPC 和 Langfuse 不注册模型工具、自动追踪仍然生效。

```sh
cargo build --locked -p rpi-server -p rpi-im-message -p rpi-langfuse
python3 tools/rpi-package-smoke/verify-management-tools.py --rpi /absolute/path/to/rpi --libraries target/debug
```

用隔离的本机模拟模型验证打印模式和 RPC 提问、取消、委派与子进程工具范围。脚本只加载本次构建的测试库，不修改全局安装。

```sh
cargo build --locked -p rpi-ask-user -p rpi-goal -p rpi-intercom -p rpi-optchat -p rpi-orchestrator -p rpi-subagents
python3 tools/rpi-package-smoke/verify-child-tools.py --rpi /absolute/path/to/rpi --libraries target/debug
```
