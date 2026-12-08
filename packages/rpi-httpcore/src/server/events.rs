use super::AppState;
use crate::{
    access::AuthLease,
    security::Security,
    transport::{
        authorized_stream, upgrade_websocket, ConnectionPolicy, ConnectionRegistry,
        WebSocketSession,
    },
};
use axum::{
    extract::{
        ws::{Message, WebSocketUpgrade},
        Extension, Json, Path, Query, State,
    },
    http::{header, HeaderMap, StatusCode, Uri},
    response::{sse::Event, IntoResponse, Response, Sse},
};
use futures_util::{future::Either, stream, Stream, StreamExt};
use rpi_extcore::{
    events::{StreamItem, Subscription},
    host::BufferedEvent,
};
use serde_json::{json, Value};
use std::{convert::Infallible, sync::Arc, time::Duration};
#[cfg(test)]
use tokio::sync::broadcast;
use tokio::sync::watch;

const SESSIONS_CHANGED: &str = "sessions_changed";
const QUEUE_CHANGED: &str = "queue_changed";

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct EventQuery {
    after: Option<u64>,
    event_epoch: Option<String>,
    push: Option<String>,
}

#[derive(Debug, serde::Deserialize)]
struct LiveQuery {
    push: Option<String>,
}

enum SubscriptionError {
    InvalidEpoch,
    MissingSession,
    Terminal,
}

impl IntoResponse for SubscriptionError {
    fn into_response(self) -> Response {
        match self {
            Self::InvalidEpoch => (
                StatusCode::BAD_REQUEST,
                Json(json!({"error":"invalid event epoch","code":"invalid_event_epoch"})),
            )
                .into_response(),
            Self::MissingSession => (
                StatusCode::NOT_FOUND,
                Json(json!({"error":"session not found"})),
            )
                .into_response(),
            Self::Terminal => StatusCode::NO_CONTENT.into_response(),
        }
    }
}

async fn events(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    lease: Option<Extension<AuthLease>>,
    Query(query): Query<EventQuery>,
) -> Response {
    let after = headers
        .get("last-event-id")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok())
        .or(query.after);
    match subscribe(&state, &id, after, query).await {
        Ok(frames) => sse_response(state, lease, frames),
        Err(error) => error.into_response(),
    }
}

async fn live_events(
    State(state): State<AppState>,
    lease: Option<Extension<AuthLease>>,
    Query(query): Query<LiveQuery>,
) -> Response {
    match live_frames(&state, query) {
        Ok(frames) => sse_response(state, lease, frames),
        Err(error) => error.into_response(),
    }
}

fn sse_response(
    state: AppState,
    lease: Option<Extension<AuthLease>>,
    frames: impl Stream<Item = SessionEventFrame> + Send + 'static,
) -> Response {
    let mut shutdown = state.shutdown;
    Sse::new(
        authorized_events(
            frames.map(|frame| Ok(frame.into_sse())),
            &state.security,
            lease,
        )
        .take_until(async move {
            if !*shutdown.borrow_and_update() {
                let _ = shutdown.changed().await;
            }
        }),
    )
    .keep_alive(axum::response::sse::KeepAlive::default())
    .into_response()
}

async fn subscribe(
    state: &AppState,
    id: &str,
    after: Option<u64>,
    query: EventQuery,
) -> Result<impl Stream<Item = SessionEventFrame> + Send, SubscriptionError> {
    let expected_epoch = query
        .event_epoch
        .as_deref()
        .map(uuid::Uuid::parse_str)
        .transpose()
        .map_err(|_| SubscriptionError::InvalidEpoch)?;
    let subscription = state
        .backend
        .subscribe_shared_events(id, after, expected_epoch)
        .await
        .ok_or(SubscriptionError::MissingSession)?;
    if subscription.terminal && subscription.replay.is_empty() && !subscription.gap {
        return Err(SubscriptionError::Terminal);
    }
    let use_push = query.push.as_deref() == Some("1");
    let push = if use_push {
        Some(SessionPush {
            sessions: state.backend.subscribe_session_changes(),
            queue: state.backend.subscribe_queue_changes(id).await,
        })
    } else {
        None
    };
    let terminal = subscription.terminal || subscription.gap;
    let frames = event_frames(subscription, push);
    Ok(
        match state
            .session_idle_timeout_seconds
            .filter(|_| use_push && !terminal)
        {
            Some(seconds) => Either::Left(keep_session_active(
                frames,
                Arc::clone(&state.backend),
                id.to_owned(),
                (Duration::from_secs(seconds) / 3).max(Duration::from_secs(1)),
            )),
            None => Either::Right(frames),
        },
    )
}

