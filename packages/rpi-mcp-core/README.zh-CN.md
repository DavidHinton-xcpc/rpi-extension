# rpi-mcp-core

[English](README.md)

面向 Rust 嵌入方的 MCP 客户端。一个 `McpRuntime` 实例拥有连接、请求关联、取消、资源订阅和更新队列。不同实例各自拥有状态，需要共用连接时显式传递 `Arc<McpRuntime>`。

## `mcp.json` 中的环境变量

HTTP `headers` 和 stdio `env` 的值可在任意位置引用 `$NAME` 或 `${NAME}`，变量名符合 `[A-Za-z_][A-Za-z0-9_]*`。例如，在运行 MCP 客户端的进程环境中设置 `DOCS_TOKEN` 和 `LOCAL_TOKEN`。

```json
{
  "mcpServers": {
    "docs": {"url":"https://docs.example.org/mcp", "headers":{"Authorization":"Bearer ${DOCS_TOKEN}"}},
    "local": {"command":"my-mcp-server", "env":{"API_KEY":"$LOCAL_TOKEN"}}
  }
}
```

运行时在每次建立连接时展开一次变量，包括探测和重连。已有连接继续使用原凭据。变量未设置或值不是有效 UTF-8 时，客户端会在发送请求或启动子进程前报错，仅指出变量名和对应的键。允许空值。解析文件或仅列出服务名（`mcp_list` 传入 `{"probe":false}`）无需凭据。URL、命令、参数和键名保持原样，不支持执行 `!command`。

仅选择可信配置文件和服务。文件可将环境变量值转发给远端或子进程。适配器仅在宿主授权项目资源时自动发现项目配置，显式指定 `configPath` 的调用者须自行确认文件可信。内存目标和底层传输 API 按原样使用值。为避免泄露凭据，子进程的 `env` 使用变量展开时，传输错误会省略服务的标准错误输出。

## MCP 2026-07-28

在单个服务配置中设置 `"protocolVersion":"2026-07-28"`，直连 URL 时每次请求都传该字段。内存目标可在发现前调用 `ConfiguredHttp::with_modern_protocol()` 或 `ConfiguredStdio::with_modern_protocol()`。切换协议后需要重新发现，省略配置时沿用旧版握手。

新版从 `server/discover` 开始，每次请求携带客户端元数据。HTTP 支持 JSON 和 POST SSE 响应，自动设置 `Mcp-Method`、`Mcp-Name` 和每个工具最多 128 个 `x-mcp-header` 参数头。无效标注会使该工具从目录中排除。代理可能看到这些参数，请避免记录敏感请求头。

通过 `call_with_input` 和 `resources_with_input` 传入用户表单回调。回调须响应取消，不能重入同一连接。最多继续 8 轮，每轮最多 16 个输入请求。每轮使用新请求 ID，只携带上一轮的状态和答复。无回调时不声明交互能力。

`resources` 支持 stdio 和 HTTP 订阅，每条连接最多 64 个监听器。客户端检查确认消息和订阅 ID，重建连接时恢复订阅。单条流结束后可重新订阅。工具参数、声明了模式的结构化输出及用户表单按 JSON Schema 2020-12 校验。仅解析文档内的 JSON Pointer，每份模式最多展开 40 层、访问 8192 个值，拒绝外部引用和循环引用。

## 选择 API

- 从配置或 URL 接入时，用 `list`、`call` 或 `resources`，并传入指定 `scope` 与 `cwd` 的 `CoreRequestContext`。
- 在内存配置工具服务时，用 `ConfiguredStdio` 或 `ConfiguredHttp`，先发现目录再调用。
- 方法会阻塞，调用者提供 `Control` 来管理截止时间和取消。结束使用时关闭连接，释放此运行时拥有的资源。

原生插件用这一库调用 MCP 工具和资源。`rpi-extcore` 用同一库为指定会话注册 MCP 工具。Streamable HTTP 工具路径支持 POST 的 JSON 或事件流响应。

```sh
cargo test --locked -p rpi-mcp-core
```

[配置与代码示例](README.md#ownership-and-request-context) · [MCP 客户端扩展](../rpi-mcp-adapter/README.zh-CN.md)
