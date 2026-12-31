# rpi-tui

A terminal frontend for `rpi --mode rpc`. The frontend owns the editor, input
loop and rendering. It uses the same `rpi-extcore` session, event and transcript
services as Web and ACP. The native RPC host owns the agent, tools and saved
transcripts. The standalone binary uses pipes to its local RPC child.

With a native host that supports skill exclusion, use `rpi-tui --exclude-skills mail,goal`
or `rpi --tui --exclude-skills mail,goal` to omit specific skills after discovery.
Repeat the flag to add names. This applies to native sessions and resource reloads.

## Install and run

Use a host build whose `rpi install --help` lists `rpi install rpi-tui`.
Automatic local startup with this extension requires a host build that supports
the workspace handoff. The current-host smoke test uses [this host source
revision](https://github.com/bigfish1913/pi-rust/tree/4cc622cac4957cb8e76c18cbc3452e0a83c61e3f).

Install the extension once, then run `rpi` from your project directory for each session.

```sh
rpi install rpi-tui
rpi
```

Ordinary interactive launches use the installed frontend and the native
platform screen default. Same-project continue and resume use the existing
native session files, including exact paths in large session directories. On macOS,
plain `rpi` also attaches to an initialized default Host area when configured
for its current project. The Host selects the agent and session. Use `rpi --native-tui` to choose the built-in interface
for one launch. `rpi uninstall rpi-tui` removes the installed frontend.

The standard shell, PowerShell and global npm installers attempt this package
installation after installing a supporting rpi binary. An unavailable package
or a plugin that cannot register leaves the built-in interface available. If the
frontend index cannot be opened, automatic startup preserves it and uses the
built-in terminal before opening any session writer.
Headless modes, existing Host entry points and launch arguments outside the
automatic frontend's supported set retain their native handling. The `rpi`
process still owns execution, permissions and native transcripts.

## Run from source

```sh
cargo build --locked --manifest-path packages/rpi-tui/Cargo.toml
./target/debug/rpi-tui --rpi /path/to/rpi
```

Run from the project directory with a model configured in rpi. `--rpi` defaults
to `rpi` on `PATH`. Use `--resume` to choose a saved session in the current
project. Tab switches between the project and all workspaces in the native
session directory. Type or paste a title or ID fragment to filter. Move with
the arrow keys and press Enter to resume. During discovery, the picker waits
for older pages to be ranked before applying navigation and Enter. The mouse
wheel moves the selection at startup and scrolls the transcript inside an
active session. At startup Esc clears the filter, then exits when the filter
is empty. `--session-id ID` opens a native transcript
in the current project, including one created outside the TUI index. `--session-dir`
overrides the native transcript directory. `--registry` overrides the TUI index at
`~/.rpi-tui/sessions.json`. The default index has one writer. Another local window
can run with a private temporary index, and its transcripts remain discoverable
in native storage. Explicitly configured index paths require one writer each.
To send prompts on launch, pass one argument per turn. For example,
`rpi-tui @notes.md "Review the notes" "List the next steps"` sends two
requests in order. With the plugin, use `rpi --tui=true "Review the notes"`
to keep the first prompt separate from the optional flag value.
The frontend resolves `@FILE` arguments in the launch directory. It attaches
UTF-8 text and images to the first turn. PNG and JPEG are sent unchanged.
Local hosts advertising `semantics.promptImageFormats` as `gif-webp-v1`
receive original GIF and WebP data for both file arguments and pasted images.
Other hosts receive a PNG of the first frame. BMP input is always converted
to a still PNG. Terminal preview conversion does not change the model input.
An ordered RPC prompt can carry 32 KiB of text and four images. A local
host advertising `semantics.promptImageBatch: "v1"` accepts up to 63 small
images, reserving one of the 64 blocks for text. The limits remain 1 MiB per
image, 2 MiB combined, 2000 pixels per side and 16 million pixels combined.
Older hosts and remote sessions keep the four-image limit.
Esc cancels the active run and drops remaining launch prompts. Session
switches do not repeat these prompts.

In Apple Terminal, iTerm2 and SSH or Mosh sessions, the startup logo uses
colored terminal cells to avoid gaps between block glyphs. It keeps the same
eight-row layout and switches to a six-row wordmark in a narrow pane.

Use `--tui-mode regular` for terminal scrollback or `fullscreen` for the default
scrollable viewport.

`--continue` opens the newest session with content, falling back to the
newest empty session if necessary. `--session` and `--fork` accept a native
ID, an unambiguous ID prefix or filename fragment, or a native transcript path.
With `--fork SOURCE --fork-entry MESSAGE_ID` the new branch ends before the
selected message. Use `--fork-position at` to include it. The frontend checks
the actual branch boundary before opening the fork. The shared Host socket
supports inclusive cuts only. `--no-session`
and `--mini` use an in-memory native session and a temporary frontend index.
`/new` and `/clear` keep the current storage mode. With `--no-session`,
explicitly opening a saved session or importing a complete journal switches to
persistent history. With `--mini`, the session picker is read-only and the
host disallows importing, forking and exporting sessions.
Local sessions use the active project’s trusted `.rpi/settings.json` for startup
appearance, editor padding and the maximum number of completion rows.
Use `--verbose` to show startup details even with quiet startup enabled.
Use `--name TITLE` or `-n TITLE` to name the initial session and
`--name=` to clear a saved name. With `--fork` the name applies only to the
destination. `--timeout SECONDS` sets a positive model request deadline.
`--stream-idle-timeout SECONDS` limits gaps between response bytes. Zero
disables the idle timeout. These deadlines follow subsequent owned sessions.
Use `--thinking`, `--system-prompt`, repeated `--append-system-prompt` and
`--base-url` to configure the local RPC child. When `--api-key` is supplied,
the frontend hands the override to a supporting child through its stdin pipe.

For standalone exact selection, pass `--resource-config FILE`. A transition
uses `--session-id ID --resource-transition FILE` with the native operation ID
and expected binding. The owning service fences the session and verifies the
native result before allowing further work. Native exact startup requires a
trusted project. Use standalone `rpi-tui` for exact declarations. Native policy
reserves exact startup for RPC children and rejects stdio-owning plugins in an
exact resource profile. `--tui-footer` accepts `full`, `context`, `hidden` or `auto`.

In a locally owned session, `/session` opens the saved-session picker and
`/resume ID` opens a session by its full ID in the current project.
An unknown ID or an ID from another project opens the picker.
`/new` starts a session and keeps the previous transcript. During a reply,
a session switch waits for the current turn to settle. Unsent editor text stays in the editor. A running
`!` shell command must finish or be cancelled before a switch.
`/clone` duplicates the current branch and `/fork ID`
starts a new session at the specified entry. `/name TITLE` names the current
session in the local index. An explicit entry UUID that cannot be found
leaves the source session active. Staged images stay with the unsent draft
across a fresh `/new` or `/clear` in the same project. Other successful
session switches clear the images and show a notice. A failed switch or
resuming the current session keeps staged images and recovered drafts.
A fresh session also keeps drafts recovered from the queue. Review any
remaining drafts with `/draft-next` before switching to another conversation.
The editor shows the number of images carried over with a draft.
Forking at an entry keeps the active model, thinking level and tool choices.

On Unix, `--host-socket /absolute/path/to/rpc.sock --session-dir /absolute/path`
uses a running local Host through the existing private socket transport. On
macOS, `--host-area NAME` uses the detached native Host area RPC bridge. Grant
`ask_user` in the named Host tool profile to use its question mailbox.
For TCP clients, `rpi-tui --connect HOST:PORT` starts and owns one session on
`rpi-server`. Supply `RPI_SERVER_TOKEN` or `--token` for authentication. Startup
settings for remote sessions come from the server. The client requests session
cleanup on exit. If the connection is lost, the server can retain the session.

To start the same frontend as an extension, load its library with the standard
plugin loader:

```sh
rpi --extension /path/to/librpi_tui_extension.dylib --tui
rpi --extension /path/to/librpi_tui_extension.dylib --tui=resume
```

Use `.so` on Linux or `.dll` on Windows. The plugin uses the existing SDK CLI
flag and stdio lifecycle. It runs the same frontend as the standalone command
and starts RPC with the executable that loaded it. The plugin takes optional
`--tui=resume` or `--tui=help` values and uses `--tui-screen=regular` to
select regular mode. It needs a terminal on stdin and stdout. The launcher
forwards native model, provider, session directory and resource discovery flags
including `--local-only` and `--project-only` to its RPC child.

Enter submits. Up and Down recall previously sent prompts at the editor boundary.
Ctrl+L opens model selection, and `/m` and `/think` alias `/model` and `/thinking`.
Ctrl+G edits the draft with `RPI_EXTERNAL_EDITOR`, `VISUAL` or `EDITOR` when the
session is idle. Ctrl+Shift+F or `/find QUERY` searches loaded transcript rows.
Enter and Shift+Enter move through matches. Esc closes search.
The terminal reads the native agent's `settings.json` keybindings. `/hotkeys`
shows the active bindings. Use `/hotkeys extended` for the additional terminal
shortcuts. Prompt bindings for clear and interrupt do not replace a selector’s
own Escape key. Double Escape requires consecutive presses with no text or
images in the editor. On Unix, Ctrl+Z hands the terminal back to the shell.
Run `fg` to return to the same draft and session.
During a run, tool cards appear as the model streams its calls. A Bash card
waits for the command text. When a provider schedules a retry, the dock
shows the attempt number, retry limit and remaining delay. Esc cancels the
run during this wait. The final transcript follows the native session history.

During a run, Enter queues steering and Alt+Enter queues a
follow-up on hosts that support it. In the prompt editor, Alt+Enter sends
the message directly, including lines beginning with `!`, `!!` or a slash
command. Use plain Enter to run a command. Credential entry stays in the
login flow. Submitted text is trimmed at both ends. A rejected prompt
keeps the original draft available.
`/queue` lists pending messages. The dock also shows pending steering and
follow-up messages. With a host that advertises draft recovery,
`/dequeue` recalls them without interrupting the current run. Esc and `/abort`
cancel an active run and recover unconsumed prompts. Recovered prompts
retain their individual text and attachments. The next recovered draft loads
when the current draft is sent, or use `/draft-next` when the editor is empty.
`/compact` summarizes a conversation, with optional guidance after the command.
`/resume-pending` continues an interrupted native run when one is available.
Use ↑/↓ to highlight a row in a selector. Type to filter in `/model` and
`/provider`. In the `/tools` checklist, Enter toggles the highlighted tool.
Use `/tools filter` for a searchable checklist. The session must keep at least
one active tool. In editor suggestions, ↑/↓ and Alt+P/N stop at the first
and last rows. Enter accepts a highlighted slash command even when the keys
arrive together. An unambiguous `@file` completion stays in the editor.
In the middle of a filename, explicitly select a candidate and press Enter
to replace the whole token. Tab preserves mismatched suffixes. Ordinary
paths leave the arrow keys available for editor movement and history.
`/models` lists models and `/model [provider/]id` selects one directly.
`/thinking LEVEL` sets the reasoning level directly. `/quit` and Ctrl+D with an
empty draft exit. Saved local sessions print a resume command on exit.
Temporary sessions omit it. Ctrl+C clears the draft. Press it twice to exit.
In regular mode the exit messages and shell prompt appear below the last
terminal row, preserving the editor, footer and conversation in scrollback.
In fullscreen mode, Page Up and Page Down scroll by one viewport with
four lines of overlap. At the edge of the viewport they
switch history pages. End jumps to the latest message. Use `/history older`,
`/history newer` and `/history latest` for the same page navigation. The
terminal reads up to 50 native entries at a time and retains cursors for the
return trip. If a page starts with tool results, the terminal can look back
up to four pages on the same branch for matching call arguments. It keeps the
current page intact if the lookup fails or exceeds two seconds. A reply that
arrives while browsing leaves the older page in place.
`/usage` reads the native session's token totals. `/context` browses loaded
context files, skills, and prompt templates. The header and overview use the same
resource inventory. Each group previews up to 16 native pages locally or
4 on shared connections. Each page holds up to 40 rows or 32 KiB.
A continuation mark indicates more entries. `/skills` and `/context` display
`[hidden]` for skills that disable model invocation. When the native inventory
omits this flag, an owned local session checks the first 16 KiB of the selected
skill files on startup and successful reload. Paths must belong to a permitted
skill source and the name and description must match the inventory. Shared
and exact sessions rely on host metadata.
`/context browse files`, `/context browse skills` and `/context browse templates`
open paged lists. Type to filter the current page. Page Down applies a new
query across pages, then Page Down and Page Up browse the results.

`/skills` lists skill descriptions. `/skills NAME [instructions]` uses the
loaded skill and shows an activation notice. `/skill:NAME` reads the live
file unless the host pins the resource. `/prompts` lists prompt templates
and prepares `/template:NAME` for native quoted arguments. Tab completes a
slash command without adding a space. Type a space before the arguments.

On owned local sessions with a complete native command and resource catalog,
registered commands take precedence. The host receives an unregistered
slash line as typed, including a bare template name such as `/greet` and
an unknown `/skill:NAME`. Use `/template:greet` to expand the template.
`/copy` copies the last assistant reply. `/commands` lists host extension
commands. Commands that return a
selector or editor can continue through the TUI. User questions use a separate
input area, preserving the current chat draft. Use ↑/↓ and Enter to select,
Space to toggle multiple answers, or choose “Type another answer…” when
offered. Esc cancels the question. Paste local image paths to stage images.
Relative paths and extensionless files work too. The frontend detects the format from the bytes
and applies the same conversion as for startup attachments. A symbolic
link or a path with an unfinished quote stays in the editor as text.
Newline-separated paths accept Finder's escaped spaces. Drops exceeding any negotiated image limit
leave existing attachments unchanged.
Separate paths with newlines or use quotes and escaped spaces. The editor
treats pastes larger than 16 KiB or containing more than 64 paths as text.
Check the draft before sending a long file list. When a picker, search box or
dialog has focus, pasted paths stay in that field or are ignored.
Ctrl+V accepts local bitmaps and file lists from Finder or Explorer. Over SSH
or Mosh, use the terminal’s paste command to supply text from the client.
An image-only draft keeps Ctrl+D from exiting. Enter runs `/detach-images`
locally, even while a reply is streaming. Alt+Enter sends literal prompt text
and any staged images. Click reasoning to expand or
collapse it. Images and commands depend on the model and transport capabilities.

SSH and Mosh clients copy via OSC 52. Paste from the client terminal in
these sessions. Set `PI_CLIPBOARD_OSC52=1` to prefer OSC 52 locally. The
`RPI_OSC52_MAX_ENCODED_LENGTH` setting limits the Base64 payload to 100,000
bytes by default. Zero removes that limit. If copying fails, `/copy` displays
the first 200 characters of the reply for manual selection.

`/settings` opens the terminal settings. Use ↑/↓ to move, Enter or Space to
change a setting or open a submenu, and Esc to close. `/scoped-models` chooses the local
model cycle list. Enter toggles a row and Esc saves the scope. Ctrl+P and Ctrl+Shift+P cycle through that list, and Shift+Tab
cycles the native model’s supported thinking levels. On editable local
sessions, the Default model and Default thinking selectors save the host's
native defaults. The same menu controls thinking visibility, copy on selection,
and the chat editor's padding on the next launch. It also controls terminal
progress, double-Escape actions, startup details, upgrade notes, cache miss
notices and the suggestion count for Tab completion of slash commands. The
local HTTP idle timeout setting applies to future native sessions.

On local startup the TUI runs `rpi updates refresh --json` once in the
background. Available host and extension updates appear above the transcript
with their upgrade commands. Regular mode also shows a muted one-line hint
near the editor. The check never installs updates. Switching sessions clears
startup notices. `quietStartup` only hides the welcome listing.

Use `--offline`, `RPI_OFFLINE=1` or `RPI_DISABLE_UPDATE_CHECK=1` to skip
the check. Remote TCP sessions and exact resource selections skip it too.
The upgrade notices are independent of the release notes for an already
installed version.

`/version` displays the native host version. `/changelog [all]`
shows the notes bundled with the native host. `/hotkeys` lists terminal shortcuts.

`/theme` selects a preset or a theme installed in the local agent `themes`
directory. On owned local sessions with standard resource discovery, trusted
projects also contribute `.rpi/themes`. Project files take priority over global
files with the same name. A successful `/reload` checks project trust again,
rebuilds the list and redirects the file watch. `/theme NAME` applies a
preset or discovered theme directly. For a single launch,
`--theme NAME_OR_FILE` selects a built-in preset, discovered theme or JSON
file. `--no-themes` skips the saved theme and custom theme discovery.
Startup leaves the saved choice intact. The terminal checks the
active theme file once a second. A failed edit keeps the previous palette
and reports the error. A successful edit reapplies the palette and saves the active theme.
Switching to a preset stops the watch. After the active file is deleted,
`/reload` falls back to dark. `/images` opens the inline image selector, including
when given `on` or `off`. Use `/images set on` or `/images set off` to apply
the change directly, including to images already in the transcript. The frontend saves
these choices in the native agent’s `settings.json`. Existing `tui-settings.json` preferences supply defaults for unset fields.

`/name NAME` saves a display name in the native transcript. `/export [md|html|jsonl]`
writes the native export into the frontend's working directory.
Local exports use a portable session name, the active entry ID or `session`.
Unsafe names, named Host and remote exports use the validated RPC filename. Existing
files are preserved by appending a numeric suffix. `/share` attempts to publish a Gist with the local `gh` CLI and falls back
to the clipboard on failure. `/share clipboard` always copies locally.
`/share gist` reports publication failures directly. `/import PATH` validates and copies a native session
file into the current project's session directory, then opens it. It is
available on local connections that can switch sessions.

On editable local sessions the provider picker includes add and remove actions.
Choosing a provider switches to its current, saved or first available model
and saves the default through the host. The local native catalog includes
providers without credentials. Only authenticated models loaded by the session
can be selected.
`/provider add` opens the provider form and `/provider remove ID`
removes a saved provider configuration. Restart rpi after adding or removing
a provider. Removing the default provider also clears its saved default model.
`/trust [yes|no|clear]` updates the native
project's trust record. Use `/login` to choose a provider and enter a masked
API key or OAuth response. The native shortcuts `/login PROVIDER KEY` and
`/login KEY` also work. The single argument form treats an unrecognized
token as an Anthropic key and can replace the saved credential. A provider
name alone reports a missing key. Inline login arguments are masked and
excluded from draft sharing, completion and prompt recall.
`/logout [provider]` removes saved credentials and revokes a stored OAuth grant.
The terminal asks the native host to refresh providers after a credential change.
OAuth prompts show the provider's URL and instructions. Esc cancels response
entry. While a provider request is pending, keystrokes never go to the chat
draft. The host owns an in-flight exchange or revocation. Esc dismisses a
pending interaction when the request returns and cannot undo a completed save
or revocation.
TCP and named Host sessions use credentials and trust managed by their owners.

On frontend-owned local sessions with shell support, `!command` runs in the
native session's working directory and records the output in context.
`!!command` records the output in the transcript and excludes it from model
context. Esc cancels a running shell command. Ctrl+O expands tool output and live shell output. Completed shell commands
appear as native `bashExecution` journal entries. Ctrl+T toggles thinking visibility. Local switchable sessions restore
these choices on reopen. Ctrl+X copies the mouse selection, editor selection
or last assistant reply, in that order. A failed mouse copy keeps the selection
highlighted so you can retry with Ctrl+X.

Collapsed tool headers show the visible line count for reads, line changes for
edits and writes, or the PowerShell exit code when available. Failed tools
show the first nonempty line of the error. After a live run that used tools,
the terminal shows elapsed time and the number of calls. Reopening a session
restores the tool headers without adding run summaries to the transcript.

### Tidy mode

Use `/tidy on` to enable folding or `/tidy off` to disable it. `/tidy` shows
the current state. You can also open `/settings`, press ↑ from the first
item to reach **Tidy mode**, then press Space or Enter. Both controls update
the same setting. The change takes effect immediately in the current
transcript and persists as `"tuiTidyMode": true` in the agent's `settings.json`.
The default is off. The standalone frontend and the installed extension use
the same preference. No additional package is required.

```text
  ▸ 3 calls · read ×2 · bash ×1

  ✓ edit src/app.rs → +12/-4 ▸
  ✗ bash cargo test ✗ test failed ▸
```

Consecutive successful calls fold into a single row followed by a blank line.
A ● marks a running `bash`, `powershell`, `read`, `grep`, `ls` or `find` call.
Only completed calls count toward the group total. After 800 ms the full card
opens automatically and stays visible for at least 600 ms before folding.
Ctrl+O and search can reveal the card immediately.

User messages and visible assistant content separate groups. The `/tidy`
status appears below the transcript and clears on the next prompt. Checking
the setting during a run keeps consecutive calls together.

Errors, interactive questions, file edits and writes stay visible.
When an edit or write returns a diff, the preview appears as soon as the
call finishes, even while other tools are running. The live run summary
counts top-level calls by tool. Restored pages group the calls on that page
without adding summaries or changing the saved messages or model context.

- In fullscreen, click a group to list its calls. Click a call to inspect its
  arguments and output. Click again to close it. Drag to select text as usual.
  A simple press leaves live output running. During a drag the transcript
  stays stable until release or one second without movement. A late release
  at the same cell can still copy the original text for up to 15 seconds.
  Returning to the starting cell cancels the selection. A paused drag can
  continue while a timer updates beside the selected text. If the selected
  cells change or the view scrolls, start a new selection. Click the group
  where it appears, including beside a left panel or a side question.
  Ctrl+X can repeat a copy across folding. A new selection or submitted
  prompt clears the previous mouse selection.
- In both regular and fullscreen mode, Ctrl+O expands all tool output. Press
  it again to return to groups. A session saved with all outputs expanded
  starts expanded. Ctrl+T continues to control thinking visibility.
- `/find` and Ctrl+Shift+F temporarily reveal matching calls on the loaded
  page. Search includes output and summary labels such as `120 lines` and
  `exit 0` even when Ctrl+O has expanded the cards. Matches refresh as calls
  finish and the terminal resizes. Esc restores the previous folds. Turning
  off Tidy mode restores the ordinary cards.

### Extension interactions

Supporting local RPC sessions expose extension footer text, notifications and
editor edits through an explicit UI subscription. The main editor publishes its
draft to that local session. When an extension schedules a draft for automatic
submission, the footer shows the remaining time. Press any key to cancel the
countdown and use the key normally. A draft received during a reply stays in
the editor for manual submission.

Owned sessions support registered shortcuts,
file and extension completions, editor and sidebar panels, and separate side
questions. In fullscreen at 100 columns or more, click either editor or
use Tab to switch focus. Narrow screens and regular mode show just the side
thread while it is open. PgUp, PgDn and Ctrl+End navigate side history.
Esc hides the thread and Ctrl+C cancels its active question. The main draft
stays separate. Voice extensions can replace the transcript with a themed
stage or display it next to the latest chat rows. Remote TCP sessions can display extension status
without transmitting unsent text. Named Host owns its UI dialog mailbox.

On a local host with native durable v1 enabled, `/durable` shows the workflow
and manual queue. `/durable help` includes the supported JSON commands.
The frontend sends a mutation once, preserving the original arguments and any
explicit guard. It displays the host’s receipt or conflict. `/durable runs`
shows a read-only index using up to 16 scope-checked RPC pages and 64 verified
or unavailable runs. The host counts all operation starts in its native index.
For longer histories `/durable runs-page` reads one window of up to 64 records
and prints the continuation command. Reopening the session displays the saved
workflow status and outstanding counts without showing queue text.
`--no-native-durable` disables the native workflow feature.

With a host that advertises tree RPC, `/tree` opens the current session tree.
The selector opens on the current leaf, with entries in chronological order.
Type to search by type, sequence, ID or preview. On trees larger than 640
entries, the selector scans older metadata in 40-entry pages and ranks the
best 640 matches. Editing the query restarts the scan. Page Up and Page Down
browse individual windows with the same filter. Enter moves to the highlighted
entry. If the search is still running, Enter waits for the final ranking.
Editing the query, paging or pressing Esc cancels a pending selection.
Continuing from an older entry creates a new branch. `/reload` asks a supporting native RPC session to
reload extensions, skills, prompts and settings in place. Frozen named Host
profiles and exact resource selections require a host-side restart or rebind.

## Prompt suggestions

After a run settles, the frontend may ask a configurable model for a short next
prompt suggestion. The first suggestion is rendered dim as a ghost placeholder
while the editor is empty; press **Tab** to accept it into the editor, or keep
typing to ignore it. It never overwrites a draft.

Configuration is read from the agent home and project config files, then the
environment (later wins):

- `$RPI_CODING_AGENT_DIR/prompt-suggest.json` (default `~/.rpi/agent/prompt-suggest.json`)
- `<cwd>/.rpi/prompt-suggest.json`
- `RPI_PROMPT_SUGGEST=1|0`, `RPI_PROMPT_SUGGEST_MODEL=provider/model`,
  `RPI_PROMPT_SUGGEST_CONTEXT`,
  `RPI_PROMPT_SUGGEST_LANGUAGE`, `RPI_PROMPT_SUGGEST_THINKING`,
  `RPI_PROMPT_SUGGEST_BASE_URL`, `RPI_PROMPT_SUGGEST_TIMEOUT`,
  `RPI_PROMPT_SUGGEST_RPI_BIN`, `RPI_PROMPT_SUGGEST_EXTRA_ARGS`

```json
{
  "enabled": true,
  "contextMessages": 8,
  "language": "auto",
  "model": {
    "provider": "anthropic",
    "model": "claude-haiku-4-5",
    "thinking": "low",
    "timeoutSeconds": 30
  }
}
```

The suggestion model is called through a headless
`rpi -p --no-session --no-extensions --no-tools --no-context-files` child; any
custom provider/model known to `rpi` (`models.json`) can be used. Without a
configured model the current session provider/model is used. Set
`"enabled": false` or `RPI_PROMPT_SUGGEST=0` to turn it off.

## Connection capabilities

| Connection | Session control | Native editing and resources |
| --- | --- | --- |
| Standalone and `rpi --tui` | Create, resume, import, fork and close local sessions | Local credentials and trust, live reload, extension editor and status |
| Unix `--host-socket` | Create and switch sessions through the shared Host | Host startup options govern resources. Active sessions can negotiate the same UI subscription. |
| `--connect` to `rpi-server` | Start and close the connection's session | The server owns startup, trust and credentials. The terminal can render status and download exports. |
| macOS `--host-area` | Attach and detach from the Host-owned session | The Host profile grants models and dialogs. Profile changes and resource replacement go through the Host owner. |

Read and mutation commands depend on the native host version and resource profile.
Exact resource profiles retain their pinned resources and owner-managed settings.

## Compare with the built-in terminal

The installed TUI workflow builds two native references. The current one
uses the exact `rpi-tui` revision in [Cargo.toml](Cargo.toml), including the
main-screen repaint fix from [pi-rust #605](https://github.com/bigfish1913/pi-rust/pull/605).
The compatibility reference is [pi-rust f1ebb788](https://github.com/bigfish1913/pi-rust/tree/f1ebb7886eb4e5cde5cc992238e39963fef4472a).
For the compatibility screen checks, the [installed TUI workflow](../../.github/workflows/tui-installed.yml)
rebuilds that host with the ten rendering files from the pinned widget revision.
This keeps text wrapping, styling and terminal sanitization consistent.
Different revisions can report the same version. In each comparison the
same binary runs the native UI with `--native-tui` and serves the RPC child.

The screen comparison runs both frontends in temporary agent directories with
the same loopback model. It replays terminal output at 116×38, 80×32 and 80×24,
checking text, color, emphasis and editor cursor placement. When the native
host displays its migration notice, the test compares the visible launch
header and dock, then opens fresh sessions to compare every row and column.
The extension omits the native migration notice.

The editor also closes obsolete suggestions after Alt+Enter and reuses
an existing closing quote in a completed path. These prevent a popup for
an empty editor and a second quote after the filename.

```sh
python3 packages/rpi-tui/tests/native_parity.py \
  --host /path/to/rpi --tui target/debug/rpi-tui
python3 packages/rpi-tui/tests/native_parity.py \
  --host /path/to/rpi --extension target/debug/librpi_tui_extension.dylib
```

For a matching native build, add `--all target/debug/librpi_ask_user.dylib`
to either command to run the main suites. This includes a 42×24 comparison
of the compact logo, wrapped notices, selectors, and footer, which can also
be run separately with `--narrow`. Use `--completion` to check the Apple
Terminal and SSH logo, burst input, mid-token completion, literal follow-ups,
selector keys and the saved session ID printed on exit. The installed TUI
workflow exercises plain `rpi` after installing a temporary release. On Linux
and macOS it runs `--all` on the compatibility reference and `--shared` on
the current reference, for both plugin and standalone entry points.
`--shared` covers fullscreen, narrow and regular modes, selectors, session
changes during streaming, long trees, live tool cards, retries and mouse
selection. Use `--session-filter` to exercise
both session pickers with more than one page of journals. It checks immediate
Enter, delayed selection, Tab, explicit navigation, wheel routing and Escape
against the model request history and the journal that received the prompt.
The workflow also checks the real
RPC queue, draft and image recovery, progress negotiation, double Escape,
live reload and session switches on the current host. Use `--selectors` for Chinese
filters, duplicate IDs, provider aliases, stale model scopes, key remapping
and shrinking and restoring a live picker. Use `--long-tree` to
search and navigate a 690-entry session created by the native fixture. Use `--regular` to compare 100×50
main-screen rendering through menus, two replies, usage and recall. It checks
the displayed leaf UUID against each journal and verifies that neither frontend
opens the alternate screen. Use `--startup` for the launch-time
resume list, project scope, filtering, cancellation and restored transcript.
Use `--fork` to check inclusive, exclusive, and empty forks on an older
branch. The test checks the copied message IDs and source transcript bytes.
Use `--initial` to check startup prompts, text attachments, images, and
subsequent interactive turns against both the provider input and history.

Add `--sessions` to either command to compare a persisted journal against a
matching native build. This creates a branch in a temporary directory and
opens independent copies of the same journal. It checks the restored history,
tree navigation and filtering, session discovery, model switching, fork and
rename across the complete viewport. Use `--controls` for the provider list,
protocol selection, masked login, cancellation, help and shortcut views.
Use `--settings` for live changes, restart-only settings, timeout labels,
theme switching and a second launch with the saved preferences.
Use `--project` to check project preferences, trust overrides and revocation.
Use `--themes` to compare custom palette selection, replacement, error
recovery, switching away, deletion and fallback after a reload.
Use `--auth` to compare masked key login, validation, logout and cancellation.
For a separate offline OAuth test, build the fixture with
`cargo build --locked --manifest-path packages/rpi-tui/Cargo.toml --example oauth_fixture` and pass
`--oauth target/debug/examples/liboauth_fixture.dylib` instead of `--all`.
The test covers pending input, cancellation, rejection, multiple interactions,
save and revoke against a local test provider. It never contacts a real provider.
Use `--providers` for all six form steps, validation errors, protocol labels,
removal, and cleanup of the default provider and model.
Use `--resources` to check hidden flags across reloads, search, completion, and skill
activation during a turn. The loopback model checks the received text
after a skill file changes and for both forms of a template name.
Use `--clipboard` for two pasted images, OSC 52 payload bytes and size limits.
Run `native_parity.py --host-alignment` with `--host` and either `--extension`
or `--tui` against the matching native build. This separate suite requires
batch and original GIF/WebP support, plus a host that reports
`exactProviderMatch: true` in `get_available_models`. Two local model servers
check that cycling between providers differing only in case reaches the
selected endpoint. Older hosts cannot safely route these collisions, so the
frontend rejects ambiguous switches. The suite compares macOS and SSH logo cells,
quoted completions, picker and search paste, image removal, damaged images
and exact branch selection. It checks ordered image bytes at the loopback
model, entry IDs in the destination journal and the first prompt sent
immediately after a clone. This suite also needs the native fixes for
consecutive submissions, focused paste, startup filter editing, repeated search and configured
`/hotkeys extended`. It submits a prompt, `/new` and more typing in one PTY
write and verifies the resulting journals. It also sends Esc, Ctrl+Shift+F
and a bracketed image path in one PTY write. The path must stay in search.
Esc followed directly by the same paste must attach the image to the draft.
Both builds need the [Unix input fix](../../vendor/crossterm/README.md).
The native-only migration notice is specific to launch. Comparisons with
a host showing this notice use a fresh session for the shared UI.
This uses a pseudo-terminal and leaves the system clipboard alone.
Use `--turns` for `/new` during generation, checking both journals and the
draft after the switch. It also covers search, navigation and exit.
Use `--footer` to check all four footer modes, wrapped Unicode input and
completion. Use `--shell` for live `!` and `!!` output, expansion, cancellation
and commands submitted while a shell is running.
Use `--tools` to run read, edit and bash against a temporary file. It checks
collapsed and expanded tool cards after a turn and after reopening the journal.
It also checks Tidy mode during execution, group and call clicks, selection,
search, a narrow viewport and restoration in regular mode.
Use `--live-tools` to pause the loopback model before each tool executes and
compare the preview, cancellation and final cards. `--retry` tests the countdown,
successful recovery, exhausted attempts and cancellation with a draft in the editor.
`--selection` tests automatic copy, Ctrl+X, retry notices and OSC 52 bytes in
an isolated PTY.
Add `--ask-user target/debug/librpi_ask_user.dylib` for live streaming, an
interactive question, draft recovery and queued steering and follow-ups.
Use `--notices` to check deferred release notes, export paths and errors.
Use `--ephemeral` to compare in-memory session controls, explicit exports,
read-only browsing in mini mode and switching to a saved session. It checks
the transcript and required progress file in an isolated project.
Use `--durable` to check the queue, receipt lookup, duplicate requests,
conflicts, help, and the notice on reopening the session.
Use `--history` to check run pagination and an explicit run ID in a
three-page native journal. It also tests keyboard and command navigation
while a live reply arrives.
Build the `rpc_ui_fixture` example and use
`--widgets target/debug/examples/librpc_ui_fixture.dylib` separately for
docked panels, highlighted sidebars, both voice layouts and a loopback side
conversation. It checks automatic submission of untouched drafts, cancellation
on cursor movement or editing, and drafts received during an active turn.
This includes mouse focus, draft restoration, scrolling, and
switching between split and single-pane rendering. It also checks command
selectors, single-line input, multiline editing, cancellation and Markdown.
Use `--tasks target/debug/librpi_plan_mode.dylib target/debug/librpi_todo.dylib`
after building `rpi-plan-mode` and `rpi-todo`. The test exercises repeated
updates to both panels, Ctrl+O, `/plan show`, `/plan status` and journal restore.
To reproduce the complete screen checks on macOS, build the fixtures in
this checkout and set `HOST` to the compatibility executable. On Linux change
the library suffix to `.so`.

```sh
set -e
cargo build --locked --manifest-path packages/rpi-tui/Cargo.toml --lib --bins --examples
cargo build --locked -p rpi-plan-mode -p rpi-todo -p rpi-ask-user --lib
compare_terminal() {
  python3 packages/rpi-tui/tests/native_parity.py --host "$HOST" "$@"
}
for mode in --tui --extension; do
  frontend=target/debug/rpi-tui
  if [ "$mode" = --extension ]; then frontend=target/debug/librpi_tui_extension.dylib; fi
  compare_terminal "$mode" "$frontend" --all target/debug/librpi_ask_user.dylib
  compare_terminal "$mode" "$frontend" --oauth target/debug/examples/liboauth_fixture.dylib
  compare_terminal "$mode" "$frontend" --widgets target/debug/examples/librpc_ui_fixture.dylib
  compare_terminal "$mode" "$frontend" --tasks target/debug/librpi_plan_mode.dylib target/debug/librpi_todo.dylib
done
```

The live comparison ignores spinner phase and elapsed digits. It compares
the status glyph, viewport, styles, token totals, cursor visibility and editor
caret. A hidden terminal pen in a selection-only list has no visible position.
The extension uses its own `rpi-tui` identifier for OSC 7501. Successful
turns report `done`, cancellations report `idle` and failures report `error`.
`RPI_PROGRAM_STATUS` takes precedence over `PI_PROGRAM_STATUS`. Use `1`, `true`
or `on` to enable, `0`, `false` or `off` to disable, or `auto` for discovery.

Run the following against the paired host to test both frontends and the
native UI. Add `--frontends-only` to the progress test when the native build
predates the draft and double-Escape fixes.

```sh
python3 packages/rpi-tui/tests/pty_progress_escape.py \
  --host "$HOST" --tui target/debug/rpi-tui \
  --extension target/debug/librpi_tui_extension.dylib
```

## Verify with a pseudo-terminal

The fixture runs against a native host and a loopback-only model.
It covers Unicode paste, resize, a real `ask_user` dialog, streaming before
settlement, saved-session discovery, command continuations, draft preservation,
concurrent windows, plugin startup options and terminal restoration. The Linux
run checks that closing an RPC session leaves a shared Host running. Pass
`--server-extension` with a built `rpi-server` library for the TCP fixture.
On macOS, pass `--macos-host-area` with a host built with the area RPC changes
to exercise a detached Host, model switching, and an explicitly granted question.
Pass `--tree-reload` with a host that supports session tree and resource reload RPC
to verify branch navigation and an edited system prompt in the same session. Pass
`--queue` to verify steering, follow-ups, rejected drafts, large-image queue
recovery and manual compaction.
Pass `--session-switch` to verify session switching, naming, cloning, import,
export, sharing, trust and idle child reaping. Pass `--ui-extension` with the
built `rpc_ui_fixture` example to verify native SDK status, notification,
editor edits, delayed submission and command inputs.

```sh
cargo build --locked -p rpi-ask-user
cargo build --locked --manifest-path packages/rpi-tui/Cargo.toml --bins --lib --example rpc_ui_fixture
python3 packages/rpi-tui/tests/pty_rpc.py \
  --host /path/to/rpi \
  --tui target/debug/rpi-tui \
  --extension target/debug/librpi_tui_extension.dylib \
  --ask-user target/debug/librpi_ask_user.dylib \
  --ui-extension target/debug/examples/librpc_ui_fixture.dylib \
  --queue --tree-reload --session-switch --macos-host-area
```

On Linux, use `.so` library paths and pass `--server-extension` in place of
`--macos-host-area` to include the authenticated TCP fixture.

On Windows, run the ConPTY smoke fixture with an installed `pywinpty` and native
Windows builds. It runs both entry points against a loopback model and checks
Unicode input, unbracketed multiline paste, resizing, alternate-screen restoration and RPC child exit.

```powershell
python packages/rpi-tui/tests/conpty_rpc.py `
  --host C:\path\to\rpi.exe --tui target\debug\rpi-tui.exe `
  --extension target\debug\rpi_tui_extension.dll
```
