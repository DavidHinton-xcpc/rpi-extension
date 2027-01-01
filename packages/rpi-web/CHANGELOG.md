# Changelog

## 0.2.24-preview

- Keep the post-compaction message-stats clear inside the attached-session guard, so a late `get_state` cannot clear the newly selected session's per-message stats fallback.
- Return focus to the message-search toolbar button when the panel closes.
- Scan loaded rows for message search only while its panel is open; a streaming transcript is no longer re-searched on every token while search is closed.
- Bound the in-memory settlement and connection-error dedupe sets, so a long-lived tab no longer retains one string per event forever.
- Ignore Enter and arrow keys in message search and session search while an IME composition is active, matching the composer.
- Make select menus keyboard-operable: opening moves focus into the listbox (Arrow/Enter/Space navigate and choose), Escape closes only the popover instead of also closing an enclosing Settings dialog, and closing returns focus to the trigger.
- Panels, popovers, dialogs, sheets and the sidebar animate in, and buttons get a consistent press response that uses the independent `scale` property so transformed controls never jump; `prefers-reduced-motion` still disables all of it.
- Keep the row-level action callbacks (fork, edit, rewind, cold-image load) at a stable identity, so memoized transcript rows no longer re-render on every composer keystroke.
- Mount a collapsed thinking row's Markdown body only while it is expanded (like tool cards), so long sessions keep less reasoning content in the DOM.
- Coalesce streamed `message_update` frames to one application per animation frame (the newest frame per assistant message wins; any other event flushes the queue first to keep the native event order), so long sessions stay responsive while a reply streams.

## 0.2.23-preview