// A push subscription is the activity signal. Its owner stops this timer on
// disconnect, logout, parking, or shutdown without sending browser requests.
fn keep_session_active(
    frames: impl Stream<Item = SessionEventFrame> + Send,
    backend: Arc<rpi_extcore::service::Service>,
    id: String,
    interval: Duration,
) -> impl Stream<Item = SessionEventFrame> + Send {
    let mut timer = tokio::time::interval_at(tokio::time::Instant::now() + interval, interval);
    timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    stream::unfold((Box::pin(frames), timer, backend, id), |state| async move {
        let (mut frames, mut timer, backend, id) = state;
        loop {
            tokio::select! {
                frame = frames.next() => return frame.map(|frame| (frame, (frames, timer, backend, id))),
                _ = timer.tick() => backend.touch_session(&id).await,
            }
        }
    })
}

fn live_frames(
    state: &AppState,
    query: LiveQuery,
) -> Result<impl Stream<Item = SessionEventFrame> + Send, StatusCode> {
    if query.push.as_deref() != Some("1") {
        return Err(StatusCode::BAD_REQUEST);
    }
    let changes = state.backend.subscribe_session_changes();
    Ok(stream::iter([push_frame(SESSIONS_CHANGED)])
        .chain(watch_frames(SESSIONS_CHANGED, Some(changes))))
}

pub(super) fn socket_registry(security: &Security) -> ConnectionRegistry {
    const MAX_FRAME_BYTES: usize = 4 * 1024 * 1024;
    let policy = ConnectionPolicy::new(64, MAX_FRAME_BYTES, 1).expect("valid event socket policy");
    ConnectionRegistry::new(security.access_state(), policy)
}

async fn socket(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    lease: Option<Extension<AuthLease>>,
    Query(query): Query<EventQuery>,
    upgrade: WebSocketUpgrade,
) -> Response {
    let lease = match socket_lease(&headers, lease) {
        Ok(lease) => lease,
        Err(status) => return status.into_response(),
    };
    match subscribe(&state, &id, query.after, query).await {
        Ok(frames) => socket_response(state, lease, upgrade, frames).await,
        Err(error) => error.into_response(),
    }
}

async fn live_socket(
    State(state): State<AppState>,
    headers: HeaderMap,
    lease: Option<Extension<AuthLease>>,
    Query(query): Query<LiveQuery>,
    upgrade: WebSocketUpgrade,
) -> Response {
    let lease = match socket_lease(&headers, lease) {
        Ok(lease) => lease,
        Err(status) => return status.into_response(),
    };
    match live_frames(&state, query) {
        Ok(frames) => socket_response(state, lease, upgrade, frames).await,
        Err(error) => error.into_response(),
    }
}

fn socket_lease(
    headers: &HeaderMap,
    lease: Option<Extension<AuthLease>>,
) -> Result<AuthLease, StatusCode> {
    let Some(Extension(lease)) = lease else {
        return Err(StatusCode::UNAUTHORIZED);
    };
    let origin = headers
        .get(header::ORIGIN)
        .and_then(|header| header.to_str().ok())
        .and_then(|origin| origin.parse::<Uri>().ok());
    if !origin.is_some_and(|origin| {
        origin.authority().map(|host| host.as_str())
            == headers
                .get(header::HOST)
                .and_then(|host| host.to_str().ok())
            && origin.authority().is_some()
    }) {
        return Err(StatusCode::FORBIDDEN);
    }
    Ok(lease)
}

