//! Browser-facing HTTP adapter for a Work-owned private listener.
use crate::{
    security::{self, Security},
    transport::authorized_stream,
};
use axum::{
    body::{to_bytes, Body},
    extract::{Request, State},
    http::{header, HeaderMap, HeaderValue, Method, StatusCode, Uri},
    middleware::from_fn_with_state,
    response::{IntoResponse, Response},
    routing::{any, get},
    Json, Router,
};
use futures_util::{stream, StreamExt};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::{future::Future, net::SocketAddr, sync::Arc, time::Duration};
use tokio::{net::TcpListener, sync::watch, time::timeout};

const CONTROL: &str = "x-rpi-node-control";
const LIVE_PROMPT: &str = "desktopLivePrompt";
const UPSTREAM_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_CAPABILITIES_BYTES: usize = 256 * 1024;
const MAX_PROMPT_BYTES: usize = 16 * 1024;
const MAX_PROMPT_BODY_BYTES: usize = 6 * MAX_PROMPT_BYTES + 128;
/// A timing query carries at most 400 entry IDs plus a short cursor.
const MAX_TIMINGS_BODY_BYTES: usize = 256 * 1024;

type ServerError = Box<dyn std::error::Error + Send + Sync>;

#[derive(Clone)]
pub struct DesktopUpstream {
    address: SocketAddr,
    token: HeaderValue,
    client: reqwest::Client,
    allow_prompts: bool,
}

impl DesktopUpstream {
    pub fn new(origin: &str, token: &str) -> Result<Self, ServerError> {
        let address = origin
            .strip_prefix("http://")
            .filter(|authority| !authority.contains('%'))
            .and_then(|authority| authority.parse::<SocketAddr>().ok())
            .filter(|address| address.ip().is_loopback() && address.port() != 0)
            .ok_or("RPI_WEB_DESKTOP_ORIGIN must be http:// followed by a loopback IP and port")?;
        if token.len() != 64 || !token.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err("RPI_WEB_DESKTOP_TOKEN must contain exactly 64 hex characters".into());
        }
        let mut token = HeaderValue::from_str(token)?;
        token.set_sensitive(true);
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .no_gzip()
            .no_brotli()
            .no_deflate()
            .no_zstd()
            .connect_timeout(Duration::from_secs(5))
            .build()?;
        Ok(Self {
            address,
            token,
            client,
            allow_prompts: false,
        })
    }

    pub fn with_prompts(mut self, allow_prompts: bool) -> Self {
        self.allow_prompts = allow_prompts;
        self
    }

    fn request(&self, method: Method, url: impl reqwest::IntoUrl) -> reqwest::RequestBuilder {
        self.client
            .request(method, url)
            .header(header::HOST, self.address.to_string())
            .header(CONTROL, self.token.clone())
            .header(header::ACCEPT_ENCODING, "identity")
    }
}

#[derive(Clone)]
struct Attachment {
    upstream: DesktopUpstream,
    security: Arc<Security>,
    shutdown: watch::Receiver<bool>,
}