- Keep the last measured TTFT and generation speed (tokens/s) footer readouts per session in browser storage: each session keeps its own record (sessions never share or overwrite each other's values), switching to a session without one clears the readouts, and ending a run or steering does not erase them until a later streamed run replaces that session's value.
- Mount collapsed tool cards' detail only when they are expanded: the summary row renders alone until the reader opens the card (or a group), so long tool-heavy sessions no longer keep every member's output, arguments and diff in the DOM.
- Explain a send that a hydrating or unwritable session refuses with a transient notice instead of swallowing the click silently; a read-only composer keeps its own refusal notice.
- Count grouped tool process members with their unit in both languages: "Tool process · N commands" / "工具过程 · N 个命令".

## 0.2.22

- Make the mobile voice-input release regression wait for the transcription round-trip under slow CI instead of failing on the five-second default.

## 0.2.21

- Auto-archive window and project-tree collapse state are stored per mount path like the footer readouts, so nodes sharing one browser origin no longer overwrite each other's settings; legacy shared values migrate once.
- Footer readout preferences are stored per mount path so nodes sharing one origin (for example `/` and a reverse-proxied `/local/`) no longer overwrite each other; an older node cannot drop newer TTFT and tokens/s choices, and legacy shared preferences migrate once.
- Composer dock renders inside the composer card border; hover paint is gated on fine pointers so touch WebViews keep no residue.
- Footer readout options show their matching grayscale icon in Settings.
- History strips stay collapsed instead of flickering; history paging preserves the reading anchor, expands collapsed timeline targets in place and keeps anchored messages in historical windows. Reproduced and verified against #672.
- Long mobile composer drafts stay scrollable when clipped by the six-line cap or a soft-keyboard viewport.
- Extension settings groups start folded in the Extensions dialog.
- Web Voice switches to tap-to-toggle recording with a live volume waveform and static-wave fallback; Space push-to-talk remains.
- Web Voice applies transcription and polish without focusing the composer, so mobile no longer pops the soft keyboard after tapping voice or polish (#684).
- Model tool definitions and prompt guidance are scoped to the active run mode and available capabilities, removing unused RPC, Langfuse, IM, CodeGraph and coordination tools without weakening explicit selection (#686).

## 0.2.19-preview

- Render the composer extension dock as the first row inside the composer card instead of a separate tab protruding above it: no dock border/fill/negative margin, so the card border wraps it 1:1 and it no longer covers the scrolling transcript.
- Fold each extension's settings group in the Extensions dialog by default, with the title on the left and a single disclosure chevron on the right.
- Remove the redundant composer dock settings slot (slot 6); use the sidebar Extensions entry instead.
- Replace footer text symbols with selected grayscale Lucide icons (cache hit Database, context Gauge, session work Timer kept; TTFT Hourglass avoids timer overlap).
- *(web)* show the matching footer readout icon before each readout name in **Settings → Footer readouts**
- *(web)* extension backends mount through the generic `WebExtensionBackend` contract; `web-voice`'s STT/polish/config backend now lives in the extension-owned `web-voice-backend` crate instead of hardcoded `rpi-httpcore` routes ([#639](https://github.com/pi-rust/rpi-extension/issues/639))
- *(web)* download `.rpi/uploads` attachments from Related even when the path was only mentioned in a user message
- *(web)* keep the visible message anchored when older history pages load (live and inline historical windows) instead of jumping to the page top; expand collapsed history blocks in place on timeline clicks and never slice away the anchored user message in a historical window
- Fix mobile composer drafts becoming unscrollable when a long draft is clipped by the six-line cap or a soft-keyboard viewport by enabling vertical overflow on the textarea and re-measuring on viewport resize.

## [0.2.18-preview](https://github.com/pi-rust/rpi-extension/compare/rpi-web-v0.2.17-preview...rpi-web-v0.2.18-preview) - 2026-12-28

### Fixed

- *(web)* stop auto-focusing the first input in settings and extension dialogs so mobile keyboards stay closed on open
- *(web)* show footer status readouts as symbol + value only, with the symbol + meaning legend in the settings list
- *(web)* download `.rpi/uploads` attachments from Related even when the path was only mentioned in a user message

## [0.2.17-preview](https://github.com/pi-rust/rpi-extension/compare/rpi-web-v0.2.16-preview...rpi-web-v0.2.17-preview) - 2026-12-28

### Added

- *(web)* host-owned E1 composer dock with generic extension slots (`registerSlot`, `registerSettingsSection`, `registerToolbar`), one-to-six-line auto-growing composer textarea and an Extensions settings entry ([#641](https://github.com/pi-rust/rpi-extension/pull/641), closes [#638](https://github.com/pi-rust/rpi-extension/issues/638))

### Changed

- *(web)* renamed the Web voice plugin from `rpi-voice-input` to `web-voice`; the UI now registers through the generic extension API, mounts in the E1 composer dock and opens its settings form in the host Extensions dialog ([#640](https://github.com/pi-rust/rpi-extension/issues/640))
- *(web)* removed the legacy `window.__RPI_VOICE_INPUT__` / `rpi-voice-input` compatibility bridge from the host extension loader

### Removed

- *(web)* removed the old `.composer-options` DOM injection and self-built settings overlay from the voice plugin

## [0.2.16-preview](https://github.com/pi-rust/rpi-extension/compare/rpi-web-v0.2.15-preview...rpi-web-v0.2.16-preview) - 2026-12-27

### Added

- *(web)* opt-in footer readouts for time to first token (TTFT) and generation speed (tokens/s), measured from live native stream frames ([#635](https://github.com/pi-rust/rpi-extension/pull/635))

### Changed

- *(web)* footer readout settings are switches only; removed the redundant restore-defaults button ([#635](https://github.com/pi-rust/rpi-extension/pull/635))

### Fixed

- *(web)* report missing plugin UI assets and mount failures without breaking the composer ([#632](https://github.com/pi-rust/rpi-extension/pull/632))
- *(web)* always show a dismiss button on the error banner and prevent narrow-screen overflow ([#625](https://github.com/pi-rust/rpi-extension/pull/625))
- *(web)* hide empty-session welcome copy while the soft keyboard is open ([#610](https://github.com/pi-rust/rpi-extension/pull/610))
- *(web)* mobile layout and touch interaction refinements

## [0.2.15-preview](https://github.com/pi-rust/rpi-extension/compare/rpi-web-v0.2.14-preview...rpi-web-v0.2.15-preview) - 2026-12-29

### Added

- *(web)* default-off web extension mount point (`/api/v1/extensions`, `/extensions/{name}`); only mounts extra routes when a plugin's web-assets manifest exists on disk, so stock rpi-web is unchanged
- *(web)* built-in voice-input API: STT/polish proxy with Qwen(DashScope)/OpenAI/DeepSeek presets and custom OpenAI-compatible endpoints, config stored at `~/.rpi/agent/voice-input.json`
- *(web)* auto-compaction settings section in Settings, persisted per session through the host command
- *(voice-input)* web dictation + prompt polish plugin: hold Space or the mic button, LLM polishes the transcript and inserts it at the caret, repeatable
- *(voice-input)* DeepSeek native ASR routing through `POST /v1/tools/asr`, client-side 16 kHz mono WAV conversion, and DashScope `qwen-audio-3.1-asr-flash`
- *(voice-input)* swiping up while holding the mic cancels with a visible trace; icon-only frameless composer toolbar with 0.1s timers in the top toast

### Fixed

- *(voice-input)* load only the published SDK 0.31.0 ABI slots; no more segfault from registering a Web handler into an unpublished slot the installed host interprets as `register_before_provider_headers`
- *(voice-input)* retry `getUserMedia` without audio effects on `NotReadableError`, fix recording races on the permission prompt and stale-session draft drops
- *(web)* download every related file from the shared toolbar with its owning root and session context, including recorded paths outside the browsable roots ([#618](https://github.com/pi-rust/rpi-extension/pull/618))
- *(web)* release loaded history outside the viewport and cold-load released images on demand ([#617](https://github.com/pi-rust/rpi-extension/pull/617))
- *(web)* render transcript when no history block boundary is registered and register boundaries from merged snapshot rows ([#619](https://github.com/pi-rust/rpi-extension/pull/619), [#620](https://github.com/pi-rust/rpi-extension/pull/620))

## [0.2.7-preview](https://github.com/pi-rust/rpi-extension/compare/rpi-web-v0.2.6...rpi-web-v0.2.7-preview) - 2026-12-21

### Fixed

- *(web)* show the bulk action spinner on the button being run instead of leaving it on the delete button during multi-select
- *(web)* keep a selected checkbox's checked surface while hovered so the last clicked row matches the earlier selected rows

## [0.2.9-preview](https://github.com/pi-rust/rpi-extension/compare/rpi-web-v0.2.8-preview...rpi-web-v0.2.9-preview) - 2026-12-23

### Fixed

- *(web)* save the exact Unicode filename on iOS and iPadOS by fetching downloads as blobs before handing them to Safari, while other clients keep the direct attachment URL ([#602](https://github.com/pi-rust/rpi-extension/pull/602))
- *(web)* scope touch press suppression to the tapped control so overlays keep their paint ([#601](https://github.com/pi-rust/rpi-extension/pull/601))
- *(extcore)* report the first backend stop reason ([#599](https://github.com/pi-rust/rpi-extension/pull/599))

## [0.2.11](https://github.com/pi-rust/rpi-extension/compare/rpi-web-v0.2.10-preview...rpi-web-v0.2.11) - 2026-12-25

### Added

- *(web)* default-off web extension mount point (`/api/v1/extensions`, `/extensions/{name}`); only mounts extra routes when a plugin's web-assets manifest exists on disk, so stock rpi-web is unchanged
- *(web)* built-in voice-input API: STT/polish proxy with Qwen(DashScope)/OpenAI/DeepSeek presets and custom OpenAI-compatible endpoints, config stored at `~/.rpi/agent/voice-input.json`
- *(voice-input)* web dictation + prompt polish plugin: hold Space (desktop, 200ms) or the mic button (desktop/mobile), LLM polishes the transcript and inserts it at the caret, repeatable

### Fixed

- *(voice-input)* load only the published SDK 0.31.0 ABI slots; no more segfault from registering a Web handler into an unpublished slot the installed host interprets as `register_before_provider_headers`

## [0.2.10-preview](https://github.com/pi-rust/rpi-extension/compare/rpi-web-v0.2.9-preview...rpi-web-v0.2.10-preview) - 2026-12-24

### Fixed

- *(web)* keep cold history loading spinning, retrying and gliding on mobile ([#606](https://github.com/pi-rust/rpi-extension/pull/606))
- *(web)* open every related file in the shared preview instead of copying an unreadable path ([#605](https://github.com/pi-rust/rpi-extension/pull/605))

## [0.2.14-preview](https://github.com/pi-rust/rpi-extension/compare/rpi-web-v0.2.11...rpi-web-v0.2.14-preview) - 2026-12-26

### Fixed

- *(web)* download every related file from the shared toolbar with its owning root and session context, including recorded paths outside the browsable roots ([#618](https://github.com/pi-rust/rpi-extension/pull/618))
- *(web)* release loaded history outside the viewport and cold-load released images on demand ([#617](https://github.com/pi-rust/rpi-extension/pull/617))
- *(web)* render transcript when no history block boundary is registered and register boundaries from merged snapshot rows ([#619](https://github.com/pi-rust/rpi-extension/pull/619), [#620](https://github.com/pi-rust/rpi-extension/pull/620))

## [Unreleased]

### Fixed

- Hide the empty-session welcome text while the phone keyboard is open and keep slash commands above the composer.

## [0.2.14](https://github.com/pi-rust/rpi-extension/compare/rpi-web-v0.2.7...rpi-web-v0.2.14) - 2026-12-26

### Added

- *(web)* release loaded history outside the viewport ([#617](https://github.com/pi-rust/rpi-extension/pull/617))

### Fixed

- *(web)* register history block boundary from merged snapshot rows ([#620](https://github.com/pi-rust/rpi-extension/pull/620))
- *(web)* render transcript when no history block boundary is registered ([#619](https://github.com/pi-rust/rpi-extension/pull/619))
- *(web)* make every related file download from the shared actions ([#618](https://github.com/pi-rust/rpi-extension/pull/618))
- *(web)* stop automatic paging after one visible history page ([#607](https://github.com/pi-rust/rpi-extension/pull/607))
- *(web)* preserve the recorded absolute path for external previews
- *(web)* open every related file in the shared preview
- *(web)* keep cold history loading spinning, retrying and gliding
- *(web)* preserve Unicode download names on iPadOS Safari ([#602](https://github.com/pi-rust/rpi-extension/pull/602))
- *(web)* scope touch press suppression to the tapped control ([#601](https://github.com/pi-rust/rpi-extension/pull/601))
- *(web)* keep pointer hover while suppressing touch residue
- *(web)* clear touch tap highlights immediately
- *(web)* keep selected checkbox filled in every state
- *(web)* prefer the embedded frontend bundle over stale disk directories

### Other

- *(web)* prepare 0.2.14-preview ([#621](https://github.com/pi-rust/rpi-extension/pull/621))
- Guard tool selection in the standalone terminal and Web settings ([#581](https://github.com/pi-rust/rpi-extension/pull/581))
- Merge pull request #608 from pi-rust/chore/web-preview-0.2.10-preview
- *(web)* prepare 0.2.10-preview
- Include the one-page history fix from #607
- *(web)* check the request count before releasing page two
- Include the updated paging fixture from the preview branch
- *(web)* hold second paging response to remove upward-paging race
- Merge pull request #606 from pi-rust/fix/web-history-cold-load-main
- *(web)* cover stalled and timed-out cold history paging
- Integrate CodeMode, Workflow and tool presentation changes with terminal and Web regressions ([#584](https://github.com/pi-rust/rpi-extension/pull/584))
- *(web)* prepare 0.2.9-preview ([#604](https://github.com/pi-rust/rpi-extension/pull/604))
- Merge pull request #595 from pi-rust/fix/web-touch-tap-residue
- Merge pull request #592 from pi-rust/fix/web-checkbox-fill
- Merge remote-tracking branch 'origin/main' into fix/web-touch-tap-residue-review
- Merge remote-tracking branch 'origin/main' into review/pr586
- Merge remote-tracking branch 'origin/main' into review/pr592

## [0.2.13-preview](https://github.com/pi-rust/rpi-extension/compare/rpi-web-v0.2.12-preview...rpi-web-v0.2.13-preview) - 2026-12-25

### Fixed

- *(voice-input)* DeepSeek speech-to-text now routes to `POST /v1/tools/asr` with a file-only multipart body instead of the nonexistent `/audio/transcriptions` endpoint; default `deepseek-asr` model when the base URL is DeepSeek. The browser converts recordings to 16 kHz mono 16-bit PCM WAV for DeepSeek ASR and surfaces 8 MiB / 120 s / format errors clearly.
- *(voice-input)* composer toolbar buttons are now frameless icon-only controls (12px icons matching the host attach icon, 36x34 touch targets on coarse pointers) with no hover/active/focus/tap feedback and no text or status labels beside the icons; recording/STT/polish timers and states live only in the top toast.
- *(voice-input)* restore swipe-up-to-cancel: holding the mic and sliding up shows a visible cancel trace and top 「取消语音」 prompt; releasing past the threshold discards the recording without calling `/stt`.

## [0.2.12-preview](https://github.com/pi-rust/rpi-extension/compare/rpi-web-v0.2.11...rpi-web-v0.2.12-preview) - 2026-12-25

### Fixed

- *(voice-input)* Space push-to-talk uses a 300ms threshold (short press types a normal space, long hold blocks all space characters) and has no max recording duration cap
- *(voice-input)* recording, STT and polish stages all show 0.1s-step timers in the toast and button labels
- *(voice-input)* clear touch tap residue (`:hover` / `:active` / `:focus` / tap-highlight) on mic and polish buttons following #468/#484/#595/#601
- *(voice-input)* lift axum's 2 MiB default body limit and upstream/proxy request timeouts on the STT/polish routes so long recordings are never truncated or timed out

## [0.2.7](https://github.com/pi-rust/rpi-extension/compare/rpi-web-v0.2.0...rpi-web-v0.2.7) - 2026-12-22

### Added

- *(web)* add download actions to the project file panel ([#490](https://github.com/pi-rust/rpi-extension/pull/490))

### Fixed

- *(web)* show bulk action spinner on the action being run ([#568](https://github.com/pi-rust/rpi-extension/pull/568))
- *(web)* keep selected checkbox styling while hovered ([#566](https://github.com/pi-rust/rpi-extension/pull/566))
- *(web)* preview external roots and list every related file ([#549](https://github.com/pi-rust/rpi-extension/pull/549))
- *(web)* drop host/plugin update UI and duplicate settings chevron ([#546](https://github.com/pi-rust/rpi-extension/pull/546))
- *(web)* apply new-session defaults on retired empty sessions ([#545](https://github.com/pi-rust/rpi-extension/pull/545))
- *(web)* style the preview download anchor like the icon toolbar ([#544](https://github.com/pi-rust/rpi-extension/pull/544))
- *(web)* restore default footer readouts from Settings ([#530](https://github.com/pi-rust/rpi-extension/pull/530))
- *(web)* preserve the session directory in file-link guidance ([#518](https://github.com/pi-rust/rpi-extension/pull/518))
- *(web)* make related files actionable ([#500](https://github.com/pi-rust/rpi-extension/pull/500))
- *(web)* collapse streaming thinking by default ([#499](https://github.com/pi-rust/rpi-extension/pull/499))
- *(web)* show footer status time in attached desktop composer ([#498](https://github.com/pi-rust/rpi-extension/pull/498))
- *(web)* move clone action out of desktop toolbar ([#495](https://github.com/pi-rust/rpi-extension/pull/495))
- *(web)* keep failed tool details collapsed ([#496](https://github.com/pi-rust/rpi-extension/pull/496))
- *(web)* clean file rows and repair Android downloads ([#494](https://github.com/pi-rust/rpi-extension/pull/494))
- *(web)* isolate image viewer zoom from page ([#489](https://github.com/pi-rust/rpi-extension/pull/489))
- *(web)* make transcript copy actions actually copy ([#493](https://github.com/pi-rust/rpi-extension/pull/493))
- *(web)* remove redundant history pagination ([#492](https://github.com/pi-rust/rpi-extension/pull/492))
- *(web)* keep historical context contiguous ([#486](https://github.com/pi-rust/rpi-extension/pull/486))
- *(web)* clear touch tap residue ([#484](https://github.com/pi-rust/rpi-extension/pull/484))
- *(web)* keep chat search caret inside the input ([#483](https://github.com/pi-rust/rpi-extension/pull/483))

### Other

- *(web)* prepare 0.2.7-preview ([#570](https://github.com/pi-rust/rpi-extension/pull/570))
- *(rpi-web)* bump to 0.2.6 ([#559](https://github.com/pi-rust/rpi-extension/pull/559))
- *(rpi-web)* bump to 0.2.5 ([#557](https://github.com/pi-rust/rpi-extension/pull/557))
- *(web)* prepare 0.2.4-preview ([#503](https://github.com/pi-rust/rpi-extension/pull/503))
- *(android)* prepare 0.1.7 ([#480](https://github.com/pi-rust/rpi-extension/pull/480))
- *(web)* prepare 0.2.1-preview ([#488](https://github.com/pi-rust/rpi-extension/pull/488))

### Added

- *(web)* restore the default composer footer readouts from Settings while preserving explicitly saved selections on upgrade

### Fixed

- *(web)* style the file preview download anchor like the other toolbar icon buttons so it stays centered, muted and hoverable
- *(web)* save the exact Unicode filename on iOS and iPadOS by fetching downloads as blobs before handing them to Safari, while other clients keep the direct attachment URL
- *(web)* use direct attachment URLs for downloads so file downloads work inside the Android WebView
- *(android)* handle HTTP download responses with DownloadManager instead of treating them as external browser links

## [0.2.4-preview](https://github.com/pi-rust/rpi-extension/compare/rpi-web-v0.2.3-preview...rpi-web-v0.2.4-preview) - 2026-12-15

### Fixed

- *(web)* keep failed tool details collapsed with the failure still marked in the row summary
- *(web)* collapse streaming thinking by default while preserving in-place updates and scrollable output when opened
- *(web)* show the footer status time in the attached desktop live-prompt composer, and read native run timings through the desktop proxy
- *(web)* move clone out of the desktop toolbar into the session menu
- *(web)* make related files actionable with shared file previews, basename labels and controlled upload access
- *(web)* keep file rows clean with a single icon-only download action in the active file toolbar

## [0.2.1-preview](https://github.com/pi-rust/rpi-extension/compare/rpi-web-v0.2.0...rpi-web-v0.2.1-preview) - 2026-12-14

### Fixed

- *(web)* keep historical context contiguous by extending the transcript with a bounded sliding window anchored at the selected message ([#486](https://github.com/pi-rust/rpi-extension/pull/486))
- *(web)* clear touch tap residue on mobile rows by blurring touched controls after WebView focus and restricting pressed styles to hover devices ([#484](https://github.com/pi-rust/rpi-extension/pull/484))
- *(web)* give the mobile chat search input explicit font, line and box metrics so Android Chrome no longer paints a 1-2px light strip under the caret and typed text ([#483](https://github.com/pi-rust/rpi-extension/pull/483))
- *(extcore)* list related files from durable `tool_started` history records and page backwards ([#481](https://github.com/pi-rust/rpi-extension/pull/481))

## [0.2.0](https://github.com/pi-rust/rpi-extension/compare/rpi-web-v0.1.132...rpi-web-v0.2.0) - 2026-12-14

### Changed

- Show upload progress around the attachment icon without moving the draft.
- Count extension calls by category in grouped tool messages.

## [0.1.132](https://github.com/pi-rust/rpi-extension/compare/rpi-web-v0.1.127...rpi-web-v0.1.132) - 2026-12-13

### Added

- *(web)* watch a running session while the Android app is backgrounded ([#473](https://github.com/pi-rust/rpi-extension/pull/473))
- *(web)* group tool messages and add a display setting ([#460](https://github.com/pi-rust/rpi-extension/pull/460))

### Fixed

- *(web)* synchronize send button ready state ([#470](https://github.com/pi-rust/rpi-extension/pull/470))
- *(web)* keep room between a tool row and the next block ([#471](https://github.com/pi-rust/rpi-extension/pull/471))
- *(web)* tighten icon-only queue action tests ([#467](https://github.com/pi-rust/rpi-extension/pull/467))
- *(web)* merge reviewed PR #466
- *(web)* merge reviewed PR #464
- *(web)* merge reviewed PR #462
- *(web)* keep session details read-only ([#461](https://github.com/pi-rust/rpi-extension/pull/461))
- *(web)* match the TUI output token readout ([#451](https://github.com/pi-rust/rpi-extension/pull/451))

### Other

- *(web)* prepare 0.1.132-preview ([#474](https://github.com/pi-rust/rpi-extension/pull/474))
- *(web)* prepare 0.1.129-preview ([#469](https://github.com/pi-rust/rpi-extension/pull/469))

## [0.1.132-preview](https://github.com/pi-rust/rpi-extension/compare/rpi-web-v0.1.130-preview...rpi-web-v0.1.132-preview) - 2026-12-13

### Added

- *(web)* watch a running session while the Android app is backgrounded: the shell keeps the session event stream open in a foreground service, posts a system notification when the run settles, and the page reconciles with the observed settlement on return

## [0.1.129-preview](https://github.com/pi-rust/rpi-extension/compare/rpi-web-v0.1.128-preview...rpi-web-v0.1.129-preview) - 2026-12-13

### Fixed

- *(web)* include edit cards in adjacent grouped tool activity while keeping interactive cards separate
- *(web)* remove the redundant queue send-now text label and keep the icon action accessible
- *(web)* keep session details read-only and open provider management from runtime settings

## [0.1.127](https://github.com/pi-rust/rpi-extension/compare/rpi-web-v0.1.125...rpi-web-v0.1.127) - 2026-12-11

### Added

- Allow authenticated Web clients to send text to an already-open, idle WorkrPi conversation when the desktop node opts in. ([#447](https://github.com/pi-rust/rpi-extension/pull/447))

### Fixed

- *(web)* keep the composer footer status row on screen while a soft keyboard is open; the row is no longer clipped by the composer box, and it keeps a real gap to the keyboard edge
- *(web)* show uploaded files in their own strip above the composer box, so a long wrapped draft can no longer squeeze the attachment cards out of sight
- *(web)* restore the fixed desktop draft height that the phone keyboard cap had shortened

### Changed

- *(web)* session work is back in the default footer row, as it was before the readouts became configurable; hide it under Settings → Footer readouts to stop the whole-session timing query entirely

## [0.1.125](https://github.com/pi-rust/rpi-extension/compare/rpi-web-v0.1.118...rpi-web-v0.1.125) - 2026-12-11

### Fixed

- *(web)* end the phone shell at the soft keyboard instead of leaving a blank band under the composer
- *(web)* start a live conversation under the toolbar instead of pushing the opening message onto the composer
- *(web)* remove the execution trace panel and its toolbar entry from the workspace
- *(web)* keep the phone composer, footer metrics and attachments visible while a soft keyboard is open
- *(web)* bound the slash palette by the toolbar-to-composer gap so its first command is no longer clipped

### Added

- *(web)* Session work footer readout, opt-in under Settings → Footer readouts; it sums every recorded native run in the session, so a session that never enables it issues no whole-session timing request and no startup history read

## [0.1.117](https://github.com/pi-rust/rpi-extension/compare/rpi-web-v0.1.116...rpi-web-v0.1.117) - 2026-12-08

### Added

- *(web)* push session and queue updates over WebSocket ([#405](https://github.com/pi-rust/rpi-extension/pull/405))

### Fixed

- *(web)* remove the empty composer header ([#404](https://github.com/pi-rust/rpi-extension/pull/404))
- *(web)* remove the session runtime restore warning ([#401](https://github.com/pi-rust/rpi-extension/pull/401))

## [0.1.116](https://github.com/pi-rust/rpi-extension/compare/rpi-web-v0.1.115...rpi-web-v0.1.116) - 2026-12-07

### Added

- *(web)* add message search entry to the top toolbar ([#397](https://github.com/pi-rust/rpi-extension/pull/397))
- *(web)* re-edit the newest prompt by rewinding and re-sending it ([#379](https://github.com/pi-rust/rpi-extension/pull/379))
- *(web)* set the default model and thinking level for new sessions in Runtime settings ([#386](https://github.com/pi-rust/rpi-extension/pull/386))
- *(web)* session action menus in chat search ([#383](https://github.com/pi-rust/rpi-extension/pull/383))

### Fixed

- *(web)* restore provider manager entry in the details sheet ([#398](https://github.com/pi-rust/rpi-extension/pull/398))
- *(web)* unify ask cards into single-page, enter-to-send dialogs ([#396](https://github.com/pi-rust/rpi-extension/pull/396))
- *(web)* session details sheet keeps only resources and instruction files ([#395](https://github.com/pi-rust/rpi-extension/pull/395))
- *(web)* remove redundant composer project context ([#390](https://github.com/pi-rust/rpi-extension/pull/390))
- *(web)* remember dismissed session runtime restore warnings ([#393](https://github.com/pi-rust/rpi-extension/pull/393))
- *(web)* dock prompt-edit badge above the composer ([#389](https://github.com/pi-rust/rpi-extension/pull/389))
- *(web)* keep the composer thinking-level picker between 768 and 1199px ([#388](https://github.com/pi-rust/rpi-extension/pull/388))
- *(web)* dock live questions above the composer instead of covering the window ([#385](https://github.com/pi-rust/rpi-extension/pull/385))
- *(web)* render plan-mode and orchestrator plans as structured cards ([#381](https://github.com/pi-rust/rpi-extension/pull/381))
- *(web)* keep sidebar row menus inside the viewport
- *(web)* refresh interaction time when restoring archived chats
- *(web)* chunk bulk session metadata below the service ceiling

### Other

- Merge pull request #376 from pi-rust/fix/web-session-menu-viewport
- Merge pull request #374 from pi-rust/fix/web-restore-refreshes-interaction
- Merge pull request #365 from pi-rust/fix/web-auto-archive-bulk-chunk

### Added

- *(web)* live `ask_user` and permission questions now cover the composer's own box instead of stacking above it or hiding it behind a full-window sheet: the transcript, sidebar and drafts stay where the user left them, the answer field appears where the user already types, and the card has no pager
- *(web)* question cards now have exactly three shapes — single choice (at most five options plus one fill-in), multiple choice (at most six options plus one fill-in), and fill-in alone; permissions remain a single click on the choice
- *(web)* Enter submits a typed answer and Shift+Enter inserts a line break, matching the composer; touch keyboards keep the newline
- *(web)* a plugin-supplied `timeout` is shown as a live countdown on the question card, so an expiring question never looks open-ended
- *(web)* Runtime settings → **New-session defaults** now has explicit **Default model** and **Default thinking level** selectors (per project, per browser origin), so new sessions start on a chosen model instead of only inheriting the last-used one; setting a default never changes the current session, and **Restore native defaults** returns to native configuration
- *(web)* a failed remembered-default notice offers **Use native default** / **Use default level** to reset the default and clear the notice in one step
- *(web)* re-edit the newest prompt and re-send it: the branch is rewound to
  that prompt's parent entry first, so the old answer is replaced instead of
  duplicated (needs `history_mutation` + `navigate` and a host-reported
  `parentId`)

### Fixed

- *(web)* the composer no longer repeats the active project path and Git branch on every prompt
- *(web)* the prompt edit action no longer reuses the copy icon and no longer
  only fills the composer without rewriting the turn
- *(web)* render plan-mode and orchestrator plans as structured cards instead of raw result text
- *(web)* a question with many options no longer grows past the viewport and hides its own submit and skip actions

## [0.1.115](https://github.com/pi-rust/rpi-extension/compare/rpi-web-v0.1.114...rpi-web-v0.1.115) - 2026-12-05

### Fixed

- *(web)* retain composer runtime labels during reconnects ([#363](https://github.com/pi-rust/rpi-extension/pull/363))

## [0.1.114](https://github.com/pi-rust/rpi-extension/compare/rpi-web-v0.1.113...rpi-web-v0.1.114) - 2026-12-05

### Fixed

- *(web)* route ordinary sends through native prompt delivery ([#371](https://github.com/pi-rust/rpi-extension/pull/371))

## [0.1.113](https://github.com/pi-rust/rpi-extension/compare/rpi-web-v0.1.101...rpi-web-v0.1.113) - 2026-12-04

### Added

- *(web)* related-files tab — session file tool records in the project panel ([#345](https://github.com/pi-rust/rpi-extension/pull/345))
- *(web)* route PDF, spreadsheet, Office and images to rich preview in file panel ([#353](https://github.com/pi-rust/rpi-extension/pull/353))
- *(web)* smart session naming in Settings, on by default, with a naming-model picker ([#340](https://github.com/pi-rust/rpi-extension/pull/340))
- *(web)* add platform guidance and verified file presentation ([#330](https://github.com/pi-rust/rpi-extension/pull/330))
- *(web)* choose which readouts the composer footer shows ([#258](https://github.com/pi-rust/rpi-extension/pull/258))
- *(web)* drop files on the composer, show upload progress, preview sent images ([#257](https://github.com/pi-rust/rpi-extension/pull/257))
- *(web)* smart session naming at prompt, compact and fork anchors ([#169](https://github.com/pi-rust/rpi-extension/pull/169))
- *(web)* convert auto-archive setting to dropdown ([#168](https://github.com/pi-rust/rpi-extension/pull/168))

### Fixed

- *(web)* suppress blue selection blocks on touch taps ([#341](https://github.com/pi-rust/rpi-extension/pull/341))
- *(web)* label the queued message send-now action ([#357](https://github.com/pi-rust/rpi-extension/pull/357))
- *(web)* match the browser tab icon to the rpi logo ([#352](https://github.com/pi-rust/rpi-extension/pull/352))
- *(web)* show stop progress until the run settles ([#344](https://github.com/pi-rust/rpi-extension/pull/344))
- *(web)* footer context meter survives events that land after message_end ([#346](https://github.com/pi-rust/rpi-extension/pull/346))
- *(web)* remove toolbar runtime settings shortcut ([#338](https://github.com/pi-rust/rpi-extension/pull/338))
- *(web)* refresh footer context meter on message_end ([#331](https://github.com/pi-rust/rpi-extension/pull/331))
- *(web)* bound the embedded trace and dedupe the details sheet ([#329](https://github.com/pi-rust/rpi-extension/pull/329))
- *(web)* expose Markdown preview in the project files panel ([#334](https://github.com/pi-rust/rpi-extension/pull/334))
- *(web)* fit version badges to the actual sidebar width ([#326](https://github.com/pi-rust/rpi-extension/pull/326))
- *(web)* disable send during session preference restore ([#327](https://github.com/pi-rust/rpi-extension/pull/327))
- *(web)* reject session creation responses without an ID ([#325](https://github.com/pi-rust/rpi-extension/pull/325))
- *(web)* collapse footer readout toggles behind their settings row ([#323](https://github.com/pi-rust/rpi-extension/pull/323))
- *(web)* gracefully shut down on SIGTERM ([#295](https://github.com/pi-rust/rpi-extension/pull/295))
- *(web)* fall back to message usage for the footer context readout ([#291](https://github.com/pi-rust/rpi-extension/pull/291))
- *(web)* retry interrupted successful JSON reads ([#310](https://github.com/pi-rust/rpi-extension/pull/310))
- *(web)* preserve exact match priority in file preview lookup ([#308](https://github.com/pi-rust/rpi-extension/pull/308))
- *(web)* keep JSON body reads cancellable ([#307](https://github.com/pi-rust/rpi-extension/pull/307))
- *(httpcore)* encode attachment names for project downloads ([#305](https://github.com/pi-rust/rpi-extension/pull/305))
- *(web)* abort project file lookup with the preview ([#306](https://github.com/pi-rust/rpi-extension/pull/306))
- *(extcore)* isolate project catalogs for custom session registries ([#301](https://github.com/pi-rust/rpi-extension/pull/301))
- *(extcore)* keep attached area preferences in memory ([#288](https://github.com/pi-rust/rpi-extension/pull/288))
- *(extcore)* use the native Host area entry point ([#287](https://github.com/pi-rust/rpi-extension/pull/287))
- *(web)* offer Code Mode child inspection under its real tool name ([#271](https://github.com/pi-rust/rpi-extension/pull/271))
- *(web)* route plan-mode results to the plan card ([#270](https://github.com/pi-rust/rpi-extension/pull/270))
- *(web)* answer permission and confirm dialogs in the native shape ([#269](https://github.com/pi-rust/rpi-extension/pull/269))
- *(web)* carry PR 198 connection-error scoping into main ([#267](https://github.com/pi-rust/rpi-extension/pull/267))
- *(web)* align slash command menu rows ([#248](https://github.com/pi-rust/rpi-extension/pull/248))
- *(web)* bound the remembered connection-error records ([#183](https://github.com/pi-rust/rpi-extension/pull/183))

### Other

- *(web)* bump to 0.1.113-preview ([#362](https://github.com/pi-rust/rpi-extension/pull/362))
- Hide Goal automatic prompts from Web queues ([#358](https://github.com/pi-rust/rpi-extension/pull/358))
- Show delegate_task progress in collapsed Web cards ([#349](https://github.com/pi-rust/rpi-extension/pull/349))
- *(web)* bump to 0.1.112-preview ([#356](https://github.com/pi-rust/rpi-extension/pull/356))
- *(web)* remove smart session naming from main ([#355](https://github.com/pi-rust/rpi-extension/pull/355))
- Keep Goal context notices out of the Web message queue ([#354](https://github.com/pi-rust/rpi-extension/pull/354))
- Fix Web read-aloud truncation and spoken Markdown markers ([#350](https://github.com/pi-rust/rpi-extension/pull/350))
- Show Web skill tool messages as skills:<name> ([#347](https://github.com/pi-rust/rpi-extension/pull/347))
- refresh bilingual crate READMEs and complete the extension catalog ([#336](https://github.com/pi-rust/rpi-extension/pull/336))
- Add Web prompt actions and keep Send now pending through delivery ([#339](https://github.com/pi-rust/rpi-extension/pull/339))
- *(web)* load syntax highlighting on demand ([#324](https://github.com/pi-rust/rpi-extension/pull/324))
- *(release)* rpi-web 0.1.107 stable ([#272](https://github.com/pi-rust/rpi-extension/pull/272))
- *(web)* use immutable update CLI fixtures ([#245](https://github.com/pi-rust/rpi-extension/pull/245))

### Added

- related-files tab in the project panel: every file path an explicit read/write/edit tool call touched in the open session, newest first, capped at 200 with an explicit truncation note; project-contained rows open the existing preview (download included), outside-project rows offer copy-path only

## [0.1.107](https://github.com/pi-rust/rpi-extension/compare/rpi-web-v0.1.101...rpi-web-v0.1.107) - 2026-12-02

### Fixed

- *(web)* answer permission and confirm dialogs in the native shape ([#269](https://github.com/pi-rust/rpi-extension/pull/269))
- *(web)* route plan-mode results to the plan card ([#270](https://github.com/pi-rust/rpi-extension/pull/270))
- *(web)* offer Code Mode child inspection under its real tool name ([#271](https://github.com/pi-rust/rpi-extension/pull/271))

## [0.1.101](https://github.com/pi-rust/rpi-extension/compare/rpi-web-v0.1.100...rpi-web-v0.1.101) - 2026-11-30

### Fixed

- *(sse)* preserve terminal host state when recovering event gaps ([#227](https://github.com/pi-rust/rpi-extension/pull/227))
- *(events)* bind transcript cursors to the native host lifetime ([#221](https://github.com/pi-rust/rpi-extension/pull/221))
- *(sse)* end root event streams after native host closure ([#223](https://github.com/pi-rust/rpi-extension/pull/223))
- *(web)* bound and reap update inventory commands ([#216](https://github.com/pi-rust/rpi-extension/pull/216))
- *(web)* keep in-flight update refreshes owned by the service ([#215](https://github.com/pi-rust/rpi-extension/pull/215))
- *(web)* retry failed update support probes ([#214](https://github.com/pi-rust/rpi-extension/pull/214))
- *(web)* bind update refreshes to their proxy setting ([#213](https://github.com/pi-rust/rpi-extension/pull/213))
- *(web)* honor forced update inventory checks ([#209](https://github.com/pi-rust/rpi-extension/pull/209))
- *(web)* report each session connection error once ([#157](https://github.com/pi-rust/rpi-extension/pull/157))
- *(web)* add Huawei-only cutout strip in browser fullscreen ([#166](https://github.com/pi-rust/rpi-extension/pull/166))
- *(web)* restore native mobile fullscreen behaviour from 0.1.85 ([#164](https://github.com/pi-rust/rpi-extension/pull/164))
- *(web)* paint a black cutout strip in mobile fullscreen ([#162](https://github.com/pi-rust/rpi-extension/pull/162))

## [0.1.100](https://github.com/pi-rust/rpi-extension/compare/rpi-web-v0.1.99...rpi-web-v0.1.100) - 2026-11-29

### Added

- *(web)* split runtime settings from session details, fold trace into details ([#143](https://github.com/pi-rust/rpi-extension/pull/143))

### Fixed

- *(web)* archive legacy idle sessions ([#154](https://github.com/pi-rust/rpi-extension/pull/154))
- *(web)* keep version badges inside narrow sidebar ([#152](https://github.com/pi-rust/rpi-extension/pull/152))
- *(web)* keep page chrome in mobile browser fullscreen ([#153](https://github.com/pi-rust/rpi-extension/pull/153))
- recheck session activity before idle retirement ([#148](https://github.com/pi-rust/rpi-extension/pull/148))
- harden session replay and retirement ([#144](https://github.com/pi-rust/rpi-extension/pull/144))
- *(web)* keep mobile fullscreen toolbar out of the display cutout ([#142](https://github.com/pi-rust/rpi-extension/pull/142))

### Other

- Fix subagent schema ownership and unlimited-turn display ([#155](https://github.com/pi-rust/rpi-extension/pull/155))
- Stream delegate text and estimated progress during refresh ([#156](https://github.com/pi-rust/rpi-extension/pull/156))

## [0.1.99](https://github.com/pi-rust/rpi-extension/compare/rpi-web-v0.1.98...rpi-web-v0.1.99) - 2026-11-28

### Fixed

- *(web)* make ask dialog non-modal with manual answers ([#132](https://github.com/pi-rust/rpi-extension/pull/132))

## [0.1.98](https://github.com/pi-rust/rpi-extension/compare/rpi-web-v0.1.97...rpi-web-v0.1.98) - 2026-11-28

### Fixed

- *(web)* probe for `rpi updates` before spending a model turn ([#127](https://github.com/pi-rust/rpi-extension/pull/127))

## [0.1.97](https://github.com/pi-rust/rpi-extension/compare/rpi-web-v0.1.96...rpi-web-v0.1.97) - 2026-11-27

### Added

- *(web)* add automatic update settings ([#116](https://github.com/pi-rust/rpi-extension/pull/116))
- *(web)* share a native Host across Web sessions ([#105](https://github.com/pi-rust/rpi-extension/pull/105))

### Fixed

- *(web)* open local Host sessions in the native default execution mode ([#123](https://github.com/pi-rust/rpi-extension/pull/123))
- *(web)* show compacting status during context compaction ([#110](https://github.com/pi-rust/rpi-extension/pull/110))
- *(web)* update session work time during active runs ([#122](https://github.com/pi-rust/rpi-extension/pull/122))

### Other

- *(release)* prepare workspace-wide SDK 0.31.0 release ([#124](https://github.com/pi-rust/rpi-extension/pull/124))

## [0.1.95](https://github.com/pi-rust/rpi-extension/compare/rpi-web-v0.1.86...rpi-web-v0.1.95) - 2026-11-27

First stable Web release after the 0.1.87–0.1.95 preview series, built from `main`
(production frontend without the preview badge).

### Added

- *(web)* add a progress ring to the composer action button (#102)

### Changed

- *(web)* remove the redundant Fork session action (#87)
- *(web)* revert the saved default model and thinking UI (#86)

### Fixed

- *(web)* deduplicate committed assistant messages across snapshot replay and the live SSE stream (#117)
- *(web)* show saved session history while native opens (#106)
- *(web)* align read thumbnails with tool labels (#104)
- *(web)* archive multi-selected sessions in one batch request and stay on the project view after archiving (#97)
- *(web)* show read images outside tool details (#100)
- *(web)* suppress completion notifications for skipped runs (#92)
- *(web)* keep mobile composer opaque over empty-state copy (#91)
- *(web)* keep queued messages visible when stopping a run (#84)
- *(web)* total every native run in the session work metric (#85)
- *(web)* improve installed workspace icons (#83)

## [0.1.94-preview](https://github.com/pi-rust/rpi-extension/compare/rpi-web-v0.1.93-preview...rpi-web-v0.1.94-preview) - 2026-11-26

### Fixed

- *(web)* archive multi-selected sessions in one batch request and stay on the project view after archiving

## [0.1.86](https://github.com/pi-rust/rpi-extension/compare/rpi-web-v0.1.85...rpi-web-v0.1.86) - 2026-11-23

### Other

- updated the following local packages: rpi-httpcore

### Fixed

- *(web)* acknowledge a steering send in the composer: while the queued message is being accepted the send button shows a spinning "Sending…" state instead of flipping straight back to the bare stop square

## [0.1.74](https://github.com/pi-rust/rpi-extension/compare/rpi-web-v0.1.73...rpi-web-v0.1.74) - 2026-11-20

### Fixed

- *(web)* restore reclaimed queue messages on stop ([#7](https://github.com/pi-rust/rpi-extension/pull/7))

### Fixed

- *(web)* keep streamed assistant replies from shrinking the transcript while Markdown reflows ([#371](https://github.com/pi-rust/rpi-package/pull/371))
- *(web)* sort recent chats by the latest settled turn instead of ordinary activity ([#372](https://github.com/pi-rust/rpi-package/pull/372))

## [0.1.66](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.65...rpi-web-v0.1.66) - 2026-11-20

### Added

- *(web)* remember a session's last-used model and thinking level: new sessions use the web-set defaults (per project), historical sessions keep the model/thinking of their last round, and a reopened native host restores them before the composer is usable ([#335](https://github.com/pi-rust/rpi-package/pull/335))

### Fixed

- *(web)* let Enter insert a newline in the mobile composer instead of sending ([#332](https://github.com/pi-rust/rpi-package/pull/332))
- *(web)* send unknown slash words as prompts instead of an error ([#334](https://github.com/pi-rust/rpi-package/pull/334))

## [0.1.65](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.64...rpi-web-v0.1.65) - 2026-11-19

### Changed

- *(web)* show recent chats inline in a five-row sidebar list and use the project logo as the browser favicon


### Fixed

- *(web)* release native hosts left waiting on an unanswered dialog: after the idle budget with no requests, the reaper cancels the pending dialog so the tool call settles and the host can later be closed without interrupting a running operation. Requires the matching `rpi-extcore` backend update.

## [0.1.64](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.63...rpi-web-v0.1.64) - 2026-11-18

### Fixed

- *(web)* keep the right-aligned composer metrics details fix (#306) and remove the #302/#296 changes from the stable line

## [0.1.63](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.62...rpi-web-v0.1.63) - 2026-11-17

### Fixed

- *(web)* regular-weight runtime labels, right-aligned details jump, inline recent chats

## [0.1.62](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.57...rpi-web-v0.1.62) - 2026-11-17

### Fixed

- *(web)* retry idempotent GET reads with a 30s timeout and bounded backoff ([#310](https://github.com/pi-rust/rpi-package/pull/310))
- *(web)* animate the stop indicator during send/stop transitions ([#312](https://github.com/pi-rust/rpi-package/pull/312))
- *(web)* restore panel state when leaving immersive mode ([#313](https://github.com/pi-rust/rpi-package/pull/313))
- *(web)* keep only the retained fixes on main ([#318](https://github.com/pi-rust/rpi-package/pull/318))

## [0.1.57](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.56...rpi-web-v0.1.57) - 2026-11-16

### Added

- *(web)* slim the sidebar and merge the right-hand panels

### Fixed

- *(web)* keep the project tree usable when recent chats expand ([#289](https://github.com/pi-rust/rpi-package/pull/289)) ([#297](https://github.com/pi-rust/rpi-package/pull/297))
- *(web)* copy the absolute local path in file previews ([#287](https://github.com/pi-rust/rpi-package/pull/287)) ([#288](https://github.com/pi-rust/rpi-package/pull/288))

## [0.1.56](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.55...rpi-web-v0.1.56) - 2026-11-14

### Fixed

- *(web)* remove the preview build badge from the sidebar ([#285](https://github.com/pi-rust/rpi-package/pull/285))
- *(web)* keep the working indicator off the last transcript row ([#284](https://github.com/pi-rust/rpi-package/pull/284))
- *(web)* make the inspector entry visible and put resources at the top
- *(web)* make the installed build self-identifying and uncached

## [0.1.55](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.54...rpi-web-v0.1.55) - 2026-11-13

### Fixed

- *(web)* let long resource names wrap inside the inspector

### Other

- *(web)* keep model preference e2e production-safe
- Merge pull request #274 from pi-rust/fix/web-resource-overflow

## [0.1.54](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.53...rpi-web-v0.1.54) - 2026-11-13

### Added

- *(web)* read-only resource catalog for global and project scopes, default steer

### Fixed

- *(web)* recover a session whose native host was retired
- *(web)* distinguish the runtime panel from the settings dialog by icon
- *(web)* keep the working indicator out of transcript flow
- *(web)* make the queue delivery kind reachable from the composer
- *(web)* keep the selected session alive for the advertised idle timeout
- *(web)* keep hidden project paths as plain text instead of dead previews
- *(web)* re-enqueue an edited next-run message with the host's spelling
- *(web)* preview raster files linked from messages
- *(web)* remember explicit model choices for new project sessions

### Other

- *(web)* account for the read-only resource catalog in the trace mock
- *(web)* tolerate a one-shot recovery probe in the keepalive guard

## [0.1.53](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.52...rpi-web-v0.1.53) - 2026-11-10

### Fixed

- *(config)* expand home paths for projects root
- *(web)* place provider key below base URL
- *(web)* allow safe Mermaid styling

### Other

- merge main into dev/web-hmr before PR merge

## [0.1.52](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.51...rpi-web-v0.1.52) - 2026-11-10

### Fixed

- *(tts)* support Edge TTS v2 token ([#247](https://github.com/pi-rust/rpi-package/pull/247))

## [0.1.51](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.50...rpi-web-v0.1.51) - 2026-11-09

### Other

- *(http)* split HTTP core server modules ([#243](https://github.com/pi-rust/rpi-package/pull/243))

## [0.1.50](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.49...rpi-web-v0.1.50) - 2026-11-08

### Other

- updated the following local packages: rpi-extcore, rpi-http

## [0.1.49](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.48...rpi-web-v0.1.49) - 2026-11-08

### Added

- *(web)* add free Edge TTS message reading
- *(web)* add current conversation message search
- *(web)* improve session actions and mobile conversation UX ([#235](https://github.com/pi-rust/rpi-package/pull/235))
- *(web)* add fork session sidebar action
- *(web)* auto-dismiss session notifications
- *(web)* show project labels in recent chats

### Fixed

- align local rpi-http dependency versions
- *(web)* align message reading actions
- *(web)* remove mobile message search focus ring
- *(web)* hide composer in mobile immersive view
- *(web)* keep pending queue visible during delivery
- *(web)* isolate recent chat rows from project navigation
- *(web)* allow generic type labels in Mermaid diagrams

### Other

- merge main into dev/web-hmr before PR merge
- *(web)* allow fork when organization actions are unavailable
- Merge pull request #234 from pi-rust/feat/recent-session-project-label

## [0.1.48](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.47...rpi-web-v0.1.48) - 2026-11-07

### Added

- *(web)* release idle session hosts

## [0.1.47](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.46...rpi-web-v0.1.47) - 2026-11-06

### Fixed

- *(web)* keep settlement errors visible ([#228](https://github.com/pi-rust/rpi-package/pull/228))

## [0.1.46](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.45...rpi-web-v0.1.46) - 2026-11-06

### Fixed

- *(release)* publish musl builds for non-voice extensions ([#222](https://github.com/pi-rust/rpi-package/pull/222))

## [0.1.45](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.44...rpi-web-v0.1.45) - 2026-11-06

### Fixed

- *(web)* preserve failure and retry feedback ([#218](https://github.com/pi-rust/rpi-package/pull/218))

## [0.1.44](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.43...rpi-web-v0.1.44) - 2026-11-06

### Other

- honor per-crate musl support matrix ([#215](https://github.com/pi-rust/rpi-package/pull/215))

## [0.1.43](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.42...rpi-web-v0.1.43) - 2026-11-05

### Added

- *(web)* notify when sessions settle
- *(web)* edit and delete provider configurations
- *(web)* configure image input support
- *(web)* configure maximum output tokens
- *(web)* configure provider context window
- *(web)* add provider model discovery and connection test
- *(web)* add provider configuration form
- *(web)* show pending answers and inspect code children
- *(web)* inspect bounded Code Mode child calls
- *(web)* expose provider management in runtime settings
- *(web)* toggle the existing conversation timeline from the toolbar
- *(web)* follow system light and dark appearance
- *(web)* upload pasted clipboard images and files
- *(web)* add paged history, file previews and execution traces

### Fixed

- *(web)* deduplicate settlement notifications ([#203](https://github.com/pi-rust/rpi-package/pull/203))
- *(web)* render session notifications as overlays
- *(web)* size image support checkbox
- *(web)* allow the public dev host
- *(web)* refresh full child phase windows
- *(web)* expose mobile fork and guard pending fork requests
- *(web)* guard session archival and permanent deletion
- *(web)* remove intrusive mobile provider suggestions
- *(ci)* stabilize Web production frontend release checks
- *(web)* simplify execution trace duration bars
- *(web)* reset file chooser before asynchronous uploads
- *(web)* navigate timeline questions inline without a popup
- *(web)* keep historical reader mounted during summary refresh

### Other

- sync dev web branch with main
- Merge remote-tracking branch 'origin/main' into dev/web-hmr
- *(web)* use the exact accessible send control name
- *(web)* synchronize release fixtures with session readiness
- *(web)* make branding checks portable across clean checkouts

## [0.1.42](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.41...rpi-web-v0.1.42) - 2026-11-05

### Other

- updated the following local packages: rpi-extcore, rpi-http

## [0.1.41](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.40...rpi-web-v0.1.41) - 2026-11-04

### Other

- updated the following local packages: rpi-extcore, rpi-http

## [0.1.40](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.39...rpi-web-v0.1.40) - 2026-11-04

### Added

- *(web)* show pending answers and inspect Code Mode children

## [0.1.39](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.38...rpi-web-v0.1.39) - 2026-11-03

### Fixed

- *(web)* expose mobile fork and guard pending fork requests ([#185](https://github.com/pi-rust/rpi-package/pull/185))

## [0.1.38](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.37...rpi-web-v0.1.38) - 2026-11-03

### Fixed

- *(web)* retire archived sessions and permanently delete native history ([#183](https://github.com/pi-rust/rpi-package/pull/183))

## [0.1.37](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.36...rpi-web-v0.1.37) - 2026-11-02

### Other

- updated the following local packages: rpi-extcore, rpi-http

## [0.1.36](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.35...rpi-web-v0.1.36) - 2026-11-02

### Fixed

- *(android)* confirm HTTP download links in system browser

### Other

- Merge pull request #172 from pi-rust/fix/android-http-links

## [0.1.35](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.34...rpi-web-v0.1.35) - 2026-11-02

### Added

- *(web)* expose provider management in runtime settings
- *(web)* toggle the existing conversation timeline from the toolbar

### Fixed

- *(web)* remove intrusive mobile provider suggestions

## [0.1.34](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.33...rpi-web-v0.1.34) - 2026-11-02

### Fixed

- *(ci)* stabilize Web production frontend release checks ([#173](https://github.com/pi-rust/rpi-package/pull/173))

## [0.1.33](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.32...rpi-web-v0.1.33) - 2026-11-02

### Added

- *(android)* save custom sites locally for reuse ([#169](https://github.com/pi-rust/rpi-package/pull/169))

### Fixed

- *(android)* inject node origins from build environment ([#168](https://github.com/pi-rust/rpi-package/pull/168))

## [0.1.32](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.31...rpi-web-v0.1.32) - 2026-11-01

### Added

- *(web)* add Android client, protected releases and system appearance ([#166](https://github.com/pi-rust/rpi-package/pull/166))

## [0.1.31](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.30...rpi-web-v0.1.31) - 2026-11-01

### Fixed

- *(web)* simplify execution trace duration bars

## [0.1.30](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.29...rpi-web-v0.1.30) - 2026-11-01

### Added

- *(web)* upload pasted clipboard images and files

### Fixed

- *(web)* reset file chooser before asynchronous uploads

### Added

- Add System / 随系统 appearance mode (the new default), following live OS light/dark changes without reloading chat or clearing drafts. Preserve existing explicit light/dark preferences and allow returning to System in Settings.

- Paste clipboard images and files into the composer using the existing project-scoped upload endpoint. Preserve native text paste, queue repeated/multi-file pastes, block premature sending, cancel uploads on session/project changes, and retain successful files and newer attachments across failures or delayed prompt acknowledgements.

## [0.1.29](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.28...rpi-web-v0.1.29) - 2026-11-01

### Other

- *(web)* use the exact accessible send control name
- *(web)* synchronize release fixtures with session readiness

## [0.1.28](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.27...rpi-web-v0.1.28) - 2026-11-01

### Added

- *(web)* add paged history, file previews and execution traces
- *(web)* offer icon-only continuation after failed or stopped runs

### Fixed

- *(web)* navigate timeline questions inline without a popup
- *(web)* keep historical reader mounted during summary refresh
- *(web)* collapse the right sidebar by default
- *(web)* keep timeline visible and page earlier history at its edge
- *(web)* move conversation timeline to the left
- *(web)* distinguish todo summaries from empty task lists
- *(web)* render readable delegated task reports
- *(web)* collapse consecutive todo updates into the latest card

### Other

- *(web)* make branding checks portable across clean checkouts
- Merge pull request #144 from pi-rust/fix/web-composer-continue
- Merge pull request #142 from pi-rust/fix/web-right-sidebar-collapsed
- Merge pull request #139 from pi-rust/fix/web-timeline-visible-history
- Merge pull request #137 from pi-rust/fix/web-timeline-left
- Merge pull request #136 from pi-rust/perf/web-session-snapshot-first
- *(web)* prioritize session snapshots before runtime hydration

### Added

- Fetch user-only timeline summaries in ten-question pages through capability-gated, leaf-pinned core/HTTP APIs. Open unloaded questions in a read-only 48-message historical context window with both paging directions, cancellation, explicit errors and a bounded old-host fallback.
- Add a default-closed execution trace with a correlated call tree, native-duration timeline, bounded inert details and an optional top-five duration ranking. Reuse already-observed messages, SSE and timings without extra trace requests, guessed execution schedules or external services.
- Preview project-contained Markdown/inline-code file links on demand with read-only syntax highlighting, line/range positioning, copy, retry and isolated cancellation. Keep fenced code inert and open HTTP(S) links in a safe new tab.
- Apply the locally bundled light rpi mark to workspace/login branding and browser icons; use 15px question-timeline spacing on desktop and phones.

### Fixed

- Navigate unloaded timeline questions inline in the main transcript instead of opening a historical popup. Replace one bounded 48-message page at a time with Earlier/Later controls and inline loading/error/Retry; return through Back to latest, without a modal focus trap. Keep live SSE/snapshots updating separately while live rows are hidden, preserve the selected page through summary refreshes, and cancel/ignore obsolete reads on a newer click, return to latest or session navigation. Reuse the existing native queries and pinned leaf/cursors; no runtime, backend, model, transcript-storage or deployment change.
- Fill the initial ten-question rail through bounded legacy history pages when native summaries are unsupported, preserving reading anchors and stopping on errors, exhausted/nonadvancing cursors or the ten-page budget.
- Preserve local model/thinking/command notices in their original message gaps through snapshot refresh and history pagination.
- Display original skill directory names for explicit SKILL.md reads and place successful-tool checks after elapsed time, before the disclosure chevron.
- End unfinished trace observations as unknown when the native host closes, without fabricating a settlement or duration; restore timeline keyboard focus after closing historical context, including development StrictMode.
- Keep new browser-test screenshots in Playwright-managed output paths instead of developer-specific directories.

## [0.1.27](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.26...rpi-web-v0.1.27) - 2026-10-31

### Other

- updated the following local packages: rpi-extcore, rpi-http

## [0.1.26](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.25...rpi-web-v0.1.26) - 2026-10-31

### Other

- updated the following local packages: rpi-extcore, rpi-http

## [0.1.25](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.24...rpi-web-v0.1.25) - 2026-10-30

### Fixed

- *(web)* render structured ask history cards
- *(web)* preserve global todo progress for filtered results

### Other

- Merge pull request #124 from pi-rust/fix/web-todo-progress

## [0.1.24](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.23...rpi-web-v0.1.24) - 2026-10-30

### Added

- *(web)* scrub conversation turns by dragging the timeline
- *(web)* slim conversation timeline into a scrollable rail
- *(web)* add conversation timeline and hide completed notes

### Fixed

- *(web)* keep timeline visible on tool-heavy initial pages

### Other

- Merge pull request #121 from pi-rust/feat/web-conversation-timeline

## [0.1.23](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.22...rpi-web-v0.1.23) - 2026-10-30

### Added

- *(web)* default to native tool names with mapped toggle
- *(web)* flag interrupted sessions in chat lists
- *(web)* render Mermaid flowcharts in chat Markdown
- *(web)* show authoritative elapsed time for completed runs
- *(web)* show uploaded files as readable attachment cards
- *(web)* present tools as compact Codex-style disclosures
- *(web)* page older messages automatically on upward scroll

### Fixed

- *(web)* remove redundant composer queue heading
- *(web)* align tool icons and trailing disclosure controls
- *(web)* preview long commands before expanding full text
- *(web)* unify user bubble corners and sender labels

### Other

- Merge pull request #119 from pi-rust/fix/web-image-rendering

## [0.1.22](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.21...rpi-web-v0.1.22) - 2026-10-30

### Added

- *(web)* enlarge transcript and Markdown images in a viewer

### Fixed

- *(web)* serve project raster image artifacts securely
- *(web)* render inline and user message images

### Added

- Add a tiny left-side conversation rail for loaded user messages: hold and drag vertically with a mouse or finger to switch questions in real time, scroll with a wheel to browse without navigating, hover/focus for a single localized preview, and click/tap or use keyboard arrows plus Enter to navigate. Held drags scroll long rails at their edges; release, Escape, pointer cancellation and session changes stop cleanly without a synthetic-click jump back. Keep active reading markers, mobile containment, image/attachment grouping and upward history paging without a full-session scan or extra timeline RPCs. Show even a single loaded question, and retain an ↑ history button when a tool-only initial page has no questions; explicit clicks reuse the existing bounded page loader.
- Add Settings → Tool names to switch between exact native names (the default) and mapped/localized action labels across all tool cards. Save the choice locally, preserve expansion, targets, details and timings, and leave native calls and transcript data unchanged.
- Show compact translated interruption/resume hints in desktop and mobile session lists from existing error and settlement metadata, with accessible explanations and no per-session RPC reads. Active retries suppress old errors; normal stops, declined operations, and offline/closed sessions without evidence are not mislabeled. This does not add persistent crash detection for registry-only offline sessions.
- Render fenced `mermaid` flowcharts (`flowchart`/`graph`) and sequence diagrams locally as zoomable SVG images, with source/copy controls, theme updates, mobile containment and debounced streaming recovery. Lazy-load the pinned Mermaid dependency; reject authored configuration, shape metadata, HTML/images and custom CSS before rendering, retaining exact source for invalid, unsupported or oversized diagrams.
- Show Codex-style total elapsed time after completed conversation runs, including stopped/failed runs, in both live and historical views. Use matching native operation start/finish records through a bounded, resumable core/HTTP query; never estimate from individual tool times or browser clocks. Requires the matching backend update; unavailable or incomplete timing metadata is omitted.
- Open transcript and Markdown images in an accessible, keyboard-operated viewer with fit-to-window and scrollable original-size modes.
- Load earlier transcript messages automatically when scrolling near the top, using smaller 48-entry pages with request deduplication and stable reading position, including late-loading images.
- Present tool calls as compact Codex-style activity summaries with paths, commands, change counts and timings; reveal code, outputs, images, diffs and structured plans with one click or keyboard activation. Place tool/status icons on the left and the expand/collapse chevron at the far right. Preserve expansion through live updates without jumping to the bottom.
- Preview long shell commands as four rendered lines inside tool details, with a separate localized expand/collapse control. Keep short commands uncollapsed and copy the complete original command even from the preview.
- Display uploaded documents as compact filename/type cards instead of UUID-prefixed internal paths; expand to inspect or copy the unchanged upload path. Preserve inline user commentary and show known file sizes and image previews before sending.

### Fixed

- Show an icon-only composer Continue action with a localized tooltip and accessible name for native pending recovery or explicit failed/interrupted/manually stopped run settlements. Acknowledging Stop alone does not expose Continue before native settlement. Use native resume when available, otherwise send an explicit continuation instruction only on user action; preserve draft/attachment Send and running Stop, reject duplicate/stale submissions, and keep recovery available after notice dismissal or a rejected request without inventing work from ordinary network errors.
- Start the right-side project files/changes panel collapsed at every viewport width and after reload; retain manual toolbar toggling and the panel's close button.
- Keep timeline ticks clearly visible without activation and show up to ten at once, scrolling excess nodes. Load one bounded 48-message page when the reader scrolls to the earlier edge, releases an upper-edge scrub, or presses Up/Home again on the first node. Preserve both reading anchors, manual ↑ retry and legacy/loading visibility; guard wheel bursts, failures, stale sessions and tool-only pages against repeated reads or full-history scans.
- Move the conversation timeline to the left on desktop and phones, reserving left-side message space and opening previews inward to the right. Preserve narrow sizing, keyboard/mouse/touch navigation, hover-preview access and bounded history paging.
- Prioritize the bounded conversation snapshot on session switch: restore history, native lifecycle state and SSE before loading runtime metadata and catalogs. Defer and serialize diagnostic reads, abort superseded browser requests, ignore stale session/event callbacks, avoid a duplicate state read from old settlement ticks and leave active-session re-selection unchanged. Preserve legacy status fallback, read-only local slash commands, authentication and snapshot/replay boundaries; slow or failed auxiliary metadata no longer blocks an authoritative snapshot.
- Distinguish summary-only todo results from empty task lists: retain progress such as 4/4, explain that task details were not returned, and omit misleading “0/N listed” text and empty checklists. Actual empty lists keep their own message; old lists are not inferred or backfilled as current task state.
- Render `delegate_task` history and live results as read-only task/report cards, with Markdown reports, roles, child status, turns used and explicit turn-limit warnings. Fold execution metadata and original JSON away, retain readable progress/errors and actual call timings, and preserve live expansion without changing native child lifecycle, task execution or history.
- Collapse consecutive todo updates into the latest card, with previous calls available in a closed earlier-updates disclosure instead of repeated progress cards. Keep errors, active calls and native run footers visible; preserve expansion and reading anchors through live updates and older-page prepends without modifying task state/history or issuing new reads.
- Render ask tool history as read-only structured question/answer cards rather than raw JSON, including option descriptions, selections, comments, free text and multi-question ID matching. Keep confirmations, cancellation and errors distinct, preserve native summaries and call timings, and hide raw payloads behind an opt-in disclosure without changing the live answering flow or native history.
- Preserve todo progress from the native result header when completed items are filtered, instead of recounting only listed tasks (for example, keep 6/7 rather than 0/1). Explain partial lists, retain in-progress markers, support header-only/empty and legacy checklist results, and distinguish a completed todo operation from completed tasks without changing native state or call timings.
- Omit generic successful-completion chat notes (Run completed / 运行状态：已完成) while keeping meaningful summaries, error/stopped states, elapsed footers and native settlement/history behavior.
- Omit the redundant visible Queue label above pending composer messages while preserving the count, preview, item actions and localized accessible expand/collapse names.
- Use equal user-message corner radii and show the localized sender label only once instead of repeating it in both avatar and name.
- Render inline Markdown `data:image` sources without allowing data URLs in links or raw HTML.
- Preserve user image blocks in snapshots, reloads and live message events, including image-only messages, without duplicating start/end rows.
- Resolve local raster image references against the active project and serve authenticated image bytes through the project API instead of receiving the Web/Vite SPA HTML fallback. Requires the matching backend update.

## [0.1.21](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.20...rpi-web-v0.1.21) - 2026-10-29

### Fixed

- *(web)* keep project archive actions visible without hover

## [0.1.20](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.19...rpi-web-v0.1.20) - 2026-10-29

### Added

- *(web)* add permanent session deletion
- *(web)* add project archiving

### Fixed

- *(web)* restore archived chats and unblock production regression checks
- *(web)* preview image attachments without mime type
- *(web)* withdraw queued message when editing

### Other

- Merge main into feature-1028 and preserve canonical durable recovery
- Merge remote-tracking branch 'origin/feat/project-archive' into HEAD
- *(web)* align e2e expectations with queue UI

## [0.1.19](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.18...rpi-web-v0.1.19) - 2026-10-29

### Other

- updated the following local packages: rpi-extcore, rpi-http

## [0.1.18](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.17...rpi-web-v0.1.18) - 2026-10-28

### Other

- updated the following local packages: rpi-extcore, rpi-http

## [0.1.17](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.16...rpi-web-v0.1.17) - 2026-10-28

### Other

- updated the following local packages: rpi-extcore, rpi-http

## [0.1.16](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.15...rpi-web-v0.1.16) - 2026-10-28

### Other

- *(transcript)* reduce session snapshot and branch polling cost

## [0.1.15](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.14...rpi-web-v0.1.15) - 2026-10-28

### Other

- *(web)* align e2e expectations with queue UI ([#95](https://github.com/pi-rust/rpi-package/pull/95))

## [0.1.14](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.13...rpi-web-v0.1.14) - 2026-10-28

### Fixed

- *(web)* add send-now queue action and expand projects ([#92](https://github.com/pi-rust/rpi-package/pull/92))

## [0.1.13](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.12...rpi-web-v0.1.13) - 2026-10-28

### Other

- updated the following local packages: rpi-extcore, rpi-http

## [0.1.12](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.11...rpi-web-v0.1.12) - 2026-10-26

### Fixed

- *(web)* deduplicate restored settlement notes

### Other

- Merge pull request #81 from pi-rust/fix/web-settlement-dedupe

## [0.1.11](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.10...rpi-web-v0.1.11) - 2026-10-26

### Added

- *(web)* refine workspace composer and tool output

## [0.1.10](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.9...rpi-web-v0.1.10) - 2026-10-25

### Added

- *(durable)* add branch-backed durable runtime

## [0.1.9](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.8...rpi-web-v0.1.9) - 2026-10-25

### Other

- *(snapshot)* parallelize messages and history requests
- add architecture boundary guidance

## [0.1.8](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.7...rpi-web-v0.1.8) - 2026-10-24

### Fixed

- *(web)* improve session loading and workspace UI

### Other

- extract shared extension core and HTTP adapter

### Fixed

- Show the session's project directory and Git branch beside the composer, with linked-worktree detection and compact path truncation on narrow screens.
- Load the latest 80 messages for the initial snapshot and fetch model catalogs after history, while retaining native pagination for earlier messages.
- Return native structured `ask_user` answers, including multiple choices and comments, without changing permission dialog responses.
- Keep the mobile composer at its intended 14px corner radius instead of inheriting the desktop's 17px radius.
- Use square corners for fenced code blocks and remove the nested preformatted border that doubled the frame and heading separator.
- Restore token and cache metrics from the latest historical response when legacy session totals are unavailable, retain them across diagnostic refreshes, and derive input/output counts from native aggregate statistics.
- Keep the composer footer on one line with input, output, cache hit rate and context usage/capacity; move total/cached tokens and secondary metrics into the expandable details.

## [0.1.7] - 2026-10-24

### Changed

- Prefer `rpi --webserver` for starting the Web server, including `=init`, `=help`, explicit configuration paths, and host `--port` / `--bind` overrides. Keep `--web` as a compatibility alias with the same configuration and session storage.
- Reject different values supplied to `--webserver` and `--web` together, and retain service-entry conflict checks and inactive RPC child behavior.
- Document how React/Vite assets are built, embedded in the extension, and served without a separate frontend process.

### Fixed

- Allow the generated, ignored frontend bundle to be included during crate publication, fixing the release failure caused by Cargo's dirty-file check.

## [0.1.6](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.5...rpi-web-v0.1.6) - 2026-10-23

### Added

- *(e2e)* mock stats data and update shell card assertions
- *(rpi-web)* add MenuSelect component and background process helper

### Fixed

- *(web)* restore desktop chrome after the mobile responsive pass
- *(rpi-web)* prevent console windows in background processes
- fix queued message editing

### Other

- *(web)* note the desktop chrome and toolbar fixes in the changelog
- *(web)* stop tracking generated frontend bundle
- *(release)* bump workspace to 0.1.9
- *(rpi-web)* add session tags and sidebar filters`

### Fixed

- Restore the desktop workspace chrome after the responsive pass: keep the rounded buttons, cards, popovers and composer instead of the global square-corner override, and restore the missing `--radius` token.
- Hide the mobile-only session switcher and its backdrop on desktop, and keep the connection status chip in the toolbar.
- Keep the model and thinking (provider) pickers in the composer only instead of duplicating them in the top-right toolbar.
- Prevent background RPC, Git and authentication refresh processes from opening console windows on Windows while preserving their standard I/O and shutdown behavior.

### Added

- Add durable session tags, server-side session list filters, and sidebar tag/status filtering.
- Add a session tag editor with bounded, normalized tag persistence.

### Notes

- Session search currently indexes project names, session titles, IDs, and tags without opening offline native hosts. Transcript full-text search remains a follow-up feature.

## [0.1.5] - 2026-10-21

### Changed

- Render shell tool calls as terminal cards: the command stays on one summary line with the elapsed time, the full command is shown with a copy button, and output is displayed as cleaned plain text (ANSI colours removed) instead of JSON. Long commands and output stay contained on narrow screens.

### Added

- Accept `rpi --web --port N` and `rpi --web --bind ADDR`: the extension reads the host's parsed CLI flags and applies them after every configuration file, matching the standalone `--port` / `--bind` behavior.
- Read global Web settings from `~/.rpi/agent/web.json`, honoring `RPI_CODING_AGENT_DIR`, so Web configuration lives beside the host's other agent files. A legacy `~/.rpi/web.json` is still read first and overridden by the agent-dir file.

## [0.1.4](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.3...rpi-web-v0.1.4) - 2026-10-21

### Added

- *(web)* show a terminal server status page after startup ([#49](https://github.com/pi-rust/rpi-package/pull/49))

- Display a terminal Web server status page after binding, with version, listening IP, actual port, browser URL, project, authentication state, Host rules, and Ctrl+C guidance. Report stopping/stopped states during graceful shutdown.
- Support IPv6 listener addresses and use OS-assigned ports consistently in startup output and Host validation. Verify startup and HTTP access on all five release platforms.

## [0.1.3](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.2...rpi-web-v0.1.3) - 2026-10-21

### Fixed

- *(web)* preserve command feedback during initial history load ([#47](https://github.com/pi-rust/rpi-package/pull/47))

- Preserve local command feedback while the initial transcript snapshot loads, and wait for the model catalog before resolving slash model names.

## [0.1.2](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.1...rpi-web-v0.1.2) - 2026-10-21

### Added

- *(web)* display durable tool execution timings and support native extension ([#45](https://github.com/pi-rust/rpi-package/pull/45))

- Show live tool execution durations, freeze timers on completion or interruption, and preserve completed Bash timings across page reloads and service restarts.

- Add a native `rpi --web` extension entry point alongside the standalone executable, including `rpi --web=init`, shared JSON configuration, embedded frontend assets, and bounded shutdown of HTTP streams and native session children.
- Publish a standard `rpi-extension.json` with five-platform extension libraries, plus separate standalone archives built with the same verified frontend.

## [0.1.1](https://github.com/pi-rust/rpi-package/compare/rpi-web-v0.1.0...rpi-web-v0.1.1) - 2026-10-21

### Added

- *(web)* load startup settings from .rpi/web.json ([#43](https://github.com/pi-rust/rpi-package/pull/43))

- Load global `~/.rpi/web.json` and project `.rpi/web.json` settings, with explicit `--config`, CLI overrides and non-overwriting `--init` setup. Keep existing session storage defaults and support `allowedHosts` in JSON.

## [0.1.0] - 2026-10-21

- Initial project and chat workspace with Chinese/English interfaces, password login, Markdown rendering, streaming RPC, tool/permission dialogs, model settings, history recovery and file previews.
- Publish portable binaries with the verified frontend for Windows, Linux and macOS. The native `rpi` host is installed separately.
