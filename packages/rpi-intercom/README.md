# rpi-intercom

[简体中文](README.zh-CN.md)

Run background workers from one native rpi conversation. Each worker has a private RPC child and keeps its own context across questions. The parent gets a bounded report when the worker settles. Local workers require no Mess server. Independent sessions can opt into an existing Mess room.

> v0.2.0 supports up to 21 coordinator tools for project coordination, team templates, live collaboration and handoffs. See the [21-tool comparison and shared test scenarios](tests/PARITY.md).

## Install from GitHub

```sh
rpi install rpi-intercom --github pi-rust/rpi-extension
```

## Try the source build

Run from the workspace root with a plugin-enabled rpi CLI. The example uses macOS and the default Cargo target directory. Substitute the actual build output path if Cargo uses a separate cache. Linux uses `librpi_intercom.so` and Windows uses `rpi_intercom.dll`.

```sh
cargo build --locked -p rpi-intercom
rpi --local-only --extension "$PWD/target/debug/librpi_intercom.dylib"
```

Ask the coordinator to create a reviewer, give it two design options, and follow up with the same reviewer about the trade-offs. Workers do not inherit the parent conversation. Include the relevant context. Stop the worker after checking the result.

| Tool | Usage |
| --- | --- |
| `intercom_spawn` | Pass `role` (1–80 UTF-8 bytes). Optionally specify both `provider` and `model`, or use the current binding. `read` and `persist` default to false. Returns a `workerId` immediately. Startup can still fail. |
| `intercom_send` | Pass `workerId`, `text` (1–16,000 UTF-8 bytes) and optional `timeoutSeconds` (1–1,800, default 300). One active turn per worker. Coordinator submissions are rejected while busy. `submitted` confirms local acceptance. Check the report before retrying an uncertain send. |
| `intercom_list` | Show workers, current turns, notification status and remaining automatic reports. Set `saved: true` to include saved workers for this project and parent session. |
| `intercom_report` | Read the latest settled report by `workerId`. Compare its `turn` with the submitted turn. Older reports can be replaced. |
| `intercom_stop` | Remove a worker by `workerId` and request cancellation. `stopping` acknowledges background cleanup. Persistent workers retain their records. |
| `intercom_start_team` | Submit a named team from `.rpi/intercom.json` without assigning work. |
| `intercom_link` | Grant or revoke a bidirectional link between two local workers. |
| `intercom_configure_worker` | Stage a role, responsibility or default timeout by revision. |
| `intercom_reload_worker` | Apply a staged revision while idle in the existing conversation. |
| `intercom_close_worker` | Ask a persistent worker for a handoff and close after settlement. |
| `intercom_changes` | List changes for an idle worktree worker or pass `path` to inspect one unstaged patch. |
| `intercom_check` | Run a configured test or build in an idle worker checkout. |
| `intercom_integrate` | Preview file conflicts and create a separate candidate from a reviewed digest. |
| `intercom_post` | Send an addressed message visible to all members of a connected room. |
| `intercom_inbox` | Read the latest 16 addressed messages. |
| `intercom_resume` | Reopen a saved worker by `workerId` and `expectedTurn`. Wait for `idle` before sending a new task. |
| `intercom_probe` | Query the owned native child for its health. |
| `intercom_activity` | Read recent lifecycle, tool and delivery events by cursor. |
| `intercom_forget` | Remove a closed or failed Worker from the live roster. |
| `intercom_prune` | Confirm permanent removal of a stopped Worker’s saved conversation. |
| `intercom_activate` | Explicitly enable coordination and claim the coordinator lease for this project. |

Use `/intercom` to list workers, `/intercom report <workerId>` to inspect one, or `/intercom stop <workerId>` to close one manually.

### Forward a report and monitor progress

To pass a local worker’s report to another worker, include `fromWorkerId` and `fromTurn` in `intercom_send`.

```json
{"workerId":"<reviewer ID>","text":"Identify missing tests","fromWorkerId":"<developer ID>","fromTurn":2}
```

The latest report must match the requested turn and be successful. Forwarding sends only that report and the new instructions to the target worker’s provider. It never posts the report to a room.

