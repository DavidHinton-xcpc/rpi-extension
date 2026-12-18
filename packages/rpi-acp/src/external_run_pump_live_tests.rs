use crate::{protocol::Writer, session::Session};
use rpi_extcore::host::HostSession;
use serde_json::{json, Value};
use std::{sync::Arc, time::Duration};
use tokio::io::{AsyncBufReadExt, BufReader, DuplexStream, Lines};

async fn frame(reader: &mut Lines<BufReader<DuplexStream>>) -> Value {
    let line = tokio::time::timeout(Duration::from_secs(2), reader.next_line())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    serde_json::from_str(&line).unwrap()
}

fn external(kind: &str, execution: &str, fields: Value) -> Value {
    let mut result = json!({"type":kind,"executionId":execution,"requestId":null,"lane":"main"});
    result
        .as_object_mut()
        .unwrap()
        .extend(fields.as_object().unwrap().clone());
    result
}

/// The next session update, skipping `_rpi/external_run` run-state frames.
async fn update_frame(reader: &mut Lines<BufReader<DuplexStream>>) -> Value {
    loop {
        let next = frame(reader).await;
        if next["method"] != "_rpi/external_run" {
            return next;
        }
    }
}

/// Assert that no session update arrives, ignoring run-state frames.
async fn no_update(reader: &mut Lines<BufReader<DuplexStream>>) {
    let wait = async {
        loop {
            let line = reader.next_line().await.unwrap().unwrap();
            let next: Value = serde_json::from_str(&line).unwrap();
            if next["method"] != "_rpi/external_run" {
                return next;
            }
        }
    };
    assert!(tokio::time::timeout(Duration::from_millis(20), wait)
        .await
        .is_err());
}

#[tokio::test]
async fn rapid_runs_use_exact_history_before_output_and_forward_each_steer_once() {
    let (input, commands) = tokio::io::duplex(8192);
    let (host, events) = HostSession::test_connection_with_ready(
        input,
        64,
        json!({"semantics":{"executionLifecycle":"correlated-v1"},"supportedCommands":["get_history"]}),
    );
    let session = Session::attach_for_test(host).await.unwrap();
    let (output, peer) = tokio::io::duplex(8192);
    let writer = Arc::new(Writer::with_output(output));
    let mut updates = BufReader::new(peer).lines();
    let mut commands = BufReader::new(commands).lines();

    for (execution, run) in [("old", "run-old"), ("new", "run-new")] {
        for event in [
            external("execution_started", execution, json!({"runId":null})),
            external("agent_start", execution, json!({"runId":run})),
        ] {
            events.send(event).unwrap();
        }
        if execution == "old" {
            let user = json!({"messageId":"steer-id","message":{"role":"user","content":"steer"}});
            for kind in ["message_start", "message_end"] {
                events
                    .send(external(kind, execution, user.clone()))
                    .unwrap();
            }
            events
                .send(external(
                    "tool_execution_start",
                    execution,
                    json!({"toolCallId":"tool","toolName":"read","args":{"path":"file"}}),
                ))
                .unwrap();
        }
        events
            .send(external(
                "agent_settled",
                execution,
                json!({"runId":run,"outcome":"completed","finalText":execution}),
            ))
            .unwrap();
    }
    // Runs queued before the ACP response are retained by the early subscription.
    session
        .start_external_run_pump("session", writer.clone(), None)
        .await;
    session
        .start_external_run_pump("session", writer, None)
        .await;

    let records = json!([
        {"type":"operation_started","id":"run-old","lane":"main","intent":{"kind":"run","originalPrompt":[{"role":"user","content":"old prompt"}]}},
        {"type":"operation_started","id":"run-new","lane":"main","intent":{"kind":"run","originalPrompt":[]}},
    ]);
    let first = frame(&mut commands).await;
    assert_eq!(first["type"], "get_history");
    assert_eq!(first["limit"], 32);
    no_update(&mut updates).await;
    events.send(json!({"type":"response","id":first["id"],"success":true,"data":{"records":records,"leafId":"unrelated"}})).unwrap();
    for (kind, content) in [
        ("user_message_chunk", "old prompt"),
        ("user_message_chunk", "steer"),
        ("tool_call", ""),
        ("agent_message_chunk", "old"),
    ] {
        let update = &update_frame(&mut updates).await["params"]["update"];
        assert_eq!(update["sessionUpdate"], kind);
        if !content.is_empty() {
            assert_eq!(update["content"]["text"], content);
        }
        if content == "steer" {
            assert_eq!(update["messageId"], "steer-id");
        }
    }
    let second = frame(&mut commands).await;
    events
        .send(
            json!({"type":"response","id":second["id"],"success":true,"data":{"records":records}}),
        )
        .unwrap();
    assert_eq!(
        update_frame(&mut updates).await["params"]["update"]["content"]["text"],
        "new"
    );
    no_update(&mut updates).await;
    session.kill().await;
}

