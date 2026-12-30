#![forbid(unsafe_code)]
// The SDK's `export_plugin!` macro expands to a raw-pointer entrypoint and
// clippy attributes the generated deref here; the ABI signature is fixed.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

mod server;
pub mod tls;
pub mod transport;

use rpi_plugin_sdk::{
    EventTag, FreeStringFn, RuntimeActionFn, RuntimeActionId, StablePluginEvent, StbString,
    StbStringRef,
};
use serde_json::{json, Value};
use server::{generate_token, run_server};
use std::sync::atomic::{AtomicPtr, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::Duration;
use transport::{TcpTransport, WebSocketTransport};

// ── Data ──────────────────────────────────────────────────────────────────────

// CLI listeners live until SessionShutdown. Their owning threads stop the
// children on the same runtime that started them.
struct Listener {
    stop: mpsc::Sender<()>,
    stopped: mpsc::Receiver<()>,
}

static LISTENERS: Mutex<Vec<Listener>> = Mutex::new(Vec::new());

// The host's `runtime_action` entry point + its opaque `user_data` (the host's
// `ActionBridge`), copied OUT of the vtable during `register`. The vtable is the
// host's to own — we must not retain the `api` pointer (that is a
// use-after-free: the host builds it on the register stack). `GetCliFlag` needs
// both the entry point and the `user_data`.
static RUNTIME_ACTION: OnceLock<RuntimeActionFn> = OnceLock::new();
static RUNTIME_USER_DATA: AtomicPtr<std::ffi::c_void> = AtomicPtr::new(std::ptr::null_mut());
// The host's `free_string`, for reclaiming host-produced `out` strings.
static HOST_FREE_STRING: OnceLock<FreeStringFn> = OnceLock::new();

/// Call the host's `GetCliFlag` runtime action to read a parsed CLI flag value.
fn get_cli_flag(name: &str) -> Option<Value> {
    let runtime_action = *RUNTIME_ACTION.get()?;
    let user_data = RUNTIME_USER_DATA.load(Ordering::Acquire);
    if user_data.is_null() {
        return None;
    }

    let args = json!({"name": name});
    let args_str = args.to_string();
    let args_ref = StbStringRef::from_str(&args_str);
    let mut out = StbString::empty();

    let rc = runtime_action(
        RuntimeActionId::GetCliFlag as u32,
        args_ref,
        &mut out,
        user_data,
    );

    // The host may have produced `out` even on an error path; reclaim it via the
    // host's free so we don't leak the host allocation.
    let free = HOST_FREE_STRING.get().copied();
    let result_str = rpi_plugin_sdk::stb_take!(out, free);
    if rc != 0 {
        return None;
    }
    let result: Value = serde_json::from_str(&result_str).ok()?;
    result.get("value").cloned()
}

fn optional_string(params: &Value, key: &str) -> Result<Option<String>, String> {
    match params.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if !s.trim().is_empty() => Ok(Some(s.clone())),
        Some(Value::String(_)) => Err(format!("{key} must not be empty")),
        Some(_) => Err(format!("{key} must be a string")),
    }
}

// ── Server lifecycle ──────────────────────────────────────────────────────────

/// How often rotated `wss` material is checked for.
const TLS_RELOAD_INTERVAL: Duration = Duration::from_secs(10);

/// Validate `wss` credentials before any listener starts, and keep the paths so
/// the running listener can pick up rotation.
fn rpi_tls_files(
    cert: String,
    key: String,
    client_ca: Option<String>,
) -> Result<(tls::TlsFiles, Arc<tokio_rustls::rustls::ServerConfig>), String> {
    let mut files = tls::TlsFiles::new(cert, key);
    if let Some(ca) = client_ca {
        files = files.with_client_ca(ca);
    }
    let config = files.load()?;
    Ok((files, config))
}