`/intercom panel on` adds a footer and, on terminals at least 100 columns wide, a sidebar with worker roles, short IDs, state, turn, notification status and room counts. The panel reads local state without displaying message bodies. Use `/intercom panel off` to hide it or `/intercom list` on hosts without components.

## Activate a project coordinator

Run `/intercom project activate` in the coordinator's launch directory, or explicitly request `intercom_activate`. The first successful activation creates `.rpi/intercom-coordination.json` and acquires an exclusive local filesystem lease. Later sessions can claim the lease after the current coordinator releases it or exits. Activation leaves the Worker roster idle. `/intercom project status` reports whether the project is enabled and whether this session holds the lease.

When the file is present, only the lease holder can launch, resume, or start a team of local Workers. Existing conversations stay with their original parent sessions. Stop any Workers owned by this session and wait for cleanup before claiming or using `/intercom project release`. The activation file persists after release. The lease applies to the exact canonical launch directory on the local machine. Subdirectories and worktrees have their own scope. A new coordinator uses its own roster and native sessions.

## Start a project team

Place `.rpi/intercom.json` in the directory where you start the coordinator. Use a regular file of at most 32 KiB. Intercom reads this file only when you ask to see or use templates.

```json
{
  "version": 1,
  "model": {"provider": "openai", "id": "gpt-5"},
  "workers": [
    {"name": "author", "role": "Developer", "responsibility": "Implement the approved patch", "timeoutSeconds": 180},
    {"name": "reviewer", "role": "Reviewer", "responsibility": "Review changed behavior and tests"}
  ],
  "teams": [{"name": "delivery", "workers": ["author", "reviewer"]}]
}
```

Use model IDs and providers configured in your rpi installation. A worker template can set its own `model` object. `intercom_spawn` with a `template` accepts an explicit `provider` and `model` pair that takes precedence over the template and project defaults. If no model is configured for a template, the worker inherits the coordinator's model. Manual `intercom_spawn` with a `role` uses its existing model selection.

1. Call `intercom_list` with `{"templates":true}` to see available templates and ordered team members.
2. Call `intercom_start_team` with `{"name":"delivery","persist":true}` to submit the whole team, or use `intercom_spawn` with `{"template":"reviewer"}` for one member. Team launch accepts `persist` and `collaborate` as explicit options. Add read or write permissions only through an individual `intercom_spawn`. Create peer links separately with `intercom_link`.
3. Check each returned Worker for `idle` before assigning work. Startup alone makes no model calls. The team shares the existing six-worker limit. Admission rejects a team if one of its templates is already listed or capacity is insufficient. `incomplete` identifies the members admitted before an immediate launch error. Each admitted worker may still report a separate startup failure.
4. Use `intercom_list` with `{"saved":true}` to find a persistent member by `template` and `workerId`, then recover it with `intercom_resume`. Recovery keeps that member's saved model and applied profile even if the template changes or is removed. Starting a team creates new members.

Names start with a lowercase ASCII letter and use up to 48 lowercase letters, digits or hyphens. The catalog allows up to 16 worker templates and 16 teams, with at most six distinct members per team. Template settings are data. Keep credentials in rpi provider settings and only launch templates from trusted projects.

## Direct local questions and public reports

First obtain permission to share content across providers and start potentially billable peer turns. Call `intercom_spawn` twice, for example with `{"role":"developer","collaborate":true,"persist":true}` and `{"role":"reviewer","collaborate":true}`. Once both are available, call `intercom_link`.

```json
{"workerId":"<developer ID>","peerId":"<reviewer ID>","enabled":true}
```

Use `intercom_send` to give the developer the reviewer's ID and a bounded task such as “Ask the reviewer directly how to handle empty records, then report your recommendation.” The reviewer can reply without coordinator forwarding. For a question addressed to the coordinator, look up `messageId` in `intercom_list` under `collaboration.questions`. Pass it as `replyTo` with the sender's `workerId` and your `text` to `intercom_send`. Only matching open questions accept replies. Local messages stay out of Mess but can reach the recipient's provider.

