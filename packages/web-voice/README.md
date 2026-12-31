# web-voice

Web 语音输入与提示词润色插件（rpi-web 专用）。

## 功能

- **点按录音**：点击麦克风按钮开始录音，再次点击同一按钮停止录音并自动发起语音转文字请求，结果插入输入框光标处；插入文字不会自动聚焦输入框或弹出移动端软键盘，仅在用户主动点按输入框时才弹出。
- **桌面端长按空格键（300ms 阈值）**：按下超过 300ms 进入录音并完全阻止空格字符输入；松开即转文字并插入输入框光标处。短按（≤300ms）保持原生空格输入。
- **移动端 / 鼠标按键**：输入框工具栏提供纯图标、无框的麦克风/润色按钮（12px 图标，粗指针设备 36×34 点按区域，无 hover/active/focus/tap 视觉反馈，不显示文字或状态标签）；点按麦克风切换录音。
- **录音声波指示**：录音时麦克风图标切换为声波条，并在顶部提示旁显示同样的声波指示，随麦克风音量实时波动，便于确认是否在录音。
- **上滑取消语音（首次点按后手指仍按住并上滑）**：按住麦克风向上滑动时显示竖向取消轨迹与顶部「取消语音」提示；滑过 64px 阈值后松手直接丢弃本段录音，不发送识别请求；滑回阈值内可继续录音。
- **无录音时长上限**：录音持续到用户再次点按结束为止（不设置最大录音时长截断）；后端 STT / 润色请求也不设固定超时，并放宽了路由默认请求体大小限制，适配自托管长音频识别。
- **实时阶段计时**：开启麦克风、录音、语音识别（STT）与提示词润色阶段均在顶部悬浮提示中按 0.1s 步进刷新计时，按钮旁不再显示文字或计时。
- **润色（Polish）**：一键整理提示词，去除语气词、理顺逻辑，不改原意；润色完成后直接替换输入框内容，同样不会聚焦输入框或弹出移动端软键盘。
- **自定义接口**：STT 支持 OpenAI 兼容 `multipart /audio/transcriptions`、千问百炼 DashScope 原生多模态 ASR 协议（`qwen-audio-3.1-asr-flash` 等最新模型，自动识别百炼地址并切换原生接口）以及 DeepSeek 原生 `POST /v1/tools/asr`（自动把浏览器 WebM/MP4 录音转为 16 kHz 单声道 16-bit PCM WAV，DeepSeek 限制单段 8 MiB / 120 秒）；润色走 OpenAI 兼容 Chat Completions。支持自定义 Base URL / Model / API Key / 额外 Header；内置 Qwen（默认 `qwen-audio-3.1-asr-flash`）、OpenAI、DeepSeek 预设。

## 安装

```bash
rpi install web-voice --github pi-rust/rpi-extension --version 0.1.0-voice.8
```

安装后重启 `rpi --webserver`（或 `rpi --web`）。插件会在 `~/.rpi/agent/extensions/web-assets/web_voice/` 提供静态 UI 与安装标记，rpi-web 会自动发现并加载；未安装时 rpi-web 行为完全不变。

后端的 STT / 润色 / 配置接口由本扩展自己的 `web-voice-backend` crate 提供，通过 `rpi-httpcore` 的通用 `WebExtensionBackend` 挂载约定接入（`/api/v1/extensions/web-voice/api/...`）。路由只在插件 manifest 存在时挂载，不再硬编码在 `rpi-httpcore` 中；配置路径与环境变量保持兼容。

## 配置

Web 输入框左上角 composer dock 的固定设置按钮（扩展设置入口）可配置接口；也可编辑 `~/.rpi/agent/voice-input.json`：

```json
{
  "stt": {"baseUrl": "https://dashscope.aliyuncs.com/compatible-mode/v1", "model": "qwen-audio-3.1-asr-flash", "apiKey": "sk-..."},
  "polish": {"baseUrl": "https://dashscope.aliyuncs.com/compatible-mode/v1", "model": "qwen-plus", "apiKey": "sk-..."},
  "language": "zh"
}
```

环境变量：`RPI_VOICE_INPUT_STT_BASE_URL` / `_MODEL` / `_API_KEY`、`RPI_VOICE_INPUT_POLISH_BASE_URL` / `_MODEL` / `_API_KEY`、`RPI_VOICE_INPUT_LANGUAGE`（为兼容已部署的宿主机保留旧环境变量名）。

## 本地构建 Web UI

`web-assets/web_voice/ui/` 是提交到仓库的构建产物（用于打包 sidecar 资源）。修改 `web/src/main.ts` 后：

```bash
# 在 packages/rpi-web/frontend 下 npm ci 后：
cd packages/web-voice/web
ln -sfn ../../rpi-web/frontend/node_modules node_modules
./node_modules/.bin/prettier --write src/main.ts
./node_modules/.bin/tsc --noEmit && ./node_modules/.bin/vite build
rm -f node_modules
```
