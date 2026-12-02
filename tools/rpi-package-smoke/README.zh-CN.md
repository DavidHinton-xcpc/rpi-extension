# rpi-package-smoke

[English](README.md)

进程内加载扩展动态库的集成测试 crate。依赖同级目录的 `pi-rust` 源码中的 Agent、扩展加载器和 SDK，有自己的 Cargo 锁文件。

## 执行测试

在仓库根目录运行 `task smoke`。任务会构建 release 库、准备 `target/smoke-plugins` 和组件夹具，再串行执行忽略测试，避免不同测试共享插件的进程全局状态。

产物准备好后，可以单独验证扩展加载、工具注册和委派调用。

```sh
RPI_SMOKE_PLUGIN_DIR="$PWD/target/smoke-plugins"   cargo test --manifest-path tools/rpi-package-smoke/Cargo.toml   release_plugins_load_and_execute -- --ignored --test-threads=1
```

缺少指定夹具变量时，对应测试会提前返回。Playwright 检查还需提供 `RPI_REAL_MCP_CONFIG`。验证本机 rpi 命令行启动时，使用各 crate 的独立原生测试。

[Taskfile](../../Taskfile.yml) · [产物收集脚本](stage_plugins.py)