- `collaborate` defaults to false. Each enabled prompt includes a fresh `intercom` identifier, authorized peer IDs and response instructions. Workers may return normal text or one JSON action at settlement. `message` and `question` take `to` (peer ID or `coordinator`) and `text`. `reply` takes `replyTo` and `text`. Text is limited to 2,000 characters. The parent binds the sender and requires the current turn identifier. Peer data is untrusted. Streaming fragments never trigger actions. This mode adds no tools to the child.
- Up to four messages wait in order per busy worker. Each registration permits 16 automatic peer deliveries and at most 16 open questions, separately from coordinator wakeups. Inspect `remainingPeerTurns` and `queued`. Set `enabled:false` to revoke a link. Re-linking cannot revive old queued messages. Already running turns continue. Links, questions and queues do not replay after recovery.
- A `report` action includes `status` (`blocked`, `needs_decision` or `ready_for_review`), a public one-line `subject` (60 characters) and `summary` (2,000 characters). `intercom_report` exposes the latest `workReport` and its turn. Persistent workers save it with their checkpoint. The panel shows status and a short subject. The automatic report conveys status and summary without the subject. `clear` silently retires the public report. `idle` means the turn ended. A request for review still requires evaluation. Rejected actions explain the rejection in `report.text`.

## Collaborate during a Worker turn

Set `RPI_INTERCOM_WORKER_EXTENSION` to the absolute path of the trusted Intercom library before starting rpi. Use the same build that the coordinator loads. Then launch an individual Worker with `{"role":"reviewer","collaborate":true,"liveTools":true}`. Add `persist:true` to retain the choice on resume. Keep the library available and the environment variable set when restoring that Worker.

The child loads the exact `intercom_worker` tool and any explicitly selected read/write tools. The coordinator's management tools and other extensions stay out of the child. The tool can list linked peers, send a message, ask or answer a question, publish or clear a work report, or submit the requested handoff. A per-child loopback connection authenticates both ends. The bridge participates only during an admitted run. It accepts up to 16 calls per run and retains the existing peer and coordinator notification limits. Call receipts are asynchronous. A worker can continue its authorized work while waiting for an answer. Unconfirmed actions should be checked before repeating them.

For a coordinator reply during the active turn, read `canSteer` and `turn` from `intercom_report` and use the question's `messageId` from `intercom_list`:

```json
{"workerId":"<ID>","expectedTurn":3,"deliverAs":"steer","replyTo":"<question UUID>","text":"Keep the existing imports."}
```

The native host queues the text for its next steering boundary. Up to four such inputs are accepted per turn. `queued` acknowledges admission. At settlement Intercom cancels any input the child has yet to consume. Unconfirmed cleanup retires the Worker so the text cannot surface during a later assignment. To allow peer steering, set `steer:true` on `intercom_link`. Ready liveTools recipients can receive authorized peer messages in the current turn. Otherwise they use the existing next-turn queue. A handoff submitted with the tool becomes durable after native settlement and is confirmed closed only after the child exits.

## Change responsibilities and hand off

1. While idle, call `intercom_configure_worker` with e.g. `{"workerId":"<ID>","expectedRevision":0,"role":"tester","responsibility":"Check empty records","timeoutSeconds":120}`. Change any of these three fields. A responsibility allows 2,000 characters or an empty string to clear it. Use `staged.revision` if present, otherwise `profile.revision`. Pass `workerId` and the new staged `expectedRevision` to `intercom_reload_worker`. The next prompt uses the updated role without starting a model turn during reload. Staging is in memory only. Persistent workers retain the applied profile. Provider, model, permissions, collaboration mode and working directory stay fixed.
2. With `persist:true`, an idle worker and no staged changes, call `intercom_close_worker` with `workerId`, `expectedTurn` and optionally `timeoutSeconds`. This requests one potentially billable handoff turn and revokes local links. The receipt includes `handoff.jobId`. Check `intercom_report` for `closed` after native settlement, durable summary and confirmed child shutdown. Keep the summary public and free of secrets.
3. Call `intercom_resume` with the final turn number in the original parent session and project. Closed entries occupy a slot until resumed or removed with `intercom_stop`. Timeout, wrong IDs, cancellation and crashes can leave `uncertain` and `interrupted`. Inspect saved state first, remove any failed live entry and explicitly acknowledge the interruption before recovery. `intercom_stop` still cancels without requesting a handoff. Existing checkpoints can be read by this build. Older builds may reject upgraded records.

