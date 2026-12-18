//! `_rpi/steer` through the production ACP dispatcher: the arm must read `sessionId` and find the session.
use super::protocol_configuration_dispatch_tests::poll;
use super::*;
use rpi_extcore::host::HostSession;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};

#[tokio::test]
async fn steer_request_is_routed_by_session_id() {
    let (stdin, commands) = tokio::io::duplex(8192);
    let (host, events) = HostSession::test_connection_with_ready(
        stdin,
        64,
        json!({"type":"ready","protocol":"rpi","supportedCommands":[],"semantics":{"executionLifecycle":"correlated-v1","promptStreamingBehavior":"v1","promptRequireActive":"v1"}}),
    );
    let session = Session::attach_for_test(host.clone()).await.unwrap();
    let sessions = Arc::new(Mutex::new(HashMap::from([("known".to_string(), session)])));
    let (input, mut requests_in) = tokio::sync::mpsc::unbounded_channel::<String>();
    let (output, peer) = tokio::io::duplex(65536);
    let writer = Arc::new(Writer::with_output(output));
    let mut frames = BufReader::new(peer).lines();
    let mut native = BufReader::new(commands).lines();
    let (stop_tx, stop) = watch::channel(false);
    let server = run_connection_with_sessions(
        stop,
        || poll(&mut requests_in),
        None,
        writer,
        Err("unused session list root".into()),
        sessions,
    );
    let scenario = async {
        let mut ask = async |id: u64, params: Value| {
            input
                .send(
                    json!({"jsonrpc":"2.0","id":id,"method":"_rpi/steer","params":params})
                        .to_string(),
                )
                .unwrap();
            let line = tokio::time::timeout(Duration::from_secs(2), frames.next_line())
                .await
                .expect("dispatcher output timed out")
                .unwrap()
                .expect("dispatcher output closed");
            serde_json::from_str::<Value>(&line).unwrap()
        };
        let prompt = json!([{"type":"text","text":"also BANANA"}]);
        // A known session with no running turn is found by `sessionId` and refused by the session itself.
        let refused = ask(1, json!({"sessionId":"known","prompt":prompt})).await;
        assert_eq!(refused["id"], 1);
        assert_eq!(refused["error"]["code"], -32603);
        assert_eq!(refused["error"]["message"], "no running execution to steer");
        // Another id, and no id at all, never reach a session.
        let unknown = ask(2, json!({"sessionId":"other","prompt":prompt})).await;
        assert_eq!(unknown["error"]["code"], -32602);
        assert_eq!(unknown["error"]["message"], "unknown sessionId");
        let missing = ask(3, json!({"prompt":prompt})).await;
        assert_eq!(missing["error"]["message"], "unknown sessionId");
        // Nothing was ever sent to the native process.
        assert!(
            tokio::time::timeout(Duration::from_millis(40), native.next_line())
                .await
                .is_err()
        );
        let _run = host.begin_prompt("in flight".into()).await.unwrap();
        let started: Value =
            serde_json::from_str(&native.next_line().await.unwrap().unwrap()).unwrap();
        assert_eq!(started["message"], "in flight");
        input.send(json!({"jsonrpc":"2.0","id":4,"method":"_rpi/steer","params":{"sessionId":"known","prompt":prompt}}).to_string()).unwrap();
        let queued: Value =
            serde_json::from_str(&native.next_line().await.unwrap().unwrap()).unwrap();
        assert_eq!(queued["requireActive"], true);
        // The dispatcher must still answer another request while the native
        // receipt is pending, including one it rejects before reaching a host.
        let other = ask(5, json!({"sessionId":"other","prompt":prompt})).await;
        assert_eq!(other["id"], 5);
        events.send(json!({"type":"response","id":queued["id"],"success":false,"error":"no active run to steer"})).unwrap();
        let rejected: Value =
            serde_json::from_str(&frames.next_line().await.unwrap().unwrap()).unwrap();
        assert_eq!(rejected["id"], 4);
        assert_eq!(rejected["error"]["code"], -32603);
        assert!(rejected["error"]["message"]
            .as_str()
            .unwrap()
            .contains("no active run to steer"));
        stop_tx.send_replace(true);
    };
    let (exit, ()) = tokio::time::timeout(Duration::from_secs(8), async {
        tokio::join!(server, scenario)
    })
    .await
    .unwrap();
    assert_eq!(exit, 0);
}