#[tokio::test]
async fn stop_joins_a_pending_prompt_lookup_and_rejects_late_output() {
    let (input, commands) = tokio::io::duplex(8192);
    let (host, events) = HostSession::test_connection_with_ready(
        input,
        64,
        json!({"semantics":{"executionLifecycle":"correlated-v1"},"supportedCommands":["get_history"]}),
    );
    let session = Session::attach_for_test(host).await.unwrap();
    let (output, peer) = tokio::io::duplex(8192);
    let writer = Arc::new(Writer::with_output(output));
    let mut updates = BufReader::new(peer).lines();
    let mut commands = BufReader::new(commands).lines();
    session
        .start_external_run_pump("session", writer.clone(), None)
        .await;
    events
        .send(external("execution_started", "exec", json!({})))
        .unwrap();
    events
        .send(external("agent_start", "exec", json!({"runId":"run"})))
        .unwrap();
    let lookup = frame(&mut commands).await;
    session.pump.stop().await;
    session
        .start_external_run_pump("session", writer.clone(), None)
        .await;
    let _ = events.send(json!({"type":"response","id":lookup["id"],"success":true,"data":{"openOperations":[
        {"id":"run","lane":"main","intent":{"kind":"run","originalPrompt":[{"role":"user","content":"late"}]}}
    ]}}));
    writer.respond(&json!(1), json!({})).await;
    assert_eq!(update_frame(&mut updates).await["id"], 1);
}

#[tokio::test]
async fn owned_prompt_stays_between_two_autonomous_runs() {
    let (input, commands) = tokio::io::duplex(8192);
    let (host, events) = HostSession::test_connection_with_ready(
        input,
        64,
        json!({"semantics":{"executionLifecycle":"correlated-v1"},"supportedCommands":["prompt","get_history"]}),
    );
    let session = Session::attach_for_test(host).await.unwrap();
    let (output, peer) = tokio::io::duplex(8192);
    let writer = Arc::new(Writer::with_output(output));
    let mut updates = BufReader::new(peer).lines();
    let mut commands = BufReader::new(commands).lines();
    session
        .start_external_run_pump("session", writer.clone(), None)
        .await;

    events
        .send(external("execution_started", "first", json!({})))
        .unwrap();
    events
        .send(external("agent_start", "first", json!({"runId":"r1"})))
        .unwrap();
    let lookup = frame(&mut commands).await;
    assert_eq!(lookup["type"], "get_history");

    events
        .send(external(
            "execution_released",
            "first",
            json!({"runId":"r1"}),
        ))
        .unwrap();
    events
        .send(external(
            "agent_settled",
            "first",
            json!({"outcome":"completed", "finalText":"first"}),
        ))
        .unwrap();
    let prompt = tokio::spawn({
        let session = session.clone();
        async move {
            session
                .prompt(
                    &writer,
                    "session",
                    &[crate::protocol::ContentBlock::Text {
                        text: "ACP prompt".into(),
                    }],
                )
                .await
        }
    });
    let request = frame(&mut commands).await;
    assert_eq!(request["type"], "prompt");
    events
        .send(json!({"type":"response","id":request["id"],"success":true,"data":{"accepted":true}}))
        .unwrap();
    for (kind, fields) in [
        ("execution_started", json!({})),
        ("execution_released", json!({})),
        (
            "agent_settled",
            json!({"outcome":"completed","finalText":"owned"}),
        ),
    ] {
        let mut fields = fields;
        fields["requestId"] = request["id"].clone();
        events.send(external(kind, "owned", fields)).unwrap();
    }
    events
        .send(external("execution_started", "last", json!({})))
        .unwrap();
    events
        .send(external(
            "agent_settled",
            "last",
            json!({"outcome":"completed","finalText":"last"}),
        ))
        .unwrap();
    no_update(&mut updates).await;
    events
        .send(json!({"type":"response","id":lookup["id"],"success":true,"data":{}}))
        .unwrap();
    for expected in ["first", "owned", "last"] {
        assert_eq!(
            update_frame(&mut updates).await["params"]["update"]["content"]["text"],
            expected
        );
    }
    assert_eq!(prompt.await.unwrap().unwrap(), "end_turn");
    session.kill().await;
}