fn do_start(params: &Value) -> Result<String, String> {
    let bind_addr = optional_string(params, "bind")?.unwrap_or_else(|| "127.0.0.1".into());
    let port: u16 = match params.get("port") {
        Some(Value::Number(n)) => n
            .as_u64()
            .and_then(|n| u16::try_from(n).ok())
            .ok_or("port must be an integer 0–65535")?,
        None => 9800,
        Some(_) => return Err("port must be an integer".into()),
    };

    // Wire transport: TCP JSONL (default), WebSocket, or WebSocket over TLS.
    let transport_name: &'static str = match params.get("transport") {
        None | Some(Value::Null) => "tcp",
        Some(Value::String(name)) if name.eq_ignore_ascii_case("tcp") => "tcp",
        Some(Value::String(name)) if name.eq_ignore_ascii_case("ws") => "ws",
        Some(Value::String(name)) if name.eq_ignore_ascii_case("wss") => "wss",
        Some(Value::String(other)) => {
            return Err(format!(
                "transport must be \"tcp\", \"ws\" or \"wss\" (got {other})"
            ))
        }
        Some(_) => return Err("transport must be a string".into()),
    };

    // `wss` terminates TLS with an operator-supplied certificate; `ws`/`tcp` must
    // not silently ignore TLS files.
    let tls = match (
        transport_name,
        optional_string(params, "tlsCert")?,
        optional_string(params, "tlsKey")?,
        optional_string(params, "tlsClientCa")?,
    ) {
        ("wss", Some(cert), Some(key), client_ca) => Some(rpi_tls_files(cert, key, client_ca)?),
        ("wss", _, _, _) => return Err("transport wss requires both tlsCert and tlsKey".into()),
        (_, None, None, None) => None,
        (_, _, _, _) => {
            return Err("tlsCert/tlsKey/tlsClientCa are only valid with transport wss".into())
        }
    };

    let executable =
        std::env::current_exe().map_err(|e| format!("failed to locate rpi executable: {e}"))?;
    let args = vec!["--mode".into(), "rpc".into()];
    let no_token = params
        .get("noToken")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let token = if no_token {
        // Authentication disabled: any client may connect (trusted local use).
        String::new()
    } else {
        params
            .get("token")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .filter(|t| !t.is_empty())
            .unwrap_or_else(generate_token)
    };

    let (ready_tx, ready_rx) = mpsc::channel();
    let (stop, stopping) = mpsc::channel();
    let (done, stopped) = mpsc::channel();
    thread::spawn(move || {
        let runtime = match tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .worker_threads(2)
            .build()
        {
            Ok(r) => r,
            Err(e) => {
                let _ = ready_tx.send(Err(format!("failed to create runtime: {e}")));
                return;
            }
        };

        let result = runtime.block_on(async {
            if transport_name == "wss" {
                let (files, config) = tls.expect("wss transport requires TLS files");
                run_server(
                    Arc::new(WebSocketTransport::with_tls_rotation(
                        files,
                        config,
                        TLS_RELOAD_INTERVAL,
                    )),
                    transport_name,
                    &bind_addr,
                    port,
                    token,
                    executable,
                    args,
                )
                .await
            } else if transport_name == "ws" {
                run_server(
                    Arc::new(WebSocketTransport::new()),
                    transport_name,
                    &bind_addr,
                    port,
                    token,
                    executable,
                    args,
                )
                .await
            } else {
                run_server(
                    Arc::new(TcpTransport::new()),
                    transport_name,
                    &bind_addr,
                    port,
                    token,
                    executable,
                    args,
                )
                .await
            }
        });

        let server = match result {
            Ok(server) => server,
            Err(error) => {
                let _ = ready_tx.send(Err(error));
                return;
            }
        };
        let info = json!({
            "id": server.id,
            "address": server.address,
            "state": "running",
            "protocol": "jsonl",
            "transport": server.transport,
        });
        if ready_tx.send(Ok(info.to_string())).is_ok() {
            // A startup timeout also drops the sender and releases the listener.
            let _ = stopping.recv();
        }
        let _ = runtime.block_on(server.stop());
        drop(runtime);
        let _ = done.send(());
    });

    let info = ready_rx
        .recv_timeout(Duration::from_secs(10))
        .map_err(|_| "timed out waiting for server startup")??;
    LISTENERS
        .lock()
        .map_err(|_| "server registry poisoned")?
        .push(Listener { stop, stopped });
    Ok(info)
}

fn stop_all_servers() {
    let listeners = std::mem::take(&mut *LISTENERS.lock().unwrap_or_else(|e| e.into_inner()));
    for listener in listeners {
        let _ = listener.stop.send(());
        if listener
            .stopped
            .recv_timeout(Duration::from_secs(5))
            .is_err()
        {
            eprintln!("[rpi-server] listener shutdown was not confirmed");
        }
    }
}

extern "C" fn on_session_shutdown(event: StablePluginEvent, _: *mut std::ffi::c_void) -> i32 {
    if event.tag == EventTag::SessionShutdown {
        stop_all_servers();
    }
    0
}

/// Whether a `GetCliFlag` result means the switch is ON. `GetCliFlag` yields
/// `true` for a bare `--flag`, a string when `--flag=v`, and `null` when unset.
fn flag_is_on(value: Option<&Value>) -> bool {
    match value {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => !s.is_empty() && !s.eq_ignore_ascii_case("false"),
        _ => false,
    }
}

