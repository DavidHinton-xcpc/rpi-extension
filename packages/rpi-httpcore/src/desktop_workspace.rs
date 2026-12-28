//! Transport adapter to the single, already-running workspace owner. Never forward
//! an arbitrary URL, browser credentials, or unadvertised session commands.
use super::*;
use crate::server::workspace::{self, Access, Operation, WorkspaceBackend};
use axum::{extract::FromRequest, http::HeaderValue};

use crate::server::events::{self, SessionEventFrame};
use axum::extract::{ws::WebSocketUpgrade, Extension, FromRequestParts};

pub(super) const FEATURES: &str = "workspaceFeaturesV1";
// Opt in only on the private startup request, never relay this from a browser.
const WORKSPACE_VERSION: &str = "x-rpi-workspace-version";
const FRAME_TYPE: &str = "application/x-ndjson";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Features {
    pub(super) event_frames: bool,
    pub(super) session_push: bool,
    pub(super) project_management: bool,
    resource_catalog: bool,
    session_tags: bool,
    saved_preview: bool,
    tool_streams: bool,
}

impl DesktopUpstream {
    /// Request the v1 workspace contract. Only the private node can grant it.
    pub fn with_workspace(mut self, requested: bool) -> Self {
        self.workspace = requested;
        self
    }

    pub(super) async fn negotiate(&self) -> Result<(Access, Features), ServerError> {
        if !self.workspace {
            return Ok((Access::Observe, Features::default()));
        }
        let response = self
            .request(
                Method::GET,
                format!("http://{}/api/v1/capabilities", self.address),
            )
            .header(WORKSPACE_VERSION, "1")
            .timeout(UPSTREAM_TIMEOUT)
            .send()
            .await?
            .error_for_status()?;
        let caps = read_capabilities(Body::from_stream(upstream_stream(response)))
            .await
            .ok_or("invalid workspace capabilities")?;
        let access = match caps.get(WORKSPACE_ACCESS).and_then(Value::as_str) {
            Some("preview") => Access::Preview,
            Some("manage") => Access::Manage,
            _ => Access::Observe,
        };
        let features = if access == Access::Manage {
            caps.get(FEATURES)
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default()
        } else {
            Features::default()
        };
        Ok((access, features))
    }
}

impl WorkspaceBackend for Attachment {
    fn allows(&self, scope: Access, operation: Operation) -> bool {
        match scope {
            Access::Observe => true,
            Access::Preview => self.access != Access::Observe,
            Access::Manage => {
                self.access == Access::Manage
                    && match operation {
                        Operation::SessionSocket => self.features.event_frames,
                        Operation::InventorySocket => {
                            self.features.event_frames && self.features.session_push
                        }
                        Operation::Inventory => self.features.session_push,
                        Operation::SavedPreview => self.features.saved_preview,
                        Operation::ChildEvents => self.features.tool_streams,
                        Operation::CreateProject
                        | Operation::RenameProject
                        | Operation::ProjectMetadata => self.features.project_management,
                        Operation::ResourceCatalog => self.features.resource_catalog,
                        _ => true,
                    }
            }
        }
    }

    async fn execute(self, operation: Operation, request: Request) -> Response {
        if request.method() == Method::HEAD {
            return StatusCode::METHOD_NOT_ALLOWED.into_response();
        }
        // Validate the raw id before URL parsing can normalize escapes or dot segments.
        let mut segments = request.uri().path().split('/').skip(3);
        if matches!(segments.next(), Some("projects" | "sessions"))
            && segments.next().is_some_and(|id| !valid_session_id(id))
        {
            return StatusCode::NOT_FOUND.into_response();
        }
        if matches!(
            operation,
            Operation::SessionSocket | Operation::InventorySocket
        ) {
            return self.socket(request).await;
        }
        self.forward(operation, request)
            .await
            .unwrap_or_else(|response| *response)
    }
}

impl Attachment {
    pub(super) fn router(&self) -> Router<Self> {
        let mut router = workspace::routes(self);
        if self.upstream.allow_prompts && self.access != Access::Manage {
            router = router.route(
                "/api/v1/sessions/{id}/prompt",
                axum::routing::post(dispatch),
            );
        }
        router.route("/api/v1/{*path}", any(|| async { StatusCode::NOT_FOUND }))
    }

