# rpi-mcp-adapter

[English](README.md)

在原生 rpi 使用 MCP 服务公开的工具和资源。支持子进程 stdio 和 Streamable HTTP。扩展负责工具注册、会话上下文和结果呈现，连接与资源订阅由 `rpi-mcp-core` 管理。

宿主支持结构化工具结果时，CodeMode 可以直接读取子工具的 `structuredContent`。
适配器仍保留原有文本和 `details.mcpResult`。需要脱敏时，请分别检查这三处数据。

`mcp_call` 和动态 MCP 工具每次最多接收 4 张图片，所有图片的 base64 `data` 合计最多 4 MiB。超限时适配器只返回简短错误，不把原始结果写入 `details`，也不会自动重试。可要求工具返回更少或更小的图片，或改为返回文件路径。再次调用前请确认上一次操作是否已生效。支持 pi-rust #821 的原生宿主负责跨轮请求中的旧图片处理，`RPI_MAX_REQUEST_BYTES` 可设为正整数字节数，默认 100 MiB。

## 配置和调用

在授权使用项目资源的工作区内创建 `.rpi/mcp.json`。也可用 `RPI_MCP_CONFIG` 指定文件，或在请求里传更优先的 `configPath`。

可信配置文件中的 HTTP `headers` 和 stdio `env` 支持 `$NAME` 或 `${NAME}`，例如 `"Authorization": "Bearer ${DOCS_TOKEN}"`。扩展在建立连接时读取变量，变量未设置会在本地报错。只需查看名称时可调用 `mcp_list` 并传 `{"probe":false}`。

```json
{"mcpServers":{"local":{"command":"node","args":["server.js"]},"remote":{"url":"http://localhost:8931/mcp"}}}
```