/// On SessionStart, check if --server CLI flag was passed and auto-start the TCP server.
extern "C" fn on_session_start(event: StablePluginEvent, _: *mut std::ffi::c_void) -> i32 {
    if event.tag != EventTag::SessionStart {
        return 0;
    }

    // Check if --server flag was passed. `GetCliFlag` returns `{"value": null}`
    // for an *unset* flag, so a bare `is_none()` would wrongly treat that as
    // present — require an explicit truthy value.
    if !flag_is_on(get_cli_flag("server").as_ref()) {
        return 0;
    }

    // Read optional --port flag (default 9800)
    let port: u16 = match get_cli_flag("port") {
        Some(Value::Number(n)) => n
            .as_u64()
            .and_then(|n| u16::try_from(n).ok())
            .unwrap_or(9800),
        Some(Value::String(s)) => s.parse().unwrap_or(9800),
        _ => 9800,
    };

    // Read optional --bind flag (default 127.0.0.1)
    let bind = match get_cli_flag("bind") {
        Some(Value::String(s)) if !s.is_empty() => s,
        _ => "127.0.0.1".to_string(),
    };

    // `--server-ws` serves the same JSON-RPC frames over WebSocket instead of
    // TCP JSONL; adding both TLS paths upgrades it to `wss`.
    let websocket = flag_is_on(get_cli_flag("server-ws").as_ref());
    let tls_cert = match get_cli_flag("server-tls-cert") {
        Some(Value::String(value)) if !value.is_empty() => Some(value),
        _ => None,
    };
    let tls_key = match get_cli_flag("server-tls-key") {
        Some(Value::String(value)) if !value.is_empty() => Some(value),
        _ => None,
    };
    let tls_client_ca = match get_cli_flag("server-tls-client-ca") {
        Some(Value::String(value)) if !value.is_empty() => Some(value),
        _ => None,
    };
    let has_tls = tls_cert.is_some() || tls_key.is_some() || tls_client_ca.is_some();
    let transport = match (websocket, has_tls) {
        (true, true) => "wss",
        (true, false) => "ws",
        (false, true) => {
            eprintln!("[rpi-server] --server-tls-cert/--server-tls-key need --server-ws");
            return 0;
        }
        (false, false) => "tcp",
    };
    eprintln!("[rpi-server] --server detected, starting {transport} server on {bind}:{port}");

    let token = match get_cli_flag("token") {
        Some(Value::String(s)) if !s.is_empty() => Some(s),
        _ => None,
    };
    let no_token = flag_is_on(get_cli_flag("no-token").as_ref());

    let params = json!({
        "bind": bind,
        "port": port,
        "token": token,
        "noToken": no_token,
        "transport": transport,
        "tlsCert": tls_cert,
        "tlsKey": tls_key,
        "tlsClientCa": tls_client_ca,
    });

    match do_start(&params) {
        Ok(info) => eprintln!("[rpi-server] {transport} server started: {info}"),
        Err(e) => eprintln!("[rpi-server] failed to start: {e}"),
    }

    0
}

// ── Plugin entry ──────────────────────────────────────────────────────────────
rpi_plugin_sdk::export_plugin!(|api| {
    // Copy the host function pointers/handles OUT of the vtable during
    // register — the `api` pointer is only valid for this call.
    let _ = RUNTIME_ACTION.set(api.runtime_action);
    RUNTIME_USER_DATA.store(api.user_data, Ordering::Release);
    let _ = HOST_FREE_STRING.set(api.free_string);
    if let Some(register_flag) = api.register_flag {
        for (name, description) in [
            (
                "server-ws",
                "Serve --server over WebSocket instead of TCP JSONL",
            ),
            (
                "server-tls-cert",
                "PEM certificate chain for --server-ws (implies wss)",
            ),
            (
                "server-tls-key",
                "PEM private key matching --server-tls-cert",
            ),
            (
                "server-tls-client-ca",
                "Require client certificates signed by this PEM CA (mTLS)",
            ),
        ] {
            let _ = register_flag(
                StbStringRef::from_str(name),
                StbStringRef::from_str(description),
            );
        }
    }

    // CLI listeners need both lifecycle callbacks.
    if let Some(register) = api.register_event_handler {
        let rc = register(
            EventTag::SessionShutdown,
            on_session_shutdown,
            std::ptr::null_mut(),
        );
        if rc != 0 {
            return rc;
        }
        return register(
            EventTag::SessionStart,
            on_session_start,
            std::ptr::null_mut(),
        );
    }
    0
});

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_listener_requires_an_explicit_flag() {
        for value in [None, Some(json!(null)), Some(json!(false))] {
            assert!(!flag_is_on(value.as_ref()));
        }
        assert!(flag_is_on(Some(&json!(true))));
    }

    #[test]
    fn cli_rejects_incomplete_or_misplaced_tls_options_before_binding() {
        for params in [
            json!({"transport":"wss", "tlsCert":"cert.pem"}),
            json!({"transport":"wss", "tlsKey":"key.pem"}),
            json!({"transport":"ws", "tlsClientCa":"ca.pem"}),
            json!({"transport":"tcp", "tlsCert":"cert.pem"}),
        ] {
            assert!(do_start(&params).unwrap_err().contains("wss"));
        }
    }

    #[test]
    fn session_shutdown_releases_the_cli_listener() {
        let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = probe.local_addr().unwrap();
        drop(probe);
        let info = do_start(&json!({"port":address.port(),"token":"fixture"})).unwrap();
        assert!(!info.contains("fixture"));
        assert!(do_start(&json!({"port":address.port()})).is_err());
        stop_all_servers();
        std::net::TcpListener::bind(address).expect("listener released");
    }

    #[test]
    fn generate_token_is_32_hex_chars() {
        let t = generate_token();
        assert_eq!(t.len(), 32);
        assert!(t.chars().all(|c| c.is_ascii_hexdigit()));
    }
}
