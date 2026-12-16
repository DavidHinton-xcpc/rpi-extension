# rpi-mcp-server

[English](README.md)

将原生 rpi Agent 提供给 MCP 客户端。`rpi-mcp-bridge` 支持 stdio 和 Streamable HTTP，`rpi --mcp` 是原生扩展的 stdio 入口。

## 启动桥接进程

客户端配置 stdio 时直接启动 `rpi-mcp-bridge`。通过 HTTP 连接时先启动监听器，再将客户端指向 `/mcp`。

```sh
rpi-mcp-bridge --http 127.0.0.1:8080 --cwd /path/to/workspace
```

非回环地址需要 `--token`。远程部署可由 TLS 代理保护连接，用 `--allow-origin` 配置浏览器来源。`/mcp/ws` 是私有 WebSocket 接口，标准 MCP 客户端使用 stdio 或 `/mcp`。

## MCP 2026-07-28

stdio 和 HTTP 自动识别新版请求。每次请求在 `params._meta` 中携带 `io.modelcontextprotocol/protocolVersion` 和 `io.modelcontextprotocol/clientCapabilities`，可直接调用 `server/discover`、工具和资源接口。无需 `initialize`。可缓存结果标记为私有，`ttlMs` 为 0。

HTTP 每次 POST 只发送一个请求，提供与正文一致的 `MCP-Protocol-Version`、`Mcp-Method` 及调用工具或读取资源时的 `Mcp-Name`。普通请求返回 JSON。发现和列表无需启动原生进程。每次工具调用或资源读取独占一个短期原生进程，受 `--max-sessions` 限制，不分配 MCP 会话 ID。需要跨 HTTP 调用延续对话时请使用旧版模式。原生对话框等待答复时会保留对应进程，直到收到应答或超时。

`subscriptions/listen` 先确认支持的资源 URI，再按订阅 ID 推送变更通知。HTTP 使用 POST SSE，不提供重放 ID。监听器向订阅方发送资源失效通知，不传输对话内容。每次读取使用当前请求的原生上下文。关闭 HTTP 响应流即可取消，stdio 通过 `notifications/cancelled` 指定订阅 ID。

客户端声明 `elicitation.form` 后，可应答的原生对话框会返回 `input_required`。客户端用新的 ID、原参数和客户端元数据继续 `tools/call`，原样回传 `requestState`，并在 `inputResponses` 中按表单 ID 提供应答。服务端只恢复一次原操作。请保护该随机凭据，对话框超时后它会失效。未声明表单能力时，原生对话框默认拒绝。

## 旧版会话与恢复

HTTP 客户端在 `initialize` 后保留响应的 `Mcp-Session-Id`，后续请求携带它。SSE 流可以通过 `Last-Event-ID` 恢复已有响应，过期或未知的游标会明确返回错误。`DELETE /mcp` 结束会话。

同一个调度器处理工具、资源、进度和取消。原生进程和运行结算由 `rpi-extcore` 管理。通过资源读取获取消息或会话状态。

[详细部署和客户端配置](../../docs/mcp-server.md) · [HTTP 接口表](README.md#http-and-websocket)