async fn state_frames(updates: &mut Lines<BufReader<DuplexStream>>, count: usize) -> Vec<Value> {
    let mut frames = Vec::new();
    for _ in 0..count {
        frames.push(frame(updates).await);
    }
    frames
}

#[tokio::test]
async fn announces_start_and_end_of_each_autonomous_run() {
    let (input, _commands) = tokio::io::duplex(8192);
    let (host, events) = HostSession::test_connection_with_ready(
        input,
        64,
        json!({"semantics":{"executionLifecycle":"correlated-v1"}}),
    );
    let session = Session::attach_for_test(host).await.unwrap();
    let (output, peer) = tokio::io::duplex(8192);
    let writer = Arc::new(Writer::with_output(output));
    let mut updates = BufReader::new(peer).lines();
    session
        .start_external_run_pump("session", writer, None)
        .await;
    for (execution, run, outcome) in [
        ("e1", "run-1", "completed"),
        ("e2", "run-2", "failed"),
        ("e3", "run-3", "aborted"),
    ] {
        events
            .send(external(
                "execution_started",
                execution,
                json!({"runId":null}),
            ))
            .unwrap();
        events
            .send(external("agent_start", execution, json!({"runId":run})))
            .unwrap();
        events
            .send(external(
                "agent_settled",
                execution,
                json!({"runId":run,"outcome":outcome,"error":"boom"}),
            ))
            .unwrap();
    }
    let all = state_frames(&mut updates, 6).await;
    let states: Vec<(String, String)> = all
        .iter()
        .map(|frame| {
            assert_eq!(frame["method"], "_rpi/external_run");
            assert_eq!(frame["params"]["sessionId"], "session");
            (
                frame["params"]["runId"].as_str().unwrap().to_owned(),
                frame["params"]["state"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    // rpi's error text travels with a failed run.
    let failed = &all[3];
    assert_eq!(failed["params"]["state"], "failed");
    assert_eq!(failed["params"]["error"], "boom");
    let want = [
        ("run-1", "started"),
        ("run-1", "completed"),
        ("run-2", "started"),
        ("run-2", "failed"),
        ("run-3", "started"),
        ("run-3", "cancelled"),
    ];
    assert_eq!(
        states,
        want.map(|(run, state)| (run.to_owned(), state.to_owned()))
    );
    session.kill().await;
}

#[tokio::test]
async fn prompt_owned_runs_are_not_announced() {
    let (input, _commands) = tokio::io::duplex(8192);
    let (host, events) = HostSession::test_connection_with_ready(
        input,
        64,
        json!({"semantics":{"executionLifecycle":"correlated-v1"}}),
    );
    let session = Session::attach_for_test(host).await.unwrap();
    let (output, peer) = tokio::io::duplex(8192);
    let writer = Arc::new(Writer::with_output(output));
    let mut updates = BufReader::new(peer).lines();
    session
        .start_external_run_pump("session", writer, None)
        .await;
    events
        .send(json!({"type":"execution_started","executionId":"own","requestId":"r","lane":"main","runId":null}))
        .unwrap();
    events
        .send(json!({"type":"agent_start","executionId":"own","requestId":"r","lane":"main","runId":"own-run"}))
        .unwrap();
    assert!(
        tokio::time::timeout(Duration::from_millis(50), updates.next_line())
            .await
            .is_err()
    );
    session.kill().await;
}

#[tokio::test]
async fn pump_exit_announces_an_end_for_the_open_run() {
    let (input, _commands) = tokio::io::duplex(8192);
    let (host, events) = HostSession::test_connection_with_ready(
        input,
        64,
        json!({"semantics":{"executionLifecycle":"correlated-v1"}}),
    );
    let session = Session::attach_for_test(host).await.unwrap();
    let (output, peer) = tokio::io::duplex(8192);
    let writer = Arc::new(Writer::with_output(output));
    let mut updates = BufReader::new(peer).lines();
    session
        .start_external_run_pump("session", writer, None)
        .await;
    events
        .send(external("execution_started", "e1", json!({"runId":null})))
        .unwrap();
    events
        .send(external("agent_start", "e1", json!({"runId":"run-1"})))
        .unwrap();
    events.send(json!({"type":"host_closed"})).unwrap();
    let frames = state_frames(&mut updates, 2).await;
    assert_eq!(frames[0]["params"]["state"], "started");
    assert_eq!(frames[1]["params"]["runId"], "run-1");
    assert_eq!(frames[1]["params"]["state"], "cancelled");
    session.kill().await;
}
