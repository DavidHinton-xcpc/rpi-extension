use axum::{
    extract::State,
    http::{header, StatusCode},
    response::{Html, IntoResponse},
    routing::get,
    Router,
};
use std::{path::PathBuf, sync::Arc};
use tower_http::services::ServeDir;

#[derive(Clone, Debug)]
pub struct AppConfig {
    pub project: PathBuf,
    /// Additional roots explicitly made available to the browser.
    pub projects: Vec<PathBuf>,
    pub projects_root: Option<PathBuf>,
    /// Extra read-only roots a preview may read besides each project root and
    /// its linked worktrees. `None` selects the default sibling root.
    pub read_roots: Option<Vec<PathBuf>>,
    /// Web assets are independent of the agent's working directory.
    pub assets: Option<PathBuf>,
    pub rpi_bin: PathBuf,
    pub bind: String,
    pub port: u16,
    /// Optional Host allowlist; RPI_WEB_ALLOWED_HOSTS takes precedence.
    pub allowed_hosts: Option<Vec<String>>,
    /// Optional `--session-dir` forwarded to the native host.
    pub session_dir: Option<PathBuf>,
    /// A local Host v1 Unix socket for all Web sessions.
    pub local_host_socket: Option<PathBuf>,
    /// Where the bridge remembers session ids across restarts.
    pub registry: PathBuf,
    /// Idle timeout for live native hosts, in seconds. Zero/None disables it.
    pub session_timeout_seconds: Option<u64>,
    /// Ask a bounded native child for smart session names.
    ///
    /// Off by default: each name is one extra model call, so enabling it is an
    /// explicit choice through `autoName: true` or `--auto-name`.
    pub auto_name: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            project: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
            projects: Vec::new(),
            projects_root: None,
            read_roots: None,
            assets: None,
            rpi_bin: PathBuf::from("rpi"),
            bind: "127.0.0.1".into(),
            port: 3030,
            allowed_hosts: None,
            session_dir: None,
            local_host_socket: None,
            registry: rpi_httpcore::config::default_registry_path(),
            session_timeout_seconds: Some(30 * 60),
            auto_name: false,
        }
    }
}

#[derive(Clone)]
struct FrontendState {
    config: Option<Arc<AppConfig>>,
}
pub async fn run(config: AppConfig) -> Result<(), Box<dyn std::error::Error>> {
    run_with_host_area(config, None).await
}

/// Run Web with a native area selection. An empty selection uses the default area.
pub async fn run_with_host_area(
    config: AppConfig,
    area: Option<String>,
) -> Result<(), Box<dyn std::error::Error>> {
    run_until(config, area, async {
        let _ = tokio::signal::ctrl_c().await;
    })
    .await
}

pub(crate) async fn run_until(
    config: AppConfig,
    host_area: Option<String>,
    stop: impl std::future::Future<Output = ()> + Send + 'static,
) -> Result<(), Box<dyn std::error::Error>> {
    if config.local_host_socket.is_some() && host_area.is_some() {
        return Err("localHostSocket and hostArea cannot be enabled together".into());
    }
    // Route service-manager shutdown through the same drain as Ctrl+C and the
    // extension lifecycle callback, while native session owners are still alive.
    #[cfg(unix)]
    let stop = async move {
        use tokio::signal::unix::{signal, SignalKind};
        if let Ok(mut terminate) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = stop => {},
                _ = terminate.recv() => {},
            }
        } else {
            stop.await;
        }
    };
    let socket = config.local_host_socket.clone();
    let frontend = frontend(Some(config.clone()));
    let web_extensions = crate::web_extensions::discover_web_extensions(&config);
    let http = rpi_httpcore::AppConfig {
        service_name: "rpi-web",
        service_version: Some(env!("CARGO_PKG_VERSION")),
        project: config.project.clone(),
        projects: config.projects.clone(),
        projects_root: config.projects_root.clone(),
        read_roots: config.read_roots.clone(),
        rpi_bin: config.rpi_bin.clone(),
        bind: config.bind.clone(),
        port: config.port,
        allowed_hosts: config.allowed_hosts.clone(),
        session_dir: config.session_dir.clone(),
        registry: config.registry.clone(),
        session_timeout_seconds: config.session_timeout_seconds,
        admission_limit: 256,
        auto_name: config.auto_name,
    };
    let on_listen = move |info: rpi_httpcore::Listening| {
        println!(
            "{}",
            crate::startup::page(info.address, &config, &info.hosts, info.password_enabled)
        )
    };
    rpi_httpcore::serve_until_with_client_tools(
        http,
        frontend,
        on_listen,
        stop,
        host_area.as_deref(),
        socket,
        crate::web_docs::CLIENT_TOOLS,
        web_extensions,
    )
    .await
    .map_err(|error| error as Box<dyn std::error::Error>)
}
pub(crate) fn frontend(config: Option<AppConfig>) -> Router {
    let router = match &config {
        Some(config) => match asset_root(config) {
            // The bundle ships inside the extension (or beside a standalone
            // binary): disk directories must not shadow the inventory the
            // artifact was shipped with.
            Some(root) => {
                let files = ServeDir::new(root.join("assets"));
                let files = if config.assets.is_none() {
                    files.fallback(get(crate::assets::asset))
                } else {
                    files.fallback(get(|| async { StatusCode::NOT_FOUND }))
                };
                Router::new().nest_service("/assets", files)
            }
            None => {
                Router::new().nest("/assets", Router::new().fallback(get(crate::assets::asset)))
            }
        },
        None => Router::new().nest("/assets", Router::new().fallback(get(crate::assets::asset))),
    };
    router
        .route("/", get(index))
        .route("/favicon.svg", get(favicon))
        // `public/` files land in the bundle root, and the installed-app
        // metadata is linked from `index.html` at `/`, so it needs its own
        // route instead of the `/assets` mount.
        .route("/manifest.webmanifest", get(manifest))
        .route("/manifest-icon-192.png", get(manifest_icon_192))
        .route("/manifest-icon-512.png", get(manifest_icon_512))
        .route("/manifest-icon-maskable.png", get(manifest_icon_maskable))
        .with_state(FrontendState {
            config: config.map(Arc::new),
        })
}

