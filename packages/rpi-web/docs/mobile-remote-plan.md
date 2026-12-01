# 移动端适配与远程连接：验收口径与部署边界（#308）

> 范围：`packages/rpi-web`（前端 `frontend/`、Android 壳 `android/`、README）。
> 基线 `github-main-base@317e1b8`。**本文只定口径，不改代码**：后续实现按
> 文末的 PR 切分独立提交，各自可验收。
> 文中所有尺寸/行为都是本机 2026-12-01 在 Chromium 设备模拟 + 源码走查下测得的，
> **未在真机（iOS / HarmonyOS / Android）复测**；真机结论以落地 PR 的实测为准。

## 1. 为什么是「回归 + 边界」，不是新功能

窄屏支持已经散落在多次合并里：#64（桌面 chrome 与会话导航）、#113（触屏项目
操作）、#185（移动端 fork）、#235（会话操作与移动会话 UX）、#166（Android 客户端与
受保护发布）、#91/#66/#68（移动 composer 不透明、slash 面板避让软键盘）、
#142/#153/#164/#166（浏览器全屏与刘海避让）、#152（窄侧栏版本徽章）、#290
（不建第二个 App 变体）。基线已包含全部这些修复（逐个 `merge-base --is-ancestor`
核实）。

因此「适配移动端」的目标是**在现有单页应用上验收窄屏闭环**，而不是新增移动端
构建变体、独立路由或第二套前端。

## 2. 窄屏验收口径

### 2.1 目标视口

| 区间 | 性质 | 口径 |
| --- | --- | --- |
| 360–767px | 必须可用 | 下表四项闭环全部完成；无横向溢出 |
| 768–1199px | 不破版 | 桌面布局降级可读；侧栏仍为常驻、inspector 为侧板 |
| ≥1200px | 桌面基线 | 现状，不在本 issue 范围 |

360px 是下限：现有 e2e 里最低的断言是 320px（`dev-web.spec.ts:13585`，只验证
移动端头部状态，不覆盖完整闭环）。360px 下实测度量条 `.composer-metrics` 可用
宽度 332px，再窄就要打掉 session work 指标；因此以 360px 为「必须闭环」的下限，
320px 仍然要求不破版。

### 2.2 四项闭环（360–767px 必须全部满足）

1. **读会话**：打开会话能看到 transcript，工具卡可展开，长代码不横向溢出
   （`.transcript`/`.message`/`.tool-card` 在 `styles.css:3147` 的 767px 媒体查询里
   已是 `width/max-width: 100%` 且 `.tool-card { overflow: hidden }`）。
2. **发消息**：软键盘下 Enter 是换行、*发送走图标按钮*（`isMobileViewport()`
   用 coarse pointer 或 UA 判定，`App.tsx:802`；已由
   `dev-web.spec.ts`「mobile composer keeps Enter and Shift+Enter as newlines」
   覆盖）。运行中发第二条走 steer/queue 入队，不丢弃草稿。
3. **切换项目/会话**：工具栏 `.mobile-session-switcher`（`App.tsx:6942`）打开移动
   会话面板；侧栏退化为抽屉（`styles.css:3199` 宽 280px，被 `workbench.css:457`
   改为 `min(300px, 85vw)`；390px 实测 300px）。`.sidebar.open` 与
   `.sidebar-backdrop` 控制开合（`App.tsx:6767`）。
4. **停止运行**：运行中主按钮是 Stop（`composerAbort`），触摸目标 ≥44px。
   注意现状：**按钮实际是 32×32px**（`composer-refinement.css:164` 的
   `.workspace .send-button` 覆盖了 `styles.css:3514` 的 36×36）。这是 PR-1 要修的
   第一项，本次不动。

### 2.3 窄屏下退化的面板

- **inspector（runtime/details/trace）**：`workbench.css:462` 与
  `styles.css:3521` 都把它变成全宽覆盖层（`position: fixed; inset: 56px 0 0`），
  `desktop.css:1814` 覆盖为 `top: 51px`。390px 实测：全宽 390px、`z-index: 30`、
  从工具栏底部 51px 开始，覆盖在 transcript 之上，关闭走面板内 Close。
- **execution trace**：`execution-trace.css:518` 同样是全宽固定层，工具栏入口保留。
- **workbench 项目文件**：`workbench.css:455` 全宽；splitter 在窄屏隐藏。
- **slash 面板**：`styles.css:4036` 限制到 `min(44dvh, 340px)` 并跟随
  `--slash-keyboard-max-height`，条目 `min-height: 44px`。

结论：窄屏不需要新面板，只需保证**入口可达**（工具栏/度量条/details 跳转）与
**返回路径存在**（Close / Escape / 返回最新消息）。

### 2.4 已知破版点（落地 PR-1 的候选清单）

| # | 现象 | 证据 | 建议 |
| --- | --- | --- | --- |
| 1 | 发送/停止主按钮 32×32px，低于 44px 触摸目标 | 实测 360/390/768px 均 32px；`composer-refinement.css:164` | 窄屏提到 44px（保持桌面 32px） |
| 2 | composer 文本域在窄屏是 14px，iOS 聚焦时会自动放大页面 | `composer-refinement.css:94` 的 `.workspace .composer textarea` 覆盖了 `styles.css:3506` 的 16px | 窄屏强制 16px，避免聚焦缩放 |
| 3 | 面板 `top` 起点有两套值（51px / 56px） | `desktop.css:1814`、`workbench.css:462`、`styles.css:3521` | 统一到工具栏实测高度，减少缝隙/遮挡 |
| 4 | 1440px+ 与 ≤1100px 的侧栏宽度会与 `--sidebar-width`（200–360px 可调）叠加 | `styles.css:3085`、`:3102`、`App.tsx:996` | 窄屏忽略自定义宽度（抽屉固定宽度），仅桌面生效 |

