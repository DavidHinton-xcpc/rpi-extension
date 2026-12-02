# rpi-package-install

[English](README.md)

工作区的本地扩展安装和发布归档工具。输入是已经构建的动态库和桥接可执行文件。上传由仓库发布流程负责，远程下载安装由原生 `rpi install` 负责。

## 从工作区运行

| 命令 | 作用 |
| --- | --- |
| `task install` | 构建并安装工作区扩展。 |
| `task install-bundle ARCHIVE=/path/to/bundle` | 从本地归档提取和安装扩展。 |
| `task pack` / `task pack-stage` | 打包或仅准备发布目录。 |
| `task pack-acp` / `task pack-mcp` | 分别打包 ACP 或 MCP 桥接可执行文件。 |

```sh
cargo run --release --locked -p rpi-package-install -- --help
cargo run --release --locked -p rpi-package-install -- install --dry-run
cargo test --locked -p rpi-package-install
```

预览安装需要已构建的 release 产物。工作区模式从 Cargo metadata 得到 `cdylib` 产物，默认按发布目录选包。可以指定 `--source-dir` 和 `--target-dir`。默认目标是 `$RPI_CODING_AGENT_DIR/extensions`，变量缺省时为 `~/.rpi/agent/extensions`。

[Taskfile](../../Taskfile.yml) · [发布目录](../../catalog/packages.json)
