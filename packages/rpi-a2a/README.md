# rpi-a2a

Serve text tasks over A2A 1.0 JSON-RPC. The native extension and standalone executable use `rpi-extcore` to run an isolated rpi session for each task. The shared `rpi-a2a-core` library provides Agent Card discovery, bearer authentication and wire encoding. Mess embeds that library and supplies its own task backend. [Mess setup](../rpi-mess/README.md#expose-a-room-agent-over-a2a)

## Start a native agent

Once a prebuilt release is available, install the extension with `rpi install rpi-a2a --github pi-rust/rpi-extension` and start it with `rpi --a2a`. Set `RPI_A2A_TOKEN` to a private bearer token and select an exact provider and model ID configured in your native rpi.

To build the extension and binary from a checkout, run `cargo build --locked -p rpi-a2a`. The following example loads the local build on macOS.

```sh
export RPI_A2A_PROVIDER=anthropic
export RPI_A2A_MODEL=claude-sonnet-4-5
rpi --extension "$PWD/target/debug/librpi_a2a.dylib" --a2a
```

On Linux the library is `librpi_a2a.so` and on Windows it is `rpi_a2a.dll`. To run the standalone executable use `target/debug/rpi-a2a` with the same environment. `--help` lists overrides, including the path to the native rpi executable. The plugin launches the same executable that loaded it. Each task starts with a fresh temporary directory and an exact resource selection with no tools, skills or extensions.

`RPI_A2A_LISTEN` defaults to `127.0.0.1:17841`. For remote callers put an HTTPS reverse proxy in front of the loopback listener and set `RPI_A2A_ORIGIN` to its public HTTPS origin. `RPI_A2A_NAME` sets the name on the public Agent Card. All callers holding a service's bearer share the same task scope.

## Send a task

Fetch `/.well-known/agent-card.json` and use the advertised JSON-RPC endpoint. This example submits a task asynchronously. `GetTask` takes its `id` and returns the current status and any text artifact. Omitting `returnImmediately` waits for completion for up to 120 seconds. If that wait expires, resubmit the same message ID and text with `returnImmediately` to recover its task ID.

```sh
curl -fsS http://127.0.0.1:17841/a2a \
  -H "Authorization: Bearer $RPI_A2A_TOKEN" \
  -H 'A2A-Version: 1.0' -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"SendMessage","params":{"message":{"messageId":"example-1","role":"ROLE_USER","parts":[{"text":"Explain what a task lease does."}]},"configuration":{"returnImmediately":true}}'
```

The native backend supports `CancelTask`, up to four concurrent runs, and keeps the latest 256 task records in memory. When capacity is reached the oldest settled record and its message-ID association expire. Restarting clears native task records. Mess persists its records and results in the room database. Both backends support one text request per task. This first release scope covers inbound text, discovery and polling. Streaming, task listing, push notifications, multi-turn contexts and outbound delegation are outside that scope.

## Verification

Build the A2A and Mess packages, run their Rust tests and exercise both backends with the native HTTPS harness. The harness starts a local model fixture and a real native rpi. On macOS the final command also exercises the native plugin flag.

```sh
cargo test --locked -p rpi-a2a-core -p rpi-a2a -p rpi-mess
cargo build --locked -p rpi-a2a -p rpi-mess
python3 packages/rpi-mess/tests/native_https.py --a2a target/debug/rpi-a2a
python3 -B packages/rpi-a2a/tests/native.py --plugin target/debug/librpi_a2a.dylib
```
