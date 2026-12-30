# rpi-server

[English](README.md)

TCP JSONL / WebSocket server for rpi with streaming subscriptions — 基于 **Transport trait** 抽象，两种传输共用同一套 JSON-RPC 语义。

## 特性

- ✅ **TCP JSONL 协议** — 简单、高效、易于调试
- ✅ **WebSocket 传输** — 一个 JSON 帧一个文本帧，适合浏览器/网关客户端
- ✅ **Transport trait 抽象** — 可继续扩展 Unix Socket 等传输方式
- ✅ **流式订阅** — 通过 `subscribe` 方法订阅实时事件流
- ✅ **会话管理** — 支持多个 rpi 会话并行
- ✅ **连接管理** — 内置重试、心跳、延迟检测、在线状态追踪
- ✅ **标准化** — JSON-RPC 2.0 消息格式，跨语言兼容

## 安装

```sh
rpi install rpi-server --github pi-rust/rpi-extension
```

## 使用方式

### 通过 rpi CLI 启动

```bash
# 启动 rpi 并自动启动 TCP 服务器（默认 127.0.0.1:9800）
rpi --server

# 指定端口
rpi --server --port 8080

# 指定绑定地址
rpi --server --bind 0.0.0.0 --port 9800

# 改用 WebSocket 传输（同样的方法、认证与结果）
rpi --server --server-ws --port 9800

# WebSocket over TLS（证书和私钥由运维提供）
rpi --server --server-ws \
  --server-tls-cert /etc/rpi/cert.pem \
  --server-tls-key  /etc/rpi/key.pem \
  --port 9800

# 双向 TLS：再要求客户端证书（mTLS）
rpi --server --server-ws \
  --server-tls-cert /etc/rpi/cert.pem \
  --server-tls-key  /etc/rpi/key.pem \
  --server-tls-client-ca /etc/rpi/client-ca.pem \
  --port 9800
```

rpi-server 作为扩展加载，检测到 `--server` flag 后自动启动服务器；加上
`--server-ws` 时改用 WebSocket，同时给出 `--server-tls-cert` 与
`--server-tls-key` 时升级为 `wss`（TLS 终结在监听器内）。扩展不向模型注册管理工具。请用外部 JSON-RPC 客户端连接服务。

### wss 的证书要求

- 证书和私钥必须与 `--server-ws` 一起配置，参数不完整会拒绝启动。
- 证书必须是 PEM 链，私钥必须是 PEM；读取失败、缺少证书、证书与私钥不匹配都会
  让启动失败，而不是降级
- 客户端应验证服务端证书。使用私有 CA 时，需要在客户端配置信任链。
- 监听器不做 HSTS/重定向：`wss` 只加密这一条通道
- 服务端、mTLS 验证器和出站 TLS 客户端显式使用局部 `aws-lc-rs` 后端，
  不安装或覆盖进程全局 rustls provider；工作区同时启用 `ring` 时也不依赖自动选择。

### 证书轮换

监听器每次接受连接前会检查证书/私钥/客户端 CA 文件的修改时间，最多每 10 秒
一次；发现变新就重新加载：

- 轮换只影响**新连接**，已建立的连接保持原握手，不会被中断
- 轮换失败（文件半写、格式错误、私钥不匹配）只打印错误并**继续使用旧证书**，
  不会让监听器停止服务
- 没有 SIGHUP 之类的显式触发：直接替换文件即可，10 秒内生效

### mTLS（客户端证书）

`--server-tls-client-ca` 指定一个 PEM CA bundle 后，
**每个连接都必须出示由该 CA 签发的客户端证书**，否则 TLS 握手直接失败：

- 没有「只在客户端提供时校验」的模式——那等于放行任何人
- 客户端证书与 token 是两层独立机制：证书决定"能不能建立连接"，token 决定
  "能不能调用方法"；两者可以同时启用
- CA 文件可以是多个证书（多 CA），但必须至少有一个；读取失败/非 PEM/不可用作
  根证书都会让启动失败，而不是退化成无客户端校验

### RPC 消息更新模式