    async fn forward(
        &self,
        operation: Operation,
        request: Request,
    ) -> Result<Response, Box<Response>> {
        let (parts, body) = request.into_parts();
        let events = matches!(
            operation,
            Operation::Events | Operation::Inventory | Operation::ChildEvents
        );
        let mut path = parts.uri.path().to_owned();
        if matches!(
            operation,
            Operation::Snapshot | Operation::Summaries | Operation::Window
        ) {
            let (session, resource) = path.rsplit_once('/').expect("matched session route");
            path = format!("{session}/observer/{resource}");
        }
        let mut target = format!("http://{}{path}", self.upstream.address);
        if let Some(query) = parts.uri.query() {
            target.push('?');
            target.push_str(query);
        }
        let mut upstream = self.upstream.request(parts.method.clone(), target);
        if events {
            upstream = upstream.header(header::ACCEPT, "text/event-stream");
            if let Some(id) = parts.headers.get("last-event-id") {
                upstream = upstream.header("last-event-id", id);
            }
        } else {
            upstream = upstream.timeout(UPSTREAM_TIMEOUT);
        }
        let lease = parts.extensions.get::<crate::access::AuthLease>().cloned();
        let authorization = parts
            .extensions
            .get::<security::RequestAuthorization>()
            .cloned();
        let mutation = parts.method != Method::GET && operation != Operation::Timings;
        if mutation && !parts.headers.contains_key(header::ORIGIN) {
            return Err(Box::new(api_error(
                StatusCode::FORBIDDEN,
                "workspace operations require an Origin",
            )));
        }
        if parts.method == Method::POST {
            if operation == Operation::Upload {
                let multipart = timeout(
                    UPSTREAM_TIMEOUT,
                    axum::extract::Multipart::from_request(Request::from_parts(parts, body), &()),
                )
                .await
                .map_err(|_| StatusCode::REQUEST_TIMEOUT.into_response())?
                .map_err(IntoResponse::into_response)?;
                let (name, bytes) =
                    timeout(UPSTREAM_TIMEOUT, crate::server::upload_parts(multipart))
                        .await
                        .map_err(|_| StatusCode::REQUEST_TIMEOUT.into_response())??;
                // The private API accepts only an opaque payload and a file name.
                upstream = upstream.query(&[("name", name)]).body(bytes);
            } else {
                let limit = if operation == Operation::Timings {
                    MAX_TIMINGS_BODY_BYTES
                } else {
                    WORKSPACE_BODY_LIMIT
                };
                let bytes = timeout(UPSTREAM_TIMEOUT, to_bytes(body, limit))
                    .await
                    .map_err(|_| StatusCode::REQUEST_TIMEOUT.into_response())?
                    .map_err(|_| StatusCode::PAYLOAD_TOO_LARGE.into_response())?;
                if !bytes.is_empty() || operation == Operation::Timings {
                    if !parts
                        .headers
                        .get(header::CONTENT_TYPE)
                        .and_then(|v| v.to_str().ok())
                        .and_then(|v| v.split(';').next())
                        .is_some_and(|v| v.trim().eq_ignore_ascii_case("application/json"))
                    {
                        return Err(Box::new(api_error(
                            StatusCode::UNSUPPORTED_MEDIA_TYPE,
                            "expected JSON",
                        )));
                    }
                    upstream = upstream
                        .header(header::CONTENT_TYPE, "application/json")
                        .body(bytes);
                }
            }
        }
        let _commit = if mutation {
            let auth = authorization.ok_or_else(security::unauthorized_response)?;
            upstream = upstream.header("x-rpi-web", "1");
            Some(
                security::commit_fence(&self.security, &auth)
                    .await
                    .ok_or_else(security::unauthorized_response)?,
            )
        } else {
            None
        };
        let upstream = send(self, upstream)
            .await
            .map_err(IntoResponse::into_response)?;
        let status = upstream.status();
        let mime = upstream
            .headers()
            .get(header::CONTENT_TYPE)
            .cloned()
            .unwrap_or(HeaderValue::from_static("application/json"));
        let disposition = upstream.headers().get(header::CONTENT_DISPOSITION).cloned();
        let body = upstream_stream(upstream).take_until(stopping(self.shutdown.clone()));
        let body = match lease {
            Some(lease) => {
                Body::from_stream(authorized_stream(body, self.security.access_state(), lease))
            }
            None => Body::from_stream(body),
        };
        if operation == Operation::Capabilities && status.is_success() {
            return Ok(capabilities(
                body,
                self.upstream.allow_prompts,
                self.access,
                self.features,
            )
            .await);
        }
        let content_type = if status.is_success() {
            response_type(operation, mime)?
        } else {
            HeaderValue::from_static("application/json")
        };
        let mut response = (status, body).into_response();
        let headers = response.headers_mut();
        headers.insert(header::CONTENT_TYPE, content_type);
        headers.insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("private, no-store"),
        );
        headers.insert(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        );
        if operation == Operation::Download {
            headers.insert(
                header::CONTENT_DISPOSITION,
                disposition
                    .filter(|v| v.as_bytes().starts_with(b"attachment;"))
                    .unwrap_or(HeaderValue::from_static("attachment")),
            );
        }
        Ok(response)
    }
}