/// External assets root, or `None` when the shipped artifact serves its
/// embedded bundle.
///
/// A compiled artifact that embeds the frontend is authoritative: the
/// compile-time `CARGO_MANIFEST_DIR` and the project working directory can
/// hold a *stale* bundle from an earlier build, and serving it would keep an
/// outdated UI after installing a newer extension. Disk candidates remain
/// for source checkouts that never built the frontend, and for a binary
/// shipped beside its own `assets/` directory.
fn asset_root(config: &AppConfig) -> Option<PathBuf> {
    if let Some(path) = &config.assets {
        return Some(path.clone());
    }
    if crate::assets::has_frontend() {
        return None;
    }
    let executable = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.join("assets")));
    let candidates = [
        executable,
        Some(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets")),
        Some(config.project.join("packages/rpi-web/assets")),
        Some(config.project.join("assets")),
    ];
    candidates
        .into_iter()
        .flatten()
        .find(|p| p.join("index.html").is_file())
        .or_else(|| Some(config.project.join("packages/rpi-web/assets")))
}
async fn index(State(state): State<FrontendState>) -> axum::response::Response {
    // Read the bundle manifest on each request so a frontend rebuild does not
    // require recompiling the Rust server. The embedded copy is the fallback
    // for a binary shipped without its `assets/` directory.
    let html = match &state.config {
        Some(config) => match asset_root(config) {
            Some(root) => tokio::fs::read_to_string(root.join("index.html"))
                .await
                .ok(),
            // Embedded bundle is authoritative; never read a stale disk copy.
            None => None,
        },
        None => None,
    }
    .unwrap_or_else(|| crate::assets::index_html().to_owned());
    // The manifest names content-hashed bundles. A cached HTML from a previous
    // install points at old hash filenames, so a rebuilt/replaced extension
    // must never be served from cache.
    (
        [(header::CACHE_CONTROL, "no-store, must-revalidate")],
        Html(html),
    )
        .into_response()
}

/// A root-level bundle file (`public/`): served from the external assets
/// directory when there is one, otherwise from the embedded inventory.
async fn bundle_file(
    state: &FrontendState,
    name: &str,
    mime: &'static str,
) -> axum::response::Response {
    if let Some(config) = &state.config {
        if let Some(root) = asset_root(config) {
            match tokio::fs::read(root.join(name)).await {
                Ok(bytes) => return ([(header::CONTENT_TYPE, mime)], bytes).into_response(),
                Err(_) if config.assets.is_some() => return StatusCode::NOT_FOUND.into_response(),
                Err(_) => {}
            }
        }
    }
    crate::assets::named(name, mime)
}

async fn manifest(State(state): State<FrontendState>) -> axum::response::Response {
    bundle_file(&state, "manifest.webmanifest", "application/manifest+json").await
}

// Explicit routes, not a path parameter: the icon set is fixed by the manifest,
// so no requested name is ever turned into a bundle lookup.
async fn manifest_icon_192(State(state): State<FrontendState>) -> axum::response::Response {
    bundle_file(&state, "manifest-icon-192.png", "image/png").await
}

async fn manifest_icon_512(State(state): State<FrontendState>) -> axum::response::Response {
    bundle_file(&state, "manifest-icon-512.png", "image/png").await
}

async fn manifest_icon_maskable(State(state): State<FrontendState>) -> axum::response::Response {
    bundle_file(&state, "manifest-icon-maskable.png", "image/png").await
}

async fn favicon(State(state): State<FrontendState>) -> axum::response::Response {
    if let Some(config) = &state.config {
        if let Some(root) = asset_root(config) {
            match tokio::fs::read(root.join("favicon.svg")).await {
                Ok(bytes) => {
                    return ([(header::CONTENT_TYPE, "image/svg+xml")], bytes).into_response()
                }
                Err(_) if config.assets.is_some() => return StatusCode::NOT_FOUND.into_response(),
                Err(_) => {}
            }
        }
    }
    crate::assets::favicon().await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_frontend_is_not_shadowed_by_stale_disk_directories() {
        if !crate::assets::has_frontend() {
            // A checkout that never built the bundle keeps the disk candidates.
            return;
        }
        let config = AppConfig::default();
        // The test binary never ships beside its own assets/ directory, so the
        // embedded inventory must be authoritative; a stale compile-time or
        // project bundle must not win over it.
        assert_eq!(asset_root(&config), None);
    }

    #[test]
    fn explicit_assets_override_the_embedded_bundle() {
        let dir = std::env::temp_dir().join(format!("rpi-web-assets-{}", std::process::id()));
        let config = AppConfig {
            assets: Some(dir.clone()),
            ..AppConfig::default()
        };
        assert_eq!(asset_root(&config), Some(dir));
    }
}