新版 native `rpi --mode rpc` 默认使用 `compact-deltas`：文本、思考和工具参数
的高频 delta 不再携带两份累计消息快照；结构事件和最终 `message_end` 仍然完整。
原始 TCP 事件按子进程输出透传，不由 `rpi-server` 重新补入快照。

`start_session` 使用当前可执行文件及 `--mode rpc` 启动子进程，沿用原生宿主的消息更新模式。

客户端应检查 `ready.semantics.messageUpdates`；字段缺失表示旧 snapshot 模式。
推荐先升级支持两种模式的客户端及 Web/ACP 适配器，再升级 native CLI。
若升级 native CLI 而不升级旧远程 TUI，其依赖累计 `message` 的流式显示可能停止。
旧模式仅作为临时回退，后续计划移除；新集成应直接消费 delta，并在完整边界消息
到达时校准状态。compact 不代表整个事件流完全无快照、严格线性或可无损重放。

### 客户端连接

#### 方式一：使用 nc 测试

```bash
# 连接服务器
nc 127.0.0.1 9800

# 默认开启认证：先使用监听器启动时提供的 token（此处仅占位，不要公开真实令牌）
{"jsonrpc":"2.0","id":0,"method":"authenticate","params":{"token":"<private-token>"}}

# 发送启动会话请求（每行一个 JSON）
{"jsonrpc":"2.0","id":1,"method":"start_session","params":{}}

# 收到响应
{"jsonrpc":"2.0","id":1,"result":{"sessionId":"session-1","session":{...}}}

# 发送命令
{"jsonrpc":"2.0","id":2,"method":"send","params":{"sessionId":"session-1","command":{"type":"prompt","message":"hello"}}}

# 订阅事件流
{"jsonrpc":"2.0","id":3,"method":"subscribe","params":{"sessionId":"session-1"}}

# 收到事件推送
{"jsonrpc":"2.0","method":"event","params":{"subscriptionId":1,"event":{"type":"delta","content":"Hello"}}}
```

#### 方式二：使用 ManagedConnection（Rust 代码）

```rust
use std::sync::Arc;
use rpi_server::transport::{ManagedConnection, TcpTransport};
use serde_json::json;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // 创建连接管理器
    let transport = Arc::new(TcpTransport::new());
    let conn = ManagedConnection::new(transport);

    // 连接（自动重试 10 次）
    conn.connect_with_retry("127.0.0.1:9800").await?;

    let token = std::env::var("LISTENER_TOKEN")?;
    conn.send(json!({"jsonrpc":"2.0", "id":0, "method":"authenticate",
                     "params":{"token":token}})).await?;
    let auth = conn.recv().await?.ok_or("认证时连接关闭")?;
    if auth["result"]["authenticated"] != true {
        return Err("认证失败".into());
    }

    // 发送请求
    conn.send(json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "start_session",
        "params": {}
    })).await?;

    // 接收响应
    if let Some(response) = conn.recv().await? {
        println!("response: {}", response);
    }

    // 启动心跳（独立 task）
    let conn_clone = conn.clone();
    tokio::spawn(async move {
        let _ = conn_clone.start_heartbeat().await;
    });

    // 查看连接状态
    let status = conn.status().await;
    println!("connected: {}", status.connected);
    println!("latency: {}ms", status.latency_ms);

    Ok(())
}
```

## 可用方法

| 方法 | 参数 / 说明 |
|------|------|
| `start_session` | 忽略 params；启动 `rpi --mode rpc` 子进程，返回实时 `sessionId` |
| `send` | 必须 `sessionId`、`command`；将原生 JSON 命令写到该子进程 stdin；sent 不表示执行完成 |
| `stop_session` | 必须 `sessionId`；从会话表移除并 kill/wait 子进程 |
| `list_sessions` | 忽略 params；列出会话快照，不是历史记录 |
| `server_status` | 忽略 params；服务状态（含 `transport`），包含明文 token，必须保密 |
| `subscribe` | 必须有效 `sessionId`；订阅当前连接上的后续事件（每个连接最多 32 个订阅，超出返回 `-32002`） |
| `unsubscribe` | 必须 `params.subscriptionId`；释放本地订阅并返回 `{unsubscribed:true}`，未知 id 返回 `-32000` |
| `ping` | 忽略 params；返回 pong，不保证模型或子进程健康 |

## 回归检查