// Match the Work node's upper bound for a JSON command. Uploads have their own bound.
const WORKSPACE_BODY_LIMIT: usize = 8 * 1024 * 1024;

fn response_type(op: Operation, mime: HeaderValue) -> Result<HeaderValue, Box<Response>> {
    let kind = mime
        .to_str()
        .ok()
        .and_then(|s| s.split(';').next())
        .unwrap_or("")
        .trim();
    match op {
        Operation::Image
            if matches!(
                kind,
                "image/png" | "image/jpeg" | "image/webp" | "image/gif" | "image/bmp"
            ) =>
        {
            Ok(mime)
        }
        Operation::Document if kind == "application/pdf" => Ok(mime),
        Operation::Document | Operation::Download => {
            Ok(HeaderValue::from_static("application/octet-stream"))
        }
        Operation::Speech if kind == "audio/mpeg" => Ok(mime),
        Operation::Events | Operation::Inventory | Operation::ChildEvents
            if kind.eq_ignore_ascii_case("text/event-stream") =>
        {
            Ok(mime)
        }
        Operation::Image
        | Operation::Speech
        | Operation::Events
        | Operation::Inventory
        | Operation::ChildEvents => Err(Box::new(upstream_error())),
        _ => Ok(HeaderValue::from_static("application/json")),
    }
}

