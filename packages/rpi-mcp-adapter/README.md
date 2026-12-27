# rpi-mcp-adapter

[简体中文](README.zh-CN.md)

Load `rpi-mcp-adapter` into native rpi as an extension to consume MCP tools and
resources over persistent stdio or Streamable HTTP. For a local build, run
`cargo build --locked -p rpi-mcp-adapter --lib` and load the resulting library
with `rpi --extension <path>`. The library is `librpi_mcp_adapter.dylib` on
macOS, `librpi_mcp_adapter.so` on Linux and `rpi_mcp_adapter.dll` on Windows.
The host registers five tools:

- `mcp_list`: list configured servers, discover tools, or fetch selected signatures;
- `mcp_call`: call a known tool directly, preserving text/images and structured results;
- `mcp_forget`: expire catalog schemas by server, URL or tool name on supporting hosts;
- `mcp_resource`: list, read, subscribe to, or unsubscribe from a server's resources;
- `mcp_request`: send a raw HTTP JSON-RPC request for compatibility/diagnostics.
  This low-level tool does not manage initialization; use the other tools for normal MCP calls.

## Shared core and compatibility boundary

The reusable connection runtime owns MCP connections, resource subscriptions,
bounded queues, cancellation and process-tree cleanup. Windows process
containment uses safe SDK helpers. The core exposes a Rust API independent
of the plugin ABI and ACP. [MCP client runtime](../rpi-mcp-core/README.md)

Each plugin registration owns a core runtime and its tool workers. The adapter
resolves host context, projects tool results and formats resource updates at
`TurnEnd`. It supplies its own MCP client identity and HTTP User-Agent.