async fn socket_response(
    state: AppState,
    lease: AuthLease,
    upgrade: WebSocketUpgrade,
    frames: impl Stream<Item = SessionEventFrame> + Send + 'static,
) -> Response {
    let mut shutdown = state.shutdown;
    upgrade_websocket(
        upgrade.max_frame_size(4096),
        state.event_sockets,
        lease,
        move |socket| async move {
            tokio::select! {
                biased;
                _ = shutdown.wait_for(|stopping| *stopping) => {}
                _ = send_socket_events(socket, frames) => {}
            }
        },
    )
    .await
}

async fn send_socket_events(
    mut socket: WebSocketSession,
    frames: impl Stream<Item = SessionEventFrame>,
) {
    tokio::pin!(frames);
    let heartbeat = Duration::from_secs(30);
    let mut keep_alive =
        tokio::time::interval_at(tokio::time::Instant::now() + heartbeat, heartbeat);
    keep_alive.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut awaiting_pong = false;
    loop {
        let outgoing = tokio::select! {
            incoming = socket.recv() => {
                match incoming {
                    Some(Ok(Message::Pong(_))) => awaiting_pong = false,
                    Some(Ok(Message::Ping(_))) => {}
                    _ => break,
                }
                continue;
            }
            frame = frames.next() => {
                let Some(frame) = frame else { break };
                let Ok(text) = serde_json::to_string(&frame) else { break };
                Message::Text(text.into())
            }
            _ = keep_alive.tick() => {
                if awaiting_pong { break; }
                awaiting_pong = true;
                Message::Ping(axum::body::Bytes::new())
            }
        };
        if !matches!(
            tokio::time::timeout(Duration::from_secs(10), socket.send(outgoing)).await,
            Ok(Ok(()))
        ) {
            break;
        }
    }
}

#[derive(serde::Serialize)]
struct SessionEventFrame {
    event: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<u64>,
    data: Value,
}

impl SessionEventFrame {
    fn into_sse(self) -> Event {
        let event = Event::default()
            .event(self.event)
            .data(self.data.to_string());
        if let Some(id) = self.id {
            event.id(id.to_string())
        } else {
            event
        }
    }
}

#[cfg(test)]
pub(super) fn event_stream(
    ready: Value,
    replay: Vec<Arc<BufferedEvent>>,
    receiver: broadcast::Receiver<BufferedEvent>,
    gap: bool,
    after: Option<u64>,
    terminal: bool,
    closing: watch::Receiver<bool>,
) -> impl Stream<Item = Result<Event, Infallible>> {
    event_frames(
        Subscription {
            ready,
            replay,
            receiver,
            gap,
            after,
            terminal,
            closing,
        },
        None,
    )
    .map(|frame| Ok(frame.into_sse()))
}

struct SessionPush {
    sessions: watch::Receiver<()>,
    queue: Option<watch::Receiver<()>>,
}

fn push_frame(event: &str) -> SessionEventFrame {
    SessionEventFrame {
        event: event.into(),
        id: None,
        data: json!({}),
    }
}

fn watch_frames(
    event: &'static str,
    receiver: Option<watch::Receiver<()>>,
) -> impl Stream<Item = SessionEventFrame> {
    stream::unfold(receiver, move |receiver| async move {
        let mut receiver = receiver?;
        receiver.changed().await.ok()?;
        Some((push_frame(event), Some(receiver)))
    })
}

