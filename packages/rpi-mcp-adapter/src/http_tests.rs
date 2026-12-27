//! Real loopback HTTP fixtures exercise headers, initialization, SSE and ABI results.
use crate::{mcp_call, mcp_forget, mcp_list, runtime, Control};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

struct Server {
    url: String,
    seen: Arc<Mutex<Vec<(String, String, Value)>>>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}
impl Server {
    fn start(
        handler: impl Fn(&str, &str, &Value) -> (u16, String, Vec<u8>) + Send + 'static,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}/mcp", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let record = seen.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = stop.clone();
        let worker = std::thread::spawn(move || {
            while !stopping.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        // The listener polls nonblocking; accepted sockets must
                        // block while the request headers arrive (Windows can
                        // inherit the listener mode on the accepted socket).
                        stream.set_nonblocking(false).unwrap();
                        stream
                            .set_read_timeout(Some(Duration::from_secs(2)))
                            .unwrap();
                        let mut reader = BufReader::new(stream.try_clone().unwrap());
                        let mut head = String::new();
                        if reader.read_line(&mut head).unwrap_or(0) == 0 {
                            continue;
                        }
                        let mut headers = String::new();
                        let mut length = 0;
                        loop {
                            let mut line = String::new();
                            if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                                break;
                            }
                            if let Some(value) =
                                line.to_ascii_lowercase().strip_prefix("content-length:")
                            {
                                length = value.trim().parse().unwrap();
                            }
                            headers.push_str(&line.to_ascii_lowercase());
                        }
                        let mut bytes = vec![0; length];
                        if reader.read_exact(&mut bytes).is_err() {
                            continue;
                        }
                        let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
                        record
                            .lock()
                            .unwrap()
                            .push((head.clone(), headers.clone(), value.clone()));
                        let (status, extra, body) = handler(&head, &headers, &value);
                        let header = format!("HTTP/1.1 {status} fixture\r\nConnection: close\r\nContent-Length: {}\r\n{extra}\r\n", body.len());
                        let _ = stream.write_all(header.as_bytes());
                        for chunk in body.chunks(7) {
                            if stream.write_all(chunk).is_err() {
                                break;
                            }
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(2))
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            url,
            seen,
            stop,
            worker: Some(worker),
        }
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            worker.join().unwrap();
        }
    }
}
fn managed_fixture(sse: bool) -> Server {
    managed_fixture_with_delays(sse, Duration::ZERO, Duration::ZERO)
}

