# web-voice-backend

Extension-owned backend API for the `web-voice` Web extension.

`rpi-httpcore` provides only a generic `WebExtensionBackend` mount contract and
shared HTTP security (Host/Origin, session authentication, mutation fence, body
limits). This crate owns the voice routes (`/health`, `/config`, `/stt`,
`/polish`), config storage at `~/.rpi/agent/voice-input.json`, and outbound
OpenAI-compatible, DashScope and DeepSeek STT/polish requests.

`rpi-web` registers `VoiceBackend` on its extension registry. Its routes exist
only while `web-voice`'s `manifest.json` is installed under the Web extensions
root, so stock rpi-web behavior is unchanged without the plugin. Existing
`RPI_VOICE_INPUT_*` environment variables and the config path remain
compatible.
