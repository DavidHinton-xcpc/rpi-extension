# rpi-intercom

[简体中文](README.zh-CN.md)

Run background workers from one native rpi conversation. Each worker has a private RPC child and keeps its own context across questions. The parent gets a bounded report when the worker settles. Local workers require no Mess server. Independent sessions can opt into an existing Mess room.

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

Ask the coordinator to create a reviewer, give it two design options, and follow up with the same reviewer about the trade-offs. Workers receive only the role and messages you send them. Include the relevant context. Stop the worker after checking the result.

| Tool | Usage |
| --- | --- |
| `intercom_spawn` | Pass `role` (1–80 UTF-8 bytes). Optionally specify both `provider` and `model`, or use the current binding. `read` and `persist` default to false. Returns a `workerId` immediately. Startup can still fail. |
| `intercom_send` | Pass `workerId`, `text` (1–16,000 UTF-8 bytes) and optional `timeoutSeconds` (1–1,800, default 300). One outstanding turn per worker, including during startup. `submitted` confirms local acceptance. Check the report before retrying an uncertain send. |
| `intercom_list` | Show workers, current turns, notification status and remaining automatic reports. Set `saved: true` to include saved workers for this project and parent session. |
| `intercom_report` | Read the latest settled report by `workerId`. Compare its `turn` with the submitted turn. Older reports can be replaced. |
| `intercom_stop` | Remove a worker by `workerId` and request cancellation. `stopping` acknowledges background cleanup. Persistent workers retain their records. |
| `intercom_changes` | List changes for an idle worktree worker or pass `path` to inspect one unstaged patch. |
| `intercom_check` | Run a configured test or build in an idle worker checkout. |
| `intercom_integrate` | Preview file conflicts and create a separate candidate from a reviewed digest. |
| `intercom_post` | Send an addressed message visible to all members of a connected room. |
| `intercom_inbox` | Read the latest 16 addressed messages. |
| `intercom_resume` | Reopen a saved worker by `workerId` and `expectedTurn`. Wait for `idle` before sending a new task. |

Use `/intercom` to list workers, `/intercom report <workerId>` to inspect one, or `/intercom stop <workerId>` to close one manually.

### Forward a report and monitor progress

To pass a local worker’s report to another worker, include `fromWorkerId` and `fromTurn` in `intercom_send`.

```json
{"workerId":"<reviewer ID>","text":"Identify missing tests","fromWorkerId":"<developer ID>","fromTurn":2}
```

The latest report must match the requested turn and be successful. Forwarding sends only that report and the new instructions to the target worker’s provider. It never posts the report to a room.

`/intercom panel on` adds a footer and, on terminals at least 100 columns wide, a sidebar with worker roles, short IDs, state, turn, notification status and room counts. The panel reads local state without displaying message bodies. Use `/intercom panel off` to hide it or `/intercom list` on hosts without components.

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

The script uses the release archive writer and verifies the extracted library hash. It imports a project snapshot with `rpi import extension` and checks the registry, actual loaded path, 11 model tools and `/intercom`. On macOS the installer can re-sign the library, so the test verifies its installed digest and signature separately. It uses a private loopback model fixture and temporary room and removes the project snapshot after testing. `--rounds 20` adds 20 rounds for each of six workers. Use `0` to skip the concurrency test.