fn managed_fixture_with_delays(sse: bool, list_delay: Duration, delete_delay: Duration) -> Server {
    let counter = Mutex::new(0);
    Server::start(move |head, headers, request| {
        if head.starts_with("DELETE") {
            assert!(headers.contains("mcp-session-id: fixture-session"));
            std::thread::sleep(delete_delay);
            return (200, String::new(), vec![]);
        }
        assert!(headers.contains("accept: application/json, text/event-stream"));
        let method = request["method"].as_str().unwrap_or("");
        if method != "initialize" {
            assert!(
                headers.contains("mcp-session-id: fixture-session"),
                "{headers}"
            );
            assert!(headers.contains("mcp-protocol-version: 2025-06-18"));
        }
        if method == "notifications/initialized" || method == "notifications/cancelled" {
            return (202, String::new(), vec![]);
        }
        if method.is_empty() {
            // Reply to a server-initiated ping.
            assert_eq!(request["id"], "server-ping");
            assert_eq!(request["result"], json!({}));
            return (202, String::new(), vec![]);
        }
        let result = match method {
            "initialize" => {
                json!({"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"fixture","version":"1"}})
            }
            "tools/list" => {
                std::thread::sleep(list_delay);
                json!({"tools":[{"name":"image","inputSchema":{"type":"object"}},{"name":"fail","inputSchema":{"type":"object"}}]})
            }
            "tools/call" => {
                let mut counter = counter.lock().unwrap();
                *counter += 1;
                if request["params"]["name"] == "fail" {
                    json!({"isError":true,"content":[{"type":"text","text":"failed intentionally"}]})
                } else if request["params"]["arguments"]["many"] == true {
                    let image = json!({"type":"image","data":"YQ==","mimeType":"image/png"});
                    json!({"content":vec![image; 5]})
                } else {
                    json!({"content":[{"type":"image","data":"aGVsbG8=","mimeType":"image/png"}],"structuredContent":{"count":*counter}})
                }
            }
            _ => panic!("unexpected method {method}"),
        };
        let response = json!({"jsonrpc":"2.0","id":request["id"],"result":result});
        let session = if method == "initialize" {
            "Mcp-Session-Id: fixture-session\r\n"
        } else {
            ""
        };
        if sse {
            let ping = if method == "tools/list" {
                "data: {\"jsonrpc\":\"2.0\",\"id\":\"server-ping\",\"method\":\"ping\"}\r\n\r\n"
            } else {
                ""
            };
            (200, format!("{session}Content-Type: text/event-stream\r\n"),
                format!(": keepalive\r\n\r\ndata: {{\"jsonrpc\":\"2.0\",\"method\":\"notifications/message\",\"params\":{{}}}}\r\n\r\n{ping}data: {response}\r\n\r\n").into_bytes())
        } else {
            (
                200,
                format!("{session}Content-Type: application/json\r\n"),
                response.to_string().into_bytes(),
            )
        }
    })
}
fn managed_flow(sse: bool) {
    let server = managed_fixture(sse);
    let runtime = runtime::new_runtime();
    let params = json!({"url":server.url,"tool":"image","arguments":{}});
    let context = runtime::context(&params);
    let first = mcp_call(&runtime, &context, &params, &Control::default()).unwrap();
    assert_eq!(first["content"][0]["type"], "image");
    assert_eq!(first["content"][0]["data"], "aGVsbG8=");
    assert_eq!(first["structuredContent"], json!({"count":1}));
    assert_eq!(
        first["details"]["mcpResult"]["structuredContent"]["count"],
        1
    );
    let second = mcp_call(&runtime, &context, &params, &Control::default()).unwrap();
    assert_eq!(
        second["details"]["mcpResult"]["structuredContent"]["count"],
        2
    );
    let error = mcp_call(
        &runtime,
        &context,
        &json!({"url":server.url,"tool":"fail"}),
        &Control::default(),
    )
    .unwrap_err();
    assert!(
        error.contains("failed intentionally"),
        "{error}; seen={:?}",
        server.seen.lock().unwrap()
    );
    let discovery = mcp_list(
        &runtime,
        &context,
        &json!({"url":server.url,"tools":["image"]}),
        &Control::default(),
    )
    .unwrap_or_else(|e| panic!("{e}; seen={:?}", server.seen.lock().unwrap()));
    let discovery: Value =
        serde_json::from_str(discovery["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(
        discovery["tools"][0]["inputSchema"],
        json!({"type":"object"})
    );
    mcp_list(
        &runtime,
        &context,
        &json!({"url":server.url,"action":"close"}),
        &Control::default(),
    )
    .unwrap();
    let seen = server.seen.lock().unwrap();
    let (_, _, initialize) = seen
        .iter()
        .find(|(_, _, value)| value["method"] == "initialize")
        .unwrap();
    assert_eq!(
        initialize["params"]["clientInfo"],
        json!({"name":"rpi-mcp-adapter","version":env!("CARGO_PKG_VERSION")})
    );
    let user_agent = format!("user-agent: rpi-mcp-adapter/{}", env!("CARGO_PKG_VERSION"));
    assert!(seen
        .iter()
        .all(|(_, headers, _)| headers.contains(&user_agent)));
    assert_eq!(
        seen.iter()
            .filter(|(_, _, v)| v["method"] == "initialize")
            .count(),
        1
    );
    assert_eq!(
        seen.iter()
            .filter(|(_, _, v)| v["method"] == "notifications/initialized")
            .count(),
        1
    );
    assert!(seen.iter().any(|(head, _, _)| head.starts_with("DELETE")));
}

#[test]
fn image_rejection_does_not_retry_or_retire_the_connection() {
    let server = managed_fixture(false);
    let runtime = runtime::new_runtime();
    let mut params = json!({"url":server.url,"tool":"image","arguments":{"many":true}});
    let context = runtime::context(&params);
    let call = |params: &Value| mcp_call(&runtime, &context, params, &Control::default());
    assert!(call(&params).unwrap_err().contains("fewer images"));
    params["arguments"] = json!({});
    assert_eq!(call(&params).unwrap()["structuredContent"]["count"], 2);
    let seen = server.seen.lock().unwrap();
    assert_eq!(
        seen.iter()
            .filter(|(_, _, request)| request["method"] == "initialize")
            .count(),
        1
    );
}

#[test]
fn managed_json_lifecycle_and_native_images() {
    managed_flow(false);
}
#[test]
fn managed_sse_lifecycle_ping_and_native_images() {
    managed_flow(true);
}

#[test]
fn http_cancellation_interrupts_waiting_for_headers() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    let control = Control::default();
    let cancel = control.clone();
    let worker = std::thread::spawn(move || {
        crate::mcp_request(
            &json!({"url":url,"method":"tools/list","timeoutSeconds":60}),
            &control,
        )
    });
    let (_stream, _) = listener.accept().unwrap();
    // No response headers; the TCP connection stays open.
    let start = Instant::now();
    cancel.cancel();
    assert!(worker.join().unwrap().unwrap_err().contains("cancelled"));
    assert!(start.elapsed() < Duration::from_secs(1));
}
#[test]
fn mismatched_json_response_id_is_rejected() {
    let server = Server::start(|_, _, _| {
        (
            200,
            "Content-Type: application/json\r\n".into(),
            br#"{"jsonrpc":"2.0","id":999,"result":{}}"#.to_vec(),
        )
    });
    assert!(crate::mcp_request(
        &json!({"url":server.url,"method":"test"}),
        &Control::default()
    )
    .unwrap_err()
    .contains("ID"));
}
#[test]
fn expired_session_is_reinitialized_without_replaying_tool() {
    let initializes = Mutex::new(0);
    let calls = Mutex::new(0);
    let server = Server::start(move |head, _, request| {
        if head.starts_with("DELETE") || request["method"] == "notifications/initialized" {
            return (202, String::new(), vec![]);
        }
        let method = request["method"].as_str().unwrap();
        let result = match method {
            "initialize" => {
                *initializes.lock().unwrap() += 1;
                json!({"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"fixture","version":"1"}})
            }
            "tools/list" => json!({"tools":[{"name":"tool","inputSchema":{"type":"object"}}]}),
            "tools/call" => {
                let mut calls = calls.lock().unwrap();
                *calls += 1;
                if *calls == 1 {
                    return (404, String::new(), vec![]);
                }
                json!({"content":[{"type":"text","text":"ok"}]})
            }
            _ => panic!("{method}"),
        };
        let session = if method == "initialize" {
            "Mcp-Session-Id: expiring\r\n"
        } else {
            ""
        };
        (
            200,
            format!("{session}Content-Type: application/json\r\n"),
            json!({"jsonrpc":"2.0","id":request["id"],"result":result})
                .to_string()
                .into_bytes(),
        )
    });
    let runtime = runtime::new_runtime();
    let params = json!({"url":server.url,"tool":"tool"});
    let context = runtime::context(&params);
    assert!(mcp_call(&runtime, &context, &params, &Control::default())
        .unwrap_err()
        .contains("expired"));
    assert!(mcp_call(&runtime, &context, &params, &Control::default()).is_ok());
    mcp_list(
        &runtime,
        &context,
        &json!({"url":server.url,"action":"close"}),
        &Control::default(),
    )
    .unwrap();
    let seen = server.seen.lock().unwrap();
    assert_eq!(
        seen.iter()
            .filter(|(_, _, v)| v["method"] == "tools/call")
            .count(),
        2
    );
    assert_eq!(
        seen.iter()
            .filter(|(_, _, v)| v["method"] == "initialize")
            .count(),
        2
    );
}

#[test]
fn probe_page_deadline_includes_http_cleanup() {
    let slow = Duration::from_millis(1_250);
    let fixtures: Vec<_> = (0..3)
        .map(|_| managed_fixture_with_delays(false, Duration::ZERO, slow))
        .chain(std::iter::once_with(|| {
            managed_fixture_with_delays(false, slow, slow)
        }))
        .collect();
    let servers: serde_json::Map<_, _> = fixtures
        .iter()
        .enumerate()
        .map(|(index, fixture)| (format!("server{index}"), json!({"url":fixture.url})))
        .collect();
    let config = std::env::temp_dir().join(format!("mcp-http-probe-{}.json", std::process::id()));
    std::fs::write(&config, json!({"mcpServers":servers}).to_string()).unwrap();
    let runtime = runtime::new_runtime();
    let params = json!({"configPath":config,"probe":true,"timeoutSeconds":1});
    let start = Instant::now();
    let result = mcp_list(
        &runtime,
        &runtime::context(&params),
        &params,
        &Control::default(),
    );
    let elapsed = start.elapsed();
    std::fs::remove_file(config).unwrap();
    assert!(elapsed < Duration::from_millis(1_250), "{elapsed:?}");
    let result: Value =
        serde_json::from_str(result.unwrap()["content"][0]["text"].as_str().unwrap()).unwrap();
    let servers = result["servers"].as_array().unwrap();
    assert_eq!(servers.len(), 4);
    for (server, fixture) in servers[..3].iter().zip(&fixtures) {
        assert_eq!(server["status"], "ready");
        assert!(fixture
            .seen
            .lock()
            .unwrap()
            .iter()
            .any(|(head, _, _)| head.starts_with("DELETE")));
    }
    assert_eq!(servers[3]["status"], "failed");
    assert!(servers[3]["error"]
        .as_str()
        .unwrap()
        .contains("MCP probe timed out"));
}

#[test]
fn forget_matches_discovery_for_equivalent_urls() {
    let fixture = managed_fixture(false);
    let runtime = runtime::new_runtime();
    let noncanonical =
        fixture
            .url
            .replacen("http://", "HTTP://", 1)
            .replacen("/mcp", "/segments/../mcp", 1);
    let params = json!({"url":noncanonical,"tools":["image"],"retainSchemaTurns":20});
    let control = Control::default();
    let discovered = mcp_list(&runtime, &runtime::context(&params), &params, &control).unwrap();
    let forgot = mcp_forget(&json!({"url":fixture.url}), &control).unwrap();
    assert_eq!(
        discovered["details"]["rpi.providerContext"]["target"],
        fixture.url
    );
    assert_eq!(
        discovered["details"]["rpi.providerContext"]["target"],
        forgot["details"]["rpi.providerContext"]["target"]
    );
}

#[test]
fn direct_http_catalog_tracks_policy_and_rejects_retired_connections() {
    let fixture = managed_fixture(true);
    let config = std::env::temp_dir().join(format!("mcp-direct-http-{}.json", std::process::id()));
    let write = |exposure: &str| {
        std::fs::write(
            &config,
            json!({"mcpServers":{"remote":{
                "url":fixture.url, "exposure":exposure, "toolPolicy":{"deny":["fail"]}
            }}})
            .to_string(),
        )
        .unwrap();
    };
    write("direct");
    let runtime = runtime::new_runtime();
    let mut params = json!({"configPath":config,"server":"remote","arguments":{}});
    let context = runtime::context(&params);
    let control = Control::default();
    assert!(runtime
        .direct_catalog(&context, &params, &control)
        .unwrap()
        .is_none());
    assert!(fixture.seen.lock().unwrap().is_empty());
    runtime.list(&context, &params, &control).unwrap();
    let (lease, tools) = runtime
        .direct_catalog(&context, &params, &control)
        .unwrap()
        .unwrap();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].name, "image");
    let call = |p: &Value| {
        runtime.call_direct(
            &context,
            p,
            &control,
            &lease,
            &tools[0],
            &mut |_, _| unreachable!(),
        )
    };
    assert_eq!(call(&params).unwrap()["structuredContent"]["count"], 1);
    write("hidden");
    assert!(call(&params).is_err());
    assert!(runtime
        .direct_catalog(&context, &params, &control)
        .unwrap()
        .is_none());
    write("direct");
    params["action"] = json!("close");
    runtime.list(&context, &params, &control).unwrap();
    assert!(lease.changed());
    params["action"] = json!("list");
    assert!(call(&params).is_err());
    runtime.list(&context, &params, &control).unwrap();
    let (new, _) = runtime
        .direct_catalog(&context, &params, &control)
        .unwrap()
        .unwrap();
    assert!(!new.same_connection(&lease));
    assert!(call(&params).is_err());
    runtime.shutdown_connections();
    assert_eq!(
        fixture
            .seen
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, _, v)| v["method"] == "tools/call")
            .count(),
        1
    );
    std::fs::remove_file(config).unwrap();
}

