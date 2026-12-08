# rpi-node

[English](README.md)

提供 `rpi --node` 原生扩展和供 Rust 调用的节点生命周期库。节点身份、版本和协议绑定通过统一就绪帧或发现文档传递。

## 发现和就绪

```sh
rpi install rpi-node --github pi-rust/rpi-extension
rpi --node=discovery
```

发现模式在 stdout 写出一条 `node_ready` JSONL 帧，之后等待 stdin 关闭或宿主停止。诊断写到 stderr。同一安装复用持久节点 ID，每次启动生成新的 owner epoch。用 `rpi --node=help` 查看入口。

## 查找和连接其他节点

`rpi --node=browse` 在局域网查找一次 `_rpi-node._tcp.local.`，将发现记录放在 `node_browse` JSONL 帧的 `observations` 字段中。客户端核对目标身份后再登录。

`rpi --node=connect` 从 `RPI_NODE_CONNECT_HOST` 和 `RPI_NODE_CONNECT_PORT` 读取唯一允许连接的目标。启动方通过 stdin 写入随机生成的 64 位十六进制口令和换行符，并保持管道打开。`node_connect` JSONL 帧报告 IPv4 回环监听端口 `port`。两种帧均包含 `protocol` 和 `version`。客户端使用支持远端 DNS 的 SOCKS5、用户名 `work` 和该口令。关闭 stdin 会释放监听端口和现有连接。HTTP cookie、TLS 证书和 WebSocket 握手沿用目标节点的原始地址。

## 托管外部服务

`rpi --node=service` 从 `RPI_NODE_SERVICE_EXECUTABLE` 指定的绝对路径启动可信本地服务。启动方通过私有 stdin 管道交付控制令牌并保持管道打开。子进程在监听器就绪后发出 `node_ready`。父子进程的关闭由管道 EOF 和宿主生命周期驱动，超时后监督器终止并回收子进程。

Rust 嵌入方可以用 `NodeHost` 管理节点，并把实例交给协议适配器。只使用库可禁用默认 feature。只需要 LAN mDNS 时直接用 `rpi-node-discovery`。

[节点契约](../rpi-node-core/README.zh-CN.md) · [mDNS](../rpi-node-discovery/README.zh-CN.md)

## EasyTier 转发

通过 `--features easy-tier` 构建后，可用 `rpi --node=service --node-easytier` 或 `RPI_NODE_EASYTIER=1` 启用 EasyTier。独立启动时默认关闭。`RPI_NODE_EASYTIER_RELAY` 可在构建或启动时指定组网中继，例如 `tcp://relay.example:11010`。未配置中继时继续使用局域网连接。

用 `RPI_NODE_BUILTIN_EASYTIER` 指定构建时嵌入的 FFI 动态库，或在运行时用 `RPI_NODE_EASYTIER_LIBRARY` 指定替换库的绝对路径。受管服务通过扩展提供的私有目录提交 WorkrPi 配对配置。关闭共享或退出宿主会停止转发实例。SDK 代码会保留到进程退出，以便其后台任务可以安全结束。Windows 将嵌入的 DLL 缓存在节点身份目录旁，配对控制目录仍随服务清理。Windows SDK 使用 TCP 和 UDP，无需安装抓包驱动。

发行构建从固定的上游提交单独编译 SDK，需要 `protoc`。包含 SDK 的发行归档附带 LGPL-3.0、GPL-3.0 和对应源码地址，见归档中的 `LICENSE-EasyTier`。[上游 EasyTier v2.6.4](https://github.com/EasyTier/EasyTier/tree/8428a89d2dabc94c97d370ec607c6ca142473626)
