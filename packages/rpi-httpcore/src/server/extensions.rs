//! Optional Web extension mount point for rpi-web.
//!
//! By default this registry is empty and no route is added: installing a
//! Web-capable plugin is what exposes `/api/v1/extensions/<name>` and
//! `/extensions/<name>/...`.
//!
//! Extension UI assets are discovered from disk under
//! `~/.rpi/agent/extensions/web-assets/<name>/`. No plugin code is loaded into
//! the Web server process, so an installed extension can never destabilize the
//! HTTP owner or the RPC session children.
//!
//! The `rpi-voice-input` API (`/api/v1/extensions/rpi-voice-input/api/...`) is
//! implemented in [`voice_input`] and only mounted when that extension's
//! manifest is present.

mod voice_input;

use super::AppState;
use axum::{
    extract::{Path, State},
    http::{header, StatusCode},
    response::IntoResponse,
    routing::get,
    Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::{Path as FsPath, PathBuf},
    sync::Arc,
};

/// Manifest shipped by a Web extension (`manifest.json` in its assets dir).
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebExtensionManifest {
    pub name: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub ui: String,
    #[serde(default)]
    pub assets_prefix: Option<String>,
    #[serde(default)]
    pub api_prefix: Option<String>,
    #[serde(default)]
    pub capabilities: Vec<String>,
}

impl WebExtensionManifest {
    /// Resolve the installed assets directory for this extension.
    ///
    /// The disk discovery path uses `web-assets/<name>/`; packages installed
    /// through rpi's sidecar ledger land their files directly under
    /// `extensions/` (for example `extensions/web-assets/rpi_voice_input/`).
    pub fn assets_dir(&self) -> PathBuf {
        let normalized = self.name.replace('-', "_");
        web_assets_root().join(&normalized)
    }
}

/// Root of the disk-installed Web extension assets.
pub fn web_assets_root() -> PathBuf {
    let base = match std::env::var_os("RPI_AGENT_DIR") {
        Some(dir) => PathBuf::from(dir),
        None => {
            let home = if cfg!(windows) {
                std::env::var_os("USERPROFILE")
            } else {
                std::env::var_os("HOME")
            };
            home.map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("."))
                .join(".rpi")
                .join("agent")
        }
    };
    base.join("extensions").join("web-assets")
}

/// Normalized extension entry stored in a [`WebExtensionRegistry`].
#[derive(Clone, Debug)]
pub struct RegisteredWebExtension {
    pub manifest: WebExtensionManifest,
    pub assets_dir: PathBuf,
    pub api_prefix: String,
}

#[derive(Clone, Default)]
pub struct WebExtensionRegistry {
    extensions: Arc<std::sync::RwLock<HashMap<String, RegisteredWebExtension>>>,
}

impl WebExtensionRegistry {
    /// Register a static-only Web UI plugin discovered on disk.
    pub fn register_static(
        &self,
        name: &str,
        assets_dir: PathBuf,
        api_prefix: String,
    ) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty()
            || name.len() > 64
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err("invalid web extension name".to_owned());
        }
        let mut map = self.extensions.write().unwrap_or_else(|e| e.into_inner());
        if map.contains_key(name) {
            return Err(format!("web extension `{name}` is already registered"));
        }
        let manifest = WebExtensionManifest {
            name: name.to_owned(),
            version: String::new(),
            title: String::new(),
            ui: format!("/extensions/{name}/index.html"),
            assets_prefix: Some(format!("/extensions/{name}")),
            api_prefix: Some(api_prefix.clone()),
            capabilities: Vec::new(),
        };
        map.insert(
            name.to_owned(),
            RegisteredWebExtension {
                manifest,
                assets_dir,
                api_prefix,
            },
        );
        Ok(())
    }

    /// Register a manifest discovered from disk.
    pub fn register_manifest(&self, manifest: WebExtensionManifest, assets_dir: PathBuf) {
        let api_prefix = manifest
            .api_prefix
            .clone()
            .unwrap_or_else(|| format!("/api/v1/extensions/{}", manifest.name));
        let mut map = self.extensions.write().unwrap_or_else(|e| e.into_inner());
        map.insert(
            manifest.name.clone(),
            RegisteredWebExtension {
                manifest,
                assets_dir,
                api_prefix,
            },
        );
    }

    pub fn unregister(&self, name: &str) {
        let mut map = self.extensions.write().unwrap_or_else(|e| e.into_inner());
        map.remove(name);
    }

    pub fn list(&self) -> Vec<Value> {
        let map = self.extensions.read().unwrap_or_else(|e| e.into_inner());
        let mut entries: Vec<_> = map.values().collect();
        entries.sort_by(|a, b| a.manifest.name.cmp(&b.manifest.name));
        entries
            .into_iter()
            .map(|entry| {
                json!({
                    "name": entry.manifest.name,
                    "version": entry.manifest.version,
                    "title": entry.manifest.title,
                    "ui": entry.manifest.ui,
                    "assetsPrefix": entry.manifest.assets_prefix,
                    "apiPrefix": entry.api_prefix,
                    "capabilities": entry.manifest.capabilities,
                })
            })
            .collect()
    }

    /// Whether the named extension is installed.
    pub fn contains(&self, name: &str) -> bool {
        self.extensions
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .contains_key(name)
    }

    fn get(&self, name: &str) -> Option<RegisteredWebExtension> {
        self.extensions
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(name)
            .cloned()
    }
}

