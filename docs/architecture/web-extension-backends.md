# Extension-owned Web backend APIs

Web-capable extensions ship a `manifest.json` and static UI assets. Before
this change, an extension that needed server-side capabilities (for example
`web-voice`: STT, prompt polish, config) also required host source changes in
`rpi-httpcore` and a new host release. This document describes the generic
backend mount contract that removes that hardcoded coupling (issue #639).

## Boundary

- **`rpi-httpcore`** owns the generic `WebExtensionBackend` contract, route
  validation, Host/Origin and session-auth enforcement, the mutation commit
  fence, request body caps, and static UI serving. It contains no
  extension-specific backend code.
- **Extension backend crates** own request parsing, payload limits, config
  storage and outbound provider calls. `web-voice-backend` is the first
  implementation; its routes and config path (`~/.rpi/agent/voice-input.json`)
  are unchanged.
- **`rpi-web`** is the composition root: it registers the extension backends it
  ships and discovers installed manifests from disk. `rpi --webserver`,
  `rpi-web`, and desktop attachment all pass through the same composition.

The dependency direction stays `extension backend crate -> rpi-httpcore` and
`rpi-web -> { rpi-httpcore, extension backend crates }`. `rpi-extcore` remains
protocol-neutral and knows nothing about extension routes.

## Manifest and route contract

A manifest keeps its existing shape:

```json
{
  "name": "web-voice",
  "version": "0.1.0-voice.3",
  "ui": "/extensions/web-voice/voice-input.js",
  "assetsPrefix": "/extensions/web-voice",
  "apiPrefix": "/api/v1/extensions/web-voice"
}
```

A backend registered under `name` is mounted at:

```text
<apiPrefix>/api/{*path}
```

For `web-voice` this preserves `/api/v1/extensions/web-voice/api/{health,
config,stt,polish}` exactly. The `apiPrefix` is validated by the host:

- must start with `/api/`, so the shared HTTP security guard protects every
  route;
- cannot contain wildcards, control/whitespace characters or `..` segments;
- duplicate prefixes from two manifests are skipped with a warning instead of
  panicking Axum route registration;
- routes exist **only while the manifest is installed**. Stock `rpi-web`
  without the plugin is unchanged (default-off).

## Host dispatch

`WebExtensionRegistry::register_backend(Arc<dyn WebExtensionBackend>)` stores
an extension backend by name. During router construction, each installed
manifest with a registered backend receives an Axum `any` route that:

1. maps the HTTP method to `ExtensionApiMethod`;
2. derives the relative path and query;
3. for mutating methods (`POST`/`PUT`/`PATCH`/`DELETE`) acquires the same
   `security::commit_fence` used by host mutation routes, so revoked sessions
   cannot commit;
4. buffers the body up to `backend.body_limit(path)` capped by
   `MAX_EXTENSION_API_BODY_BYTES` (HTTP 413 on overflow);
5. invokes `WebExtensionBackend::handle` asynchronously;
6. converts the neutral `ExtensionApiResponse` into an HTTP response,
   ignoring invalid extension-provided headers.

The shared `security::guard` middleware still runs in front of all `/api/`
routes: Host/Origin checks, cookie session authentication and the `x-rpi-web: 1`
mutation marker are requires before the backend sees a request.

## Compatibility

- Existing `web-voice` URLs, JSON envelopes, status codes and body limits are
  preserved.
- Config remains at `~/.rpi/agent/voice-input.json` (with `RPI_AGENT_DIR`
  override).
- `RPI_VOICE_INPUT_*` environment variables keep working.
- `rpi-httpcore`'s extension-specific `voice_input.rs` module is removed.

## Follow-ups (not in this increment)

- Generic config storage / schema API shared by extension backends.
- Runtime plugin loading (native ABI or sidecar) without recompiling `rpi-web`.
- An explicit manifest capability declaration for backend routes, so the host
  can report which capabilities are active in `/api/v1/extensions`.