impl Attachment {
    async fn socket(self, request: Request) -> Response {
        let (mut parts, _) = request.into_parts();
        let lease = parts
            .extensions
            .get::<crate::access::AuthLease>()
            .cloned()
            .map(Extension);
        let lease = match events::socket_lease(&parts.headers, lease) {
            Ok(lease) => lease,
            Err(status) => return status.into_response(),
        };
        let upgrade = match WebSocketUpgrade::from_request_parts(&mut parts, &()).await {
            Ok(upgrade) => upgrade,
            Err(e) => return e.into_response(),
        };
        let Some(prefix) = parts.uri.path().strip_suffix("/socket") else {
            return StatusCode::NOT_FOUND.into_response();
        };
        let mut target = format!("http://{}{prefix}/events", self.upstream.address);
        if let Some(query) = parts.uri.query() {
            target.push('?');
            target.push_str(query);
        }
        let response = match send(
            &self,
            self.upstream
                .request(Method::GET, target)
                .header(header::ACCEPT, FRAME_TYPE),
        )
        .await
        {
            Ok(response) => response,
            Err(error) => return error.into_response(),
        };
        if !response.status().is_success() {
            return response.status().into_response();
        }
        if !response
            .headers()
            .get(header::CONTENT_TYPE)
            .is_some_and(|value| value == FRAME_TYPE)
        {
            return upstream_error();
        }
        // One bounded JSON record per frame. Ending this stream closes the socket;
        // the browser resumes through SSE from its last delivered sequence.
        let frames = stream::unfold(
            (response, Vec::new(), axum::body::Bytes::new()),
            |(mut response, mut record, mut chunk)| async move {
                loop {
                    if chunk.is_empty() {
                        chunk = response.chunk().await.ok()??;
                    }
                    let end = chunk.iter().position(|byte| *byte == b'\n');
                    let count = end.unwrap_or(chunk.len());
                    if count > events::MAX_FRAME_BYTES - record.len() {
                        return None;
                    }
                    record.extend_from_slice(&chunk.split_to(count));
                    if end.is_some() {
                        let _ = chunk.split_to(1);
                        let frame: SessionEventFrame = serde_json::from_slice(&record).ok()?;
                        record.clear();
                        return Some((frame, (response, record, chunk)));
                    }
                }
            },
        );
        events::socket_response(self.sockets, self.shutdown, lease, upgrade, frames).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tower::ServiceExt;

    #[tokio::test]
    async fn backend_negotiates_scopes_and_never_forwards_unknown_operations() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let (tx, mut received) = tokio::sync::mpsc::unbounded_channel();
        let fixture=Router::new().fallback(move |request: Request| {
            let tx=tx.clone();
            async move {
                assert!(!request.headers().contains_key(header::COOKIE));
                assert!(!request.headers().contains_key(header::AUTHORIZATION));
                let path=request.uri().path();
                if path=="/api/v1/capabilities" {
                    if !request.headers().contains_key(WORKSPACE_VERSION) {
                        return Json(json!({"supportedActions":["files","create_project"],"supportedCommands":["set_model"]})).into_response();
                    }
                    assert_eq!(request.headers()[WORKSPACE_VERSION],"1");
                    return Json(json!({WORKSPACE_ACCESS:"preview", "supportedActions":["files","create_project"],"supportedCommands":["set_model"]})).into_response();
                }
                tx.send(request.uri().to_string()).unwrap();
                ([(header::CONTENT_TYPE,"image/png"),(header::SET_COOKIE,"private=1")], vec![1u8,2,3]).into_response()
            }
        });
        let owner = tokio::spawn(async { axum::serve(listener, fixture).await.unwrap() });
        let upstream = DesktopUpstream::new(&origin, &"f".repeat(64)).unwrap();
        assert_eq!(upstream.negotiate().await.unwrap().0, Access::Observe);
        let upstream = upstream.with_workspace(true);
        let (access, features) = upstream.negotiate().await.unwrap();
        assert_eq!(access, Access::Preview);
        let (_stop, shutdown) = watch::channel(false);
        let security = Arc::new(Security::desktop(Vec::new(), None));
        let state = Attachment {
            features,
            sockets: events::socket_registry(&security),
            upstream,
            access,
            security,
            shutdown,
        };
        let router = state.router().with_state(state);
        let call = |method, path: &str| {
            router.clone().oneshot(
                Request::builder()
                    .method(method)
                    .uri(path)
                    .header(header::COOKIE, "browser=1")
                    .body(Body::empty())
                    .unwrap(),
            )
        };
        for path in [
            "/api/v1/projects/id%2Ffile/image",
            "/api/v1/projects/id/upload",
            "/api/v1/sessions/id/commands",
            "/api/v1/local/plugins",
        ] {
            assert!(call(Method::GET, path)
                .await
                .unwrap()
                .status()
                .is_client_error());
        }
        assert!(call(Method::POST, "/api/v1/sessions/id/open")
            .await
            .unwrap()
            .status()
            .is_client_error());
        assert!(received.try_recv().is_err());
        let caps = read_capabilities(
            call(Method::GET, "/api/v1/capabilities")
                .await
                .unwrap()
                .into_body(),
        )
        .await
        .unwrap();
        assert_eq!(caps[WORKSPACE_ACCESS], "preview");
        assert_eq!(caps["supportedActions"], json!(["projects", "files"]));
        assert_eq!(caps["supportedCommands"], json!(["get_messages"]));
        let path = "/api/v1/projects/id/image?path=charts%2Fpreview.png";
        let response = call(Method::GET, path).await.unwrap();
        assert_eq!(received.try_recv().unwrap(), path);
        assert_eq!(response.headers()[header::CONTENT_TYPE], "image/png");
        assert!(!response.headers().contains_key(header::SET_COOKIE));
        assert_eq!(
            to_bytes(response.into_body(), 16).await.unwrap().as_ref(),
            &[1, 2, 3]
        );
        assert!(response_type(Operation::Image, HeaderValue::from_static("text/html")).is_err());
        owner.abort();
    }
    #[tokio::test]
    async fn authenticated_workspace_socket_preserves_cursors_and_closes_on_logout() {
        use sha2::{Digest, Sha256};
        use tokio::sync::oneshot;
        use tokio_tungstenite::{connect_async, tungstenite::client::IntoClientRequest};
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let upstream = DesktopUpstream::new(
            &format!("http://{}", listener.local_addr().unwrap()),
            &"b".repeat(64),
        )
        .unwrap()
        .with_workspace(true);
        let owner=Router::new().route("/api/v1/capabilities", get(|| async {Json(json!({
            WORKSPACE_ACCESS:"manage",FEATURES:{"eventFrames":true,"sessionPush":true},"supportedCommands":["prompt"]
        }))})).route("/api/v1/sessions/s/events",get(|req:Request|async move {
            assert_eq!(req.uri().query(),Some("after=5&push=1"));
            assert_eq!(req.headers()[header::ACCEPT],FRAME_TYPE);
            assert!(!req.headers().contains_key(header::COOKIE));
            let chunks=stream::iter(["{\"event\":\"ready\",\"id\":null,", "\"data\":{}}\n{\"event\":\"message_end\",\"id\":6,\"data\":{}}\n"]).map(Ok::<_,std::convert::Infallible>).chain(stream::pending());
            ([(header::CONTENT_TYPE,FRAME_TYPE)],Body::from_stream(chunks))
        }));
        let owner = tokio::spawn(async { axum::serve(listener, owner).await.unwrap() });
        let credential = uuid::Uuid::new_v4().to_string();
        let (ready, addr) = oneshot::channel();
        let (stop, stopped) = oneshot::channel();
        let server = tokio::spawn(serve_until(
            "127.0.0.1:0".parse().unwrap(),
            None,
            Some(Sha256::digest(credential.as_bytes()).into()),
            upstream,
            Router::new(),
            move |a| {
                ready.send(a).unwrap();
                Ok(())
            },
            async {
                let _ = stopped.await;
            },
        ));
        let address = addr.await.unwrap();
        let origin = format!("http://{address}");
        let http = reqwest::Client::builder().no_proxy().build().unwrap();
        let auth = format!("{origin}/api/v1/auth");
        let logged = http
            .post(&auth)
            .header(header::ORIGIN, &origin)
            .header("x-rpi-web", "1")
            .json(&json!({"password":credential}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        let cookie = logged.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap();
        let caps = http
            .get(format!("{origin}/api/v1/capabilities"))
            .header(header::COOKIE, cookie)
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        assert_eq!(caps["sessionWebSocket"], true);
        assert_eq!(caps["sessionPush"], true);
        let url = format!("ws://{address}/api/v1/sessions/s/socket?after=5&push=1");
        let mut request = url.as_str().into_client_request().unwrap();
        request
            .headers_mut()
            .insert(header::COOKIE, cookie.parse().unwrap());
        assert!(connect_async(request.clone()).await.is_err());
        request
            .headers_mut()
            .insert(header::ORIGIN, origin.parse().unwrap());
        let (mut socket, _) = connect_async(request).await.unwrap();
        for expected in [
            json!({"event":"ready","data":{}}),
            json!({"event":"message_end","id":6,"data":{}}),
        ] {
            let frame = timeout(Duration::from_secs(3), socket.next())
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            assert_eq!(
                serde_json::from_slice::<Value>(&frame.into_data()).unwrap(),
                expected
            );
        }
        http.delete(auth)
            .header(header::ORIGIN, &origin)
            .header(header::COOKIE, cookie)
            .header("x-rpi-web", "1")
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        let result = timeout(Duration::from_secs(3), socket.next())
            .await
            .unwrap();
        assert!(!matches!(result,Some(Ok(frame)) if frame.is_text()));
        let _ = stop.send(());
        server.await.unwrap().unwrap();
        owner.abort();
    }
}