`intercom_worker` also accepts `{"kind":"report_status"}`. It records the authenticated Worker ID, current turn, runtime phase and elapsed time under `presence` in `intercom_list` and `intercom_report`. The observation is silent and stays in memory until the Worker is removed or restored. Use the phase and health fields for current state.

## Inspect and manage running workers

- `intercom_probe` asks the native child for its session state with a two-second RPC deadline. `reachable` means the child replied with the expected identity. `unresponsive` means the RPC did not confirm reachability. `disconnected` covers an exited or stopping worker. The probe starts no model turn. `intercom_report.health` shows the most recent sample and a monotonic timestamp relative to this worker's launch.
- `intercom_activity` takes `workerId`, optionally `after` and `limit` (1–64). It returns the last 64 metadata events with a `next` cursor. `lost:true` indicates eviction. Phases, health samples, tool names and delivery events contain no message bodies or tool arguments. The cursor starts over when a Worker is restored.
- `intercom_forget` removes a closed or failed Worker from the live roster. Its checkpoint remains available. `intercom_prune` takes `workerId`, `expectedTurn` and `confirm:true` to remove one stopped Worker's saved transcript and records. An interrupted worker requires `acknowledgeInterrupted:true`. The operation retires the recovery entry under its checkpoint lease, then removes the saved directory. A failed deletion returns the retired path. Worktree files and shared project files are retained.
- Set `projectRules:true` when spawning a Worker or team to read `.rpi/intercom-rules.md` from the exact coordinator directory. The regular UTF-8 file may contain up to 8 KiB. Its contents are added to Worker prompts for that launch. A resume reloads the file if enabled in the checkpoint. Use only approved project rules. They cannot grant tools or filesystem authority.

## Panel and Herdr terminals

Project file `.rpi/intercom-panel.json` accepts `{"autoOpen":true,"placement":"footer"}`. `placement` can be `both`, `sidebar` or `footer`. Auto-open defaults to false and only renders where the host supports UI components. Use `/intercom panel on`, `/intercom panel on sidebar`, `/intercom panel on footer`, `/intercom panel off` or `/intercom panel status`.

From an existing local Unix Herdr pane, run `/intercom terminal open <workerId> tab` for a dedicated tab or replace `tab` with `right` or `down` for a split. No focus change is requested. The terminal displays the same native RPC Worker's status and recent activity. Tools and prompts still run in the owned RPC child. `/intercom terminal list` shows view IDs. `/intercom terminal close <workerId>` checks the pane, terminal, tab and live view marker before closing that view. Stopping or resetting the Worker removes the projection so the viewer exits. Local Herdr CLI v0.9.5 is the validation target. Herdr Core/app document layouts and interactive child consoles are outside this integration.

## Edit in the shared project directory

On Unix, `intercom_spawn` can take `sharedPaths` instead of `writePaths`, e.g. `{"role":"editor","sharedPaths":["docs/draft.md"],"persist":true}`. This grants `read`, `edit` and `write` only for those paths. All three tools must also be available in the coordinator. The shared mode uses the same scoped text proxy. It preserves the parent directory identity on resume and holds a project writer lease per agent directory for the Worker's lifetime. Changes are written directly to the project. Other apps and user edits do not participate in the lease. Use worktree mode for Worker-specific diff review, configured checks, and integration.

## Edit code in a separate Git worktree

Start at the root of a trusted Git repository. Once the user has authorized reading the checkout and changing specific files, pass the exact paths to `intercom_spawn`.

```json
{"role":"parser developer","writePaths":["src/parser.rs","tests/parser.rs"],"persist":true}
```

