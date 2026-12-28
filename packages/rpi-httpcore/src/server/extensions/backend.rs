//! Extension-owned HTTP backend API contract and mount helpers.
//!
//! A Web-capable extension can own its backend API without adding routes to
//! `rpi-httpcore`. The host discovers the extension's `manifest.json`, mounts
//! `<apiPrefix>/api/{*path}` only while it is installed, and forwards requests
//! after the shared Host/Origin, session-authentication and mutation-fence
//! checks. Request parsing, payload limits, config storage and outbound
//! provider calls stay in the extension's backend crate.

use crate::{
    security::{self, RequestAuthorization},
    server::AppState,
};
use axum::{
    body::{to_bytes, Body},
    extract::{Extension, Request, State},
    http::{header, HeaderName, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::any,
    Json, Router,
};
use serde_json::{json, Value};
use std::{future::Future, pin::Pin, sync::Arc};

/// Absolute cap for one request body accepted by an extension backend.
pub const MAX_EXTENSION_API_BODY_BYTES: usize = 512 * 1024 * 1024;
/// Default per-request body cap when a backend does not choose a larger one.
pub const DEFAULT_EXTENSION_API_BODY_BYTES: usize = 2 * 1024 * 1024;

/// HTTP method carried to an extension backend.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExtensionApiMethod {
    Get,
    Head,
    Post,
    Put,
    Patch,
    Delete,
    Options,
    Other,
}

impl ExtensionApiMethod {
    pub fn from_http(method: &axum::http::Method) -> Self {
        match method.as_str() {
            "GET" => Self::Get,
            "HEAD" => Self::Head,
            "POST" => Self::Post,
            "PUT" => Self::Put,
            "PATCH" => Self::Patch,
            "DELETE" => Self::Delete,
            "OPTIONS" => Self::Options,
            _ => Self::Other,
        }
    }

    /// Mutating requests are authorized under the shared commit fence before
    /// the extension handler runs, including handlers that only read config.
    pub fn is_mutating(self) -> bool {
        matches!(self, Self::Post | Self::Put | Self::Patch | Self::Delete)
    }
}

/// Request passed from the HTTP host to an extension backend.
///
/// `path` is relative to the extension API base (`<apiPrefix>/api`) and always
/// starts with `/` (for example `/stt`). The host has already verified the
/// request marker and, for mutating methods, acquired the authorization commit
/// fence.
#[derive(Clone, Debug)]
pub struct ExtensionApiRequest {
    pub extension: String,
    pub extension_version: String,
    pub method: ExtensionApiMethod,
    pub path: String,
    pub query: Option<String>,
    pub content_type: Option<String>,
    pub body: Vec<u8>,
}

/// Response returned by an extension backend.
#[derive(Clone, Debug)]
pub struct ExtensionApiResponse {
    pub status: u16,
    pub content_type: Option<String>,
    /// Extra response headers. Invalid header names or values are ignored by
    /// the host instead of failing the whole response.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl ExtensionApiResponse {
    pub fn json(status: u16, value: &Value) -> Self {
        let body = serde_json::to_vec(value).unwrap_or_else(|_| {
            br#"{"ok":false,"status":500,"error":"response serialization failed"}"#.to_vec()
        });
        Self {
            status,
            content_type: Some("application/json".to_owned()),
            headers: Vec::new(),
            body,
        }
    }

    pub fn text(status: u16, text: impl Into<String>) -> Self {
        Self {
            status,
            content_type: Some("text/plain; charset=utf-8".to_owned()),
            headers: Vec::new(),
            body: text.into().into_bytes(),
        }
    }

    pub fn empty(status: u16) -> Self {
        Self {
            status,
            content_type: None,
            headers: Vec::new(),
            body: Vec::new(),
        }
    }
}

pub type ExtensionApiFuture<'a> = Pin<Box<dyn Future<Output = ExtensionApiResponse> + Send + 'a>>;

/// Backend API implemented by a Web-capable extension crate.
///
/// The backend is registered by extension name. Its routes only exist while a
/// matching `manifest.json` is installed under the Web extensions root.
pub trait WebExtensionBackend: Send + Sync {
    /// Stable extension name matching `manifest.json` (`web-voice`).
    fn extension_name(&self) -> &str;

