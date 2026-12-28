# @rpi/web-extension-sdk

TypeScript declarations for `rpi-web` UI extensions. This package is types-only:
the host owns layout, density, theme and focus styles, and extensions only
register into host-owned slots through `export function register(host)`.

## Install

```bash
npm install --save-dev @rpi/web-extension-sdk
```

## Manifest

Place a `manifest.json` alongside the built UI bundle in the installed web
assets directory (`~/.rpi/agent/extensions/web-assets/<name>/manifest.json`,
or `extensions/web-assets/<normalized_name>/manifest.json` when installed via
sidecar ledger, where `-` becomes `_`):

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

`ui` must be a regular file under `/extensions/<name>/` (no `..`, symlinks or
external URLs). When omitted, the host defaults to `/extensions/<name>/ui.js`.
`assetsPrefix` and `apiPrefix` default to `/extensions/<name>` and
`/api/v1/extensions/<name>` respectively.

The host advertises the manifest in `GET /api/v1/capabilities` as
`webExtensions`, serves static assets at `GET /extensions/<name>/{*file}`, and
exposes `GET /api/v1/extensions` and `GET /api/v1/extensions/<name>/health`.

## Registration contract

Build a browser ES module exporting `register(host: ExtensionHostBridge)`.
The host dynamically imports the `ui` entry, calls `register(host)`, and uses
the host-owned renderer for all controls:

```ts
import type { ExtensionHostBridge } from "@rpi/web-extension-sdk";

export function register(host: ExtensionHostBridge) {
  const disposeSlot = host.registerSlot({
    id: "ping",
    slot: "composer-1",
    title: "Ping",
    mount(button) {
      button.textContent = "Ping";
      const onClick = () => host.setDraft(host.getDraft() + "ping");
      button.addEventListener("click", onClick);
      return () => button.removeEventListener("click", onClick);
    },
  });

  const disposeSettings = host.registerSettingsSection({
    id: "settings",
    title: "Demo Settings",
    render(container) {
      container.textContent = "Configured via host settings dialog";
    },
  });

  const disposeToolbar = host.registerToolbar({
    id: "status",
    title: "Demo status",
    icon: '<svg width="13" height="13" viewBox="0 0 24 24"><circle cx="12" cy="12" r="4"/></svg>',
    onPress: () => host.note("Demo extension active"),
  });

  return () => {
    disposeSlot();
    disposeSettings();
    disposeToolbar();
  };
}
```

### Slots

| Method | Host-owned area | Notes |
|---|---|---|
| `registerSlot` | Composer dock at the top-left of the composer | `composer-1..4` visible; overflow folds into a `⋯` menu. |
| `registerSettingsSection` | Extensions settings dialog (sidebar Extensions entry) | One section per extension id. |
| `registerToolbar` | Top menu bar extension slot (pinned + `⋯` overflow) | `icon` is inline SVG markup. |

All registration methods return a cleanup function. `apiVersion` is currently
`1`; `host.apiPrefix` lets the UI call its own API when the host provides one.

## Backend APIs

Static UI discovery is generic. Host-provided backend APIs are currently
declared by manifest and mounted by the host; `web-voice` is the built-in
reference implementation. See
[`docs/web-extension-sdk.md`](../../docs/web-extension-sdk.md) for the full
author guide and current limitations.
