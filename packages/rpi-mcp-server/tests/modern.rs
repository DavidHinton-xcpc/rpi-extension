//! Real client and listener with scripted native commands. No external model.
use rpi_extcore::host::HostSession;
use rpi_mcp_core::{Control, CoreRequestContext, McpRuntime, MODERN_PROTOCOL_VERSION};
use rpi_mcp_server::{
    http::{serve_listener_until, HttpOptions, SessionFactory},
    McpServer,
};
use serde_json::{json, Value};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    net::TcpListener,
    sync::oneshot,
};

type Log = Arc<Mutex<Vec<Value>>>;
fn dialogs(log: Log) -> SessionFactory {
    Arc::new(move || {
        let log = log.clone();
        Box::pin(async move {
            let (stdin, commands) = tokio::io::duplex(65536);
            let (session, events) = HostSession::test_connection_with_ready(
                stdin,
                64,
                json!({"type":"ready","protocol":"rpi","supportedCommands":["get_state"]}),
            );
            tokio::spawn(async move {
                let mut lines = BufReader::new(commands).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let cmd: Value = serde_json::from_str(&line).unwrap();
                    log.lock().unwrap().push(cmd.clone());
                    match cmd["type"].as_str().unwrap_or_default() {
                        "prompt" => {
                            events
                                .send(json!({
                                    "type":"response", "id":cmd["id"], "success":true,
                                    "data":{"accepted":true}
                                }))
                                .unwrap();
                            events.send_projected(json!({
                                "type":"ui_dialog_request", "requestId":"q", "title":"Choose",
                                "ui":{"kind":"selector", "options":["Allow","Deny"], "timeout":3}
                            })).await;
                        }
                        "ui_dialog_response" => {
                            events.send_projected(json!({
                                "type":"agent_settled", "outcome":"completed", "finalText":"finished"
                            })).await;
                        }
                        "get_state" => {
                            events
                                .send(json!({
                                    "type":"response", "id":cmd["id"], "success":true,
                                    "data":{"model":"fixture"}
                                }))
                                .unwrap();
                        }
                        _ => (),
                    }
                }
            });
            Ok(McpServer::from_session(session))
        })
    })
}
async fn start(
    log: Log,
) -> (
    String,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<Result<(), String>>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let (stop, rx) = oneshot::channel();
    let task = tokio::spawn(serve_listener_until(
        listener,
        HttpOptions::new(&addr),
        dialogs(log),
        async {
            let _ = rx.await;
        },
    ));
    (format!("http://{addr}/mcp"), stop, task)
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn http_client_subscribes_and_resumes_native_dialog_without_replaying_prompt() {
    let log = Log::default();
    let (url, stop, task) = start(log.clone()).await;
    tokio::task::spawn_blocking(move || {
        let rt = McpRuntime::new();
        let control = Control::default();
        let ctx = CoreRequestContext::default();
        let mut params = json!({
            "url":url, "protocolVersion":MODERN_PROTOCOL_VERSION, "timeoutSeconds":5,
            "uri":"rpi://session/state", "action":"subscribe"
        });
        rt.resources(&ctx, &params, &control).unwrap();
        let call = json!({
            "url":url,"protocolVersion":MODERN_PROTOCOL_VERSION,"tool":"rpi_prompt",
            "arguments":{"message":"hello"},"timeoutSeconds":5
        });
        let result = rt
            .call_with_input(&ctx, &call, &control, |_, _| Ok(()), &mut |form, _| {
                assert_eq!(form["message"], "Choose");
                Ok(json!({"action":"accept","content":{"choice":"Allow"}}))
            })
            .unwrap();
        assert_eq!(result["structuredContent"]["text"], "finished");
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        loop {
            let updates = rt.take_resource_updates(None);
            if let Some(update) = updates.first() {
                assert!(update.text.contains("fixture"));
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "missing subscription update"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        params["action"] = json!("unsubscribe");
        rt.resources(&ctx, &params, &control).unwrap();
        rt.shutdown_connections();
    })
    .await
    .unwrap();
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
    let log = log.lock().unwrap();
    assert_eq!(log.iter().filter(|c| c["type"] == "prompt").count(), 1);
    assert!(log
        .iter()
        .any(|c| c["type"] == "ui_dialog_response" && c["answer"]["values"] == json!(["Allow"])));
}

#[tokio::test]
async fn http_rejects_reused_ids_changed_arguments_and_replayed_state() {
    let log = Log::default();
    let (url, stop, task) = start(log.clone()).await;
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(6))
        .build()
        .unwrap();
    let post = |body: &Value| {
        client
            .post(&url)
            .header("mcp-method", "tools/call")
            .header("mcp-name", "rpi_prompt")
            .header("mcp-protocol-version", MODERN_PROTOCOL_VERSION)
            .json(body)
            .send()
    };
    let mut body = json!({
        "jsonrpc":"2.0", "id":1, "method":"tools/call",
        "params":{
            "_meta":{
                "io.modelcontextprotocol/protocolVersion":MODERN_PROTOCOL_VERSION,
                "io.modelcontextprotocol/clientCapabilities":{"elicitation":{"form":{}}}
            },
            "name":"rpi_prompt", "arguments":{"message":"hello"}
        }
    });
    let first: Value = post(&body).await.unwrap().json().await.unwrap();
    assert_eq!(first["result"]["resultType"], "input_required", "{first}");
    let key = first["result"]["inputRequests"]
        .as_object()
        .unwrap()
        .keys()
        .next()
        .unwrap();
    body["params"]["requestState"] = first["result"]["requestState"].clone();
    body["params"]["inputResponses"] = json!({(key):{"action":"decline"}});
    assert_eq!(post(&body).await.unwrap().status(), 400);
    body["id"] = json!(2);
    body["params"]["arguments"]["message"] = json!("different");
    assert_eq!(post(&body).await.unwrap().status(), 400);
    body["params"]["arguments"]["message"] = json!("hello");
    let final_reply: Value = post(&body).await.unwrap().json().await.unwrap();
    assert_eq!(final_reply["id"], 2);
    assert_eq!(final_reply["result"]["resultType"], "complete");
    body["id"] = json!(3);
    assert_eq!(post(&body).await.unwrap().status(), 400);
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
    let log = log.lock().unwrap();
    assert_eq!(log.iter().filter(|c| c["type"] == "prompt").count(), 1);
    assert!(log
        .iter()
        .any(|c| c["type"] == "ui_dialog_response" && c["cancelled"] == true));
}

#[tokio::test]
async fn http_expired_continuation_never_restarts_the_prompt() {
    let log = Log::default();
    let (url, stop, task) = start(log.clone()).await;
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(6))
        .build()
        .unwrap();
    let mut body = json!({
        "jsonrpc":"2.0", "id":1, "method":"tools/call",
        "params":{
            "_meta":{
                "io.modelcontextprotocol/protocolVersion":MODERN_PROTOCOL_VERSION,
                "io.modelcontextprotocol/clientCapabilities":{"elicitation":{}}
            },
            "name":"rpi_prompt", "arguments":{"message":"expires"}
        }
    });
    let post = |body: &Value| {
        client
            .post(&url)
            .header("mcp-method", "tools/call")
            .header("mcp-name", "rpi_prompt")
            .header("mcp-protocol-version", MODERN_PROTOCOL_VERSION)
            .json(body)
            .send()
    };
    let first: Value = post(&body).await.unwrap().json().await.unwrap();
    let key = first["result"]["inputRequests"]
        .as_object()
        .unwrap()
        .keys()
        .next()
        .unwrap();
    body["id"] = json!(2);
    body["params"]["requestState"] = first["result"]["requestState"].clone();
    body["params"]["inputResponses"] =
        json!({(key):{"action":"accept","content":{"choice":"Allow"}}});
    tokio::time::sleep(Duration::from_millis(3300)).await;
    assert_eq!(post(&body).await.unwrap().status(), 400);
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
    let log = log.lock().unwrap();
    assert_eq!(log.iter().filter(|c| c["type"] == "prompt").count(), 1);
    assert!(!log
        .iter()
        .any(|c| c["type"] == "ui_dialog_response" && c["answer"].is_object()));
}