/// Own the browser listener and its connections. Work owns the upstream runtime.
pub async fn serve_until(
    requested: SocketAddr,
    hosts: Option<Vec<String>>,
    password_digest: Option<[u8; 32]>,
    upstream: DesktopUpstream,
    frontend: Router,
    on_listen: impl FnOnce(SocketAddr) -> std::io::Result<()>,
    stop: impl Future<Output = ()>,
) -> Result<(), ServerError> {
    if password_digest.is_none() && !requested.ip().is_loopback() {
        return Err("desktop Web requires a password digest for a non-loopback bind".into());
    }
    if upstream.allow_prompts && password_digest.is_none() {
        return Err("desktop Web prompts require RPI_WEB_DESKTOP_PASSWORD_DIGEST".into());
    }
    let listener = TcpListener::bind(requested).await?;
    let address = listener.local_addr()?;
    let mut hosts = hosts.unwrap_or_default();
    hosts.extend([
        format!("127.0.0.1:{}", address.port()),
        format!("localhost:{}", address.port()),
        format!("[::1]:{}", address.port()),
    ]);
    if !address.ip().is_unspecified() {
        hosts.push(address.to_string());
    }
    let security = Arc::new(Security::desktop(hosts, password_digest));
    let (shutdown, receiver) = watch::channel(false);
    let state = Attachment {
        upstream,
        security: security.clone(),
        shutdown: receiver.clone(),
    };
    let router = Router::new()
        .route("/api/v1/{*path}", any(dispatch))
        .route(
            "/api/v1/auth",
            get(auth_status).post(auth_login).delete(auth_logout),
        )
        .route(
            "/api/v1/health",
            get(|| async { Json(json!({"ok": true, "service": "rpi-web"})) }),
        )
        .with_state(state)
        .merge(frontend)
        .layer(from_fn_with_state(security, security::guard));
    on_listen(address)?;
    let serving = std::future::IntoFuture::into_future(
        axum::serve(listener, router).with_graceful_shutdown(stopping(receiver)),
    );
    tokio::pin!(serving);
    tokio::select! {
        result = &mut serving => result?,
        _ = stop => {
            shutdown.send_replace(true);
            if let Ok(result) = timeout(Duration::from_secs(2), serving).await {
                result?;
            }
        }
    }
    Ok(())
}

async fn stopping(mut shutdown: watch::Receiver<bool>) {
    let _ = shutdown.wait_for(|stopping| *stopping).await;
}

async fn auth_status(State(state): State<Attachment>, headers: HeaderMap) -> impl IntoResponse {
    security::status_for(&state.security, &headers).await
}

async fn auth_login(
    State(state): State<Attachment>,
    headers: HeaderMap,
    Json(request): Json<security::LoginRequest>,
) -> Response {
    security::login_for(&state.security, &headers, request).await
}

async fn auth_logout(State(state): State<Attachment>, headers: HeaderMap) -> Response {
    security::logout_for(&state.security, &headers).await
}

#[derive(PartialEq, Eq)]
enum ReadRoute {
    Json,
    Capabilities,
    Observer,
    Events,
    RunTimings,
}

fn read_route(uri: &Uri) -> Option<ReadRoute> {
    let path = uri.path().strip_prefix("/api/v1/")?;
    match path {
        "capabilities" => return Some(ReadRoute::Capabilities),
        "projects" | "sessions" => return Some(ReadRoute::Json),
        _ => {}
    }
    let mut segments = path.strip_prefix("sessions/")?.split('/');
    let id = segments.next()?;
    if !valid_session_id(id) {
        return None;
    }
    let route = match segments.next() {
        Some("events") => ReadRoute::Events,
        Some("snapshot" | "message-summaries" | "message-window") => ReadRoute::Observer,
        // Run timing query is a read-only POST. It is the only POST routed
        // here; the strict path match keeps every other mutation blocked.
        Some("run-timings") if matches!(segments.next(), Some("query")) => {
            return segments.next().is_none().then_some(ReadRoute::RunTimings);
        }
        None => ReadRoute::Json,
        _ => return None,
    };
    segments.next().is_none().then_some(route)
}

// Validate raw path segments before either URL parsing or upstream path extraction.
fn valid_session_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

async fn dispatch(State(state): State<Attachment>, request: Request) -> Response {
    if state.upstream.allow_prompts && request.method() == Method::POST {
        let uri = request.uri();
        if let Some(id) = uri
            .path()
            .strip_prefix("/api/v1/sessions/")
            .and_then(|path| path.strip_suffix("/prompt"))
            .filter(|id| valid_session_id(id) && uri.query().is_none())
        {
            return prompt(&state, id.to_owned(), request).await;
        }
    }
    read(state, request).await
}