运行 `cargo test --locked -p rpi-server`，验证服务启动与关闭、认证、传输协议、订阅及 TLS 证书校验。

## 协议格式

每行一个 JSON，以 `\n` 结尾：

```
请求: {"jsonrpc":"2.0","id":1,"method":"start_session","params":{}}\n
响应: {"jsonrpc":"2.0","id":1,"result":{...}}\n
事件: {"jsonrpc":"2.0","method":"event","params":{"subscriptionId":1,"event":{...}}}\n
```

## 架构

```
Transport trait (抽象层)
    ↓
TcpTransport (已实现) / WebSocketTransport (已实现)
    ↓
ManagedConnection (连接管理)
    - 自动重试 (10次)
    - 心跳检测 (30s)
    - 延迟测量
    - 在线状态
    ↓
AppState + Sessions (业务逻辑)
```

## Transport trait 扩展

`WebSocketTransport` 就是按这个方式实现的参考（单帧一个 JSON，服务端做
`accept_async`，客户端连 `ws://host:port/`）。添加新传输只需实现同样的两个 trait：

```rust
use async_trait::async_trait;
use rpi_server::transport::{Transport, Connection};

pub struct UnixSocketTransport {
    // ...
}

#[async_trait]
impl Transport for UnixSocketTransport {
    type Connection = UnixSocketConnection;

    async fn listen(&self, addr: &str) -> Result<(), String> {
        // 实现 WebSocket 监听
    }

    async fn accept(&self) -> Result<UnixSocketConnection, String> {
        // 实现接受连接
    }

    async fn connect(&self, addr: &str) -> Result<UnixSocketConnection, String> {
        // 实现客户端连接
    }

    async fn shutdown(&self) -> Result<(), String> {
        // 实现关闭
    }
}

pub struct UnixSocketConnection {
    // ...
}

#[async_trait]
impl Connection for UnixSocketConnection {
    async fn send(&mut self, msg: serde_json::Value) -> Result<(), String> {
        // 实现发送
    }

    async fn recv(&mut self) -> Result<Option<serde_json::Value>, String> {
        // 实现接收
    }

    fn id(&self) -> &str {
        // 返回连接 ID
    }

    async fn close(&mut self) -> Result<(), String> {
        // 实现关闭
    }
}
```

然后在 `run_server` 中使用：

```rust
let transport = Arc::new(WebSocketTransport::new());
run_server(transport, "127.0.0.1", 9800, token, executable, args).await?;
```

## 连接管理

`ManagedConnection` 提供以下功能：

### 自动重试

```rust
// 连接失败时自动重试，最多 10 次，间隔递增
conn.connect_with_retry("127.0.0.1:9800").await?;
```

### 心跳检测

```rust
// 启动心跳任务（30s 间隔）
let conn_clone = conn.clone();
tokio::spawn(async move {
    let _ = conn_clone.start_heartbeat().await;
});
```

### 状态追踪

```rust
let status = conn.status().await;
println!("connected: {}", status.connected);
println!("latency: {}ms", status.latency_ms);
println!("messages sent: {}", status.messages_sent);
println!("messages received: {}", status.messages_received);
```

## 性能

- **TCP JSONL** 比 WebSocket 少一层协议开销，但需要自己处理消息边界（`\n`）
- **broadcast channel** 支持多个订阅者同时接收事件
- **异步 I/O** — 基于 tokio，高并发性能优秀
- **零拷贝** — 消息直接序列化到 TCP 流，无中间缓冲

## 与 WebSocket 对比

| 特性 | TCP JSONL | WebSocket |
|------|-----------|-----------|
| 协议开销 | 低（仅 `\n` 分隔） | 中（帧协议） |
| 浏览器支持 | ❌ 需要代理 | ✅ 原生支持（`ws://host:port/`） |
| 认证/方法/结果 | 相同 | 相同（`authenticate` 仍在最前） |
| 加密 | 无 | `wss` 由监听器终结 TLS（`ws` 仍为明文） |
| 调试难度 | 低（nc/telnet） | 中（需要工具） |
| 心跳检测 | 应用层实现 | 协议自带 |
| 适用场景 | 服务间通信 | Web 客户端 |

## License

MIT