fn event_frames(
    subscription: Subscription<Arc<BufferedEvent>>,
    push: Option<SessionPush>,
) -> impl Stream<Item = SessionEventFrame> {
    let Subscription {
        ready,
        replay,
        receiver,
        gap,
        after,
        terminal,
        closing,
    } = subscription;
    let head = std::iter::once(SessionEventFrame {
        event: "ready".into(),
        id: None,
        data: ready,
    })
    .chain(gap.then(|| resync_frame(None, terminal || *closing.borrow())))
    .chain(
        push.is_some()
            .then(|| [push_frame(SESSIONS_CHANGED), push_frame(QUEUE_CHANGED)])
            .into_iter()
            .flatten(),
    );
    let (sessions, queue) = match push {
        Some(push) if !terminal => (Some(push.sessions), push.queue),
        _ => (None, None),
    };
    let changes = stream::select(
        watch_frames(SESSIONS_CHANGED, sessions),
        watch_frames(QUEUE_CHANGED, queue),
    );
    let events = rpi_extcore::events::shared_replay_stream(replay, receiver, after, terminal);
    let tail = stream::unfold(
        Some((Box::pin(events), Box::pin(changes), closing)),
        |state| async move {
            let (mut events, mut changes, closing) = state?;
            let event = tokio::select! {
                event = events.next() => event?,
                Some(frame) = changes.next() => return Some((frame, Some((events, changes, closing)))),
            };
            let (output, closed) = match event {
                StreamItem::Event(event) => {
                    let closed = event.value["type"] == "host_closed";
                    (event_frame(event), closed)
                }
                StreamItem::ResyncRequired { dropped } => {
                    (resync_frame(Some(dropped), *closing.borrow()), false)
                }
            };
            Some((output, (!closed).then_some((events, changes, closing))))
        },
    );
    stream::iter(head).chain(tail)
}

fn resync_frame(dropped: Option<u64>, terminal: bool) -> SessionEventFrame {
    let mut data = json!({"type": "resync_required"});
    if let Some(dropped) = dropped {
        data["code"] = json!("event_stream_lagged");
        data["dropped"] = json!(dropped);
    }
    if terminal {
        data["terminal"] = json!(true);
    }
    SessionEventFrame {
        event: "resync_required".into(),
        id: None,
        data,
    }
}

// The middleware checks only the initial HTTP request. A long-lived stream must
// also stop after another tab logs out, sharing is revoked or the lease expires.
pub(super) fn authorized_events(
    events: impl Stream<Item = Result<Event, Infallible>> + Send + 'static,
    security: &Security,
    lease: Option<Extension<AuthLease>>,
) -> impl Stream<Item = Result<Event, Infallible>> {
    match (security.enabled(), lease) {
        (false, _) => Either::Left(events),
        (true, Some(Extension(lease))) => Either::Right(Either::Left(authorized_stream(
            events,
            security.access_state(),
            lease,
        ))),
        (true, None) => Either::Right(Either::Right(stream::empty())),
    }
}

fn event_frame(mut event: BufferedEvent) -> SessionEventFrame {
    rpi_extcore::timing::refresh_event(&mut event.value);
    SessionEventFrame {
        event: event
            .value
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("message")
            .into(),
        id: Some(event.seq),
        data: event.value,
    }
}