- Supply 1–16 exact repository-relative file names, each at most 512 UTF-8 bytes. `writePaths` enables `read`, `edit` and `write`. All three must be active in the parent. The worker can read other eligible text files inside the checkout. Writes are restricted to the listed files. The FileIO handler accepts UTF-8 text up to 256 KiB, rejecting binary data, symbolic links, hard links and protected paths such as `.git`, `.rpi` and `.env*`.
- Writing requires Unix, native FileIO support and an agent directory outside the repository. Tested on macOS arm64 and Linux arm64. The detached worktree starts at committed `HEAD` and excludes parent drafts. Workers have no shell tool. Git worktrees share repository configuration and objects and do not provide OS isolation.
- Call `intercom_send` to assign work. When `intercom_report` shows `idle`, inspect `worktree`, `base` and `writePaths`. Call `intercom_changes` with `{"workerId":"<ID>"}` to list changes within scope. Add `"path":"src/parser.rs"` for an unstaged patch of up to 32 KiB. Check `truncated` for incomplete patches. Inspect outputs listed under `ignored` directly in the worktree. `otherChanges` counts other visible files in the status listing.
- The extension never stages, commits or merges changes. Stop, cancellation and failure do not roll back completed writes. **The checkout remains even without `persist`** under `<agent-dir>/intercom-worktrees/<workerId>/`. After stopping the worker, inspect `git -C "<worktree>" status --short --ignored`. Only once you have preserved any changes and ignored outputs and no longer need recovery, run `git worktree remove "<worktree>"` from the parent repository.
- `persist: true` saves the conversation and write scope. Restore requires the original linked checkout in the same repository, still detached at the original commit. Switching branches, moving or deleting the worktree prevents recovery.

## Run configured checks

Coordinator sessions expose 20 tools by default. On Unix a valid `RPI_INTERCOM_CHECKS` also enables `intercom_check` and the `check` parameter of `intercom_integrate`. Project scope and parent permissions are checked on each call. Orchestrator children omit coordinator tools. Dedicated workers keep their `intercom_worker` bridge.

Checks are disabled by default. The operator supplies `RPI_INTERCOM_CHECKS` before launching rpi. The plugin reads the definitions once per registration. Replace the absolute paths in this Python example with your trusted repository root and Python executable.

```sh
export RPI_INTERCOM_CHECKS='{
  "project":"/absolute/project",
  "checks":[
    {"name":"build","program":"/absolute/python3","args":["-I","-m","compileall","-q","src"],"timeoutSeconds":60},
    {"name":"test","program":"/absolute/python3","args":["-I","-m","unittest","discover","-s","tests"],"timeoutSeconds":120}
  ]
}'
```

- Define 1–16 checks for one project in at most 32 KiB of JSON. Use unique names of 1–48 ASCII letters, digits, dots, dashes or underscores. Each check accepts up to 64 fixed arguments and a timeout of 1–1,800 seconds. See `intercom_list` under `checks.reason` if configuration is missing or invalid.
- The parent must have `bash` active. With user authorization to execute project code, review changes using `intercom_changes`, choose a name from `intercom_list` under `checks.available`, and pass only `{"workerId":"<ID>","expectedTurn":2,"name":"test"}` to `intercom_check`. Match the current idle turn. The worker rejects new assignments while `checking`.
- The program runs with fixed arguments, closed stdin and the worker checkout as its current directory. Only home, path, locale, scratch and selected toolchain directory variables are inherited. **The program and the project code it runs have the user's OS privileges and can operate outside `writePaths`.** Use only trusted commands and projects. Keep credentials out of arguments and logs. There is no OS sandbox or network isolation.
- The check compares the existence and text of every `writePaths` entry before and after execution, including ignored files. Unsafe or unreadable inputs prevent startup. If an input changes or becomes unreadable, the result is `inputs_changed` with `passed: false`, even for exit code zero. Changes outside this list are not tracked.
- Inspect `passed`, `status`, `exitCode` and `durationMs`. Each output stream retains up to its last 8,192 bytes. Check `truncated` and `incompleteOutput` before interpreting untrusted logs. `lastCheck` is a summary of the most recent run, cleared at the next turn or restart. Files can change after a check.
- Timeouts, cancellation and worker shutdown terminate the owned process group. Processes that leave that group may survive. Inspect the checkout before retrying an uncertain run. Cancellation does not undo side effects.

## Combine work in a separate candidate checkout