async fn read(state: Attachment, request: Request) -> Response {
    let Some(route) = read_route(request.uri()) else {
        return api_error(StatusCode::NOT_FOUND, "unknown desktop attachment endpoint");
    };
    let is_timing = route == ReadRoute::RunTimings;
    let allowed_method = if is_timing { Method::POST } else { Method::GET };
    if request.method() != allowed_method {
        return (
            [(header::ALLOW, if is_timing { "POST" } else { "GET" })],
            api_error(
                StatusCode::METHOD_NOT_ALLOWED,
                "desktop attachment supports GET reads and read-only run-timings POST",
            ),
        )
            .into_response();
    }
    let events = route == ReadRoute::Events;
    let last_event_id = request.headers().get("last-event-id").cloned();
    let lease = crate::transport::lease_from_request(&request).cloned();
    let uri = request.uri();
    let path = uri.path();
    let address = state.upstream.address;
    let mut target = match route {
        ReadRoute::Observer => {
            let (session_path, resource) = path.rsplit_once('/').expect("session observer path");
            format!("http://{address}{session_path}/observer/{resource}")
        }
        _ => format!("http://{address}{path}"),
    };
    if let Some(query) = uri.query() {
        target.push('?');
        target.push_str(query);
    }
    let method = if is_timing { Method::POST } else { Method::GET };
    let mut upstream = state.upstream.request(method, target).header(
        header::ACCEPT,
        if events {
            "text/event-stream"
        } else {
            "application/json"
        },
    );
    if is_timing {
        let headers = request.headers().clone();
        let content_type = headers
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_owned();
        if content_type != "application/json" {
            return api_error(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "run-timings requires application/json",
            );
        }
        let bytes = match to_bytes(request.into_body(), MAX_TIMINGS_BODY_BYTES).await {
            Ok(bytes) => bytes,
            Err(_) => {
                return api_error(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "run-timings body is too large",
                )
            }
        };
        upstream = upstream
            .header(header::CONTENT_TYPE, "application/json")
            .body(bytes);
    }
    if events {
        if let Some(id) = last_event_id {
            upstream = upstream.header("last-event-id", id);
        }
    } else {
        upstream = upstream.timeout(UPSTREAM_TIMEOUT);
    }
    let upstream = match send(&state, upstream).await {
        Ok(upstream) => upstream,
        Err(error) => return error.into_response(),
    };
    let status = upstream.status();
    let sse = events && status.is_success();
    if sse
        && !upstream
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| {
                value
                    .split(';')
                    .next()
                    .is_some_and(|mime| mime.trim().eq_ignore_ascii_case("text/event-stream"))
            })
    {
        return upstream_error();
    }
    let body = upstream_stream(upstream).take_until(stopping(state.shutdown));
    let body = match lease {
        Some(lease) => Body::from_stream(authorized_stream(
            body,
            state.security.access_state(),
            lease,
        )),
        None => Body::from_stream(body),
    };
    if route == ReadRoute::Capabilities && status.is_success() {
        return capabilities(body, state.upstream.allow_prompts).await;
    }
    (
        status,
        [
            (
                header::CONTENT_TYPE,
                if sse {
                    "text/event-stream"
                } else {
                    "application/json"
                },
            ),
            (header::CACHE_CONTROL, "private, no-store"),
        ],
        body,
    )
        .into_response()
}

enum UpstreamFailure {
    Stopping,
    Unavailable,
}

impl IntoResponse for UpstreamFailure {
    fn into_response(self) -> Response {
        match self {
            Self::Stopping => api_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "desktop attachment is stopping",
            ),
            Self::Unavailable => upstream_error(),
        }
    }
}

async fn send(
    state: &Attachment,
    request: reqwest::RequestBuilder,
) -> Result<reqwest::Response, UpstreamFailure> {
    tokio::select! {
        biased;
        _ = stopping(state.shutdown.clone()) => {
            Err(UpstreamFailure::Stopping)
        }
        response = timeout(UPSTREAM_TIMEOUT, request.send()) => match response {
            Ok(Ok(upstream)) if !upstream.status().is_redirection() => Ok(upstream),
            _ => Err(UpstreamFailure::Unavailable),
        }
    }
}

fn upstream_stream(
    upstream: reqwest::Response,
) -> impl futures_util::Stream<Item = Result<axum::body::Bytes, reqwest::Error>> {
    stream::try_unfold(upstream, |mut upstream| async {
        upstream
            .chunk()
            .await
            .map(|chunk| chunk.map(|chunk| (chunk, upstream)))
    })
}

