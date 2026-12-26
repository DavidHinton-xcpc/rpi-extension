//! Google Gemini Developer API through the real cdylib: catalog, streaming, cancellation,
//! dropped-consumer aborts, HTTP error normalization and retry classification.
//! Every loopback server here answers the request itself; this file never reaches Google.
use std::{sync::Arc, time::Duration};

use rpi_ai::{
    AssistantMessageEvent, Context, Message, Model, Provider, SimpleStreamOptions, StopReason,
    UserMessage,
};
use rpi_provider::google::{models, BASE_URL, PROVIDER_ID};
use serde_json::{json, Value};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};

const STREAM_SUFFIX: &str = ":streamgeneratecontent?alt=sse";
const API_KEY: &str = "fixture-key";

fn library_path() -> std::path::PathBuf {
    let filename = format!(
        "{}rpi_provider{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    );
    let executable = std::env::current_exe().unwrap();
    executable
        .ancestors()
        .flat_map(|directory| {
            [
                directory.join(&filename),
                directory.join("deps").join(&filename),
            ]
        })
        .find(|path| path.is_file())
        .expect("first cargo build -p rpi-provider")
}

fn load() -> (rpi_extensions::ExtensionSession, Vec<Arc<dyn Provider>>) {
    let session = rpi_extensions::load_session_mixed(
        &[],
        &[library_path()],
        Arc::new(rpi_extensions::NullDiagnostics),
        None,
    );
    let providers = rpi_extensions::PluggableProvider::from_session(
        &session,
        tokio::runtime::Handle::current(),
    );
    (session, providers)
}

fn google(providers: &[Arc<dyn Provider>]) -> Arc<dyn Provider> {
    providers
        .iter()
        .find(|provider| provider.id() == PROVIDER_ID)
        .cloned()
        .expect("google loaded")
}

/// A catalog model pointed at a loopback base URL.
fn model(base: &str) -> Model {
    let mut model = models()
        .into_iter()
        .find(|model| model.id == "gemini-3.5-flash")
        .unwrap();
    model.base_url = base.into();
    model
}

fn options() -> SimpleStreamOptions {
    SimpleStreamOptions {
        api_key: Some(API_KEY.into()),
        timeout: Some(Duration::from_secs(10)),
        ..Default::default()
    }
}

fn context() -> Context {
    Context::new(vec![Message::User(UserMessage::new("hello", 0))])
}

#[derive(Debug, Default)]
struct Seen {
    head: String,
    path: String,
    body: Value,
}

async fn read_request(socket: &mut TcpStream) -> Seen {
    let mut bytes = Vec::new();
    let head_end = loop {
        let mut buffer = [0; 4096];
        let count = socket.read(&mut buffer).await.unwrap();
        assert_ne!(count, 0, "client closed before the request head");
        bytes.extend_from_slice(&buffer[..count]);
        if let Some(end) = bytes.windows(4).position(|window| window == b"\r\n\r\n") {
            break end;
        }
    };
    let head = String::from_utf8_lossy(&bytes[..head_end]).to_ascii_lowercase();
    let path = head
        .split_whitespace()
        .nth(1)
        .unwrap_or_default()
        .to_owned();
    let length = head
        .lines()
        .find_map(|line| line.strip_prefix("content-length:"))
        .map(|value| value.trim().parse::<usize>().unwrap())
        .unwrap_or_default();
    while bytes.len() < head_end + 4 + length {
        let mut buffer = [0; 4096];
        let count = socket.read(&mut buffer).await.unwrap();
        assert_ne!(count, 0, "client closed before the request body");
        bytes.extend_from_slice(&buffer[..count]);
    }
    let body = serde_json::from_slice(&bytes[head_end + 4..head_end + 4 + length])
        .expect("request body is JSON");
    Seen { head, path, body }
}

async fn respond_json(socket: &mut TcpStream, status: u16, body: &str) {
    let head = format!(
        "HTTP/1.1 {status} Test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    socket.write_all(head.as_bytes()).await.unwrap();
    socket.write_all(body.as_bytes()).await.unwrap();
}

async fn start_stream(socket: &mut TcpStream) {
    socket
        .write_all(
            b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
        )
        .await
        .unwrap();
}

async fn send_chunk(socket: &mut TcpStream, data: &str) {
    let wire = format!("{:x}\r\n{data}\r\n", data.len());
    socket.write_all(wire.as_bytes()).await.unwrap();
}

async fn finish_chunks(socket: &mut TcpStream) {
    socket.write_all(b"0\r\n\r\n").await.unwrap();
}

fn event(value: Value) -> String {
    format!("data: {value}\n\n")
}

fn kind(event: &AssistantMessageEvent) -> &'static str {
    match event {
        AssistantMessageEvent::Start { .. } => "start",
        AssistantMessageEvent::TextStart { .. } => "text_start",
        AssistantMessageEvent::TextDelta { .. } => "text_delta",
        AssistantMessageEvent::TextEnd { .. } => "text_end",
        AssistantMessageEvent::ThinkingStart { .. } => "thinking_start",
        AssistantMessageEvent::ThinkingDelta { .. } => "thinking_delta",
        AssistantMessageEvent::ThinkingEnd { .. } => "thinking_end",
        AssistantMessageEvent::ToolCallStart { .. } => "toolcall_start",
        AssistantMessageEvent::ToolCallDelta { .. } => "toolcall_delta",
        AssistantMessageEvent::ToolCallEnd { .. } => "toolcall_end",
        AssistantMessageEvent::Done { .. } => "done",
        AssistantMessageEvent::Error { .. } => "error",
    }
}

async fn drain(
    stream: &mut rpi_ai::AssistantMessageEventStream,
    mut on_event: impl FnMut(&AssistantMessageEvent),
) -> (Vec<AssistantMessageEvent>, usize) {
    let mut events = Vec::new();
    let mut terminals = 0;
    while let Some(event) = stream.next().await {
        on_event(&event);
        if event.is_terminal() {
            terminals += 1;
        }
        events.push(event);
    }
    (events, terminals)
}

#[tokio::test]
async fn catalog_and_registration_declare_the_google_provider() {
    let (session, providers) = load();
    assert_eq!(providers.len(), 10);
    let provider = google(&providers);
    assert_eq!(provider.models().len(), 6);
    for model in provider.models() {
        assert_eq!(model.provider, PROVIDER_ID);
        assert_eq!(model.api.as_str(), "google-generative-ai");
        assert_eq!(model.base_url, BASE_URL);
    }
    let snapshot = session.snapshot().expect("bundle loaded");
    let manifest = snapshot
        .provider_manifest(PROVIDER_ID)
        .expect("google registered");
    assert_eq!(manifest.api_key_env.as_deref(), Some("GEMINI_API_KEY"));
    assert!(manifest.requires_auth);
    assert!(manifest
        .models
        .iter()
        .any(|model| model.id == "gemini-3.5-flash"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn streams_text_and_thinking_with_google_headers_and_path() {
    let (_session, providers) = load();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1beta", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let seen = read_request(&mut socket).await;
        assert!(seen.path.starts_with("/v1beta/models/"));
        assert!(seen.path.ends_with(STREAM_SUFFIX), "{}", seen.path);
        assert!(seen.head.contains("x-goog-api-key: fixture-key"));
        assert!(seen.head.contains("content-type: application/json"));
        assert_eq!(seen.body["contents"][0]["parts"][0]["text"], "hello");
        start_stream(&mut socket).await;
        send_chunk(
            &mut socket,
            &event(
                json!({"responseId":"resp-1","candidates":[{"content":{"parts":[
                    {"text":"plan","thought":true,"thoughtSignature":"c2ln"}
                ]}}]}),
            ),
        )
        .await;
        send_chunk(
            &mut socket,
            &event(json!({"candidates":[{"content":{"parts":[{"text":"hello"}]}}]})),
        )
        .await;
        send_chunk(
            &mut socket,
            &event(
                json!({"candidates":[{"finishReason":"STOP"}],"usageMetadata":{
                    "promptTokenCount":5,"candidatesTokenCount":2,"totalTokenCount":7
                }}),
            ),
        )
        .await;
        finish_chunks(&mut socket).await;
        seen
    });

    let mut stream = google(&providers)
        .stream_simple(&model(&base), &context(), &options())
        .await;
    let (events, terminals) = drain(&mut stream, |_| {}).await;
    server.await.unwrap();

    assert_eq!(terminals, 1);
    assert_eq!(
        events.iter().map(kind).collect::<Vec<_>>(),
        [
            "start",
            "thinking_start",
            "thinking_delta",
            "thinking_end",
            "text_start",
            "text_delta",
            "text_end",
            "done"
        ]
    );
    let AssistantMessageEvent::Done { message, .. } = events.last().unwrap() else {
        panic!("expected done: {events:?}");
    };
    assert_eq!(message.response_id.as_deref(), Some("resp-1"));
    assert_eq!(message.stop_reason, StopReason::Stop);
    assert_eq!(message.usage.input, 5);
    assert_eq!(message.usage.output, 2);
    assert_eq!(message.usage.total_tokens, 7);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancellation_mid_stream_keeps_partial_text_and_aborts() {
    let (_session, providers) = load();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1beta", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        read_request(&mut socket).await;
        start_stream(&mut socket).await;
        send_chunk(
            &mut socket,
            &event(json!({"candidates":[{"content":{"parts":[{"text":"partial"}]}}]})),
        )
        .await;
        // Hold the response open until the client drops the connection.
        let mut buffer = [0; 64];
        let _ = socket.read(&mut buffer).await;
    });

    let options = options();
    let signal = options.signal.clone();
    let mut stream = google(&providers)
        .stream_simple(&model(&base), &context(), &options)
        .await;
    let (events, terminals) = drain(&mut stream, |event| {
        if matches!(event, AssistantMessageEvent::TextDelta { delta, .. } if delta == "partial") {
            signal.cancel();
        }
    })
    .await;
    tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .unwrap()
        .unwrap();

    assert_eq!(terminals, 1);
    let AssistantMessageEvent::Error { reason, error } = events.last().unwrap() else {
        panic!("expected an aborted terminal: {events:?}");
    };
    assert_eq!(*reason, rpi_ai::ErrorReason::Aborted);
    assert_eq!(error.stop_reason, StopReason::Aborted);
    let text: String = error
        .content
        .iter()
        .filter_map(|block| match block {
            rpi_ai::types::Content::Text(text) => Some(text.text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(text, "partial");
}

/// The host hands the provider a token owned by the returned stream, so dropping
/// the consumer must abort the open response instead of holding the socket.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dropping_the_stream_aborts_the_open_request() {
    let (_session, providers) = load();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1beta", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        read_request(&mut socket).await;
        start_stream(&mut socket).await;
        send_chunk(
            &mut socket,
            &event(json!({"candidates":[{"content":{"parts":[{"text":"partial"}]}}]})),
        )
        .await;
        let mut buffer = [0; 64];
        tokio::time::timeout(Duration::from_secs(5), socket.read(&mut buffer))
            .await
            .expect("client kept the connection open after the stream was dropped")
            .unwrap()
    });

    let mut stream = google(&providers)
        .stream_simple(&model(&base), &context(), &options())
        .await;
    while let Some(event) = stream.next().await {
        if matches!(event, AssistantMessageEvent::TextDelta { .. }) {
            break;
        }
    }
    drop(stream);

    assert_eq!(server.await.unwrap(), 0, "connection stayed open");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn http_errors_become_one_terminal_with_the_google_message() {
    let (_session, providers) = load();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1beta", listener.local_addr().unwrap());
    let long_but_rejected = "错".repeat(7_000);
    let body_400 = json!({
        "error": {
            "code": 400,
            "message": "API key not valid. Please pass a valid API key.",
            "status": "INVALID_ARGUMENT"
        }
    })
    .to_string();
    let body_500 = long_but_rejected.clone();
    let server = tokio::spawn(async move {
        for (status, body) in [(400, body_400), (500, body_500)] {
            let (mut socket, _) = listener.accept().await.unwrap();
            let seen = read_request(&mut socket).await;
            assert!(seen.path.ends_with(STREAM_SUFFIX), "{}", seen.path);
            respond_json(&mut socket, status, &body).await;
        }
    });

    let mut stream = google(&providers)
        .stream_simple(&model(&base), &context(), &options())
        .await;
    let (events, terminals) = drain(&mut stream, |_| {}).await;
    assert_eq!(terminals, 1, "one terminal for an HTTP error");
    let AssistantMessageEvent::Error { reason, error } = events.last().unwrap() else {
        panic!("expected an error terminal: {events:?}");
    };
    assert_eq!(*reason, rpi_ai::ErrorReason::Error);
    assert_eq!(error.stop_reason, StopReason::Error);
    let message = error.error_message.as_deref().unwrap();
    assert!(message.contains("400"), "{message}");
    assert!(message.contains("API key not valid"), "{message}");
    assert!(!message.contains(API_KEY), "key leaked: {message}");

    // A 500 without max_retries stays a single terminal, and the oversized
    // multibyte body is truncated without panicking or leaking the key.
    let mut stream = google(&providers)
        .stream_simple(&model(&base), &context(), &options())
        .await;
    let (events, terminals) = drain(&mut stream, |_| {}).await;
    server.await.unwrap();
    assert_eq!(terminals, 1);
    let AssistantMessageEvent::Error { error, .. } = events.last().unwrap() else {
        panic!("expected an error terminal: {events:?}");
    };
    let message = error.error_message.as_deref().unwrap();
    assert!(message.contains("500"), "{message}");
    // 16384 is not a character boundary for a 3-byte character, so the cap
    // backs off to 16383 bytes and the body stays valid UTF-8.
    assert_eq!(message.chars().filter(|c| *c == '错').count(), 5_461);
    assert!(message.len() <= 16 * 1024 + 32, "body was not capped");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn retry_after_above_the_cap_stops_retries() {
    let (_session, providers) = load();
    let retry_date =
        httpdate::fmt_http_date(std::time::SystemTime::now() + Duration::from_secs(60));
    for retry_after in ["60", retry_date.as_str()] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/v1beta", listener.local_addr().unwrap());
        let response = format!(
            "HTTP/1.1 429 Too Many Requests\r\nRetry-After: {retry_after}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            read_request(&mut socket).await;
            socket.write_all(response.as_bytes()).await.unwrap();
            drop(socket);
            let (mut retry, _) = listener.accept().await.unwrap();
            read_request(&mut retry).await;
            respond_json(
                &mut retry,
                429,
                r#"{"error":{"message":"retried too early"}}"#,
            )
            .await;
        });

        let options = SimpleStreamOptions {
            max_retries: Some(1),
            max_retry_delay: Some(Duration::from_secs(5)),
            ..options()
        };
        let mut stream = google(&providers)
            .stream_simple(&model(&base), &context(), &options)
            .await;
        let result = tokio::time::timeout(Duration::from_secs(5), drain(&mut stream, |_| {})).await;
        server.abort();
        let _ = server.await;
        let (events, terminals) = result.expect("retry delay above the cap must fail promptly");
        assert_eq!(terminals, 1);
        let AssistantMessageEvent::Error { error, .. } = events.last().unwrap() else {
            panic!("expected an error terminal: {events:?}");
        };
        let message = error.error_message.as_deref().unwrap();
        assert!(
            message.contains("Server requested") && message.contains("max: 5s"),
            "{message}"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn retryable_status_is_retried_then_succeeds() {
    let (_session, providers) = load();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1beta", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        read_request(&mut socket).await;
        respond_json(
            &mut socket,
            429,
            r#"{"error":{"code":429,"message":"Quota exceeded.","status":"RESOURCE_EXHAUSTED"}}"#,
        )
        .await;

        let (mut socket, _) = listener.accept().await.unwrap();
        read_request(&mut socket).await;
        start_stream(&mut socket).await;
        send_chunk(
            &mut socket,
            &event(
                json!({"candidates":[{"content":{"parts":[{"text":"ok"}]},"finishReason":"STOP"}]}),
            ),
        )
        .await;
        finish_chunks(&mut socket).await;
    });

    let options = SimpleStreamOptions {
        max_retries: Some(1),
        max_retry_delay: Some(Duration::from_secs(5)),
        ..options()
    };
    let mut stream = google(&providers)
        .stream_simple(&model(&base), &context(), &options)
        .await;
    let (events, terminals) = drain(&mut stream, |_| {}).await;
    server.await.unwrap();

    assert_eq!(terminals, 1);
    let AssistantMessageEvent::Done { message, .. } = events.last().unwrap() else {
        panic!("expected done after one retry: {events:?}");
    };
    assert_eq!(message.stop_reason, StopReason::Stop);
}
