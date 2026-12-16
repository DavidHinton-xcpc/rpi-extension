//! Stateless Streamable HTTP. A native worker, if needed, belongs to this POST.
use super::*;
use crate::protocol::modern::{self, VERSION, VERSION_KEY};
use base64::{engine::general_purpose::STANDARD, Engine};

pub(super) fn applies(headers: &HeaderMap, frames: &[Value]) -> bool {
    headers.contains_key("mcp-method")
        || header(headers, "mcp-protocol-version") == Some(VERSION)
        || frames
            .iter()
            .any(|f| modern::is_modern(f["method"].as_str().unwrap_or_default(), &f["params"]))
}

fn single<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let mut values = headers.get_all(name).iter();
    let value = values.next()?.to_str().ok()?;
    values.next().is_none().then_some(value)
}

fn name_matches(headers: &HeaderMap, expected: &Value) -> bool {
    let (Some(header), Some(name)) = (single(headers, "mcp-name"), expected.as_str()) else {
        return false;
    };
    match header
        .strip_prefix("=?base64?")
        .and_then(|s| s.strip_suffix("?="))
    {
        Some(encoded) => STANDARD
            .decode(encoded)
            .is_ok_and(|bytes| bytes == name.as_bytes()),
        None => header == name,
    }
}

pub(super) fn fault(id: &Value, code: i64, message: &str) -> Response {
    (
        StatusCode::BAD_REQUEST,
        axum::Json(json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})),
    )
        .into_response()
}

pub(super) async fn post(state: &AppState, headers: &HeaderMap, frame: Value) -> Response {
    let id = &frame["id"];
    let Some(method) = frame["method"]
        .as_str()
        .filter(|_| frame["jsonrpc"] == "2.0")
    else {
        return fault(id, -32600, "expected one JSON-RPC request");
    };
    let params = &frame["params"];
    let version = params["_meta"][VERSION_KEY].as_str();
    if version.is_none() && frame.get("id").is_some() {
        return fault(id, -32602, "missing protocolVersion in params._meta");
    }
    let named = match method {
        "tools/call" | "prompts/get" => name_matches(headers, &params["name"]),
        "resources/read" => name_matches(headers, &params["uri"]),
        _ => !headers.contains_key("mcp-name"),
    };
    if single(headers, "mcp-protocol-version") != Some(version.unwrap_or(VERSION))
        || single(headers, "mcp-method") != Some(method)
        || !named
    {
        return fault(id, -32020, "MCP header mismatch");
    }
    if frame.get("id").is_none() {
        return StatusCode::ACCEPTED.into_response();
    }
    if let Some(reply) = modern::preflight(id, method, params) {
        let status = match reply["error"]["code"].as_i64() {
            Some(-32601) => StatusCode::NOT_FOUND,
            Some(_) => StatusCode::BAD_REQUEST,
            None => StatusCode::OK,
        };
        return (status, axum::Json(reply)).into_response();
    }
    if method == "subscriptions/listen" {
        return listen(state, id.clone(), params);
    }
    let changed = method == "tools/call"
        && matches!(
            params["name"].as_str(),
            Some("rpi_prompt" | "rpi_compact" | "rpi_set_model" | "rpi_set_thinking_level")
        );
    let (tx, mut rx) = broadcast::channel(1);
    let deadline = Instant::now() + REQUEST_DEADLINE;
    let session = if let Some(token) = params["requestState"].as_str() {
        // A continuation is never allowed to fall through to a new invocation.
        let sessions = state.sessions.lock().expect("sessions");
        let Some(entry) = sessions
            .values()
            .find(|e| e.session.server.has_round(token))
        else {
            return fault(id, -32602, "unknown or expired requestState");
        };
        if entry
            .session
            .server
            .resume(id, params, ReplySink::Json(tx))
            .is_err()
        {
            return fault(id, -32602, "invalid continuation");
        }
        entry.session.touch();
        entry.session.clone()
    } else {
        let session = match state.create().await {
            Ok(session) => session,
            Err(error) => return error.into_response(),
        };
        if session
            .inbound
            .try_send(Frame {
                text: frame.to_string(),
                reply_to: Some(ReplySink::Json(tx)),
            })
            .is_err()
        {
            state.remove(&session.id).await;
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
        session
    };
    let mut worker = Worker {
        state,
        session: &session,
        parked: false,
    };
    let mut stop = session.stop.subscribe();
    let result = recv_outbound(&mut rx, deadline, &mut stop).await;
    if let Ok(reply) = &result {
        if reply["result"]["resultType"] == "input_required" {
            // The native dialog timeout revokes the token. Release the worker
            // when that happens even if the client never retries.
            let token = reply["result"]["requestState"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            park(state, &session, token);
            worker.parked = true;
            return axum::Json(reply).into_response();
        }
        if changed && reply.get("result").is_some() {
            state.changes.send_modify(|n| *n = n.saturating_add(1));
        }
    }
    session.shutdown().await;
    drop(worker);
    match result {
        Ok(reply) => axum::Json(reply).into_response(),
        Err(error) => error.into_response(),
    }
}

fn park(state: &AppState, session: &Arc<HttpSession>, token: String) {
    let state = state.clone();
    let session = session.clone();
    let mut stop = session.stop.subscribe();
    let accepted = session.server.acceptance(&token);
    tokio::spawn(async move {
        if let Some(mut accepted) = accepted {
            tokio::select! {
                _=session_ended(&mut stop)=>return,
                result=accepted.changed()=>if result.is_ok() && *accepted.borrow() {return;},
            }
        }
        state.remove(&session.id).await;
    });
}

fn listen(state: &AppState, id: Value, params: &Value) -> Response {
    let Ok(uris) = modern::filter(params) else {
        return fault(&id, -32602, "invalid notifications filter");
    };
    let Ok(permit) = state.listeners.clone().try_acquire_owned() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let changes = state.changes.subscribe();
    let queue = std::collections::VecDeque::from([modern::ack(&id, &uris)]);
    let stream = futures_util::stream::unfold(
        (queue, changes, permit, false),
        move |(mut queue, mut changes, permit, mut closed)| {
            let id = id.clone();
            let uris = uris.clone();
            async move {
                loop {
                    if let Some(frame) = queue.pop_front() {
                        return Some((
                            Ok::<_, std::convert::Infallible>(format!("data: {frame}\n\n")),
                            (queue, changes, permit, closed),
                        ));
                    }
                    if closed {
                        return None;
                    }
                    if changes.changed().await.is_err() || *changes.borrow_and_update() == u64::MAX
                    {
                        queue.extend(modern::end(&id));
                        closed = true;
                    } else {
                        queue.extend(uris.iter().map(|uri| modern::update(&id, uri)));
                    }
                }
            }
        },
    );
    (
        [
            ("content-type", "text/event-stream"),
            ("cache-control", "no-store"),
            ("x-accel-buffering", "no"),
        ],
        Body::from_stream(stream),
    )
        .into_response()
}

struct Worker<'a> {
    parked: bool,
    state: &'a AppState,
    session: &'a HttpSession,
}
impl Drop for Worker<'_> {
    fn drop(&mut self) {
        if self.parked {
            return;
        }
        // A client may disconnect while the handler is awaiting a native reply.
        self.session.stop.send_replace(true);
        self.state
            .sessions
            .lock()
            .expect("sessions")
            .remove(&self.session.id);
    }
}
