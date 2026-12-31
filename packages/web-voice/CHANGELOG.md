# Changelog

## [0.1.0-voice.8] (voice-preview)(https://github.com/pi-rust/rpi-extension/compare/web-voice-v0.1.0-voice.7...web-voice-v0.1.0-voice.8) - 2026-12-31

### Fixed

- 移动端录音全流程（点按麦克风开始、再次点按结束、转录填入、润色）不再弹出软键盘：宿主输入框仅响应用户显式点按获得焦点与光标，转录/润色/队列恢复均不聚焦也不调用 `setSelectionRange`。
- 录音声波持续按实时麦克风音量包络更新；仅在 AudioContext 确实不可用时才降级为静态波形。


## [0.1.0-voice.7] (voice-preview)(https://github.com/pi-rust/rpi-extension/compare/web-voice-v0.1.0-voice.6...web-voice-v0.1.0-voice.7) - 2026-12-30

### Fixed

- 转录结果填入输入框、润色结果应用后不再主动调用 `focus()`，避免移动端自动弹出软键盘打断用户；仍保留光标定位，用户需要输入时点按输入框即可弹出键盘。


## [Unreleased]

### Changed

- Backend STT/polish/config API moved to the extension-owned `web-voice-backend` crate, mounted through the generic `rpi_httpcore::WebExtensionBackend` contract only while the `web-voice` manifest is installed (issue #639). Routes, config path and `RPI_VOICE_INPUT_*` environment compatibility are unchanged.


## [0.1.0-voice.6] (voice-preview)(https://github.com/pi-rust/rpi-extension/compare/web-voice-v0.1.0-voice.5...web-voice-v0.1.0-voice.6) - 2026-12-29

### Fixed

- 修复麦克风声波不随音量变化、偶发突然跳满的问题：在用户手势同步阶段预先创建并 `resume()` `AudioContext`（避免 `await getUserMedia` 后创建导致移动端 WebView/Safari 处于 `suspended` 挂起态而读数恒 0）。
- 采样改为 `getFloatTimeDomainData`（无 8-bit 量化台阶）+ dBFS 分贝映射（-48dB ~ -14dB），并采用快起慢落非对称包络平滑单帧毛刺；每根柱按相邻频段能量与总响度混合，既能跟随说话幅度连续变化又不突跳。
- 若浏览器策略持续挂起 `AudioContext`（1.2s 内未能进入 `running`），自动降级为干净的静态波形图标，不展示无响应的假动画。

## [0.1.0-voice.5] (voice-preview)(https://github.com/pi-rust/rpi-extension/compare/web-voice-v0.1.0-voice.4...web-voice-v0.1.0-voice.5) - 2026-12-29

### Changed

- 录音声波只保留在麦克风按钮位置（替换原麦克风图标），移除顶部录音提示框左侧的波形动画。
- 顶部录音提示改为纯 `正在录音 N.Ns`（0.1 秒精度），删除「点按结束」文案并禁止换行。
- 音量响应改为每帧实时峰值采样（去掉平滑延迟与 CSS transition 延迟，放大高度行程至 2–20px，并保留非对称声波轮廓）。

## [0.1.0-voice.4] (voice-preview)(https://github.com/pi-rust/rpi-extension/compare/web-voice-v0.1.0-voice.3...web-voice-v0.1.0-voice.4) - 2026-12-29

### Changed

- 麦克风按钮改为点按切换：点击开始录音，再次点击停止并自动发起语音转文字请求。桌面端长按空格 300ms 仍为按住说话；首次点按按住时上滑取消手势保留。
- 录音时显示随麦克风音量实时波动的声波条（麦克风按钮图标切换为声波、顶部录音提示旁同步显示声波），同时保留 0.1 秒计时读数。

## [0.1.0-voice.3] (voice-preview)(https://github.com/pi-rust/rpi-extension/compare/rpi-voice-input-v0.1.0-voice.2...web-voice-v0.1.0-voice.3) - 2026-12-28

### Changed

- Renamed the Web voice plugin from `rpi-voice-input` to `web-voice` (package, crate, assets directory, manifest name/title/URLs, frontend registration key and host hardcoded routes/fallback).
- Moved settings access into the host-owned E1 composer dock (`composer-6` Extensions settings dialog) and dropped the legacy `window.__RPI_VOICE_INPUT__` bridge.
- Preserved `~/.rpi/agent/voice-input.json` as the on-disk config path so existing API keys and settings carry over without migration.

## [0.1.0-voice.2] (voice-preview)(https://github.com/pi-rust/rpi-extension/compare/rpi-voice-input-v0.1.0-voice.1...rpi-voice-input-v0.1.0-voice.2) - 2026-12-25

### Fixed

- 修复桌面端语音输入/识别失败：DeepSeek ASR 实际接口为 `POST https://api.deepseek.com/v1/tools/asr`（file-only multipart，只接受 16-bit PCM WAV 或 Ogg Opus，最大 8 MiB / 120 秒），旧后端请求 `/v1/audio/transcriptions` 返回 404 且浏览器录制的 WebM/MP4 被拒绝。现在后端自动路由 DeepSeek 到 `/v1/tools/asr` 且不发送 `model`/`language` 字段；前端在 DeepSeek 端点上将录音转成 16 kHz 单声道 16-bit PCM WAV 再上传，并对 413/408/504/格式错误给出明确提示。
- 工具栏按钮改为无框、纯图标（12px，与宿主「添加文件」Paperclip 一致），去掉「语音」「润色」等文字、状态圆点与按钮旁的计时/「识别中」状态；顶部 toast 与设置弹窗/录音状态单独反馈，按钮在 hover/active/focus/disabled 下也零视觉反馈。
- 手机等粗指针设备图标点按区域放大到 36×34，桌面保持 30×27 的紧凑尺寸。
- 恢复上滑取消语音：按住录音键上滑显示明显的竖向取消轨迹（刻度、进度填充、可拖动圆点、文字标签），到 64px 阈值后顶部提示「取消语音」，松手直接丢弃录音且不发送 `/stt` 请求；滑回阈值内可继续录音。
- 移除按钮上的 `title` 悬浮提示（保留 `aria-label`），并统一取消手势期间顶部提示文案。

### Changed

- 阶段计时（开启麦克风 / 录音 / 识别语音 / 润色）全部只显示在顶部 toast，0.1s 步进不变。

## [0.1.0-voice.1] (voice-preview)(https://github.com/pi-rust/rpi-extension/compare/rpi-voice-input-v0.1.0...rpi-voice-input-v0.1.0-voice.1) - 2026-12-25

### Fixed

- Space push-to-talk threshold raised from 200ms to 300ms; once long-press triggers, all subsequent Space characters (including OS key-repeat) are prevented, and only the space/selection replaced by that single keydown is restored from the draft. Short presses (<=300ms) keep native space insertion.
- Recording timer refreshes every 0.1s instead of 0.5s; STT (transcribing) and Polish now also display 0.1s timers in the floating toast and button labels with a dedicated `polishing` phase.
- Mobile touch tap residue removed on mic, polish and settings buttons (`-webkit-tap-highlight-color`, hover media-query gating, blur on touch release, scoped `.rpi-touch-press` cleanup matching rpi-web #27/#468/#484/#595/#601).
- Recording duration cap removed (`MAX_RECORD_MS` removed; recording continues until release). Client fetch timeout removed; host STT/polish proxy timeout removed; axum default 2 MiB body limit lifted and size caps raised (256 MiB audio / 256 KiB polish text) for self-hosted long recordings.

## [0.1.0](https://github.com/pi-rust/rpi-extension/releases/tag/rpi-voice-input-v0.1.0) - 2026-12-25

- Initial stable Web voice dictation and prompt polish plugin.