pub(crate) fn routes(registry: WebExtensionRegistry) -> Router<AppState> {
    let voice_input = registry.contains(voice_input::EXTENSION_NAME);
    let mut router = Router::new()
        .route("/api/v1/extensions", get(list_extensions))
        .route("/api/v1/extensions/{name}/health", get(health))
        .route("/extensions/{name}/{*file}", get(static_asset))
        .route("/extensions/{name}/index.html", get(static_index))
        .route("/extensions/{name}", get(static_index))
        .with_state(registry);

    if voice_input {
        router = router.merge(voice_input::routes());
    }
    router
}

async fn list_extensions(State(registry): State<WebExtensionRegistry>) -> Json<Value> {
    Json(json!({"extensions": registry.list()}))
}

async fn health(
    State(registry): State<WebExtensionRegistry>,
    Path(name): Path<String>,
) -> axum::response::Response {
    match registry.get(&name) {
        Some(entry) => Json(json!({
            "ok": true,
            "name": entry.manifest.name,
            "version": entry.manifest.version,
            "apiPrefix": entry.api_prefix,
        }))
        .into_response(),
        None => (StatusCode::NOT_FOUND, Json(json!({"ok": false}))).into_response(),
    }
}

async fn static_index(
    State(registry): State<WebExtensionRegistry>,
    Path(name): Path<String>,
) -> axum::response::Response {
    serve_asset(&registry, &name, "index.html").await
}

async fn static_asset(
    State(registry): State<WebExtensionRegistry>,
    Path((name, file)): Path<(String, String)>,
) -> axum::response::Response {
    serve_asset(&registry, &name, &file).await
}

async fn serve_asset(
    registry: &WebExtensionRegistry,
    name: &str,
    file: &str,
) -> axum::response::Response {
    let Some(entry) = registry.get(name) else {
        return (StatusCode::NOT_FOUND, "extension not found").into_response();
    };
    let relative = FsPath::new(file);
    if relative.is_absolute()
        || relative.components().any(|c| {
            matches!(
                c,
                std::path::Component::ParentDir
                    | std::path::Component::RootDir
                    | std::path::Component::Prefix(_)
            )
        })
    {
        return StatusCode::NOT_FOUND.into_response();
    }
    let path = entry.assets_dir.join(relative);
    let Ok(bytes) = tokio::fs::read(&path).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let mime = match path.extension().and_then(|e| e.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("json") => "application/json; charset=utf-8",
        Some("woff2") => "font/woff2",
        _ => "application/octet-stream",
    };
    (
        [
            (header::CONTENT_TYPE, mime),
            (header::CACHE_CONTROL, "no-store"),
        ],
        bytes,
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_normalizes_camel_case_and_rejects_bad_names() {
        let manifest: WebExtensionManifest = serde_json::from_str(
            r#"{"name":"rpi-voice-input","version":"0.1.0","assetsPrefix":"/extensions/rpi-voice-input","apiPrefix":"/api/v1/extensions/rpi-voice-input"}"#,
        )
        .unwrap();
        assert_eq!(manifest.name, "rpi-voice-input");
        assert_eq!(
            manifest.api_prefix.as_deref(),
            Some("/api/v1/extensions/rpi-voice-input")
        );

        let registry = WebExtensionRegistry::default();
        assert!(registry
            .register_static("../evil", PathBuf::from("/tmp"), "/x".into())
            .is_err());
        assert!(registry
            .register_static("", PathBuf::from("/tmp"), "/x".into())
            .is_err());
    }

    #[test]
    fn static_registry_is_empty_by_default() {
        let registry = WebExtensionRegistry::default();
        assert!(registry.list().is_empty());
    }
}