#[test]
fn automatic_http_discovery_pins_the_opt_in_and_only_lists_tools() {
    let fixture = managed_fixture(true);
    let file = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("mcp-autostart-{}.json", std::process::id()));
    let server = json!({"url":fixture.url,"autoDiscover":true,"exposure":"deferred","toolPolicy":{"deny":["fail"]}});
    let runtime = runtime::new_runtime();
    let context = runtime::context(&json!({}));
    let discover = |expected: &Value| {
        runtime.discover_automatic(&context, &file, "demo", expected, &Control::default())
    };
    for (field, value) in [
        ("autoDiscover", json!(false)),
        ("enabled", json!(false)),
        ("exposure", json!("hidden")),
        ("autoDiscover", json!("true")),
    ] {
        let mut disabled = server.clone();
        disabled[field] = value;
        std::fs::write(&file, json!({"mcpServers":{"demo":disabled}}).to_string()).unwrap();
        assert!(discover(&disabled).is_err());
        assert!(discover(&server).is_err());
    }
    assert!(fixture.seen.lock().unwrap().is_empty());
    std::fs::write(&file, json!({"mcpServers":{"demo":server}}).to_string()).unwrap();
    discover(&server).unwrap();
    let (lease, items) = runtime
        .direct_catalog(
            &context,
            &json!({"configPath":file,"server":"demo"}),
            &Control::default(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].name, "image");
    std::fs::remove_file(&file).unwrap();
    runtime.close_catalog(&context, &file, "demo").unwrap();
    assert!(lease.changed());
    assert!(!fixture
        .seen
        .lock()
        .unwrap()
        .iter()
        .any(|(_, _, r)| r["method"] == "tools/call"));
}