pub(super) fn routes() -> axum::Router<AppState> {
    axum::Router::new()
        .route("/api/v1/sessions/{id}/events", axum::routing::get(events))
        .route("/api/v1/sessions/{id}/socket", axum::routing::get(socket))
        .route("/api/v1/live/events", axum::routing::get(live_events))
        .route("/api/v1/live/socket", axum::routing::get(live_socket))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[cfg(unix)]
    #[tokio::test]
    async fn websocket_uses_browser_auth_epoch_and_connection_lifecycle() {
        use crate::server::{app_state, listener::serve_http, secured_routes};
        use rpi_extcore::{
            protocol::ApiCommand,
            reply::ReplyKind,
            service::{self, BackendConfig, CreateSessionRequest, RenameRequest, Service},
        };
        use std::os::unix::fs::PermissionsExt;
        use tokio::net::TcpListener;
        use tokio_tungstenite::{
            connect_async,
            tungstenite::{client::IntoClientRequest, Error},
        };

        let root = std::env::temp_dir().join(format!("rpi-event-socket-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let executable = root.join("native");
        std::fs::write(
            &executable,
            r#"#!/bin/sh
printf '%s\n' '{"type":"ready","protocol":"rpi"}'
while IFS= read -r line; do
    case "$line" in
        *'"type":"stop"'*) exit 0 ;;
        *'"type":"queue_message"'*)
            id=$(printf '%s\n' "$line" | sed -n 's/.*"id":"\([^"]*\)".*/\1/p')
            printf '{"type":"response","id":"%s","command":"queue_message","success":true,"data":{"accepted":true}}\n' "$id"
            ;;
    esac
done
"#,
        )
        .unwrap();
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).unwrap();
        let backend = Service::new(BackendConfig {
            project: root.clone(),
            registry: root.join("registry.json"),
            rpi_bin: executable,
            session_dir: Some(root.join("sessions")),
            ..Default::default()
        })
        .unwrap();
        let (kind, reply) =
            service::create_session(&backend, CreateSessionRequest::default()).await;
        assert_eq!(kind, ReplyKind::Created, "{reply}");
        let id = reply["sessionId"].as_str().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let origin = format!("http://{address}");
        let (shutdown, receiver) = watch::channel(false);
        let mut state = app_state(
            backend.clone(),
            &crate::config::AppConfig::default(),
            receiver.clone(),
        );
        let credential = uuid::Uuid::new_v4().to_string();
        let security = Arc::new(Security::new([address.to_string()], Some(&credential)));
        state.security = security.clone();
        state.event_sockets = socket_registry(&security);
        let server = tokio::spawn(serve_http(
            listener,
            secured_routes(state, None),
            receiver,
            Duration::from_secs(1),
        ));
        let socket_url = format!(
            "ws://{address}/api/v1/sessions/{id}/socket?after=1&push=1&eventEpoch={}",
            uuid::Uuid::new_v4()
        );
        let auth_url = format!("{origin}/api/v1/auth");
        let http = reqwest::Client::new();
        let logged_in = http
            .post(&auth_url)
            .header("X-Rpi-Web", "1")
            .json(&json!({"password": credential}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        let cookie = logged_in.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap();
        let request = |cookie: Option<&str>, browser_origin: Option<&str>| {
            let mut request = socket_url.as_str().into_client_request().unwrap();
            if let Some(cookie) = cookie {
                request
                    .headers_mut()
                    .insert(header::COOKIE, cookie.parse().unwrap());
            }
            if let Some(origin) = browser_origin {
                request
                    .headers_mut()
                    .insert(header::ORIGIN, origin.parse().unwrap());
            }
            request
        };
        for (cookie, socket_origin, expected) in [
            (None, Some(origin.as_str()), StatusCode::UNAUTHORIZED),
            (
                Some(cookie),
                Some("https://other.invalid"),
                StatusCode::FORBIDDEN,
            ),
            (Some(cookie), None, StatusCode::FORBIDDEN),
        ] {
            let result = tokio::time::timeout(
                Duration::from_secs(3),
                connect_async(request(cookie, socket_origin)),
            )
            .await
            .unwrap();
            assert!(matches!(result, Err(Error::Http(response)) if response.status() == expected));
        }
        let (mut socket, _) = tokio::time::timeout(
            Duration::from_secs(3),
            connect_async(request(Some(cookie), Some(&origin))),
        )
        .await
        .unwrap()
        .unwrap();
        for expected in ["ready", "resync_required", SESSIONS_CHANGED, QUEUE_CHANGED] {
            let message = tokio::time::timeout(Duration::from_secs(3), socket.next())
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            let frame: Value = serde_json::from_str(message.to_text().unwrap()).unwrap();
            assert_eq!(frame["event"], expected);
            assert!(frame["data"].is_object());
            assert!(frame.get("id").is_none());
        }

        let changed = service::rename_session(
            &backend,
            id.to_owned(),
            RenameRequest {
                title: "Renamed in another tab".into(),
            },
        )
        .await;
        assert_eq!(changed.kind, ReplyKind::Success);
        let queued = service::command(
            &backend,
            id.to_owned(),
            serde_json::from_value::<ApiCommand>(json!({
                "type": "queue_message", "message": "Queued in another tab"
            }))
            .unwrap(),
        )
        .await;
        assert_eq!(queued.0, ReplyKind::Success);
        let mut saw_sessions = false;
        let mut saw_queue = false;
        while !saw_sessions || !saw_queue {
            let message = tokio::time::timeout(Duration::from_secs(3), socket.next())
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            let frame: Value = serde_json::from_str(message.to_text().unwrap()).unwrap();
            match frame["event"].as_str() {
                Some(SESSIONS_CHANGED) => saw_sessions = true,
                Some(QUEUE_CHANGED) => saw_queue = true,
                _ => panic!("unexpected push frame: {frame}"),
            }
            assert!(frame.get("id").is_none());
        }
        http.delete(auth_url)
            .header("X-Rpi-Web", "1")
            .header(header::COOKIE, cookie)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        let closed = tokio::time::timeout(Duration::from_secs(3), async {
            while let Some(Ok(message)) = socket.next().await {
                if message.is_close() {
                    return true;
                }
            }
            false
        })
        .await
        .unwrap();
        assert!(closed);
        shutdown.send_replace(true);
        tokio::time::timeout(Duration::from_secs(3), server)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        backend.shutdown().await;
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn a_terminal_replay_gap_carries_the_closed_boundary() {
        let (_sender, receiver) = broadcast::channel(4);
        let stream = event_stream(
            json!({"type":"ready"}),
            vec![Arc::new(BufferedEvent {
                seq: 3,
                value: json!({"type":"host_closed"}),
            })],
            receiver,
            true,
            Some(1),
            true,
            watch::channel(false).1,
        );
        let body = axum::body::to_bytes(Sse::new(stream).into_response().into_body(), 4096)
            .await
            .unwrap();
        let text = String::from_utf8(body.to_vec()).unwrap();
        assert!(text.contains("event: resync_required"));
        assert!(text.contains(r#""terminal":true"#), "{text}");
        assert!(text.contains("event: host_closed"));
    }

    #[tokio::test]
    async fn a_live_gap_reports_closure_when_the_host_starts_closing() {
        let (sender, receiver) = broadcast::channel(2);
        let (closing, closed) = watch::channel(false);
        let stream = event_stream(
            json!({"type":"ready"}),
            Vec::new(),
            receiver,
            false,
            Some(1),
            false,
            closed,
        );
        for seq in 2..=5 {
            let event_type = if seq == 5 {
                "host_closed"
            } else {
                "message_update"
            };
            sender
                .send(BufferedEvent {
                    seq,
                    value: json!({"type":event_type}),
                })
                .unwrap();
        }
        closing.send_replace(true);
        let body = axum::body::to_bytes(Sse::new(stream).into_response().into_body(), 4096)
            .await
            .unwrap();
        let text = String::from_utf8(body.to_vec()).unwrap();
        assert!(text.contains(r#""dropped":2"#), "{text}");
        assert!(text.contains(r#""terminal":true"#), "{text}");
        assert!(text.contains("event: host_closed"));
    }

    #[tokio::test]
    async fn terminal_event_ends_the_stream_even_if_the_host_is_still_owned() {
        let (sender, receiver) = broadcast::channel(4);
        let stream = event_stream(
            json!({"type":"ready"}),
            Vec::new(),
            receiver,
            false,
            None,
            false,
            watch::channel(false).1,
        );
        futures_util::pin_mut!(stream);
        assert!(stream.next().await.is_some());
        sender
            .send(BufferedEvent {
                seq: 1,
                value: json!({"type":"host_closed"}),
            })
            .unwrap();
        let terminal = stream.next().await.expect("terminal SSE frame").unwrap();
        assert!(format!("{terminal:?}").contains("host_closed"));
        let end = tokio::time::timeout(Duration::from_millis(100), stream.next())
            .await
            .expect("the terminal SSE stream is still waiting on the host");
        assert!(end.is_none());
    }

    #[tokio::test]
    async fn resume_at_a_terminal_boundary_does_not_wait_for_an_event() {
        let (_sender, receiver) = broadcast::channel(4);
        let stream = event_stream(
            json!({"type":"ready"}),
            Vec::new(),
            receiver,
            false,
            Some(1),
            true,
            watch::channel(false).1,
        );
        futures_util::pin_mut!(stream);
        assert!(stream.next().await.is_some());
        let end = tokio::time::timeout(Duration::from_millis(100), stream.next())
            .await
            .expect("the completed SSE cursor is still waiting on the host");
        assert!(end.is_none());
    }
}