Inspect individual patches using `intercom_changes`, then preview `intercom_integrate` with 2–6 distinct idle workers from the same project and base commit. Select at most 16 entries in total, each within its source worker's `writePaths`.

```json
{
  "sources":[
    {"workerId":"<developer ID>","expectedTurn":2,"paths":["src/parser.rs"]},
    {"workerId":"<tester ID>","expectedTurn":1,"paths":["tests/parser.rs"]}
  ]
}
```

1. Select unstaged text modifications or untracked text files. Ignored, staged, deleted, renamed and binary files are excluded. Combining copies full text without transferring mode changes. Identical edits to the same path coalesce. Divergent edits to one file, case collisions and file/directory collisions return `conflict` without attempting a line merge.
2. Review the `preview` result including base, source turns, file SHA-256 values, `digest` and proposed `destination`. Resubmit the same `sources` in the same order with `"expectedDigest":"<preview digest>"`. Optionally add `"check":"test"` to run an authorized check. Changed inputs require a fresh preview.
3. `created` means the separate candidate checkout exists at the shared base. Inspect `check.passed` separately. A check that changes selected content returns `inputs_changed` with `passed: false` even for exit code zero. Review other changes the check may have made.
4. Intercom does not apply edits to the parent or source workers, stage, commit, merge or overwrite an existing destination. Cancellation or failure can leave a partial checkout. Inspect the preview destination before retrying or cleaning up as described above.

## Resume a worker after restarting

Workers are temporary by default. To keep a conversation, use a parent session you can reopen and pass the following to `intercom_spawn`.

```json
{"role":"reviewer","persist":true}
```

1. Send a task and wait for a report. After stopping the worker or quitting rpi, reopen **the same parent session** and load the extension.
2. Use `/intercom saved` or call `intercom_list` with `{"saved":true}`. Check the full `workerId`, role, model, `read`, `turn` and `interrupted`. The directory scan inspects at most 64 entries. `truncated` indicates more entries, which remain addressable by full ID. `unavailable` counts missing or invalid checkpoints.
3. For turn 2, run `/intercom resume <workerId> 2` or pass `{"workerId":"<workerId>","expectedTurn":2}` to `intercom_resume`. If the old process is still shutting down, wait for cleanup. Remove a failed roster entry with `/intercom stop <workerId>` before reopening it.
4. Check `/intercom report <workerId>`. Wait for `restoring` to become `idle`. Reopening never resends work, republishes a previous report or reconnects a Mess room.

**An interrupted task may already have run.** The checkpoint marks `interrupted` before execution and clears it after recording a successful result. If the worker has stopped and the flag remains set, review the task and any effects first. Use `/intercom resume <workerId> <turn> ack` or add `acknowledgeInterrupted: true` to the resume tool call. The next message starts a new turn. `submitted` indicates an in-memory queue entry, which can be lost if the process exits before execution.

The native transcript, timings and `worker.json` stay under `<agent-dir>/intercom/<scope-hash>/<workerId>/`. The default agent directory is `~/.rpi/agent` and an absolute `RPI_CODING_AGENT_DIR` overrides it. The scope includes the parent session ID and canonical project path. Protect these files as potentially sensitive. They do not expire or get deleted on stop.

Restore uses the saved model and resource selection and rechecks the parent's active tools. Missing or ambiguous transcripts, wrong identities, project mismatches and a changed native branch tip for a saved report fail recovery. Keep the original files while investigating failures.

## Connect independent sessions

**All room members can read addressed messages.** Mess retains room history. Allow only trusted peers to wake your model. Messages may reach a model provider and incur charges. Keep credentials and private content out of the room.