// The callback can block a list or send a list_changed notification before
// its response. Both happen while the runtime owns the connection lock.
fn live_fixture(list: impl Fn() -> (Value, bool) + Send + 'static) -> Server {
    Server::start(move |_, _, request| {
        let (result, changed) = match request["method"].as_str() {
            Some("initialize") => (
                json!({"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"fixture","version":"1"}}),
                false,
            ),
            Some("tools/list") => list(),
            Some("tools/call") => (json!({"content":[]}), false),
            _ => return (202, String::new(), vec![]),
        };
        let response = json!({"jsonrpc":"2.0","id":request["id"],"result":result});
        let change = if changed {
            "data: {\"jsonrpc\":\"2.0\",\"method\":\"notifications/tools/list_changed\"}\r\n\r\n"
        } else {
            ""
        };
        (
            200,
            "Content-Type: text/event-stream\r\n".into(),
            format!("{change}data: {response}\r\n\r\n").into_bytes(),
        )
    })
}

#[test]
fn queued_live_call_rechecks_policy_and_connection_settings_before_sending() {
    use std::sync::mpsc;
    let (entered, waiting) = mpsc::channel();
    let (release, resume) = mpsc::channel();
    let fixture = live_fixture(move || {
        entered.send(()).unwrap();
        resume.recv_timeout(Duration::from_secs(5)).unwrap();
        (
            json!({"tools":[{"name":"echo","inputSchema":{"type":"object"}}]}),
            false,
        )
    });
    let config = std::env::temp_dir().join(format!("mcp-queued-{}.json", std::process::id()));
    let params = json!({"configPath":config,"server":"demo","arguments":{}});
    let context = runtime::context(&params);
    let allowed = json!({"url":fixture.url,"exposure":"direct"});
    let write = |server: &Value| {
        std::fs::write(&config, json!({"mcpServers":{"demo":server}}).to_string()).unwrap()
    };
    for (field, value, error) in [
        (
            "toolPolicy",
            json!({"deny":["echo"]}),
            "denied by toolPolicy",
        ),
        (
            "headers",
            json!({"X-Generation":"new"}),
            "configuration changed",
        ),
    ] {
        write(&allowed);
        let runtime = runtime::new_runtime();
        let list = || {
            runtime
                .list(&context, &params, &Control::default())
                .unwrap()
        };
        release.send(()).unwrap();
        list();
        waiting.recv().unwrap();
        let (lease, tools) = runtime
            .direct_catalog(&context, &params, &Control::default())
            .unwrap()
            .unwrap();
        let control = Control::default();
        std::thread::scope(|scope| {
            let held = scope.spawn(list);
            waiting.recv_timeout(Duration::from_secs(3)).unwrap();
            let queued = scope.spawn(|| {
                runtime.call_direct(
                    &context,
                    &params,
                    &control,
                    &lease,
                    &tools[0],
                    &mut |_, _| unreachable!(),
                )
            });
            // with_session_access links the control only after resolving the
            // initial config. Wait for that point instead of guessing a delay.
            let end = Instant::now() + Duration::from_secs(3);
            while Arc::strong_count(&control.0) == 1 {
                assert!(Instant::now() < end);
                std::thread::sleep(Duration::from_millis(1));
            }
            let mut changed = allowed.clone();
            changed[field] = value;
            write(&changed);
            release.send(()).unwrap();
            held.join().unwrap();
            assert!(queued.join().unwrap().unwrap_err().contains(error));
        });
    }
    assert!(!fixture
        .seen
        .lock()
        .unwrap()
        .iter()
        .any(|(_, _, request)| request["method"] == "tools/call"));
    std::fs::remove_file(config).unwrap();
}

#[test]
fn dirty_live_catalog_shares_one_deadline_across_pages() {
    let page = std::sync::atomic::AtomicUsize::new(0);
    let fixture = live_fixture(move || {
        let index = page.fetch_add(1, Ordering::Relaxed);
        if index == 0 {
            return (json!({"tools":[]}), true);
        }
        std::thread::sleep(Duration::from_millis(400));
        let mut result = json!({"tools":[]});
        if index < 5 {
            result["nextCursor"] = json!(index.to_string());
        }
        (result, false)
    });
    let config = std::env::temp_dir().join(format!("mcp-dirty-{}.json", std::process::id()));
    std::fs::write(
        &config,
        json!({"mcpServers":{"demo":{"url":fixture.url,"timeout":1,"exposure":"direct"}}})
            .to_string(),
    )
    .unwrap();
    let params = json!({"configPath":config,"server":"demo"});
    let context = runtime::context(&params);
    let runtime = runtime::new_runtime();
    let control = Control::default();
    runtime.list(&context, &params, &control).unwrap();
    let error = runtime
        .direct_catalog(&context, &params, &control)
        .err()
        .unwrap();
    assert!(error.contains("timed out"), "{error}");
    let requests = fixture
        .seen
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, _, request)| request["method"] == "tools/list")
        .count();
    assert!((3..=4).contains(&requests), "{requests}");
    std::fs::remove_file(config).unwrap();
}