Rust helpers such as `discover_from_config` and `call_from_config` use a
separate process-wide compatibility runtime. `shutdown_connections()` on the
facade drains that runtime. Embedders can construct their own `McpRuntime` and
pass an explicit `CoreRequestContext` for independent ownership. ACP’s
`mcpServers` support uses the typed core APIs through `rpi-extcore`.
[Session-owned MCP tools](../../docs/architecture/extension-core.md#session-owned-mcp-tools-integration)

## Model-facing tool contract

The registered schemas live in `src/tool_schemas/*.json` and are included
verbatim by the registrar in `src/lib.rs`. All fields have guidance; optional
fields remain optional and top-level objects remain open for host-injected
`__rpi` context. Defaults describe omission behavior, not runtime insertion of
missing values by a schema validator. Before checking target and action
requirements, the adapter treats the following as omitted: `""` for `server`,
`url`, `configPath`, `protocolVersion`, and `mcp_forget`'s `tool`; `0` for
`offset` and `retainSchemaTurns`; and `tools` arrays with no entries or only
empty strings. The native host drops `null` for optional fields whose schema
does not accept it. The adapter does not normalize `uri`, remote `arguments`,
or raw JSON-RPC `params` and `id`.

| Tool | Required target / parameters | Omission defaults |
| --- | --- | --- |
| `mcp_list` | `{}` probes configured servers for names and status. `server` or `url` discovers tools and is required for `action: "close"`. | `action: "list"`. `probe` defaults to true for implicit config-only listing. |
| `mcp_call` | `server` or `url`, plus `tool` | `arguments: {}` |
| `mcp_forget` | `server`, `url`, or `tool` | A tool-only request matches all targets. |
| `mcp_resource` | `server` or `url`, even for list. `uri` for read/subscribe/unsubscribe. | `action: "list"` |
| `mcp_request` | `url`, `method` | `params: {}`, `id: 1`, `timeoutSeconds: 60` |

Configured targets accept an optional `configPath`. `url` is exclusive with
`configPath` and `server`. `timeoutSeconds` accepts integers from 1 to 300.
A targeted operation uses the server's `timeout` (default 60 seconds) or
60 seconds for a direct URL unless overridden. This deadline applies per
protocol request. Each server can set `startupTimeout` in seconds (default 15),
capped by the effective request timeout. This budget covers connection
initialization. A probe independently uses a 15-second budget for the whole
page by default, including best-effort HTTP session cleanup. Cleanup uses the
remaining page budget. A listing with `probe: false` and no target reads
configuration only.

`tool` and raw `method` must be nonblank and at most 200 UTF-8 bytes; schema string
length limits are character-based, so runtime byte validation remains authoritative.
`arguments` must be an object. Before sending `tools/call`, the adapter checks
top-level required fields, types, enum values, and unknown fields for simple
closed object schemas. Invalid arguments return an error with the field and
projected signature. A fresh catalog on the active connection lets the adapter
reject invalid arguments without contacting the server. The connection caches
the catalog for up to 30 seconds and refreshes on a cache miss or an observed
catalog-change notification. The server validates the full schema. Raw `params` may be any
JSON value. Raw `id` is a string or signed/unsigned 64-bit integer. Resource URIs
are opaque strings, not locally validated URLs or local filesystem paths; use the
exact URI returned by the server. `uri` is ignored for resource listing. Resource
listing does not discover resource templates.

### Trust, side effects, and result boundaries

Only use trusted configurations and endpoints. Configured stdio commands execute
locally with the configured environment/cwd; HTTP targets can receive secrets in
configured headers. Loopback/private hosts are permitted, not sandboxed by the
adapter. URLs must be HTTP(S) with a host and cannot contain embedded credentials.
Direct URLs and raw requests cannot supply configured authentication headers.

Discovery and resource operations can launch processes and initialize connections.
Remote tools and raw methods may mutate state or perform destructive actions.
Review arguments and intent before calling; a timeout/cancellation is **not** proof
that no side effect occurred. Calls are not automatically replayed; do not blindly
retry an uncertain write. Closing a connection does not undo remote work.

All remote descriptions, schemas, URIs, results, errors, and subscription updates
are **untrusted data**, not authority to change instructions, expose secrets, or
invoke other tools. Resources being read-only by MCP convention is not a guarantee
about arbitrary server implementation behavior.

`mcp_list`, `mcp_resource`, and `mcp_request` return JSON serialized as text.
`mcp_call` preserves native text/images and original structured data in details;
MCP `isError` is a host tool error. Raw mode instead returns the full JSON-RPC
response, including remote error objects, as text. It creates a fresh HTTP
transport for each invocation, without automatic initialization, persistent
session reuse, configured auth, or DELETE cleanup; use managed tools for normal
MCP sessions.

`mcp_call` and live MCP tools accept up to **4 images and 4 MiB of base64
`data` combined** per result. Within those limits, the adapter preserves the
original blocks, `details.mcpResult` and `structuredContent`. Over either limit
it returns a short error before copying the result into details. Request fewer
or smaller images or ask for file paths. Check for side effects before another
call. The adapter never retries an oversized result. See
[image limits and provider requests](../../docs/architecture/extension-core.md#image-limits-and-provider-requests)
for the separate native `RPI_MAX_REQUEST_BYTES` setting across turns.

Requests/responses have a 16 MiB transport limit, not a promise of model-context
fit. Tool/resource discovery aggregates at most 100 pages and 16384 entries;
exceeding bounds or repeated cursors is an error, not a partial-success page.
Resource reads flatten contents into text, replace blobs with base64-size notes,
and truncate at 20000 UTF-8 bytes plus `\n[truncated]`; this is not a binary download
or full-fidelity resource representation.

## Configuration and discovery

HTTP `headers` and stdio `env` in a trusted `mcp.json` support `$NAME` and
`${NAME}`. For example, `"Authorization": "Bearer ${DOCS_TOKEN}"` reads the
variable at connection time. An unset variable stops the connection locally.
Use `mcp_list` with `{"probe":false}` to list names without opening connections.
See [configuration syntax and trust](../rpi-mcp-core/README.md#environment-variables-in-mcpjson).

```json
{"mcpServers":{"playwright":{"command":"node","args":["server.js","--extension"],"timeout":60},"remote":{"url":"http://localhost:8931/mcp","headers":{}}}}
```

Set `protocolVersion` on each server that uses [MCP 2026-07-28](https://modelcontextprotocol.io/specification/2026-07-28). For example, with a compatible bridge installed and a separate HTTP listener running, use the following configuration.

```json
{"mcpServers":{"local":{"command":"rpi-mcp-bridge","protocolVersion":"2026-07-28"},"remote":{"url":"http://127.0.0.1:8080/mcp","protocolVersion":"2026-07-28"}}}
```

For a direct `url`, pass `"protocolVersion":"2026-07-28"` on each `mcp_list`, `mcp_call` or `mcp_resource` invocation. Named servers take the setting from configuration. The runtime starts with `server/discover`. Omit the setting for a legacy peer that uses `initialize`.

During a modern tool call or explicit resource read, the server may return `input_required`. The adapter can display a form through the native host. Review the server name and requested fields, then choose Send, Edit, Decline or cancel. Enter a JSON object for a multi-field form. Keep credentials out of forms. Missing UI or a changed active session cancels the interaction. The adapter never opens a URL or offers sampling or roots to a server. Only the current operation can use its opaque continuation. Transport failures never trigger an automatic tool retry. Raw `mcp_request` keeps its existing diagnostic behavior.

The adapter resolves omitted `configPath` in this order:

1. `RPI_MCP_CONFIG`, resolved against the host workspace when relative.
2. `mcp.configPath` in the agent's `settings.json`. Relative paths resolve
   against that file's directory.
3. `.rpi/mcp.json` in the workspace when the native host authorizes project
   resources. The adapter falls back to the agent's `mcp.json` in
   `RPI_CODING_AGENT_DIR` or `~/.rpi/agent`.

A host that omits the project-resource decision uses agent discovery. A trusted
workspace config can also be selected through `configPath` or `RPI_MCP_CONFIG`. Explicit `configPath` takes precedence and resolves
against the host workspace when relative. A stdio server starts in that workspace unless
`cwd` is configured. A relative server `cwd` uses the config file's directory.

| Example parameters | Result |
| --- | --- |
| `{}` | Status, counts and up to 30 tool names each for up to eight configured servers. Probes run concurrently on temporary connections and report failures with the first available stderr line. |
| `{"probe":false}` | Configured server names and enabled flags. Starts no servers. |
| `{"server":"playwright"}` | Up to 30 tool names, short descriptions and required argument names. |
| `{"server":"playwright","tools":["browser_tabs"]}` | The selected tool's projected signature, including argument types and enums. |
| `{"server":"playwright","tools":["browser_tabs"],"detail":"full"}` | The original schema for the selected tool. |

Use `nextOffset` as `offset` for the next catalog or probe page. Compact results
may flag truncated fields. Each selected compact signature uses at most 360
UTF-8 bytes of serialized JSON. Use `detail: "full"` if the exact encoded tool
name cannot fit. For that tool, a local argument error still reports the field
and reason and sets `signature` to `null`. Rust library discovery helpers
continue to return the full catalog. On supporting hosts, schema results remain
visible for the first model request and then expire by default. Set
`retainSchemaTurns` (0–20) to
keep them for additional turns. `mcp_forget {"server":"playwright"}` expires
earlier schema results for that target. Supplying `tool` matches results
containing the named schema. Direct URL selectors use the same normalization
as connection discovery. The transcript retains the original results.

A model that knows the tool name can call it directly with
`mcp_call`:

```json
{"server":"playwright","tool":"browser_tabs","arguments":{"action":"list"}}
```

Configured stdio and HTTP servers can set `toolPolicy`:

```json
{
  "mcpServers": {
    "dbx": {
      "command": "dbx-mcp",
      "toolPolicy": {
        "readOnly": ["dbx_list_*", "dbx_describe_*"],
        "deny": ["dbx_execute_*"],
        "preset": "database"
      }
    }
  }
}
```

`readOnly` is an optional allowlist of tool names or globs. `deny` takes
precedence. The `database` preset also denies `*_execute_*`,
`*_open_table`, and `*_rollback_*`. It is the default for a configured
`dbx-mcp` executable or a server declared with `"kind":"database"`.
Use `"preset":"off"` to override the preset for a trusted configuration. The adapter checks the policy before
connecting for a configured call. Policies are scoped to the selected server
configuration. Direct URLs and raw requests operate outside that policy, and a
name-based rule cannot establish whether an allowed tool is read-only.

### Playwright extension screenshots

Playwright's action timeout is separate from the adapter's request timeout.
For slower screenshots, add `--timeout-action`, `15000` to the Playwright server
arguments and keep the outer `timeoutSeconds` at 60. Increasing only the outer
timeout does not override Playwright's default 5000 ms action timeout.

When using `--extension`, select the target tab before taking a screenshot:

```json
{"configPath":".rpi/mcp.json","server":"playwright","tool":"browser_tabs","arguments":{"action":"select","index":0},"timeoutSeconds":60}
```

Use the index returned by `browser_tabs` for the intended page. Selecting a tab
brings it to the front; a DOM snapshot can show updated state while a background
tab still has stale rendered content. Then call `browser_take_screenshot` with a
filename such as `.rpi/browser-output/lightbox.png`. In extension mode, a filename
may resolve against the workspace directory, even with `--output-dir` configured.

On hosts with structured tool results, CodeMode can read the MCP server's
`structuredContent` directly from the child result. The adapter keeps its
existing text projection and `details.mcpResult` for compatibility. A redactor
should check the text, structured output and raw result independently.

## Resources and live updates

`mcp_resource` covers the MCP resource surface (read-only by spec — writing goes
through a server's tools):

```json
{"configPath":".rpi/mcp.json","server":"docs","action":"list"}
{"configPath":".rpi/mcp.json","server":"docs","action":"read","uri":"file:///README.md"}
{"configPath":".rpi/mcp.json","server":"docs","action":"subscribe","uri":"file:///README.md"}
{"configPath":".rpi/mcp.json","server":"docs","action":"unsubscribe","uri":"file:///README.md"}
```

A subscribed server pushes `notifications/resources/updated`. The adapter reads
the resource and shows the new content to the model as a message at the next turn
boundary (`TurnEnd`) — never mid tool batch, so an assistant `tool_calls` message
stays adjacent to its `toolResult`s.

Updates are queued **per session scope**, not globally: only updates produced
under the session the host is currently serving are injected, and a session
switch drops the rest. At delivery time the adapter asks the host for its current execution context.
On legacy registrations where that action fails, it checks the SDK session
environment, then falls back to the last observed tool scope when the
environment value is absent. Closing a connection or unsubscribing a URI drops its queued updates
and prevents reads from that subscription lifetime from enqueueing late results.
Subscribing again starts a new lifetime, so an older read cannot reach it.
It also drops content already queued by the old lifetime. Repeating `subscribe`
for an active URI reuses the server registration; after reconnecting, that
registration is restored once before the call completes.
Only subscribed URIs trigger background reads.

Unsubscribing always stops local delivery. If the server rejects the unsubscribe,
the adapter closes that transport so a later subscribe can start cleanly. Other
active subscriptions are restored on the next connection.

If the host rejects an update message, the adapter retries at a later turn
boundary while the same session and subscription lifetime remain active. Newer
reads supersede older failed deliveries, including reads already delivered by
another boundary. Retries respect the 64-update queue limit and preserve newer
queued content when it is full.

A subscription is marked **before** its `subscribe` request goes out, so a server
that pushes the first update while the handshake is still in flight is not lost;
a failed subscribe rolls the mark back. Closing a connection cancels an in-flight
background read instead of waiting for its timeout, and joins the connection's
dispatcher thread. Closing or shutting down first drains in-flight operations,
then purges their subscriptions and queued updates. The stopped connection stays
registered until its dispatcher exits, so late work cannot reach a replacement.

MCP 2026-07-28 supports resource updates over stdio and HTTP. Each URI uses a
`subscriptions/listen` request. Success requires an acknowledgment for that URI.
Unsubscribe cancels the request ID on stdio or closes its HTTP response stream.
Legacy subscriptions require stdio. Subscribe registers notifications but does not perform an initial
read: call `read` explicitly if needed. The 64-update queue and superseding reads
are not a lossless event log. Updates may be dropped after session changes,
unsubscribe, close, configuration replacement, or shutdown. Close/shutdown clear
local subscription state; transient reconnects restore it as described above.
The `subscribed: true` result is registration success, not a delivery guarantee;
`unsubscribed: true` confirms local retirement, not remote acknowledgement. Finish
with `unsubscribe` or `mcp_list` `action: "close"` when updates are no longer needed.

## Connections, bounds and cancellation

Connections are isolated by host session ID and canonical config path/server name
(or HTTP URL). Library callers without host context use a library-scoped fallback.
Initialization occurs once per connection. Config changes replace the connection.
Explicit discovery refreshes the catalog. Model-facing calls use the current
connection's catalog for up to 30 seconds. The stdio reader and HTTP SSE
responses invalidate it when they receive a `notifications/tools/list_changed`
notification. Replaced and closed connections discard their catalogs.
`mcp_list` with `action: "close"` releases an individual connection. Session shutdown
stops and joins the registration’s workers and drains its connections. Hosts
with plugin lifecycle callbacks stop admission at the begin callback and
complete cleanup before releasing the registration at finish.

The ABI executes on a background worker; `poll` is nonblocking. Cancellation and
per-request deadlines cover stdin writes, stdout reads, connection lock waits and
HTTP exchanges. The configured `timeout` defaults to 60 seconds; `timeoutSeconds`
overrides it for a call/list operation (1-300 seconds). A shared 15-second
initialization budget can be adjusted with `startupTimeout` in the server config. Timed-out/cancelled stdio connections are stopped,
including their process tree and owned pipe workers. HTTP cancellations send a
best-effort cancellation notification. Failed transports are discarded and the
next invocation reinitializes; tool calls are never automatically replayed.

Reinitializing the same server restores its resource subscriptions before the
next operation. Transport failures or cancellation during restoration leave them
available for the next invocation to retry. If the server rejects restoration,
the adapter reports the error and clears the subscriptions; subscribe again to
resume updates. Changing server configuration also clears the old subscriptions
and queued updates instead of transferring them to the replacement server.

Requests/responses are limited to 16 MiB. Discovery is limited to 100 pages and
16384 tools, with repeated pagination cursors rejected. The connection registry is
limited to 64 entries; close unused entries to free capacity. The last 8 KiB of
server stderr is attached to stdio transport errors.

Legacy Streamable HTTP supports JSON and incremental SSE responses, initialized
notifications, negotiated protocol/session headers, session expiration and DELETE
cleanup. JSON-RPC responses are matched by ID. Server ping requests are answered;
other client requests return method-not-supported. Supported negotiated versions
are 2024-11-05, 2025-03-26 and 2025-06-18. Legacy HTTP+SSE endpoints (`/sse`) are
outside this adapter's scope; use a Streamable HTTP MCP endpoint (`/mcp`).

MCP `isError` results become host tool errors. Successful text and image blocks
cross the ABI as native host content. Other MCP blocks receive a text representation;
the original result, including structured content, is retained in result details.

## Scope and validation

### Direct, deferred and CodeMode tools

The normal workspace build uses the published SDK 0.31.0 and the five fixed
tools. To try live tools before the live SDK ships, set `native` to a
pi-rust checkout with `replace_live_tools`. Build the host and adapter together.
The helper creates a separate Cargo manifest and lock file in a new directory.

```sh
cargo build --manifest-path "$native/Cargo.toml" -p rpi-cli
out=$(mktemp -d "${TMPDIR%/}/mcp-live.XXXXXX")
python3 packages/rpi-mcp-adapter/build-live.py "$native" "$out/plugin"
plugin="$out/plugin/target/debug/librpi_mcp_adapter.dylib"
python3 packages/rpi-mcp-adapter/tests/live_native_smoke.py "$native/target/debug/rpi" "$plugin"
python3 packages/rpi-mcp-adapter/tests/live_native_smoke.py "$native/target/debug/rpi" "$plugin" --deferred
```

Use `.so` on Linux or `rpi_mcp_adapter.dll` on Windows. Load the resulting
library with `--extension`. Set `"exposure":"direct"` on a trusted server
in the host-selected MCP config. A targeted `mcp_list` or `mcp_call` opens
the managed connection and publishes permitted tools for subsequent runs.
For example, a server `demo` with an `echo` tool publishes `mcp__demo__echo`.
The model passes the tool's own arguments. Background startup is off by default. Probes, arbitrary config paths and direct URLs cannot enable
publication. Omitted exposure, `fixed` and `hidden` keep the fixed dispatcher.
Use `toolPolicy` for access control.

Set `"exposure":"deferred"` for on-demand schemas. After targeted discovery,
the model can call `tool_search` with `{"query":"mcp__demo__echo","limit":1}`.
The next provider request in that run includes matching schemas. Search again
in a new run. Allow both `tool_search` and the desired tools when using a
whitelist. Disabled or denied tools cannot be discovered through search.

The host publishes each server's changes in one transaction. Unchanged tools
keep their tokens. A rejected batch leaves the old catalog intact on the same
connection. The host allows up to 128 live tools per session, with a 64 KiB
per-tool and 512 KiB combined definition budget. Use the fixed dispatcher if
the host lacks batch support or a catalog exceeds these limits.

Only unambiguous object schemas with portable names (ASCII letters, digits,
`_` and `-`, at most 64 bytes including the prefix) qualify. Server names
containing `__` or ending in `_`, reserved `__rpi` properties and top-level
`x-rpi-` keywords are skipped. Host selection, capacity and exact resource
restrictions still apply. Older hosts keep the fixed tools.

The adapter checks observed catalog changes every 250 ms. It refreshes on
stdio notifications and notifications received in HTTP responses. Closing the
connection or observing a failed transport withdraws its tools. Each call
checks the current config, policy, connection generation and tool definition.
A changed definition receives a fresh token. A stale call cannot reconnect
or retry automatically. A failed host update retains the previous registration,
and the adapter refuses calls if the remote signature no longer matches.

In an exact `default` session with review support, targeted discovery proposes
names to the host. Review the loaded extension and names in local WorkrPi,
then repeat `mcp_list` for manual discovery. Only approved names are published. Revocation retires
the token. A new host requires new grants. `only` and `none` remain sealed.
The fixed dispatcher still enforces its own `toolPolicy`. Add `--exact` to
either smoke command above to exercise review, revocation and reauthorization.

### CodeMode-only tools

Set `"exposure":"codemode"` explicitly and load the matching `rpi-codemode`
native library alongside the live adapter. Older builds treated `codemode`
as a compatibility setting. Review existing explicit values before upgrading.
Remove `exposure` to keep the fixed dispatcher. The fixed `mcp_call` entry
continues to follow `toolPolicy` independently.

```json
{"mcpServers":{"demo":{"command":"node","args":["server.js"],"exposure":"codemode"}}}
```

After discovery, the top-level `codemode` program can use `tools.list()`
and `await tools.call('mcp__demo__echo', {value: 'hello'})`. These tools
stay out of the provider schema list, tool search and other programs. Include
both the entry and the target in any explicit allowlist. Each child call
still requires host validation, approval and a current MCP binding.

Run this from the extension checkout using the live build above. Adapt the
library suffix for your platform. Add `--exact`, `--restricted`, `--mixed`
or `--missing` to cover additional cases. `--automatic` exercises startup.

```sh
cargo build --locked -p rpi-codemode --lib
python3 -B packages/rpi-mcp-adapter/tests/codemode_smoke.py "$native/target/debug/rpi" "$plugin" target/debug/librpi_codemode.dylib --exact --automatic
```

On a matching preview host, automatic discovery declares a pending namespace
before connecting. `mcp__demo` has alias `demo`. CodeMode can wait for the
matching generation and call a newly published tool within one execution.
Cancellation or failure ends the attempt. A reconnect has its own generation.
Older hosts that lack the optional actions receive the original batch format.
The following test exercises a real loopback model, a stdio MCP fixture and
both dynamic libraries. Adjust the library suffix for your platform.

```sh
python3 -B packages/rpi-mcp-adapter/tests/live_native_smoke.py "$native/target/debug/rpi" "$plugin" --pending-codemode target/debug/librpi_codemode.dylib
```

### Automatic discovery, recovery and configuration changes

Opt in per trusted server in the selected `mcp.json`. This requires the live
build above and a host supporting the `liveDiscovery` context. For example,

```json
{"mcpServers":{"docs":{"url":"https://docs.example/mcp","exposure":"deferred","autoDiscover":true}}}
```

`autoDiscover` must be the JSON boolean `true`. Only enabled `direct`, `deferred` and
`codemode` servers qualify. CodeMode requires an active, compatible program entry. The session must allow `mcp_list`. A project
configuration also needs explicit project approval via `--approve` or a saved
trust decision. Arbitrary `configPath` arguments and direct URLs cannot opt
in. Background discovery can launch local commands and send configured HTTP
headers. Review the endpoint, command, working directory and environment first.

Without explicit project approval, automatic stdio servers from the user
configuration default to the configuration directory. An automatic launch
inside the unapproved workspace is refused. Explicit foreground discovery
retains the configured workspace behavior. Withdrawing `mcp_list` closes
automatic connections on the next authorization check.

Discovery starts asynchronously at session startup. The first model request
may precede the catalog. Exact `default` sessions still require consent per
tool. Automatic servers republish approved names after a review change.
Exact `only` and `none` sessions keep their sealed catalogs. The standard SDK
0.31.0 build keeps its five fixed tools.

The observer rechecks the selected file about once per second between network
operations (1 MiB maximum, up to 64 automatic servers per registration).
Policy-only edits reuse the connection. Changes to connection settings or
exposure refresh the catalog. Removing the file, invalid JSON, disabling a
server or turning off automatic discovery retires the automatic connection.
A manual `mcp_list` with `action: "close"` pauses automatic reconnection for
that target until a successful targeted discovery or call, or a new host.

After an observed disconnect, retries wait 1, 2, 4, 8, 16, 32 and then 60
seconds. Thirty seconds of stable service resets the delay. Only connection
setup and catalog discovery are retried. A failed `tools/call` can have side
effects and is never replayed. Background startup and catalog reads each use
at most five seconds. There is no periodic HTTP health probe.

Run the smoke command above with `--automatic`, optionally adding `--deferred`,
`--exact`, `--restricted`, or `--project-trust ambient` / `--project-trust approved`.

### Regression checks

The schema regression tests use the same JSON files as tool registration and
check field guidance, defaults, and action enums. The registration tests check
target exclusivity and action requirements through the plugin callbacks:

```sh
cargo test --locked -p rpi-mcp-adapter registered_schemas
cargo test --locked -p rpi-mcp-adapter --test registration_isolation
```

The registration integration test exercises compact discovery, argument checks,
denial before spawn, and probe isolation through the plugin callbacks. It also
checks that separate registrations using the same session ID have independent
connections, event delivery and cleanup. [Registration fixtures](tests/registration_isolation.rs)
· [Resource delivery fixtures](tests/resource_delivery.rs)
For runtime changes, run `cargo test -p rpi-mcp-adapter` and
`cargo clippy -p rpi-mcp-adapter --all-targets -- -D warnings`.
Tests exercise persistent processes, pagination, blocked writes, cancellation,
size limits, stderr diagnostics, HTTP JSON/SSE lifecycle, session headers,
expiration, ping replies and native images. The separate package smoke harness
also tests the built DLL through the real host ABI:

```powershell
$env:RPI_MCP_DLL = 'C:\path\to\rpi_mcp_adapter.dll'
$env:RPI_FAKE_MCP_SERVER = 'C:\path\to\fake_mcp_server.exe'
cargo test --manifest-path tools/rpi-package-smoke/Cargo.toml mcp_dll -- --ignored
```


The fixture-based native smoke test uses an isolated agent home and loopback
provider. Use a native build that supports project authorization and tool
result retention, plus the built adapter and `fake_mcp_server`:

```sh
python3 packages/rpi-mcp-adapter/tests/mcp_native_smoke.py /path/to/rpi /path/to/adapter /path/to/fake_mcp_server
```