async fn read_capabilities(body: Body) -> Option<Map<String, Value>> {
    let bytes = to_bytes(body, MAX_CAPABILITIES_BYTES).await.ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn supports_live_prompt(caps: &Map<String, Value>) -> bool {
    caps.get(LIVE_PROMPT) == Some(&Value::Bool(true))
        && caps
            .get("supportedCommands")
            .and_then(Value::as_array)
            .is_some_and(|commands| {
                commands
                    .iter()
                    .any(|command| command.as_str() == Some("prompt"))
            })
}

async fn capabilities(body: Body, allow_prompts: bool) -> Response {
    let Some(mut caps) = read_capabilities(body).await else {
        return upstream_error();
    };
    if !allow_prompts || !supports_live_prompt(&caps) {
        caps.remove(LIVE_PROMPT);
    }
    let mut commands = vec!["get_messages"];
    let upstream = caps.get("supportedCommands").and_then(Value::as_array);
    for command in ["get_message_summaries", "get_message_window"] {
        if upstream.is_some_and(|items| items.iter().any(|item| item.as_str() == Some(command))) {
            commands.push(command);
        }
    }
    caps.insert("supportedCommands".into(), json!(commands));
    caps.insert("supportedActions".into(), json!(["projects"]));
    caps.insert("desktopAttached".into(), json!(true));
    caps.insert("parityComplete".into(), json!(false));
    caps.remove("sessionIdleTimeoutSeconds");
    caps.remove("sessionPush");
    caps.remove("sessionWebSocket");
    ([(header::CACHE_CONTROL, "private, no-store")], Json(caps)).into_response()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TextPrompt {
    message: String,
}

async fn prompt(state: &Attachment, id: String, request: Request) -> Response {
    // The shared guard validates both the Origin's authority and the write marker.
    if !request.headers().contains_key(header::ORIGIN) {
        return api_error(StatusCode::FORBIDDEN, "desktop prompts require an Origin");
    }
    let Some(authorization) = request
        .extensions()
        .get::<security::RequestAuthorization>()
        .cloned()
    else {
        return security::unauthorized_response();
    };
    let is_json = request
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|mime| mime.trim().eq_ignore_ascii_case("application/json"));
    if !is_json {
        return api_error(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "desktop prompts require JSON",
        );
    }
    let body = match timeout(
        UPSTREAM_TIMEOUT,
        to_bytes(request.into_body(), MAX_PROMPT_BODY_BYTES),
    )
    .await
    {
        Ok(Ok(body)) => body,
        Ok(Err(_)) => {
            return api_error(
                StatusCode::PAYLOAD_TOO_LARGE,
                "desktop prompt body is too large",
            )
        }
        Err(_) => return api_error(StatusCode::REQUEST_TIMEOUT, "desktop prompt body timed out"),
    };
    let Ok(TextPrompt { message }) = serde_json::from_slice(&body) else {
        return api_error(
            StatusCode::BAD_REQUEST,
            "expected a JSON object with only a text message",
        );
    };
    if message.len() > MAX_PROMPT_BYTES {
        return api_error(
            StatusCode::PAYLOAD_TOO_LARGE,
            "desktop prompt exceeds 16 KiB",
        );
    }
    if message.trim().is_empty() || message.contains('\0') {
        return api_error(StatusCode::BAD_REQUEST, "invalid desktop prompt text");
    }

    // Older Work listeners open dormant sessions on /commands. Require the
    // private listener to advertise atomic live-only admission before writing.
    let base = format!("http://{}/api/v1", state.upstream.address);
    let caps_request = state
        .upstream
        .request(Method::GET, format!("{base}/capabilities"))
        .header(header::ACCEPT, "application/json")
        .timeout(UPSTREAM_TIMEOUT);
    let caps = match send(state, caps_request).await {
        Ok(response) if response.status().is_success() => {
            read_capabilities(Body::from_stream(
                upstream_stream(response).take_until(stopping(state.shutdown.clone())),
            ))
            .await
        }
        Ok(_) => return upstream_error(),
        Err(error) => return error.into_response(),
    };
    let Some(caps) = caps else {
        return upstream_error();
    };
    if !supports_live_prompt(&caps) {
        return api_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "Work does not support live-only desktop prompts",
        );
    }
    let Some(_commit) = security::commit_fence(&state.security, &authorization).await else {
        return security::unauthorized_response();
    };
    let upstream = state
        .upstream
        .request(
            Method::POST,
            format!("{base}/sessions/{id}/observer/prompt"),
        )
        .header(header::ACCEPT, "application/json")
        .header("x-rpi-web", "1")
        .timeout(UPSTREAM_TIMEOUT)
        .json(&json!({"message": message}));
    let upstream = match send(state, upstream).await {
        Ok(upstream) => upstream,
        Err(error) => return error.into_response(),
    };
    (
        upstream.status(),
        [
            (header::CONTENT_TYPE, "application/json"),
            (header::CACHE_CONTROL, "private, no-store"),
        ],
        Body::from_stream(upstream_stream(upstream).take_until(stopping(state.shutdown.clone()))),
    )
        .into_response()
}

