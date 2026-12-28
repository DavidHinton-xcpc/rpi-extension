# rpi-web UI extension SDK

`rpi-web` supports optional UI extensions discovered from installed assets on
disk. This document is the author contract for building a Web extension that
embeds into host-owned extension slots.

The runtime contract is published as the types-only npm package
[`@rpi/web-extension-sdk`](../packages/rpi-web-extension-sdk/README.md).

## Architecture

1. A Web-capable extension ships a `manifest.json` and static UI assets.
2. Installation places them under `~/.rpi/agent/extensions/web-assets/<name>/`
   (or `extensions/web-assets/<normalized_name>/` via the sidecar ledger, where
   `-` becomes `_`).
3. `rpi-web` scans that directory at startup and advertises installed
   extensions in `GET /api/v1/capabilities` under `webExtensions`.
4. The browser loads the declared `ui` ES module and calls `register(host)`.
5. The host renders composer dock buttons, settings sections and top menu bar
   buttons. Extensions never edit host CSS or inject controls into host
   containers.

No extension is loaded by default; with no installed manifest, `rpi-web`
behaves exactly as before. A broken optional extension is reported in the
browser console and does not break the Web workspace.

## Manifest (`manifest.json`)

```json
{
  "name": "demo-extension",
  "version": "0.1.0",
  "title": "Demo Extension",
  "ui": "/extensions/demo-extension/entry.js",
  "assetsPrefix": "/extensions/demo-extension",
  "apiPrefix": "/api/v1/extensions/demo-extension",
  "capabilities": ["demo"]
}
```

| Field | Required | Semantics |
|---|---|---|
| `name` | yes | ASCII alphanumeric, `-` or `_`, max 64 chars; must match the `/extensions/<name>/` mount. |
| `version` | no | Extension version reported in `webExtensions`. |
| `title` | no | Human-readable title. |
| `ui` | no | Local ES module entry under `/extensions/<name>/`. Defaults to `/extensions/<name>/ui.js`. Must be a regular file (no `..`, `%`, symlinks or external URL). |
| `assetsPrefix` | no | Static asset base path; defaults to `/extensions/<name>`. |
| `apiPrefix` | no | API base path passed to `host.apiPrefix`; defaults to `/api/v1/extensions/<name>`. |
| `capabilities` | no | Advertised capability identifiers. |

Host routes:

- `GET /api/v1/extensions` — list installed extensions.
- `GET /api/v1/extensions/<name>/health` — health of an installed extension.
- `GET /extensions/<name>/{*file}` — static UI assets.
- `GET /extensions/<name>/index.html` and `GET /extensions/<name>` — static index.

## Registration API (`apiVersion: 1`)

An extension entry module exports `register(host)` (the legacy
`window.__RPI_WEB_EXTENSIONS__[name].register` global is also accepted). The
host passes `ExtensionHostBridge`:

- `apiVersion: 1`, `name`, `title`, `version`, `apiPrefix`
- `getElement()`, `getDraft()`, `setDraft(value)`, `isDisabled()`, `isMobile()`
- `note(message)` — transient host notification
- `registerSlot(registration)`, `registerSettingsSection(registration)`, `registerToolbar(registration)`

Every registration method returns a cleanup function. Import the types from
`@rpi/web-extension-sdk`; see its README for a complete example.

### Host-owned UI areas

| Method | Area | Capacity / behavior |
|---|---|---|
| `registerSlot` | Composer dock at the top-left of the composer | `composer-1..4` visible, overflow folds into a `⋯` menu. Slots are keyed by `<extension>:<id>`; `order` controls sorting. |
| `registerSettingsSection` | Extensions settings dialog (sidebar **Extensions** entry) | One section per `<extension>:<id>`; `render(container)` owns its DOM inside the host container. |
| `registerToolbar` | Top menu bar extension slot, right side of `.toolbar-actions` | Pinned buttons (4 on desktop, 2 on mobile) plus `⋯` overflow; `icon` is inline SVG markup. |

The composer dock, settings dialog and menu bar are host-owned; the host
controls layout, density, theme and focus styles.

## Packaging and local build

Prebuilt extension packages declare their static assets in `Cargo.toml`:

```toml
[package.metadata.rpi.prebuilt]
assets = ["web-assets/<name>"]
```

The release pipeline packages those files as sidecars in the platform archive.
`packages/web-voice` is the reference implementation:
[`web/src/main.ts`](../packages/web-voice/web/src/main.ts) exports
`register(host)` and registers `dictate` / `polish` composer slots plus a
`voice` settings section; its `manifest.json` lives in
`packages/web-voice/web-assets/web_voice/manifest.json`.

After modifying `packages/web-voice/web/src/main.ts`, rebuild its bundle using
the commands in `packages/web-voice/README.md`.

## Current limitations

- **Backend APIs are not yet generic.** Static UI discovery is generic, but
  HTTP endpoints with server-side capabilities are currently mounted by the
  host (for example `voice_input.rs` for `web-voice` when its manifest is
  present). A new plugin that needs its own backend API still requires host
  work; see [issue #639](https://github.com/pi-rust/rpi-extension/issues/639).
- **No version negotiation beyond `apiVersion: 1`.** Hosts with older or newer
  API versions should be handled defensively by the extension.
- **No config schema service.** Each backend service currently owns its
  config storage and routes.
