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
//! Extension-owned backend APIs are registered through
//! [`WebExtensionRegistry::register_backend`]. A backend's routes
//! (`<apiPrefix>/api/{*path}`) exist only while its extension manifest is
//! present, and the host applies the same Host/Origin, authentication and
//! mutation-fence checks as the rest of `/api`. No extension-specific backend
//! code is compiled into this crate.

pub mod backend;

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
    /// `extensions/` (for example `extensions/web-assets/web_voice/`).
    pub fn assets_dir(&self) -> PathBuf {
        let normalized = self.name.replace('-', "_");
        web_assets_root().join(&normalized)
    }
}

/// Resolve one installation root for the registry and Web plugin discovery.
/// Native installations use RPI_CODING_AGENT_DIR. Preserve the legacy Web
/// override only when the native override is absent. Never scan a relative
/// directory supplied by the process environment.
pub fn web_extensions_root() -> Option<PathBuf> {
    let agent = if std::env::var_os("RPI_CODING_AGENT_DIR").is_none() {
        std::env::var_os("RPI_AGENT_DIR").map(PathBuf::from)
    } else {
        None
    };
    agent
        .or_else(rpi_extcore::service::native_agent_dir)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join("extensions"))
}

/// Root of the disk-installed Web extension assets.
fn web_assets_root() -> PathBuf {
    web_extensions_root()
        .unwrap_or_else(|| PathBuf::from(".rpi/agent/extensions"))
        .join("web-assets")
}

/// Normalized extension entry stored in a [`WebExtensionRegistry`].
#[derive(Clone)]
pub struct RegisteredWebExtension {
    pub manifest: WebExtensionManifest,
    pub assets_dir: PathBuf,
    pub api_prefix: String,
    backend: Option<Arc<dyn backend::WebExtensionBackend>>,
}

#[derive(Clone, Default)]
pub struct WebExtensionRegistry {
    extensions: Arc<std::sync::RwLock<HashMap<String, RegisteredWebExtension>>>,
    backends: Arc<std::sync::RwLock<HashMap<String, Arc<dyn backend::WebExtensionBackend>>>>,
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
        let backend = self.backend_for(name);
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
                backend,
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
        // Resolve the backend before taking the extensions lock so
        // `register_backend` and manifest registration never invert lock order.
        let backend = self.backend_for(&manifest.name);
        let mut map = self.extensions.write().unwrap_or_else(|e| e.into_inner());
        map.insert(
            manifest.name.clone(),
            RegisteredWebExtension {
                manifest,
                assets_dir,
                api_prefix,
                backend,
            },
        );
    }

    /// Register an extension-owned backend API.
    ///
    /// The backend must be registered before [`Self::register_manifest`] or
    /// [`Self::register_static`] for its routes to coexist with the manifest;
    /// registering it later is picked up on the next discovery pass or
    /// manifest registration. The route only exists while the extension is
    /// installed.
    pub fn register_backend(&self, backend: Arc<dyn backend::WebExtensionBackend>) {
        let name = backend.extension_name().to_owned();
        let mut backends = self.backends.write().unwrap_or_else(|e| e.into_inner());
        backends.insert(name.clone(), backend.clone());
        drop(backends);
        let mut map = self.extensions.write().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = map.get_mut(&name) {
            entry.backend = Some(backend);
        }
    }

    /// Whether a backend is registered for the named extension.
    pub fn has_backend(&self, name: &str) -> bool {
        self.backends
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .contains_key(name)
    }

    fn backend_for(&self, name: &str) -> Option<Arc<dyn backend::WebExtensionBackend>> {
        self.backends
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(name)
            .cloned()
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

    fn mounted_backends(&self) -> Vec<MountedBackend> {
        let map = self.extensions.read().unwrap_or_else(|e| e.into_inner());
        let mut entries: Vec<_> = map
            .values()
            .filter_map(|entry| {
                entry.backend.clone().map(|backend| MountedBackend {
                    name: entry.manifest.name.clone(),
                    version: entry.manifest.version.clone(),
                    api_prefix: entry.api_prefix.clone(),
                    backend,
                })
            })
            .collect();
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        entries
    }

    fn get(&self, name: &str) -> Option<RegisteredWebExtension> {
        self.extensions
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(name)
            .cloned()
    }
}

struct MountedBackend {
    name: String,
    version: String,
    api_prefix: String,
    backend: Arc<dyn backend::WebExtensionBackend>,
}

