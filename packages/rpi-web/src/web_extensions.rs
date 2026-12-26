//! Discover Web-capable plugins installed alongside rpi-web.
//!
//! The host ABI cannot register Web routes from a plugin loaded into an
//! unrelated `rpi --mode rpc` process, so the `--webserver` host looks for
//! sibling plugin assets installed under `~/.rpi/agent/extensions/web-assets/`.
//! Installing a Web plugin is what creates that directory; with none installed
//! this returns an empty registry and rpi-web behaves exactly as before.

use rpi_httpcore::WebExtensionRegistry;
use serde::Deserialize;
use std::path::PathBuf;

use crate::server::AppConfig;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PluginManifest {
    name: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    ui: String,
    #[serde(default)]
    assets_prefix: Option<String>,
    #[serde(default)]
    api_prefix: Option<String>,
    #[serde(default)]
    capabilities: Vec<String>,
}

fn agent_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("RPI_AGENT_DIR") {
        return Some(PathBuf::from(dir));
    }
    let home = if cfg!(windows) {
        std::env::var_os("USERPROFILE")
    } else {
        std::env::var_os("HOME")
    }?;
    Some(PathBuf::from(home).join(".rpi").join("agent"))
}

pub(crate) fn discover_web_extensions(_config: &AppConfig) -> WebExtensionRegistry {
    let registry = WebExtensionRegistry::default();
    let Some(agent_dir) = agent_dir() else {
        return registry;
    };
    let extensions_root = agent_dir.join("extensions");
    // `web-assets/<name>/manifest.json` is the documented layout. Also accept
    // a manifest installed directly under `extensions/` via the sidecar ledger.
    let mut candidates: Vec<(PathBuf, PathBuf)> = Vec::new();
    let web_assets = extensions_root.join("web-assets");
    if let Ok(entries) = std::fs::read_dir(&web_assets) {
        for entry in entries.flatten() {
            let dir = entry.path();
            if dir.is_dir() {
                candidates.push((dir.clone(), dir));
            }
        }
    }
    if let Ok(entries) = std::fs::read_dir(&extensions_root) {
        for entry in entries.flatten() {
            let dir = entry.path();
            if dir.is_dir() && !candidates.iter().any(|(candidate, _)| candidate == &dir) {
                candidates.push((dir.clone(), dir));
            }
        }
    }
    for (dir, assets_dir) in candidates {
        let Ok(text) = std::fs::read_to_string(dir.join("manifest.json")) else {
            continue;
        };
        let Ok(manifest) = serde_json::from_str::<PluginManifest>(&text) else {
            continue;
        };
        if manifest.name.is_empty()
            || manifest.name.len() > 64
            || !manifest
                .name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            continue;
        }
        // The Web plugin owns its static UI. The `rpi-voice-input` API is
        // built into rpi-httpcore and mounted only while this manifest exists.
        let api_prefix = manifest
            .api_prefix
            .unwrap_or_else(|| format!("/api/v1/extensions/{}", manifest.name));
        let name = manifest.name.clone();
        let ui = if manifest.ui.is_empty() {
            format!("/extensions/{name}/voice-input.js")
        } else {
            manifest.ui.clone()
        };
        let assets_prefix = manifest
            .assets_prefix
            .or_else(|| Some(format!("/extensions/{name}")));
        registry.register_manifest(
            rpi_httpcore::WebExtensionManifest {
                name: manifest.name,
                version: manifest.version,
                title: manifest.title,
                ui,
                assets_prefix,
                api_prefix: Some(api_prefix),
                capabilities: manifest.capabilities,
            },
            {
                let ui_dir = assets_dir.join("ui");
                if ui_dir.is_dir() {
                    ui_dir
                } else {
                    assets_dir
                }
            },
        );
    }
    registry
}
