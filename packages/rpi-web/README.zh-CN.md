# rpi-web

[English](README.md)

在浏览器中使用原生 `rpi` Agent。工作区提供项目和会话管理、流式对话、工具提问、Markdown、文件预览和 Git 差异。项目文件及模型凭据由运行服务的机器提供。

## 安装和启动

配置原生 `rpi` 的模型和凭据，在目标项目目录执行以下命令。启动后打开终端显示的 URL，默认监听 `127.0.0.1:3030`。

```bash
rpi install rpi-web --github pi-rust/rpi-extension
rpi --webserver=init
rpi --webserver
```

`=init` 创建 `.rpi/web.json`，保留同名已有文件。可用 `rpi --webserver=/path/to/web.json` 显式加载配置。`--web` 是兼容别名。`--port` 和 `--bind` 可以临时覆盖监听设置。独立程序也支持相同的项目配置和内置前端。

```bash
rpi-web --project /path/to/project --rpi-bin /path/to/rpi --port 3031
rpi-web --config /path/to/web.json
```

默认按内置值、全局配置、项目 `.rpi/web.json`、命令行选项的顺序覆盖。全局配置通常在 `~/.rpi/agent/web.json`，也受 `RPI_CODING_AGENT_DIR` 影响。配置里的相对路径以配置文件所在目录为基准，因此项目配置中可用 `"project": ".."`。额外项目可加入 `projects`，也可用 `projectsRoot` 指定浏览器创建项目的管理目录。使用 Git 功能时让服务进程能在 `PATH` 中找到 Git。

`readRoots` 可把文件预览扩展到额外的只读目录，且默认开启：未配置时，每个项目的父目录会成为一个只读根，因此 Agent 创建的旁路检出（例如 `git worktree add ../name`）可直接预览。写入 `"readRoots": []` 可关闭该行为，只保留项目与已注册 Git worktree；也可以显式列出需要的目录。默认值不会包含文件系统根、服务用户主目录及其祖先目录和系统临时目录。敏感路径（`.git`、除浏览器上传外的 `.rpi`、`.env*`、`node_modules`、`target`、`.deploy`）在任何根下都不可读；额外根只用于读取、列目录、预览和下载，上传及其他写操作仍限制在项目目录内。

## 对话、运行明细和文件

- 合并展示工具消息时，摘要会按扩展类别显示调用次数。展开后可逐项查看参数和结果。
- 上传文件时，附件图标周围的进度环显示当前文件的上传进度。
- 从项目列表新建会话。用 Ctrl / Cmd + K 搜索会话，用 Ctrl / Cmd + F 搜索当前对话。左侧提问时间线可查看已加载消息，兼容宿主还支持分页查看历史。使用 **回到最新消息** 返回实时对话。
- 会话行悬停时会出现 `…` 会话操作菜单；搜索会话窗口里的每一行提供同一个菜单。活跃会话给出完整的会话管理项，已归档会话只给出 **恢复会话** 和 **永久删除**（其余改动对已归档会话无效）。
- 在 **设置 → 底部指标显示** 中切换缓存命中、上下文和会话工作时长等指标，默认显示缓存命中、上下文与会话工作时长。**明细** 入口始终可用，可查看用量、模型设置和折叠的诊断信息。会话工作时长会累加本会话已记录的各轮原生运行时长（含已滚出加载窗口的轮次），正在运行时再加上从 `get_history` 拿到的原生起始时间；时长查询接口按固定字节预算增量索引并保留游标，不会每次刷新都重扫会话记录。隐藏该指标后不会再发查询。宿主不支持时长查询时显示 **—**，而不是按零计。助手消息结束时会刷新原生上下文估算。宿主缺少估算时，Web 可根据最近助手消息的用量和已知模型窗口显示上下文。
- 在工具栏打开 **切换项目文件面板**，可查看文件源码和 Git 差异。打开 `.md`、`.markdown` 或 `.mdx` 文件后点击 **预览排版**，可查看与消息文件链接相同的只读 Markdown 预览。用 **查看源码** 切换到带行号的文本。预览中的相对链接和图片以该文件所在目录及检出目录为基准。
- 消息中的项目文件链接也可打开只读预览，支持源代码、Markdown、常见栅格图片、HTML、PDF 和 `.xlsx`。部分 Office 文件可下载后用桌面程序打开。服务端检查项目、只读根与 worktree 范围、敏感路径和文件大小。截图等栅格图片上限为 20 MiB，文档和下载上限为 40 MiB。在 iOS 和 iPadOS 上，浏览器会先把附件下载为 blob 再交给 Safari，使「文件」中保存的文件名保留完整 Unicode；其他客户端（含 Android WebView）仍直接使用附件 URL。不在任何可读根内的路径仍显示为链接，点击复制路径并在提示中说明无法预览。
- **相关文件** 标签列出本会话实际读取、写入或编辑过的路径（包括 worktree 与只读根），离线会话也可查看；不可预览的路径仍会列出并标注「不可预览」。
- 支持能力的宿主可用 `/compact` 压缩上下文。中断后可通过 **继续** 或 `/continue` 提交恢复操作，具体行为取决于原生宿主的能力和会话状态。
- 原生提问（`ask_user`）和权限确认**占据输入框的位置**，既不叠在输入框上方，也不遮挡整个窗口：卡片画在同一列槽位里，对话区高度不变，无需翻页或滚动就能看到卡片，填写框就出现在平时打字的地方。等待回答时仍可继续阅读和滚动上下文、打开设置、切换会话；手机沉浸模式下输入框被隐藏，但这个槽位保持可用。
- 卡片只有**三种形态**：单选（最多 5 项 + 一个填空）、多选（最多 6 项 + 一个填空）、纯填空。权限确认仍是一次点击。所有问答题都带同一个填空框和同一组 **取消 / 提交**，不再有 confirm、editor、overlay 等额外形态。过长的背景文本只在自己的区域内滚动，卡片本身不翻页。
- 输入方式与输入框一致：**Enter 发送，Shift+Enter 换行**；触屏键盘没有 Shift，保留换行。提问工具设置了 `timeout` 时，卡片会显示该截止时间的**实时倒计时**，不会让即将过期的问题看起来可以无限等待。提交、取消和权限确认发回的原生答案结构不变。

## 服务访问和数据

- 远程访问时配置监听 IP、`RPI_WEB_ALLOWED_HOSTS` 和 `RPI_WEB_PASSWORD`。对外使用 HTTPS，反向代理保留 Host，传递 HTTPS 协议并关闭 SSE 响应缓冲。访问口令是服务级的，登录用户共用该服务的项目和会话。
- 原生宿主保存会话记录。注册表默认为 `~/.rpi-web/sessions.json`，保存标题等组织信息。可用 `sessionDir` 和 `registry` 指定存储位置。每个注册表只运行一个写入方。需要自动释放空闲会话的原生进程时，配置 `sessionTimeoutSeconds`。
- 普通会话各自使用一个原生 RPC 子进程。macOS 可选择 `hostArea` 接入共享区域。Unix 可用 `localHostSocket` 接入同用户运行的本地 Host。两种接入设置互斥。

## 参考

- [配置发现和优先级](README.md#recommended-save-startup-settings-in-rpi)、[启动选项](README.md#startup-options)及[远程访问](README.md#lan-and-server-access)
- [文件预览与链接](README.md#message-links-and-branding)、[快捷键](README.md#commands-and-keyboard-shortcuts)及[持久化](README.md#persistence-and-upgrades)
- [开发与 API](README.md#development-and-api-reference)、[Android 客户端](android/README.md)及 [HTTP 适配器](../rpi-httpcore/README.zh-CN.md)