以上四项都是**回归修复**，不是新功能；每项都应配一条 360px 的 Playwright 断言
（触摸目标尺寸 / 计算后的 `font-size` / 面板 `top` 与工具栏一致 / 抽屉宽度）。

### 2.5 不在本 issue 范围

- 不做移动端专属路由、独立 bundle 或 React Native 客户端。
- 不改 Android 壳的连接协议（`android/README.md`：只加载 HTTPS 节点，不含前端
  bundle）。
- 不引入 PWA 离线缓存：`public/manifest.webmanifest` 已存在且**没有** service
  worker（全仓 grep `serviceWorker` 无命中），README「Install as a desktop app」
  也明确「installation relies on the manifest alone, so nothing is cached」。新增
  离线缓存属于独立需求。
- 不解决 #295 的工作区路径授权契约。

## 3. 远程连接（移动端 → 云服务器）边界

### 3.1 三档部署形态

| 档位 | 形态 | 现状支持 | 结论 |
| --- | --- | --- | --- |
| A | 自托管直连：`rpi --webserver` / `rpi-web --bind 0.0.0.0 --port 3030` + `RPI_WEB_PASSWORD` + `RPI_WEB_ALLOWED_HOSTS` | 已支持并写入 README「LAN and server access」 | **推荐**；局域网/内网 VPN 直接可用 |
| B | TLS 反代（Caddy/Nginx 终止 TLS，转发到 loopback） | 已支持：README 要求保留 Host、带 `X-Forwarded-Proto: https`、关闭 SSE 缓冲 | **公网部署唯一可接受形态**：必须同时开启 `RPI_WEB_PASSWORD` |
| C | 中继 / 账号体系（多租户、设备配对、托管域名） | **不存在** | 超纲，不在本 issue；需要单独的鉴权与多租户设计 |

要点：

- 认证是**一个共享密码**加 HttpOnly 会话 cookie（`RPI_WEB_PASSWORD`），没有账号
  体系，所有访问者共享同一组项目与会话（README 已明示）。移动端接入因此**不能**
  当作多用户服务。
- `allowedHosts` 只接受 `host[:port]`，拒绝 scheme/通配符（`config.rs:159-170`）。
  移动端用 IP 或域名访问时，必须把该 Host（含端口）加进列表，否则 403。
- Android 壳只接受 **HTTPS** 源（`android/README.md`），所以「手机 App 连云服务器」
  这一路径在形态 A 下不可用，需要形态 B 的 TLS 反代。
- 空闲回收：30 分钟无请求会释放 native host（README「Idle session timeout」，
  `sessionTimeoutSeconds` 可配）。手机锁屏后回来会走重开流程，不是数据丢失，但
  首次点开会慢一拍；这不是本 issue 要改的行为。

### 3.2 凭据与数据边界

- Web 密码、模型 API key 都只走服务端环境变量 / native 凭据配置；前端**不新增**
  任何凭据存储（README「Supply the Web access password and model API keys through
  environment variables…」）。
- 浏览器侧已有的本地存储只有 UI 偏好（语言、主题、草稿、`rpi-sidebar-width`、
  `rpi-session-drafts`），不含 token。
- TLS 反代终结后，浏览器到代理这一段必须 HTTPS；代理到 rpi-web 可走 loopback
  明文，但不要跨机明文转发。

### 3.3 弱网口径（与 #301 对齐）

已在基线的行为，不要在移动端 PR 里分叉：

- **只读 GET**：30s 响应超时 + 最多 3 次尝试、300ms 起指数退避
  （`api.ts:545-546`）；`ApiError`（服务器已明确应答）不重试，调用方 abort 立即
  生效。
- **写 POST/DELETE**：**不重试**（host 没有请求去重键，重放会重复 prompt / 重复
  入队）。唯一例外是 `/commands` 返回 404（host 已退休）时的「重开 host + 白名单
  命令重放一次」（`api.ts:673` `reopenHost`、`:700` `hostIsRetired`）。
- **SSE**：浏览器 `EventSource` 自动重连；404 时先探测 host 是否真退休再决定重开
  （`App.tsx:3642`），重开次数有上限 `MAX_REARMS = 3`（`App.tsx:371`）。
- 移动端特有的补充：标签页隐藏时保持探针会跳过（`App.tsx:3073` 起的
  `visibilitychange` 监听在可见时立刻补一次），锁屏回来能及时感知 host 退休。

## 4. 实施切分

| PR | 主题 | 交付物 | 验收 |
| --- | --- | --- | --- |
| PR-1 | 窄屏回归修复 | §2.4 四项 | 每项一条 360px Playwright 断言 + 真机复测记录 |
| PR-2 | 部署手册 | README「LAN and server access」补移动端一节（HTTPS 反代示例、allowedHosts 写法、Android 壳只接 HTTPS 的限制） | 文档评审；不改代码 |
| PR-3（可选） | 安装体验 | 评估是否加 service worker；**默认不做** | 单独 issue |

PR-1 必须先于 PR-3；PR-2 可与 PR-1 并行。

## 5. 未验证声明

- §2.2/§2.4 的尺寸来自 Chromium 设备模拟（360/375/390/768/1024px，2026-12-01
  实测），**没有在 iOS Safari、HarmonyOS 浏览器、Android Chrome 真机上复测**；
  软键盘弹出后的可视高度、`env(safe-area-inset-*)` 的实际值都可能不同。
- Android 壳的行为仅依据 `android/README.md` 与源码，未构建 APK 验证。
- TLS 反代形态只依据 README 现有说明，未在本机跑通一个公网反代。