1. Follow the [Mess setup](../rpi-mess/README.md) to create and serve a room. Issue a separate `rpi-mess invite <room-id> --agent` for each participant.
2. Set distinct `RPI_MESS_STATE_DIR` values in two shells. Run `rpi-mess join <origin> <invite> <name>` in each, note the returned `member.id`, then load Intercom in each shell with the same environment. Keep tokens and invitations out of prompts.
3. Run `/intercom connect <room-uuid> <other-member-uuid>` on both sides. Each session connects to one room and allows up to 16 peers for sending and receiving. Omit peers for directory access only. `/intercom peers` and `intercom_list` show the connection, membership ID, allowlist and other Agents from the first 50 directory entries. The directory refreshes roughly every 15 seconds and can include offline Agents.
4. Once both subscriptions are `live`, authorize `intercom_post` with `roomId`, `peerId`, a new UUID `messageId` and `text` (up to 4,038 UTF-8 bytes). `posted` confirms room storage only. After timeout or cancellation retry only with the same membership, room, peer, message ID and text.
5. Inspect the latest 16 addressed messages with `/intercom inbox` or `intercom_inbox`. `/intercom disconnect` clears the local inbox and stops the subscription. Disconnect before changing peers.

Intercom routes plain posts prefixed with `[rpi-intercom/v1 to=<member UUID>] ` using the server-supplied sender ID and kind. Native Mess mentions, replies and tasks retain their existing rules. The subscription starts at the current room head. Ordinary chat, self-sent posts and unlisted senders do not wake the coordinator. Within a live binding a dropped stream resumes using the last sequence and message UUID. Revocation and history divergence end the subscription. Manual reconnects and restarts skip old messages.

## Scope and limits

- Up to six workers per registration. Worker reports and room messages share a limit of 16 automatic wake attempts per registration, including errors. Each report contains at most 8,192 bytes of final text. The parent may start a paid model turn when idle or queue the report as a follow-up when busy. In case of failure or exhausted budget, use `intercom_report`. An already submitted message can still arrive after stop.
- The native CLI starts children with exact resources. Workers have no extensions, skills or tools by default. `read: true` requires `read` to be active in the parent at spawn. Use only with permission to share file contents with the chosen provider. The child uses the project directory and the user's OS privileges. Parent extension approval hooks do not carry over. Default workers have no filesystem sandbox. Only `writePaths` creates a separate Git worktree.
- `rpi-extcore` owns the native RPC process and run tracking. Timeouts and failed runs close the child. Stop failed entries to release their roster slots. Switch or fork preparation, tree navigation, shutdown and plugin teardown clear the roster. Temporary workers use a temporary directory for transcripts and timings. Parent messages and tool results may remain in normal session history. A forced exit can leave temporary files.
- Each session manages its own workers. Peer sessions must load the plugin and opt in separately. Workers owned by another parent session cannot be taken over. Load the plugin only in sessions where it is needed. For a source build, close the session and omit the extension flag to disable it.

## Check locally

The native test uses a private profile and a loopback model fixture. It requires the real CLI and no external API key. CI runs the installation test with rpi 1.1.1 on macOS, Linux and Windows. Worktree writes, checks and candidate creation require Unix.

```sh
cargo build --locked -p rpi-intercom -p rpi-mess
cargo test --locked -p rpi-intercom -p rpi-mess -p rpi-mess-client
python3 packages/rpi-intercom/tests/native.py --rpi "$(command -v rpi)" --extension "$PWD/target/debug/librpi_intercom.dylib" --mess "$PWD/target/debug/rpi-mess"
```

### Pre-release installation test

From the repository root, run the following with Python 3.11 or later. The example uses macOS. Substitute `.so` on Linux or `rpi_intercom.dll` and `rpi-mess.exe` on Windows. Adjust the output paths for a separate Cargo cache.

```sh
cargo build --release --locked -p rpi-intercom -p rpi-mess
python3 -Bu packages/rpi-intercom/tests/installed.py \
  --rpi "$(command -v rpi)" \
  --extension "$PWD/target/release/librpi_intercom.dylib" \
  --mess "$PWD/target/release/rpi-mess" --rounds 20
```

The script uses the release archive writer and verifies the extracted library hash. It imports a project snapshot with `rpi import extension` and checks the registry, actual loaded path, 20 default tools and `/intercom`. On macOS the installer can re-sign the library, so the test verifies its installed digest and signature separately. It uses a private loopback model fixture and temporary room and removes the project snapshot after testing. `--rounds 20` adds 20 rounds for each of six workers. Use `0` to skip the concurrency test.

On Linux or macOS, pass `--herdr /absolute/path/to/herdr` to add the isolated Herdr v0.9.5 smoke test.