fn upstream_error() -> Response {
    api_error(
        StatusCode::BAD_GATEWAY,
        "Work desktop control API unavailable",
    )
}

fn api_error(status: StatusCode, message: &'static str) -> Response {
    (
        status,
        [(header::CACHE_CONTROL, "private, no-store")],
        Json(json!({"error": message})),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Bytes;
    use sha2::{Digest, Sha256};
    use std::convert::Infallible;
    use tokio::sync::{mpsc, oneshot};

    #[test]
    fn requires_an_exact_http_loopback_endpoint_and_hex_token() {
        let token = "aB".repeat(32);
        for origin in ["http://127.0.0.1:8080", "http://[::1]:8080"] {
            assert!(DesktopUpstream::new(origin, &token).is_ok());
        }
        for origin in [
            "http://127.0.0.1",
            "http://127.0.0.1:0",
            "http://localhost:8080",
            "https://127.0.0.1:8080",
            "http://192.0.2.1:8080",
            "http://[::]:8080",
            "http://127.0.0.1:8080/",
            "http://127.0.0.1:8080?x=y",
            "http://127.0.0.1:8080#f",
            "http://user@127.0.0.1:8080",
        ] {
            assert!(DesktopUpstream::new(origin, &token).is_err(), "{origin}");
        }
        for token in ["0".repeat(63), "0".repeat(65), "z".repeat(64)] {
            assert!(DesktopUpstream::new("http://127.0.0.1:80", &token).is_err());
        }
    }

    #[tokio::test]
    async fn desktop_prompts_are_advertised_only_with_opt_in_and_upstream_support() {
        for (opted_in, live_only, commands, expected) in [
            (false, true, vec!["prompt"], false),
            (true, false, vec!["prompt"], false),
            (true, true, vec!["get_messages"], false),
            (true, true, vec!["prompt"], true),
        ] {
            let body = Body::from(
                json!({
                    LIVE_PROMPT: live_only,
                    "supportedCommands": commands,
                })
                .to_string(),
            );
            let response = capabilities(body, opted_in).await;
            let result = read_capabilities(response.into_body()).await.unwrap();
            assert_eq!(
                result.get(LIVE_PROMPT),
                expected.then_some(&Value::Bool(true))
            );
            assert_eq!(result["supportedCommands"], json!(["get_messages"]));
        }
    }

    #[tokio::test]
    async fn attachment_filters_requests_and_ends_live_streams_on_logout_and_shutdown() {
        const FRAME: &str =
            ": keepalive\r\nid: 42\r\nevent: message_update\r\ndata: {\"text\":\"你好\"}\r\n\r\n";
        let work = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", work.local_addr().unwrap());
        let token = "aB".repeat(32);
        let upstream = DesktopUpstream::new(&origin, &token)
            .unwrap()
            .with_prompts(true);
        let (requests, mut observed) = mpsc::unbounded_channel();
        let (streams, mut active_streams) = mpsc::unbounded_channel();
        let fixture = Router::new().fallback(move |request: Request| {
            let requests = requests.clone();
            let streams = streams.clone();
            let token = token.clone();
            async move {
                assert_eq!(request.headers()[CONTROL], token);
                for forbidden in ["cookie", "authorization", "origin", "forwarded"] {
                    assert!(!request.headers().contains_key(forbidden), "{forbidden}");
                }
                let path = request.uri().path_and_query().unwrap().as_str();
                requests.send(path.to_owned()).unwrap();
                if path == "/api/v1/sessions/id/observer/prompt" {
                    assert_eq!(request.method(), Method::POST);
                    assert_eq!(request.headers()["x-rpi-web"], "1");
                    let bytes = to_bytes(request.into_body(), 1024).await.unwrap();
                    let body: Value = serde_json::from_slice(&bytes).unwrap();
                    assert_eq!(body, json!({"message": "isolated fixture"}));
                    return Json(json!({"type": "response", "command": "prompt", "success": true}))
                        .into_response();
                }
                if path == "/api/v1/sessions/id/run-timings/query" {
                    assert_eq!(request.method(), Method::POST);
                    assert!(!request.headers().contains_key("x-rpi-web"));
                    let bytes = to_bytes(request.into_body(), 1024).await.unwrap();
                    let body: Value = serde_json::from_slice(&bytes).unwrap();
                    assert_eq!(body, json!({"all": true}));
                    return Json(json!({"timings": [], "complete": true})).into_response();
                }
                assert_eq!(request.method(), Method::GET);
                assert!(!request.headers().contains_key("x-rpi-web"));
                match request.uri().path() {
                    "/api/v1/capabilities" => Json(json!({
                        "protocol": "rpi", "parityComplete": true,
                        "sessionPush": true, "sessionWebSocket": true,
                        "desktopLivePrompt": true,
                        "supportedActions": ["projects", "clone", "files"],
                        "supportedCommands": ["get_messages", "prompt", "get_message_window"]
                    }))
                    .into_response(),
                    "/api/v1/sessions/id/events" => {
                        assert_eq!(request.headers()["last-event-id"], "41");
                        let (closed, observed_close) = oneshot::channel();
                        streams.send(observed_close).unwrap();
                        let stream = stream::once(async {
                            Ok::<_, Infallible>(Bytes::from_static(FRAME.as_bytes()))
                        })
                        .chain(stream::once(async move {
                            let _closed = closed;
                            std::future::pending().await
                        }));
                        (
                            [(header::CONTENT_TYPE, "text/event-stream")],
                            Body::from_stream(stream),
                        )
                            .into_response()
                    }
                    "/api/v1/sessions/redirect" => (
                        StatusCode::TEMPORARY_REDIRECT,
                        [(header::LOCATION, "/api/v1/secrets")],
                    )
                        .into_response(),
                    _ => (
                        [
                            (header::SET_COOKIE, "upstream=private"),
                            (
                                header::HeaderName::from_static("x-upstream-private"),
                                "private",
                            ),
                        ],
                        Json(json!({"ok": true})),
                    )
                        .into_response(),
                }
            }
        });
        let work = tokio::spawn(async { axum::serve(work, fixture).await.unwrap() });
        let (ready, listening) = oneshot::channel();
        let (stop, stopped) = oneshot::channel();
        let task = tokio::spawn(serve_until(
            "127.0.0.1:0".parse().unwrap(),
            Some(vec!["browser.test".into(), "other.test".into()]),
            Some(Sha256::digest(b"fixture password").into()),
            upstream,
            Router::new().route("/", get(|| async { "bundled frontend" })),
            |address| {
                ready.send(address).unwrap();
                Ok(())
            },
            async {
                let _ = stopped.await;
            },
        ));
        let browser = format!("http://{}", listening.await.unwrap());
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let send = |method, path: &str| {
            client
                .request(method, format!("{browser}{path}"))
                .header(header::HOST, "browser.test")
        };
        assert_eq!(
            send(Method::GET, "/")
                .send()
                .await
                .unwrap()
                .text()
                .await
                .unwrap(),
            "bundled frontend"
        );
        assert_eq!(
            client
                .get(format!("{browser}/"))
                .header(header::HOST, "untrusted.test")
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            client
                .get(format!("{browser}/"))
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
        assert_eq!(
            send(Method::GET, "/api/v1/projects")
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            send(Method::POST, "/api/v1/auth")
                .header("x-rpi-web", "1")
                .header(header::ORIGIN, "http://other.test")
                .json(&json!({"password": "fixture password"}))
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::FORBIDDEN
        );
        assert!(observed.try_recv().is_err());
        let login = || async {
            let response = send(Method::POST, "/api/v1/auth")
                .header("x-rpi-web", "1")
                .header(header::ORIGIN, "http://browser.test")
                .json(&json!({"password": "fixture password"}))
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let cookie = response.headers()[header::SET_COOKIE].to_str().unwrap();
            assert!(cookie.starts_with("rpi_web_desktop_session="));
            cookie.split(';').next().unwrap().to_owned()
        };
        let cookie = login().await;
        for (method, path, status) in [
            (
                Method::POST,
                "/api/v1/sessions",
                StatusCode::METHOD_NOT_ALLOWED,
            ),
            (
                Method::HEAD,
                "/api/v1/projects",
                StatusCode::METHOD_NOT_ALLOWED,
            ),
            (
                Method::GET,
                "/api/v1/sessions/id/commands",
                StatusCode::NOT_FOUND,
            ),
            (
                Method::GET,
                "/api/v1/sessions/id/run-timings/query",
                StatusCode::METHOD_NOT_ALLOWED,
            ),
            (
                Method::POST,
                "/api/v1/sessions/id/run-timings/other",
                StatusCode::NOT_FOUND,
            ),
            (
                Method::GET,
                "/api/v1/sessions/id%2Fsnapshot",
                StatusCode::NOT_FOUND,
            ),
            (
                Method::GET,
                "/api/v1/projects/id/file",
                StatusCode::NOT_FOUND,
            ),
        ] {
            let response = send(method, path)
                .header(header::COOKIE, &cookie)
                .header("x-rpi-web", "1")
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), status, "{path}");
        }
        assert!(observed.try_recv().is_err());
        let caps = send(Method::GET, "/api/v1/capabilities")
            .header(header::COOKIE, &cookie)
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        assert_eq!(caps["desktopAttached"], true);
        assert!(caps.get("sessionPush").is_none());
        assert!(caps.get("sessionWebSocket").is_none());
        assert_eq!(caps["supportedActions"], json!(["projects"]));
        assert_eq!(
            caps["supportedCommands"],
            json!(["get_messages", "get_message_window"])
        );
        assert_eq!(caps["parityComplete"], false);
        assert_eq!(observed.recv().await.unwrap(), "/api/v1/capabilities");
        assert_eq!(caps[LIVE_PROMPT], true);
        let submit = || send(Method::POST, "/api/v1/sessions/id/prompt").header("x-rpi-web", "1");
        let message = json!({"message":"isolated fixture"});
        assert_eq!(
            submit()
                .header(header::ORIGIN, "http://browser.test")
                .json(&message)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::UNAUTHORIZED
        );
        let authenticated = || submit().header(header::COOKIE, &cookie);
        assert_eq!(
            authenticated()
                .json(&message)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            authenticated()
                .header(header::ORIGIN, "http://other.test")
                .json(&message)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            authenticated()
                .header(header::ORIGIN, "http://browser.test")
                .json(&json!({"message":"isolated fixture", "type":"abort"}))
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::BAD_REQUEST
        );
        assert!(observed.try_recv().is_err());
        let submitted = authenticated()
            .header(header::ORIGIN, "http://browser.test")
            .json(&message)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        assert_eq!(submitted["success"], true);
        assert_eq!(observed.recv().await.unwrap(), "/api/v1/capabilities");
        assert_eq!(
            observed.recv().await.unwrap(),
            "/api/v1/sessions/id/observer/prompt"
        );
        for (path, forwarded) in [
            ("/api/v1/projects", "/api/v1/projects"),
            (
                "/api/v1/sessions?projectId=p",
                "/api/v1/sessions?projectId=p",
            ),
            ("/api/v1/sessions/id", "/api/v1/sessions/id"),
            (
                "/api/v1/sessions/id/snapshot?limit=40",
                "/api/v1/sessions/id/observer/snapshot?limit=40",
            ),
            (
                "/api/v1/sessions/id/message-summaries?role=user",
                "/api/v1/sessions/id/observer/message-summaries?role=user",
            ),
            (
                "/api/v1/sessions/id/message-window?beforeId=a%2Fb",
                "/api/v1/sessions/id/observer/message-window?beforeId=a%2Fb",
            ),
        ] {
            let response = send(Method::GET, path)
                .header(header::COOKIE, &cookie)
                .header(CONTROL, "browser-supplied")
                .header(header::AUTHORIZATION, "private")
                .header(header::ORIGIN, "http://browser.test")
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(
                response.headers()[header::CACHE_CONTROL],
                "private, no-store"
            );
            assert!(!response.headers().contains_key(header::SET_COOKIE));
            assert!(!response.headers().contains_key("x-upstream-private"));
            assert_eq!(response.json::<Value>().await.unwrap(), json!({"ok":true}));
            assert_eq!(observed.recv().await.unwrap(), forwarded);
        }
        // The read-only timing query is the one POST a desktop browser may send
        // besides an opted-in prompt; it must reach the live host unchanged.
        let timings = send(Method::POST, "/api/v1/sessions/id/run-timings/query")
            .header(header::COOKIE, &cookie)
            .header("x-rpi-web", "1")
            .header(header::CONTENT_TYPE, "application/json")
            .body("{\"all\":true}")
            .send()
            .await
            .unwrap();
        assert_eq!(timings.status(), StatusCode::OK);
        assert_eq!(
            timings.headers()[header::CACHE_CONTROL],
            "private, no-store"
        );
        assert_eq!(
            timings.json::<Value>().await.unwrap(),
            json!({"timings": [], "complete": true})
        );
        assert_eq!(
            observed.recv().await.unwrap(),
            "/api/v1/sessions/id/run-timings/query"
        );
        let redirect = send(Method::GET, "/api/v1/sessions/redirect")
            .header(header::COOKIE, &cookie)
            .send()
            .await
            .unwrap();
        assert_eq!(redirect.status(), StatusCode::BAD_GATEWAY);
        assert!(!redirect.headers().contains_key(header::LOCATION));
        assert_eq!(observed.recv().await.unwrap(), "/api/v1/sessions/redirect");
        assert!(observed.try_recv().is_err());

        let events = |cookie: String| async {
            let response = send(Method::GET, "/api/v1/sessions/id/events?after=40")
                .header(header::COOKIE, cookie)
                .header("last-event-id", "41")
                .send()
                .await
                .unwrap();
            assert_eq!(
                response.headers()[header::CONTENT_TYPE],
                "text/event-stream"
            );
            response
        };
        for stopping in [false, true] {
            let mut response = events(if stopping {
                login().await
            } else {
                cookie.clone()
            })
            .await;
            assert_eq!(
                observed.recv().await.unwrap(),
                "/api/v1/sessions/id/events?after=40"
            );
            let upstream_closed = active_streams.recv().await.unwrap();
            let mut bytes = Vec::new();
            while bytes.len() < FRAME.len() {
                bytes.extend(response.chunk().await.unwrap().unwrap());
            }
            assert_eq!(bytes, FRAME.as_bytes());
            if stopping {
                stop.send(()).unwrap();
                assert_closed(&mut response, upstream_closed).await;
                timeout(Duration::from_secs(3), task)
                    .await
                    .unwrap()
                    .unwrap()
                    .unwrap();
                break;
            }
            let logout = send(Method::DELETE, "/api/v1/auth")
                .header("x-rpi-web", "1")
                .header(header::COOKIE, &cookie)
                .send()
                .await
                .unwrap();
            assert_eq!(logout.status(), StatusCode::OK);
            assert_closed(&mut response, upstream_closed).await;
        }
        assert!(!work.is_finished());
        work.abort();
    }

    async fn assert_closed(
        response: &mut reqwest::Response,
        upstream_closed: oneshot::Receiver<()>,
    ) {
        assert!(timeout(Duration::from_secs(2), response.chunk())
            .await
            .unwrap()
            .unwrap()
            .is_none());
        assert!(timeout(Duration::from_secs(2), upstream_closed)
            .await
            .unwrap()
            .is_err());
    }
}
