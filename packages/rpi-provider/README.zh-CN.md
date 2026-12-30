# rpi-provider

[English](README.md)

如果已有提供商配置，可直接查看 [安装和迁移](#安装升级与迁移)。排查凭据时先运行 `rpi auth check --provider <id> --json`，再选择对应提供商下的模型。英文版提供简明安装步骤，以下保留完整的提供商参考。

一个可安装的原生扩展包，统一维护 DeepSeek、小米 MiMo、Google Gemini、OpenRouter、OpenCode Go、WorkBuddy、llama.cpp、Proxy、Antigravity 和 OpenAI Codex。
只有一个 Cargo package、一个动态库和一个插件入口；供应商实现分别放在模块中。
核心继续保留 OpenAI / Anthropic 通用协议，CLI 不依赖供应商包。

| provider ID | 默认模型 | 认证声明 |
| --- | --- | --- |
| `github-copilot` | `gpt-5-mini` | GitHub.com 设备码授权 |
| `deepseek` | `deepseek-v4-pro`、`deepseek-flash` | 必须认证，`DEEPSEEK_API_KEY` |
| `google` | 6 个 Gemini 目录模型及 latest 别名 | 必须认证，`GEMINI_API_KEY` |
| `xiaomi` | MiMo V2.6 Flash、Pro、Pro UltraSpeed | 按量付费，`XIAOMI_API_KEY` |
| `xiaomi-token-plan-cn` | 同上 | 中国区，`XIAOMI_TOKEN_PLAN_CN_API_KEY` |
| `xiaomi-token-plan-sgp` | 同上 | 新加坡，`XIAOMI_TOKEN_PLAN_SGP_API_KEY` |
| `xiaomi-token-plan-ams` | 同上 | 欧洲，`XIAOMI_TOKEN_PLAN_AMS_API_KEY` |
| `mimo` | `mimo-v2.6-pro`、`mimo-v2.6-flash` | 按量付费，`MIMO_API_KEY` |
| `xiaomi_plan` | `mimo-v2.6-pro`、`mimo-v2.6-flash` | Token Plan，`XIAOMI_TOKEN_PLAN_API_KEY` |
| `openrouter` | `openrouter/auto` | 浏览器授权或 `OPENROUTER_API_KEY` |
| `opencode-go` | `kimi-k3` 等 33 个目录模型 | OpenCode Console 浏览器授权或 `OPENCODE_API_KEY` |
| `workbuddy` | `auto` 和登录时发现的模型 | 腾讯官方 Agent SDK，使用 WorkBuddy Code 中国区账号 |
| `llama-cpp` | `local` | 可匿名，可选 `LLAMA_CPP_API_KEY` |
| `proxy` | `default` | 可匿名，可选 `PROXY_API_KEY` |
| `antigravity` | `antigravity-gemini-3.8-flash` 等 6 个目录模型 | 必须认证，仅 OAuth 登录，无 API key 环境变量 |
| `openai-codex` | 11 个模型，包括 `gpt-6.3-astra` | 必须认证，仅 OAuth 登录，无 API key 环境变量 |

包名 `rpi-provider` 与 provider ID 不同。一次安装注册十六份目录，认证仍按 provider ID
隔离，不能借用 `OPENAI_API_KEY` 或其他供应商的 key。已有 models.json、auth.json 的
provider ID 不变，无需合并凭据。匿名目录就绪不代表本地服务已经启动，使用时指定 provider。

与上游 `@earendil-works/pi-ai` 1.6.0 的 provider 覆盖差距（纯目录缺口、待移植协议、
认证与宿主 ABI 限制、建议搬运顺序）记录在
[docs/provider-gap.md](../../docs/provider-gap.md)；该文只做分析，不改变运行时行为。

## 安装、升级与迁移

本包使用工作区精确固定的 `rpi-ai`、`rpi-plugin-sdk` 和 `rpi-extensions` **0.31.0**。

宿主支持插件生命周期时，每个 provider 注册独立复用一个惰性 runtime 和
最多 16 个 HTTP 客户端；不同请求的 key、请求头和 provider 实例仍然独立。
重载先取消请求并拒绝新请求，最后一个调用和字符串释放完成后再清理线程、卸载 DLL。
宿主 0.8.2 缺少这项可选能力时自动退回每请求资源，原有认证和推理功能继续可用。

`rpi-provider` 原名 `rpi-providers`。旧包从 0.1.2 开始发布到 crates.io 和 GitHub Releases。
新名称发布后，已有预编译安装可先执行 `rpi uninstall rpi-providers`，再安装 `rpi-provider`。
如果通过源码链接，先用 `rpi package unlink providers` 移除旧链接。迁移沿用已有的 `models.json` 和 `auth.json`。

`provider` 默认关闭；普通工具扩展无需启用，也不会因此引入 AI / HTTP 依赖。

安装（需要上述兼容宿主）：

```sh
rpi install rpi-provider
```

也可以显式指定 GitHub 预编译包：

```sh
rpi install rpi-provider --github pi-rust/rpi-extension
```

预编译安装使用 `rpi update` 升级、`rpi uninstall rpi-provider` 卸载。

在交互会话中输入 `/providers`，查看扩展支持的 provider ID、公司或维护方及推理 API 协议。该命令无需登录。

也可以在 `rpi-extension` 仓库根目录链接源码：

```sh
rpi package link rpi-provider --path packages/rpi-provider --debug
rpi --list-models
rpi auth login --provider deepseek
rpi auth check --provider deepseek --json
rpi --provider deepseek --model deepseek-flash
# 已设置 OPENROUTER_API_KEY 时
rpi --provider openrouter --model openrouter/auto
# 本地服务已运行时
rpi --provider llama-cpp --model local --base-url http://localhost:8080/v1
rpi --provider proxy --model default --base-url http://localhost:8080/v1
```

也可以直接设置相应环境变量。`auth check` 只检查本地就绪状态，不发网络请求。
默认凭据优先级仍由宿主管理：显式 `--api-key` → auth.json → models.json → 专属 env。
扩展为 `github-copilot`、`openai`、`openrouter`、`opencode-go`、`workbuddy`、`antigravity` 和 `openai-codex` 注册 OAuth 登录。

## 小米 MiMo

### 与原版 Pi 对齐的 Chat Completions 入口

新配置可按计费方式和区域选择 `xiaomi`、`xiaomi-token-plan-cn`、`xiaomi-token-plan-sgp` 或 `xiaomi-token-plan-ams`。四个入口分别读取自己的密钥。切换 ID 时请为新入口单独配置凭据。

```sh
rpi auth login --provider xiaomi
rpi --provider xiaomi --model mimo-v2.6-pro --thinking high
rpi auth login --provider xiaomi-token-plan-cn
rpi --provider xiaomi-token-plan-cn --model mimo-v2.6-flash --thinking off
```

四个入口使用 `openai-completions`，均提供 `mimo-v2.6-flash`、`mimo-v2.6-pro` 和 `mimo-v2.6-pro-ultraspeed`。内置模型支持文本和图片输入，思考档位为 `off` 和 `high`。请求通过 `thinking.type` 控制思考，省略 `reasoning_effort`。同模型的历史推理通过 `reasoning_content` 回传，没有推理时使用空字符串。按量付费价格采用 Pi 1.12.0 的估算值，订阅入口的美元估算为零，实际消耗以套餐为准。

### 保留的 Anthropic Messages 入口

按密钥类型选择对应的提供方。两个入口分别保存凭据，不能混用。

```sh
# 按量付费
rpi auth login --provider mimo
rpi --provider mimo --model mimo-v2.6-pro --thinking high

# Token Plan，默认中国区
rpi auth login --provider xiaomi_plan
rpi --provider xiaomi_plan --model mimo-v2.6-flash --thinking high
```

两个入口均使用 [Anthropic Messages](https://mimo.mi.com/docs/zh-CN/api/chat/anthropic-api-post)。
`mimo` 默认连接 `https://api.xiaomimimo.com/anthropic`，`xiaomi_plan` 默认连接
`https://token-plan-cn.xiaomimimo.com/anthropic`。新加坡或欧洲订阅用户请将 `models.json`
中的 `providers.xiaomi_plan.baseUrl` 设为 [Token Plan](https://mimo.mi.com/docs/zh-CN/tokenplan/Token%20Plan/quick-access)
提供的 Anthropic 地址，域名中的 `cn` 分别换成 `sgp` 或 `ams`。客户端会自动追加 `/v1/messages`。

内置模型支持思考、文本和图片输入。这两个入口默认启用 `compat.allowEmptySignature`，
同一提供方和模型的工具续轮会保留空签名 `thinking` 块，避免思考内容混入正文。
显式设置的兼容选项优先。使用自定义模型定义时，设置 `reasoning: true` 可请求思考。

## ChatGPT 订阅与 OpenRouter 登录

```sh
rpi auth login --provider openai
rpi auth check --provider openai --json
rpi auth refresh --provider openai
rpi auth login --provider openrouter
rpi auth check --provider openrouter --json
```

- `openai` 使用宿主已有的 OpenAI Responses 模型目录。浏览器完成授权后会跳转到 `http://127.0.0.1:1455/auth/callback`。即使浏览器提示无法连接，也请将地址栏中的完整 URL（包含 `?` 后的参数）复制到发起登录的终端。`openai-codex` 使用 `http://localhost:1455/auth/callback`，有独立的登录流程。扩展在 agent 目录保存安装级 UUID，并将 OpenAI 签发的客户端 ID 与 refresh token 一起保存在宿主凭据中。`rpi 0.31.0` 会在请求前自动续期。
- `openrouter` 使用浏览器显示的授权码换取账号下的 API key。可在 OpenRouter 授权页选择 key 的有效期和额度。key 到期或被撤销后可重新登录。 [OpenRouter OAuth 文档](https://openrouter.ai/docs/guides/overview/auth/oauth)
- 每次登录会替换同一 provider ID 已保存的凭据。用 `rpi auth login --provider <id> --no-extensions` 可手动保存 API key。也可以通过 `--api-key` 显式指定，或退出后用环境变量或 `models.json` 提供。`rpi auth logout --provider <id>` 移除本地凭据，账号侧的授权或 key 可在各服务的设置中管理。

## GitHub Copilot

```sh
rpi auth login --provider github-copilot
rpi auth check --provider github-copilot --json
rpi --provider github-copilot --model gpt-5-mini
```

使用具有 Copilot Chat 权限的 GitHub.com 账号，在 GitHub 页面输入设备码。rpi Web 会自动检查授权结果。
在终端中，可输入同一个设备码来检查授权。rpi 在短期 Copilot 令牌过期前续期。
初始目录提供通过 Chat Completions 调用的 `gpt-5-mini`，具体可用性取决于 Copilot 订阅和组织策略。

## OpenCode Go 登录

```sh
rpi auth login --provider opencode-go
rpi auth check --provider opencode-go --json
rpi --list-models opencode-go
rpi --provider opencode-go --model kimi-k3
```

打开登录命令给出的地址，在 OpenCode Console 确认设备码，选择已订阅 Go 的工作区，然后将同一个设备码粘贴回终端。也可设置该工作区的 `OPENCODE_API_KEY`，或使用 `rpi auth login --provider opencode-go --no-extensions` 保存 API key。

33 个目录模型来自 pi-ai 1.6.0 的聊天模型清单，统一通过 OpenCode Go 的 `/openai/v1/chat/completions` 路由。扩展使用 `rpi-provider` User-Agent，并把宿主会话 ID 作为 `x-opencode-session` 发送。模型可用性取决于工作区权限、地区和 OpenCode 当前的目录。 [OpenCode Go 文档](https://opencode.ai/docs/console/go/)

支持请求前 OAuth 续期的宿主会自动刷新。OpenCode Console 的 refresh token 每次刷新后都会轮换。并行运行多个共享同一凭据目录的进程时，可以使用工作区 API key。 [OpenCode OAuth 行为](https://docs.openclaw.ai/providers/opencode)

## WorkBuddy 中国区订阅

[腾讯定价说明](https://www.workbuddy.cn/docs/workbuddy/Pricing)确认 WorkBuddy 和 WorkBuddy Code 同账号共享积分。
在运行 rpi 的机器上安装 Node.js 22 和[官方 Agent SDK](https://www.codebuddy.cn/docs/cli/sdk)。SDK 自带 CLI，其他 provider 无需安装这项依赖。

```sh
prefix="${RPI_CODING_AGENT_DIR:-$HOME/.rpi/agent}/workbuddy"
npm install --prefix "$prefix" --ignore-scripts --no-audit --no-fund @tencent-ai/agent-sdk@0.3.322
rpi auth login --provider workbuddy
rpi --list-models workbuddy
rpi --provider workbuddy --model auto
```

如终端显示授权链接，请打开腾讯登录页，完成登录后在终端输入 rpi 显示的确认码。SDK 已登录时可直接完成绑定。
SDK 管理登录凭据，rpi 在 `auth.json` 保存账号绑定标识，并在 agent 目录的 `workbuddy/models.json` 缓存模型清单。
`rpi auth logout --provider workbuddy` 仅解除 rpi 绑定，保留 CLI 登录状态。切换账号或刷新模型清单时重新运行登录命令。
已运行的会话需要重载或重启才能看到新模型。`auto` 使用 SDK 默认模型，获取清单失败时仍可选择。

SDK 禁用内置工具，通过 MCP 仅暴露 rpi 工具，权限检查和执行由 rpi 负责。每个注册实例最多保留 16 个等待工具结果的请求，每个最多等待 5 分钟。
新请求和等待超时后的续接会把先前的文本和工具记录作为 JSON 放进用户消息重放，省略历史图片和思考块。用量显示 SDK 返回的 token 统计，实际积分消耗以 WorkBuddy 账单为准。

构建扩展后，可用同一 npm 目录运行离线测试。测试使用真实 SDK 和模拟 CLI，无需登录账号。

```sh
RPI_TEST_WORKBUDDY_SDK="$prefix" cargo test --locked -p rpi-provider --test workbuddy -- --ignored
```

## Antigravity 行为与登录

目录与路由改编自 [cortexkit/antigravity-auth](https://github.com/cortexkit/antigravity-auth)
（MIT，Copyright (c) 2025 Jens），许可文本见 `src/antigravity/LICENSE`。Pi 参考实现的请求
端点为 `https://daily-cloudcode-pa.googleapis.com`，模型上的 `baseUrl` 仍登记为
`https://cloudcode-pa.googleapis.com`；本包发送到 Pi 的实际端点。模型 `baseUrl` 若被覆盖，
请求与项目发现都改用该地址（测试与自建路由使用）。

登录使用 PKCE 授权 URL。宿主打印 URL 后，在浏览器完成授权，把回调地址或 code 粘贴回终端。
授权 URL 只带随机 `state` 与 S256 挑战，PKCE verifier 仅保存在进程内。粘贴的回调地址必须携带
本次登录的 `state`，否则直接拒绝且不发起网络请求；裸 code 使用最近一次发起的登录。每次登录
10 分钟内有效，最多保留 8 次未完成的登录，使用后（无论换取成功与否）立即失效：

```sh
rpi auth login --provider antigravity
rpi auth refresh --provider antigravity
rpi auth logout --provider antigravity
```

OAuth 客户端 ID 与密钥不随源码提供。构建时设置 `RPI_ANTIGRAVITY_OAUTH_CLIENT_ID` 与
`RPI_ANTIGRAVITY_OAUTH_CLIENT_SECRET`；或在运行时环境中设置同名变量（构建期值优先）。
两者缺一或为空时，`login`、`refresh`、`logout` 返回“未配置”错误，其他供应商照常加载。
发布流程从仓库 secrets 读取同名变量，缺失时只输出 `::warning::`，不会失败。

Antigravity 不支持 Gemini API key：Pi 的同一供应商同样只接受 OAuth access token（`stream.ts`
中 `Missing Antigravity OAuth access token`）。请求中的 `apiKey` 即宿主保存的 access，本包不读取
任何 API key 环境变量。登录与刷新保存的 access 为 `<access token>|<项目>`：项目是登录时发现的
Cloud Code 项目，发往 Google 的只有 token。流式请求直接使用绑定的项目，进程重启后不再发起项目
发现。没有 `|` 后缀的旧凭据仍按原有方式使用进程内缓存与项目发现；登录时已发现项目的旧凭据，执行
一次 `rpi auth refresh` 即可写入绑定。过期凭据不会在请求前自动刷新，需要先执行 `rpi auth refresh`。

## OpenAI Codex 行为与登录

目录与协议改编自 pi-ai（`@earendil-works/pi-ai`）的 `openai-codex` provider、`auth/oauth/openai-codex.ts`
与 `api/openai-codex-responses.ts`。请求端点为 `https://chatgpt.com/backend-api/codex/responses`，
协议为 `openai-codex-responses`（OpenAI Responses API，`store: false`、`stream: true`），
请求头携带 `Authorization: Bearer <access token>`、`ChatGPT-Account-Id: <account id>` 与
`OpenAI-Beta: responses=experimental`。模型上的 `baseUrl` 登记为 `https://chatgpt.com/backend-api`；
若被覆盖，支持 backend 根地址、以 `/codex` 或 `/codex/responses` 结尾的地址及尾斜线。
[内置目录](src/codex/catalog.json) 包含 `@earendil-works/pi-ai` 1.12.0 的全部 11 个 Codex 聊天模型，
仍以 `gpt-6.1-sol` 为首。实际可用性取决于 ChatGPT 订阅方案和分批开放进度。
当前 Codex 目录未移植上游的 `compat` / `inputLimits` 元数据，不能据此宣称支持这些额外限制。
Pi 的 WebSocket 传输与 zstd 压缩未移植，SSE 路径
使用相同线上协议。

从 localhost 打开 rpi Web 时，浏览器授权后由 rpi 在本机端口 1455 接收回调。远程访问 rpi Web 时，
在 ChatGPT 授权页输入设备码后，rpi 会自动检查授权结果。两种方式都可以切换到手动回填。

终端登录或手动回填使用 PKCE 授权 URL，粘贴回调地址或授权码完成交换；OAuth 客户端为 Pi 使用的公开
Codex CLI 客户端（`app_EMoamEEZ73f0CkXaXp7hrann`，`https://auth.openai.com`），无客户端密钥，
无需构建期配置。刷新令牌在每次刷新时轮换；OpenAI 不提供吊销端点，`logout` 成功移除本地凭据，
不发送远端吊销请求，也不撤销其他设备上的授权。`ChatGPT-Account-Id` 不单独存储：交换与刷新时校验 access token 的 JWT 声明
（`https://api.openai.com/auth` 的 `chatgpt_account_id`），请求时从 JWT 重新推导；没有该声明的
令牌在登录与请求两侧都会被拒绝。每次登录 10 分钟内有效，最多保留 8 次未完成的登录：

```sh
rpi auth login --provider openai-codex
rpi auth refresh --provider openai-codex
```

已有 `models.json` 若手动配置了 `openai-codex`，请将 provider 与模型的 `api` 改为
`openai-codex-responses`；推荐 `baseUrl` 为 `https://chatgpt.com/backend-api`，也兼容 `/codex` 与完整端点。
旧 `openai-responses` 配置会与扩展目录产生重复模型，导致 TUI 报 “Model … not found in catalog”。
也可删除冗余模型声明，直接使用扩展目录；保留 `auth.json` 中的 OAuth 凭据。

本地测试通过 loopback 服务覆盖目录与路由、PKCE、令牌交换与刷新（端点注入只在单元测试内部）、
Responses 请求体与 reasoning 映射、SSE 增量（文本 / 思考 / 工具调用）、取消、HTTP 错误中的
凭据与账号脱敏、生命周期与多账号隔离；运行方式：

```sh
cargo build -p rpi-provider --locked
cargo test -p rpi-provider --test codex
cargo test -p rpi-provider --lib codex
```

### Antigravity 测试

本地测试通过 loopback 服务覆盖目录与路由、PKCE、令牌交换与刷新（端点注入只在单元测试内部）、
项目绑定与重启后的流式请求、Gemini SSE 增量、取消、HTTP 错误、生命周期与凭据隔离；运行方式与其他供应商相同：

```sh
cargo build -p rpi-provider --locked
cargo test -p rpi-provider --test antigravity
cargo test -p rpi-provider --lib antigravity
```

如果之前分别链接了 DeepSeek、OpenRouter、llama.cpp 或 Proxy 包，先用
`rpi package unlink <原安装名>` 移除旧链接，再链接 `rpi-provider`。宿主在重复加载时会保留最先注册的 provider。

`rpi package unlink rpi-provider` 会移除整个集成包的源码链接。`/provider remove <id>` 只删除对应配置。
已链接包更新后重启或 `/reload` 生效；移除当前使用的包时，重载报错并保留旧会话。

## 开发结构

```text
src/lib.rs             # 唯一 export_plugin! 入口，登记所有模块
src/registration.rs    # 各模块共用 ABI 适配，复用 rpi_plugin_sdk::provider
src/deepseek.rs        # DeepSeek 目录、思考和工具续轮
src/mimo.rs            # 小米 MiMo Anthropic 兼容入口和历史回传
src/mimo/completions.rs # 小米 MiMo 按量与分区订阅 Chat Completions 目录
src/openrouter.rs      # OpenRouter 目录及 HTTP-Referer / X-Title
src/llama_cpp/         # 本地推理、模型查询、服务管理
src/proxy/             # 通用代理推理
src/antigravity/       # Antigravity 目录、Gemini 转换、SSE、项目发现与 OAuth
src/codex/             # OpenAI Codex 目录、Responses 转换、SSE 与 OAuth（ChatGPT 账号）
src/bin/rpi-llama.rs   # 原有本地服务管理程序
```

新增 provider 时添加模块，在 `src/lib.rs` 的登记列表加入它，在本 README 与测试中声明
对应模型 / 认证策略。不新增供应商 crate，不重复导出插件入口，不修改 CLI 的供应商表。
包内模块使用 `register_provider!` 生成请求适配，只有根模块调用一次 `export_plugin!`。
通用协议与 ABI 桥接留在核心库中，供应商策略留在本包。
桥接使用 `rpi-plugin-sdk` 的可选 `provider` feature，不再依赖独立的
`rpi-provider-runtime` crate；多供应商共用 `provider::register` 和 `provider::drive`，
OpenAI-compatible 协议复用 `provider::completions`。

llama.cpp 管理命令保持原有行为，构建入口改为：

```sh
cargo run -p rpi-provider --bin rpi-llama -- status
```

## DeepSeek 行为

默认目录按 `deepseek-v4-pro`、`deepseek-flash` 排序，保持原先默认 Pro 的行为。
端点为 `https://api.deepseek.com/v1`，目录上下文为 1,000,000 token，每次请求输出预设
16,384 token；后者是保守默认值，可通过 models.json 或请求 options 覆盖。
目录价格采用 2026-10-16 的峰时美元 / 百万 token 估值，非峰时账单可能较低，可覆盖 cost。

模型名、限制与价格依据 [首次调用](https://api-docs.deepseek.com/)、
[模型说明](https://api-docs.deepseek.com/quick_start/pricing/)。供应商调整时应同步更新本包目录。

`--thinking off` 显式发送 `thinking.type=disabled`；minimal / low 映射 low，
medium / high / xhigh 映射 high，max 映射 max。遵循宿主 options 约定：`None` 与 `Off`
均关闭思考；CLI 的默认 medium 映射 high，不依赖供应商隐含默认值。
自定义模型未声明 `reasoning` 或显式设为 `false` 时，也会发送关闭思考的字段，
避免服务端默认开启思考。
部分 `compat` 对象会补全 DeepSeek 默认值，并保留用户显式指定的字段和思考等级映射。
`supportsReasoningEffort: false` 会禁止发送 `reasoning_effort`；
`thinkingFormat` 控制思考开关字段。历史思考回传始终保留。
工具请求保留所有历史 assistant 思考块，包括上一轮没有调用工具的回答，避免续轮 400。
规则依据 [思考模式与工具调用](https://api-docs.deepseek.com/guides/thinking_mode/)。

用户端点和请求头由宿主私有执行绑定提供，本包不读取进程 key 或改回固定运行时端点。
请求头名称按不区分大小写的方式合并，覆盖或删除时不会保留旧名称的另一种大小写。
Rust Proxy 调用中，请求级 headers 优先于 ProxyConfig，后者优先于模型默认 headers；
显式 API key 的认证优先级保持不变。普通 metadata 的键仍区分大小写。
涉及包的 `/reload` 会重新绑定；移除当前包时保留旧会话并报错，先切换模型再卸载。

## 流超时与兼容配置

四个 Provider 共用 SDK 的 SSE 实现。总请求超时与流空闲超时独立生效：

- 宿主默认总请求超时为 600 秒，流空闲超时为 300 秒。
- `rpi --stream-idle-timeout 60` 将空闲超时设为 60 秒；`0` 禁用空闲检测。
- `~/.rpi/agent/settings.json` 中可持久化 `"streamIdleTimeout": 60`，命令行优先。
- 心跳和未完整解析的帧，只要收到非空字节就刷新空闲计时；带事件名但无数据的
  心跳和空数据帧会被跳过。卡住后产生可重试错误。
- Rust 调用方使用 `SimpleStreamOptions.stream_idle_timeout`；Proxy 的配置超时只在
  请求未指定 `timeout` 时作为回退。llama.cpp 管理操作的超时与推理超时分别设置。

`models.json` 支持 `thinkingFormat: "deepseek"` 和
`requiresReasoningContentOnAssistantMessages: true`；原生
`requiresReasoningContent` 与别名并存时，以原生字段为准。未知字段和非法类型由宿主
在补齐扩展 API 默认值后报告，避免配置被静默忽略。

## 离线验证

在仓库根目录执行；必须先 build 真实动态库，缺少产物会失败，不静默跳过：

```sh
cargo build -p rpi-provider
cargo test -p rpi-provider
```

测试实际加载 DLL / so / dylib，覆盖：首个正文增量到达后服务端才继续发送的 SSE 门控、
中文 UTF-8 跨块、thinking 与 usage、响应未结束时取消、HTTP 401、唯一终态、思考开关，
以及工具调用 → 工具结果 → 回答 → 新用户轮次的完整历史回传。

宿主联调使用已发布的 0.31.0 CLI（也可检出 `v0.31.0` 构建），再设置路径显式执行：

```powershell
$env:RPI_TEST_CLI = 'C:\path\to\pi-rust\target\debug\rpi.exe'
cargo test -p rpi-provider --test host --locked -- --ignored --nocapture
cargo test -p rpi-provider --test reliability --locked -- --include-ignored
```

该测试使用隔离的临时配置与本地 SSE 服务，验证目录、禁用扩展、默认模型、认证来源、
OpenAI key 隔离、端点 / 请求头覆盖和实际 CLI 推理，不访问 DeepSeek 服务。
`reliability` 另覆盖四个 Provider 的流空闲超时、心跳与分帧、取消、禁用、独立总超时、
兼容字段和思考历史，以及实际宿主通过扩展重试卡住的 SSE 请求。
新增测试通过真实动态库验证四个 chat Provider 与 Antigravity、OpenAI Codex 的连接复用、
跨请求凭据隔离、生命周期取消、
关闭后拒绝请求和客户端配置错误；旧宿主回退另使用正式发布的 0.8.2 CLI 验证。
PR 工作流在 Linux、Windows、macOS 上执行这些离线检查，并验证宿主重载时将
配置警告返回界面，不直接写入正在使用的终端。

## 可选真实 API 验证

先在当前进程配置自己的 `DEEPSEEK_API_KEY`，再运行：

```sh
cargo test -p rpi-provider --test streaming live_deepseek_extension_stream -- --ignored --exact --nocapture
```

此测试消耗额度，默认 ignored，最多请求 1,024 输出 token、不重试、超时 45 秒，
要求多个正文增量。不要将 key 写入源码、配置示例、日志或快照。

Rust 调用方从原核心入口迁到 `rpi_provider::deepseek::DeepSeekProvider::new(api_key)`；
该构造函数不读取环境变量。接入标准见
[Provider 接入规范](https://github.com/bigfish1913/pi-rust/blob/feature-stream-porider/docs/extensions/provider-integration.md)。

### Shared library images

The bundle exports `rpi_plugin_shared_sessions_v1` for the shared-image Host,
which provides the plugin lifecycle callback. The SDK owns streaming runtimes
and HTTP pools per provider registration. Antigravity and Codex also bind their
pending PKCE attempts and upstream conversation metadata to that registration.
Antigravity keeps its access-token bridge and project discovery with the same
owner. OAuth workers join before their callbacks return. Shutdown stops new
work, cancels streaming and joins runtime tasks before the registration state
is removed. Older hosts without lifecycle hooks use the standard entrypoint,
per-request runtimes and the legacy per-image vendor state.
