//! Discover Web-capable plugins installed alongside rpi-web.
//!
//! The host ABI cannot register Web routes from a plugin loaded into an
//! unrelated `rpi --mode rpc` process, so the `--webserver` host looks for
//! sibling plugin assets installed under `~/.rpi/agent/extensions/web-assets/`.
//! Installing a Web plugin is what creates that directory; with none installed
//! this returns an empty registry and rpi-web behaves exactly as before.

use rpi_httpcore::WebExtensionRegistry;
use serde::Deserialize;
use std::path::{Path, PathBuf};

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

// Only probe files under the same mount and directory used by the HTTP route.
// In particular, never treat a manifest URL as an arbitrary filesystem path.
fn check_ui(name: &str, ui: &str, assets: &Path) -> Result<(), String> {
    let prefix = format!("/extensions/{name}/");
    let path = ui.split(['?', '#']).next().unwrap_or_default();
    let Some(file) = path.strip_prefix(&prefix).filter(|file| {
        file.split('/').all(|part| {
            !matches!(part, "" | "." | "..")
                && !part.contains(['\\', ':', '%'])
                && !part.chars().any(char::is_control)
        })
    }) else {
        return Err(format!(
            "cannot validate UI mount, expected a local file under {prefix}"
        ));
    };
    // Join URL segments separately so diagnostics use native separators on Windows.
    let expected = assets.join(file.split('/').collect::<PathBuf>());
    let mut current = assets.to_owned();
    for part in file.split('/') {
        current.push(part);
        match std::fs::symlink_metadata(&current) {
            Ok(meta) if meta.is_symlink() => {
                return Err(format!(
                    "cannot validate UI through a symlink, expected {expected:?}"
                ));
            }
            Ok(meta) if current == expected && meta.is_file() => return Ok(()),
            Ok(meta) if meta.is_dir() => continue,
            _ => break,
        }
    }
    Err(format!(
        "UI file missing or inaccessible, expected {expected:?}"
    ))
}

pub(crate) fn discover_web_extensions(_config: &AppConfig) -> WebExtensionRegistry {
    discover_web_extensions_in(agent_dir())
}

fn discover_web_extensions_in(agent_dir: Option<PathBuf>) -> WebExtensionRegistry {
    let registry = WebExtensionRegistry::default();
    // Extension-owned backend APIs are composed here; each one mounts only
    // while its matching manifest is installed below.
    registry.register_backend(std::sync::Arc::new(web_voice_backend::VoiceBackend::new()));
    let Some(agent_dir) = agent_dir else {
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
        // The Web plugin owns its static UI and any registered backend API;
        // the host mounts backend routes only while this manifest exists.
        let api_prefix = manifest
            .api_prefix
            .unwrap_or_else(|| format!("/api/v1/extensions/{}", manifest.name));
        let name = manifest.name.clone();
        let ui_dir = assets_dir.join("ui");
        let assets_dir = if ui_dir.is_dir() { ui_dir } else { assets_dir };
        let ui = if manifest.ui.is_empty() {
            format!("/extensions/{name}/ui.js")
        } else {
            if let Err(problem) = check_ui(&name, &manifest.ui, &assets_dir) {
                eprintln!("[rpi-web] warning: plugin {name} {problem}");
            }
            manifest.ui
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
            assets_dir,
        );
    }
    registry
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declared_ui_requires_a_regular_file_and_ignores_url_suffixes() {
        let root = std::env::temp_dir().join(format!("rpi-ui-{}", uuid::Uuid::new_v4()));
        let expected = root.join("nested").join("entry.js");
        let ui = "/extensions/demo/nested/entry.js?v=1#mount";
        std::fs::create_dir_all(root.join("nested")).unwrap();
        let error = check_ui("demo", ui, &root).unwrap_err();
        assert!(error.contains(&format!("{expected:?}")));
        assert!(check_ui("demo", "/extensions/demo/nested", &root).is_err());
        std::fs::write(&expected, "").unwrap();
        check_ui("demo", ui, &root).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.join("nested"), root.join("alias")).unwrap();
            assert!(check_ui("demo", "/extensions/demo/alias/entry.js", &root).is_err());
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn voice_backend_registers_and_mounts_only_with_its_manifest() {
        let root = std::env::temp_dir().join(format!("rpi-web-ext-{}", uuid::Uuid::new_v4()));
        let installed = root.join("extensions").join("web-assets").join("web_voice");
        std::fs::create_dir_all(installed.join("ui")).unwrap();
        std::fs::write(installed.join("ui").join("voice-input.js"), "export {}").unwrap();
        std::fs::write(
            installed.join("manifest.json"),
            r#"{"name":"web-voice","version":"0.1.0","title":"Web Voice","ui":"/extensions/web-voice/voice-input.js","assetsPrefix":"/extensions/web-voice","apiPrefix":"/api/v1/extensions/web-voice","capabilities":["stt","polish","config"]}"#,
        )
        .unwrap();
        let registry = discover_web_extensions_in(Some(root.clone()));
        assert!(registry.has_backend("web-voice"));
        assert!(registry.contains("web-voice"));
        let listed = registry.list();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0]["name"], "web-voice");
        assert_eq!(listed[0]["apiPrefix"], "/api/v1/extensions/web-voice");
        std::fs::remove_dir_all(&root).unwrap();

        // Without an installed manifest only the backend contract is known;
        // no extension route is mounted.
        let empty = discover_web_extensions_in(Some(root));
        assert!(empty.has_backend("web-voice"));
        assert!(!empty.contains("web-voice"));
        assert!(empty.list().is_empty());
    }

    #[test]
    fn rejects_unsafe_or_unrelated_mounts_before_probing() {
        for ui in [
            "https://example.org/ui.js",
            "/extensions/other/ui.js",
            "/extensions/demo/",
            "/extensions/demo//outside",
            "/extensions/demo/sub/../outside",
            "/extensions/demo/%2e%2e/outside",
            r"/extensions/demo/..\outside",
            "/extensions/demo/C:/outside",
            "/extensions/demo/ui.js\nlog",
        ] {
            let error = check_ui("demo", ui, Path::new("assets")).unwrap_err();
            assert!(error.contains("cannot validate UI mount"), "{ui:?}");
        }
    }
}