对支持 [MCP 2026-07-28](https://modelcontextprotocol.io/specification/2026-07-28) 的服务，按服务设置 `protocolVersion`。以下示例需要已安装兼容的桥接程序，并单独启动 HTTP 监听器。

```json
{"mcpServers":{"local":{"command":"rpi-mcp-bridge","protocolVersion":"2026-07-28"},"remote":{"url":"http://127.0.0.1:8080/mcp","protocolVersion":"2026-07-28"}}}
```

直接传 `url` 时，每次调用 `mcp_list`、`mcp_call` 或 `mcp_resource` 都要传 `"protocolVersion":"2026-07-28"`。指定服务名时以配置文件为准。新版从 `server/discover` 开始。工具调用和主动读取资源时，服务可以通过 `input_required` 请求表单输入。宿主显示服务名称和表单内容。多字段表单用 JSON 对象填写，可在发送前修改、拒绝或取消。请勿填写凭证。没有可用界面或会话已切换时，扩展会取消输入。扩展只声明表单能力，不会打开 URL、代为采样或公开本机根目录。

新版 stdio 和 HTTP 都可通过 `mcp_resource` 订阅指定 URI，收到 `subscriptions/listen` 确认后才返回成功。取消订阅时，stdio 按请求 ID 发送取消通知，HTTP 关闭对应响应流。旧版订阅仅限 stdio，需要旧版握手时省略 `protocolVersion`。`mcp_request` 保持原有的原始诊断行为。

用 `mcp_list` 查看配置、工具名或指定工具的签名。`probe: false` 只列配置而无需启动服务。知道工具名时直接用 `mcp_call`，并检查结构化结果。

```json
{"server":"local","tool":"list_items","arguments":{}}
```

示例中的工具名需替换为服务实际公开的名称。`mcp_resource` 管理 `list`、`read`、`subscribe` 和 `unsubscribe`。受支持的宿主可用 `mcp_forget` 让先前的工具 schema 从当前模型上下文中过期。`mcp_request` 用于兼容或诊断，直接发送 HTTP JSON-RPC。

扩展在校验目标和操作要求前，会将以下情况视为未提供：`server`、`url`、`configPath`、`protocolVersion` 或 `mcp_forget` 的 `tool` 为 `""`；`offset` 或 `retainSchemaTurns` 为 `0`；`tools` 为空数组或只含空字符串。原生宿主会删除 schema 不接受 `null` 的可选字段中的 `null` 值。扩展不会更改 `uri`、发往服务端的 `arguments` 或原始 JSON-RPC 的 `params` 和 `id`。

[连接库](../rpi-mcp-core/README.zh-CN.md) · [配置搜索顺序](README.md#configuration-and-discovery)

## 按服务启用动态工具

普通工作区构建仍使用 SDK 0.31.0 和五个固定工具。试用动态注册时，将 `native` 指向含 `replace_live_tools` 的 pi-rust 源码目录，从扩展仓库根目录构建配套宿主和插件。构建脚本在新目录中生成独立清单和锁文件。

```sh
cargo build --manifest-path "$native/Cargo.toml" -p rpi-cli
out=$(mktemp -d "${TMPDIR%/}/mcp-live.XXXXXX")
python3 packages/rpi-mcp-adapter/build-live.py "$native" "$out/plugin"
plugin="$out/plugin/target/debug/librpi_mcp_adapter.dylib"
python3 packages/rpi-mcp-adapter/tests/live_native_smoke.py "$native/target/debug/rpi" "$plugin"
python3 packages/rpi-mcp-adapter/tests/live_native_smoke.py "$native/target/debug/rpi" "$plugin" --deferred
```

Linux 使用 `.so`，Windows 使用 `rpi_mcp_adapter.dll`。用 `--extension` 加载产物。在宿主选定的 MCP 配置中为可信服务设置 `"exposure":"direct"`。例如 `demo` 服务提供 `echo`，用 `mcp_list` 或 `mcp_call` 指定 `server` 完成发现后，后续运行可直接调用 `mcp__demo__echo`，只需传入原工具的参数。

默认按需启动服务。临时探测、其他配置文件和直接 URL 不触发发布。省略 `exposure`、设置 `fixed` 或 `hidden` 时继续使用固定入口。工具授权用 `toolPolicy` 控制。旧宿主、精确资源会话和工具白名单沿用原有限制。

按需加载时设置 `"exposure":"deferred"`。指定服务完成发现后，模型可调用 `tool_search` 并传入 `{"query":"mcp__demo__echo","limit":1}`。匹配的参数定义从下一次模型请求起生效，本次运行结束后清空。工具白名单需同时允许搜索入口和目标工具。被停用或策略拒绝的工具不会出现在搜索结果中。

每个服务的目录增删和修改作为一批提交，未变化的工具保留原令牌。每会话最多 128 个动态工具，定义单项最多 64 KiB、合计最多 512 KiB。超限会拒绝整批，同一连接的旧目录保持不变。旧宿主缺少批量接口时沿用固定入口。

只发布名称无歧义且参数为对象的工具。完整名称最多 64 字节，只含英文字母、数字、下划线和连字符。跳过包含双下划线或以下划线结尾的服务名，以及声明 `__rpi` 参数或顶层 `x-rpi-` 字段的工具。

插件每 250 毫秒检查一次已观察到的目录变化，处理 stdio 和 HTTP 响应中的 `list_changed`。关闭连接或检测到断线后撤销工具。每次调用会核对配置、策略、连接实例和签名。更新成功后旧令牌失效。宿主拒绝更新时保留原注册，远端签名已变的调用仍会被拒绝。过期调用不会自动重连或重试。

在支持临时授权的精确资源 `default` 会话中，首次指定服务发现会提交名称申请。到本机 WorkrPi 会话能力概览核对并允许所需名称，手动模式下再次运行 `mcp_list`。插件仅发布获准的子集，撤销后旧令牌不能复用。`only` 和 `none` 保持封闭。撤销动态名称不改变固定调用入口的 `toolPolicy`。在上述回环脚本中添加 `--exact` 可分别验证直接和按需模式。

## 只通过 CodeMode 调用动态工具

加载配套 `rpi-codemode` 和动态版 MCP 插件，明确选择 `"exposure":"codemode"`。旧版本可能保存了这一兼容值，升级前请核对。若仅需固定入口，删除 `exposure` 即可。固定的 `mcp_call` 继续由 `toolPolicy` 独立控制。

```json
{"mcpServers":{"demo":{"command":"node","args":["server.js"],"exposure":"codemode"}}}
```

发现后，顶层 `codemode` 程序可用 `tools.list()` 查看目录，用 `await tools.call('mcp__demo__echo', {value: 'hello'})` 调用工具。模型常规工具列表、`tool_search` 和其他程序均不能直接使用这些专用工具。白名单需同时允许入口和目标。每次调用都经过宿主校验、审批和 MCP 策略检查。

在扩展仓库根目录执行以下回环测试。`native` 和 `plugin` 沿用上面的本地构建。还可以单独测试 `--restricted`、`--mixed` 和 `--missing`。

```sh
cargo build --locked -p rpi-codemode --lib
python3 -B packages/rpi-mcp-adapter/tests/codemode_smoke.py "$native/target/debug/rpi" "$plugin" target/debug/librpi_codemode.dylib --exact --automatic
```

## 自动发现、重连和配置热更新

在宿主选定的 `mcp.json` 中为可信服务单独开启 `autoDiscover`，例如

```json
{"mcpServers":{"docs":{"url":"https://docs.example/mcp","exposure":"deferred","autoDiscover":true}}}
```

需要动态版插件和支持 `liveDiscovery` 的宿主。开关默认为关闭，仅布尔值 `true` 生效。服务须启用，模式须为 `direct`、`deferred` 或 `codemode`（需启用兼容的程序入口），且会话须允许 `mcp_list`。项目配置还需显式 `--approve` 或已保存的信任决定。模型传入的临时文件路径或 URL 不能开启后台发现。开启前请核对本地命令、工作目录、环境变量、HTTP 地址和请求头。

未明确批准项目时，用户级配置的自动 stdio 服务默认在配置目录启动，拒绝在未批准的项目目录内自动启动。前台显式发现保留原工作目录规则。撤销 `mcp_list` 后，下一次授权检查会关闭自动连接。

发现在线程中异步执行，首轮模型请求可能早于工具目录就绪。精确资源 `default` 会话仍需逐项确认，自动模式会在授权更新后重新提交获准的工具。`only` 和 `none` 继续封闭。

观察线程在网络操作之间约每秒检查一次配置，文件上限 1 MiB，每个插件实例最多自动管理 64 个服务。仅修改工具策略会复用连接。更新地址、启动参数或暴露方式时重新发现。删除配置、写入无效 JSON、停用服务或关闭自动发现都会退出相应自动连接。用 `mcp_list` 执行 `action: "close"` 后暂停自动重连，直到再次成功指定该服务发现或调用，或重启宿主。

检测到断线后按 1、2、4、8、16、32、60 秒逐步延长重试间隔，稳定运行 30 秒后恢复初始间隔。仅恢复连接和工具目录，绝不重放可能已产生副作用的 `tools/call`。后台初始化和读目录各自最多等待 5 秒。HTTP 连接在收到错误时检测断线，不主动发送心跳。

在上述回环脚本中加入 `--automatic`，可配合 `--deferred`、`--exact`、`--restricted` 或 `--project-trust ambient`、`--project-trust approved` 验证各场景。