pub(crate) fn routes(registry: WebExtensionRegistry) -> Router<AppState> {
    let mounted = registry.mounted_backends();
    let mut router = Router::new()
        .route("/api/v1/extensions", get(list_extensions))
        .route("/api/v1/extensions/{name}/health", get(health))
        .route("/extensions/{name}/{*file}", get(static_asset))
        .route("/extensions/{name}/index.html", get(static_index))
        .route("/extensions/{name}", get(static_index))
        .with_state(registry);
    let mut mounted_patterns = std::collections::HashSet::new();
    for entry in mounted {
        let Some((base, pattern)) = backend::route_for(&entry.api_prefix) else {
            eprintln!(
                "[rpi-httpcore] warning: extension {} has an invalid apiPrefix {:?}",
                entry.name, entry.api_prefix
            );
            continue;
        };
        if !mounted_patterns.insert(pattern.clone()) {
            eprintln!(
                "[rpi-httpcore] warning: extension {} reuses apiPrefix {:?}; skipping duplicate mount",
                entry.name, entry.api_prefix
            );
            continue;
        }
        router = backend::mount(
            router,
            &base,
            &pattern,
            entry.name,
            entry.version,
            entry.backend,
        );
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
            r#"{"name":"web-voice","version":"0.1.0","assetsPrefix":"/extensions/web-voice","apiPrefix":"/api/v1/extensions/web-voice"}"#,
        )
        .unwrap();
        assert_eq!(manifest.name, "web-voice");
        assert_eq!(
            manifest.api_prefix.as_deref(),
            Some("/api/v1/extensions/web-voice")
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

    #[test]
    fn backend_prefixes_stay_valid_http_route_patterns() {
        for (prefix, expected) in [
            (
                "/api/v1/extensions/web-voice",
                Some((
                    "/api/v1/extensions/web-voice/api",
                    "/api/v1/extensions/web-voice/api/{*path}",
                )),
            ),
            (
                "/api/v1/extensions/web-voice/",
                Some((
                    "/api/v1/extensions/web-voice/api",
                    "/api/v1/extensions/web-voice/api/{*path}",
                )),
            ),
        ] {
            let (base, pattern) = backend::route_for(prefix).unwrap();
            assert_eq!((base.as_str(), pattern.as_str()), expected.unwrap());
        }
        for prefix in [
            "",
            "/extensions/web-voice",
            "api/v1/extensions/web-voice",
            "/api/../extensions",
            "/api//extension",
            "/api/v1/{name}",
            "/api/v1/*",
            "//api/v1/extensions",
            "/api/v1/extensions\u{1b}",
            "/api/v1/extensions?x=1",
            "/api/v1/extensions#x",
        ] {
            assert!(backend::route_for(prefix).is_none(), "{prefix:?}");
        }
        // Percent-encoding is allowed inside a literal prefix: the shared guard
        // decodes request paths, and real manifests may use it.
        assert_eq!(
            backend::route_for("/api/v1/extensions/foo%20bar"),
            Some((
                "/api/v1/extensions/foo%20bar/api".to_owned(),
                "/api/v1/extensions/foo%20bar/api/{*path}".to_owned(),
            ))
        );
    }

    #[tokio::test]
    async fn backend_routes_mount_only_when_the_manifest_is_installed() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct Probe(Arc<AtomicUsize>);
        impl backend::WebExtensionBackend for Probe {
            fn extension_name(&self) -> &str {
                "probe"
            }
            fn handle<'a>(
                &'a self,
                request: backend::ExtensionApiRequest,
            ) -> backend::ExtensionApiFuture<'a> {
                self.0.fetch_add(1, Ordering::SeqCst);
                Box::pin(async move {
                    backend::ExtensionApiResponse::json(
                        200,
                        &json!({
                            "ok": true,
                            "path": request.path,
                            "query": request.query,
                        }),
                    )
                })
            }
        }

        let calls = Arc::new(AtomicUsize::new(0));
        let registry = WebExtensionRegistry::default();
        registry.register_backend(Arc::new(Probe(calls.clone())));
        assert!(registry.has_backend("probe"));
        assert!(!registry.contains("probe"));

        // Before the manifest is installed the backend route does not exist.
        let (missing, _) = call_backend_router(
            routes(registry.clone()),
            "/api/v1/extensions/probe/api/hello",
        )
        .await;
        assert_eq!(missing, StatusCode::NOT_FOUND);
        assert_eq!(calls.load(Ordering::SeqCst), 0);

        registry.register_manifest(
            WebExtensionManifest {
                name: "probe".into(),
                version: "1.0.0".into(),
                title: "Probe".into(),
                ui: "/extensions/probe/ui.js".into(),
                assets_prefix: Some("/extensions/probe".into()),
                api_prefix: Some("/api/v1/extensions/probe".into()),
                capabilities: vec!["probe".into()],
            },
            PathBuf::from("/tmp"),
        );
        let (status, body) = call_backend_router(
            routes(registry),
            "/api/v1/extensions/probe/api/hello?name=x",
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["ok"], true);
        assert_eq!(body["path"], "/hello");
        assert_eq!(body["query"], "name=x");
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    async fn call_backend_router(router: Router<AppState>, uri: &str) -> (StatusCode, Value) {
        use axum::body::Body;
        use axum::http::Request;
        use tower::ServiceExt;
        let state = test_state();
        let security = state.security.clone();
        let app = router
            .layer(axum::middleware::from_fn_with_state(
                security,
                crate::security::guard,
            ))
            .with_state(state);
        let response = app
            .oneshot(
                Request::get(uri)
                    .header("host", "localhost:3030")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    #[tokio::test]
    async fn backend_dispatch_enforces_auth_marker_and_body_limits() {
        struct Echo {
            limit: usize,
        }
        impl backend::WebExtensionBackend for Echo {
            fn extension_name(&self) -> &str {
                "echo"
            }
            fn body_limit(&self, _path: &str) -> usize {
                self.limit
            }
            fn handle<'a>(
                &'a self,
                request: backend::ExtensionApiRequest,
            ) -> backend::ExtensionApiFuture<'a> {
                Box::pin(async move {
                    let mut response = backend::ExtensionApiResponse::json(
                        200,
                        &json!({
                            "method": format!("{:?}", request.method),
                            "contentType": request.content_type,
                            "len": request.body.len(),
                        }),
                    );
                    response.headers.push(("x-extension".into(), "ok".into()));
                    response
                        .headers
                        .push(("bad header".into(), "ignored".into()));
                    response
                })
            }
        }

        let registry = WebExtensionRegistry::default();
        registry.register_backend(Arc::new(Echo { limit: 16 }));
        registry.register_manifest(
            WebExtensionManifest {
                name: "echo".into(),
                version: "1".into(),
                title: String::new(),
                ui: String::new(),
                assets_prefix: None,
                api_prefix: Some("/api/v1/extensions/echo".into()),
                capabilities: Vec::new(),
            },
            PathBuf::from("/tmp"),
        );
        let state = test_state();
        let security = state.security.clone();
        let app = routes(registry)
            .layer(axum::middleware::from_fn_with_state(
                security,
                crate::security::guard,
            ))
            .with_state(state);
        use axum::body::Body;
        use axum::http::Request;
        use tower::ServiceExt;

        // Mutation marker is enforced by the shared guard before the backend.
        let response = app
            .clone()
            .oneshot(
                Request::post("/api/v1/extensions/echo/api/hello")
                    .header("host", "localhost:3030")
                    .header("content-type", "application/json")
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);

        let response = app
            .clone()
            .oneshot(
                Request::post("/api/v1/extensions/echo/api/hello")
                    .header("host", "localhost:3030")
                    .header("x-rpi-web", "1")
                    .header("content-type", "application/json")
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()["x-extension"], "ok");
        let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["contentType"], "application/json");
        assert_eq!(body["len"], 2);

        // Oversized bodies are rejected by the host before handler dispatch.
        let response = app
            .oneshot(
                Request::post("/api/v1/extensions/echo/api/hello")
                    .header("host", "localhost:3030")
                    .header("x-rpi-web", "1")
                    .body(Body::from(vec![b'a'; 17]))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
    }

    #[tokio::test]
    async fn duplicate_api_prefixes_do_not_panic_route_registration() {
        struct Noop;
        impl backend::WebExtensionBackend for Noop {
            fn extension_name(&self) -> &str {
                "noop"
            }
            fn handle<'a>(
                &'a self,
                _request: backend::ExtensionApiRequest,
            ) -> backend::ExtensionApiFuture<'a> {
                Box::pin(async move { backend::ExtensionApiResponse::empty(200) })
            }
        }
        let registry = WebExtensionRegistry::default();
        registry.register_backend(Arc::new(Noop));
        for name in ["noop-one", "noop-two"] {
            registry.register_manifest(
                WebExtensionManifest {
                    name: name.into(),
                    version: String::new(),
                    title: String::new(),
                    ui: String::new(),
                    assets_prefix: None,
                    api_prefix: Some("/api/v1/extensions/noop".into()),
                    capabilities: Vec::new(),
                },
                PathBuf::from("/tmp"),
            );
        }
        // Must build the router without an Axum duplicate-route panic.
        let _ = routes(registry);
    }

    fn test_state() -> AppState {
        use rpi_extcore::service::{BackendConfig, Service};
        use std::sync::Arc as StdArc;
        let config = crate::config::AppConfig::default();
        let backend = Service::new(BackendConfig {
            project: config.project.clone(),
            registry: std::env::temp_dir()
                .join(format!("rpi-ext-test-{}.json", uuid::Uuid::new_v4())),
            ..BackendConfig::default()
        })
        .unwrap();
        let (_shutdown, receiver) = tokio::sync::watch::channel(false);
        let mut state = super::super::app_state(backend, &config, receiver);
        state.security = StdArc::new(crate::security::Security::new(
            ["localhost:3030".to_owned()],
            None,
        ));
        state
    }
}