    /// Maximum request body accepted for `path` (relative, leading `/`).
    /// The host caps values at [`MAX_EXTENSION_API_BODY_BYTES`].
    fn body_limit(&self, _path: &str) -> usize {
        DEFAULT_EXTENSION_API_BODY_BYTES
    }

    /// Handle one already-authenticated request.
    fn handle<'a>(&'a self, request: ExtensionApiRequest) -> ExtensionApiFuture<'a>;
}

/// Validate the manifest's `apiPrefix` and derive `(base, route_pattern)`.
///
/// The prefix must stay under `/api/` so the shared HTTP guard protects every
/// extension route. It cannot contain wildcard or control characters because
/// it becomes an Axum route pattern.
pub(super) fn route_for(api_prefix: &str) -> Option<(String, String)> {
    let prefix = api_prefix.trim().trim_end_matches('/');
    if !prefix.starts_with("/api/") || prefix.starts_with("//") {
        return None;
    }
    if prefix.chars().any(|c| {
        c.is_control() || c.is_whitespace() || matches!(c, '{' | '}' | '*' | '\\' | '%' | '?' | '#')
    }) {
        return None;
    }
    if prefix
        .trim_start_matches('/')
        .split('/')
        .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return None;
    }
    let base = format!("{prefix}/api");
    let pattern = format!("{base}/{{*path}}");
    Some((base, pattern))
}

pub(super) fn mount(
    router: Router<AppState>,
    base: &str,
    pattern: &str,
    name: String,
    version: String,
    backend: Arc<dyn WebExtensionBackend>,
) -> Router<AppState> {
    let route_backend = backend;
    let route_name = name;
    let route_version = version;
    let route_base = base.to_owned();
    router.route(
        pattern,
        any(
            move |state: State<AppState>,
                  Extension(authorization): Extension<RequestAuthorization>,
                  request: Request| {
                let backend = route_backend.clone();
                let name = route_name.clone();
                let version = route_version.clone();
                let base = route_base.clone();
                async move {
                    dispatch(
                        &state.0,
                        authorization,
                        backend,
                        name,
                        version,
                        base,
                        request,
                    )
                    .await
                }
            },
        ),
    )
}

async fn dispatch(
    state: &AppState,
    authorization: RequestAuthorization,
    backend: Arc<dyn WebExtensionBackend>,
    name: String,
    version: String,
    api_base: String,
    request: Request,
) -> Response {
    let (parts, body) = request.into_parts();
    let method = ExtensionApiMethod::from_http(&parts.method);
    let relative = parts
        .uri
        .path()
        .strip_prefix(&api_base)
        .unwrap_or(parts.uri.path());
    let path = if relative.is_empty() {
        "/".to_owned()
    } else if relative.starts_with('/') {
        relative.to_owned()
    } else {
        format!("/{relative}")
    };
    // Keep the fence alive through the extension handler and response commit.
    let _fence = if method.is_mutating() {
        match security::commit_fence(&state.security, &authorization).await {
            Some(fence) => Some(fence),
            None => return security::unauthorized_response(),
        }
    } else {
        None
    };
    let limit = backend.body_limit(&path).min(MAX_EXTENSION_API_BODY_BYTES);
    let body = match to_bytes(body, limit).await {
        Ok(bytes) => bytes.to_vec(),
        Err(_) => return host_error(StatusCode::PAYLOAD_TOO_LARGE, "request body is too large"),
    };
    let request = ExtensionApiRequest {
        extension: name,
        extension_version: version,
        method,
        path,
        query: parts.uri.query().map(str::to_owned),
        content_type: parts
            .headers
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned),
        body,
    };
    into_http(backend.handle(request).await)
}

fn host_error(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({"error": message}))).into_response()
}

fn into_http(extension: ExtensionApiResponse) -> Response {
    let status =
        StatusCode::from_u16(extension.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let mut builder = Response::builder().status(status);
    if let Some(content_type) = extension.content_type {
        builder = builder.header(header::CONTENT_TYPE, content_type);
    }
    for (name, value) in extension.headers {
        let (Ok(name), Ok(value)) = (
            HeaderName::from_bytes(name.as_bytes()),
            HeaderValue::from_str(&value),
        ) else {
            continue;
        };
        builder = builder.header(name, value);
    }
    builder
        .body(Body::from(extension.body))
        .unwrap_or_else(|_| {
            host_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "invalid extension response headers",
            )
        })
}
