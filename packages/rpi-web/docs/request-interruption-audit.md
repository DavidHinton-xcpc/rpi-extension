# 中断路径审计：会话/任务为何断，哪里能安全重试（#301）

> 范围：`packages/rpi-web/frontend/src`（浏览器侧）。
> 基线：`github-main-base` @ `317e1b8`（2026-12-01 GitHub main）。
> 行号对应本分支改动后的文件；改动只有一处（见文末），策略未变。

## 请求面：两套入口，一个策略

`src/api.ts` 里发 HTTP 的地方分成两类，**共用 `withReadRetry()`（`api.ts:588`）**：

1. `request<T>()`（`api.ts:625`）—— JSON 读写。所有 `/api/v1` 的 JSON 流量都走它；
2. `download` / `document` / `image`（`api.ts:857` / `886` / `915`）—— 返回不透明字节（blob），
   调用方自己消费响应体，经 `readBytes()`（`api.ts:619`）走同一个策略。

`withReadRetry()` 的规则：

- 只有 **GET**（`init.method` 缺省或 `GET`）获得 **30s 响应超时**（`READ_TIMEOUT_MS`）与
  **最多 3 次尝试、300ms 起指数退避**（`READ_RETRY_ATTEMPTS` / `READ_RETRY_BASE_DELAY_MS`）；
- 只对**传输层失败**重试（`fetch` 在拿到任何服务器应答前 reject，含响应超时）；
- `ApiError` 是服务器的明确应答 → 不重试；调用方自己的 `AbortSignal` 触发 → 立即抛出；
- POST / DELETE / PATCH 一律只跑一次。

唯一的另一条重放路径是 `commandData()`（`api.ts:747`）对 **404**（host 已退休）做的
「重开 host + 重放一次」，且只对 `REPLAY_SAFE_COMMANDS`（`api.ts:668`）白名单生效。

`/tts`（`api.ts:1006`）自带 POST 语义且调用方已有自己的重试循环，不走这条策略，保持原样。

## 中断路径清单与幂等性结论

| # | 路径 | 触发 | 现有恢复机制 | 可否自动重试 |
|---|---|---|---|---|
| 1 | JSON 读（GET）瞬时失败 | 弱网、代理抖动、响应超时 | `withReadRetry`：3 次尝试 + 指数退避 | **可**（幂等） |
| 2 | 字节读（`/image`、`/document`、`/download`）瞬时失败 | 同上 | 同 `withReadRetry`，经 `readBytes` | **可**（幂等，本分支补上） |
| 3 | 命令 POST 瞬时失败（连接重置/代理 5xx/超时） | 弱网、代理抖动 | 无。`commandData` 只处理 404 | **不可**：host 无请求去重键，重放 `prompt` / `queue_message` 会产生重复副作用 |
| 4 | 命令 POST 返回 404（host 退休/idle 回收） | bridge 回收空闲 host | `commandData`：`reopenHost()`（`api.ts:697`）+ 白名单命令重放一次 | 已处理，白名单外不重放 |
| 5 | SSE 断流（idle EOF、代理断开） | 长时间无事件 | `EventSource` 自带重连；`App.tsx:3624` 的 `onerror` 先探测 host 是否真退休再决定 UI 状态 | 浏览器已重试，应用层不重复包 |
| 6 | SSE 404（host 被退休后流再也打不开） | 退休 + 探测 | `App.tsx:3642`：`hostIsRetired()` 探测 → 必要时 `openSession()`；`MAX_REARMS = 3`（`App.tsx:371`）为上限，流成功打开即重置 | 已处理 |
| 7 | 上传文件失败 | 弱网 | 无自动重试；UI 报错 | **不可**（FormData 非幂等，重传代价大） |
| 8 | 页面刷新后恢复 | 用户刷新 | URL 状态 + 会话恢复流程，非重试范畴 | 不适用 |
| 9 | 登录 401 | 凭据过期 | 跳登录页 | **不可** |

## 本分支改动

`image` / `document` / `download` 三个字节路由原来直接 `fetch()`，**在这条策略之外**：
既没有响应超时，也没有传输层重试。断链时 `FilePreview` 直接落到
「文件读取失败 / Failed to fetch」，用户只能手动点「Retry」。

改动：把三处 `fetch()` 换成 `readBytes()`（`api.ts:619`），复用同一条只读策略；
错误映射与响应体处理仍留在调用方，`ApiError` 与 MIME/尺寸校验失败都不重试，
所以服务器应答照旧只返回一次。

> 会改变状态的 POST（`prompt`、`queue_message` 等）刻意不动：host 侧没有请求去重键，
> 盲目重试会产生重复 prompt / 重复入队，比「报错让用户重发」更糟。

## 未验证 / 边界

- 超时只覆盖到「响应头到达为止」，不限制响应体传输时长；大文件下载不会因 30s 被判失败。
- 响应体传输中途断开（已收到 200，body 读到一半断）**不重试**：此时
  `readBytes()` 已经把 `Response` 交回调用方，重放决策在调用方手里。
- `TypeError: Failed to fetch` 也可能由 CORS/服务宕机引起；对 GET 重试最多多花约 900ms，
  无害但不区分根因。
- SSE 的重连节奏由浏览器内置策略控制（Chrome 默认约 3s 起），本审计不建议在应用层再包
  一层重试——那会造成双重重连。
