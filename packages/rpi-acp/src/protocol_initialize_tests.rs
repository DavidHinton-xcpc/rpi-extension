//! `initialize` version negotiation through the production dispatcher.
use super::*;
use rpi_plugin_sdk::stdio::InputLine;
use std::time::Duration;
use tokio::io::{BufReader, DuplexStream, Lines};
use tokio::sync::{mpsc, watch};

fn poll(rx: &mut mpsc::UnboundedReceiver<String>) -> std::io::Result<InputLine> {
    Ok(match rx.try_recv() {
        Ok(line) => InputLine::Line(line),
        Err(mpsc::error::TryRecvError::Empty) => InputLine::Pending,
        Err(mpsc::error::TryRecvError::Disconnected) => InputLine::Eof,
    })
}

fn initialize(id: u64, params: Value) -> String {
    json!({"jsonrpc":"2.0","id":id,"method":"initialize","params":params}).to_string()
}

async fn next(lines: &mut Lines<BufReader<DuplexStream>>) -> Value {
    serde_json::from_str(
        &tokio::time::timeout(Duration::from_secs(3), lines.next_line())
            .await
            .expect("dispatcher output stalled")
            .unwrap()
            .expect("dispatcher output closed"),
    )
    .unwrap()
}

/// The protocol has the client send the highest version it supports, and an
/// agent that does not speak it must answer with the version it does speak.
/// A client that advertises a newer protocol therefore negotiates down to v1
/// instead of being refused; a missing, zero or non-integer version stays a
/// protocol error. `initialize` needs no native host.
#[tokio::test]
async fn initialize_negotiates_newer_clients_down_to_v1() {
    let (out, peer) = tokio::io::duplex(64 * 1024);
    let writer = Arc::new(Writer::with_output(out));
    let mut lines = BufReader::new(peer).lines();
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (_stop_tx, stop) = watch::channel(false);

    tx.send(initialize(1, json!({"protocolVersion": 1})))
        .unwrap();
    tx.send(initialize(
        2,
        json!({
            "protocolVersion": 2,
            "info": {"name": "fixture", "version": "0.0.0"},
            "capabilities": {},
            "clientCapabilities": {
                "fs": {"readTextFile": false, "writeTextFile": false},
                "terminal": false,
                "subagents": {},
            },
            "clientInfo": {"name": "fixture", "version": "0.0.0"},
        }),
    ))
    .unwrap();
    tx.send(initialize(3, json!({"protocolVersion": 999})))
        .unwrap();
    tx.send(initialize(4, json!({"protocolVersion": 0})))
        .unwrap();
    tx.send(initialize(5, json!({"clientCapabilities": {}})))
        .unwrap();
    tx.send(initialize(6, json!({"protocolVersion": "1"})))
        .unwrap();
    drop(tx);

    let server = run_connection(stop, || poll(&mut rx), None, writer, Err("unused".into()));
    let client = async {
        for id in 1..=3 {
            let response = next(&mut lines).await;
            assert_eq!(response["id"], id, "{response}");
            assert_eq!(response["result"]["protocolVersion"], 1, "{response}");
            assert!(response.get("error").is_none(), "{response}");
        }
        for id in 4..=6 {
            let response = next(&mut lines).await;
            assert_eq!(response["id"], id, "{response}");
            assert_eq!(response["error"]["code"], -32602, "{response}");
        }
    };
    assert_eq!(tokio::join!(server, client).0, 0);
}
