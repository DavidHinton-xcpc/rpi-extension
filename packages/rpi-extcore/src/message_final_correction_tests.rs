// floorit#41: a provider can finish a text item with different text than it streamed.

fn end_frame(text: &str) -> Value {
    json!({"type":"message_end","message":{"role":"assistant","stopReason":"stop","content":[
        {"type":"thinking","thinking":""},{"type":"text","text":text}]}})
}

fn stream(projection: &mut MessageProjection, delta: &str) {
    projection
        .event(&json!({"type":"message_update","eventType":"text_delta","delta":delta}))
        .unwrap();
}

#[test]
fn rewritten_final_text_is_sent_as_a_marked_correction_not_an_error() {
    let mut projection = MessageProjection::default();
    stream(&mut projection, "REJECT abaa5e6. Suitability gaps.");
    let saved = "REJECT `abaa5e6`. Suitability gaps remain.";
    // message_end is provisional: it neither fails nor marks.
    assert!(projection.event(&end_frame(saved)).unwrap().is_empty());
    let update = projection.complete(saved).unwrap().unwrap();
    assert_eq!(update, json!({"kind":"text","text":saved,"replaceText":true}));
    assert_eq!(projection.text, saved);
    assert!(projection.complete(saved).unwrap().is_none());
}

#[test]
fn shorter_final_text_is_delivered_but_a_delayed_partial_snapshot_is_not() {
    let mut projection = MessageProjection::default();
    stream(&mut projection, "APPROVED if you change the API.");
    let delayed = json!({"type":"message_update","eventType":"text_delta",
        "message":{"role":"assistant","content":[{"type":"text","text":"APPROVED"}]}});
    assert!(projection.event(&delayed).unwrap().is_empty());
    assert_eq!(projection.text, "APPROVED if you change the API.");
    assert!(projection.event(&end_frame("APPROVED")).unwrap().is_empty());
    let update = projection.complete("APPROVED").unwrap().unwrap();
    assert_eq!(update, json!({"kind":"text","text":"APPROVED","replaceText":true}));
}

#[test]
fn rewritten_tool_preamble_is_not_marked_but_the_real_final_reply_is() {
    let mut projection = MessageProjection::default();
    stream(&mut projection, "Checking the diff first");
    let preamble = json!({"type":"message_end","message":{"role":"assistant","stopReason":"toolUse","content":[
        {"type":"text","text":"Checking the diff."},{"type":"toolCall","id":"c","name":"bash","arguments":{}}]}});
    assert!(projection.event(&preamble).unwrap().is_empty());
    projection
        .event(&json!({"type":"message_start","message":{"role":"assistant"}}))
        .unwrap();
    stream(&mut projection, "Verdict: ok");
    assert!(projection.event(&end_frame("Verdict: ok")).unwrap().is_empty());
    assert!(projection.complete("Verdict: ok").unwrap().is_none());
}

#[test]
fn rewritten_final_message_after_a_tool_preamble_gets_the_marker_once() {
    let mut projection = MessageProjection::default();
    projection
        .event(&json!({"type":"message_start","message":{"role":"assistant"}}))
        .unwrap();
    stream(&mut projection, "Verdict: ok!");
    assert!(projection.event(&end_frame("Verdict: ok")).unwrap().is_empty());
    let update = projection.complete("Verdict: ok").unwrap().unwrap();
    assert_eq!(update, json!({"kind":"text","text":"Verdict: ok","replaceText":true}));
}

#[test]
fn midstream_rewrite_waits_and_continuations_stay_plain_suffixes() {
    let mut projection = MessageProjection::default();
    stream(&mut projection, "Hello world");
    let rewritten = json!({"type":"message_update","eventType":"text_end",
        "message":{"role":"assistant","content":[{"type":"text","text":"Hi world"}]}});
    assert!(projection.event(&rewritten).unwrap().is_empty());
    assert_eq!(
        projection.complete("Hello world!").unwrap().unwrap(),
        json!({"kind":"text","text":"!"})
    );
}

#[test]
fn rewritten_reasoning_never_fails_the_turn() {
    let mut projection = MessageProjection::default();
    projection
        .event(&json!({"type":"message_update","eventType":"thinking_delta","delta":"old idea"}))
        .unwrap();
    let end = json!({"type":"message_end","message":{"role":"assistant","content":[
        {"type":"thinking","thinking":"new idea"},{"type":"text","text":"answer"}]}});
    assert_eq!(
        projection.event(&end).unwrap(),
        vec![json!({"kind":"text","text":"answer"})]
    );
}

// A completed turn without finalText: the last non-tool message_end rewrite is the final reply.

fn tool_end(text: &str) -> Value {
    json!({"type":"message_end","message":{"role":"assistant","stopReason":"toolUse","content":[
        {"type":"text","text":text},{"type":"toolCall","id":"c","name":"bash","arguments":{}}]}})
}

fn start(projection: &mut MessageProjection) {
    projection
        .event(&json!({"type":"message_start","message":{"role":"assistant"}}))
        .unwrap();
}

#[test]
fn rewritten_message_end_is_the_final_reply_when_settlement_has_no_final_text() {
    let mut projection = MessageProjection::default();
    stream(&mut projection, "前半段🌊");
    assert!(projection.event(&end_frame("Saved verdict")).unwrap().is_empty());
    let update = projection.settle(None, true).unwrap().unwrap();
    assert_eq!(update, json!({"kind":"text","text":"Saved verdict","replaceText":true}));
    assert_eq!(projection.text, "Saved verdict");
    assert!(projection.settle(None, true).unwrap().is_none());
}

#[test]
fn a_rewritten_tool_call_message_end_is_never_the_final_reply() {
    let mut projection = MessageProjection::default();
    stream(&mut projection, "Checking the diff first");
    assert!(projection.event(&tool_end("Checking the diff.")).unwrap().is_empty());
    assert!(projection.settle(None, true).unwrap().is_none());
    assert_eq!(projection.text, "Checking the diff first");
}

#[test]
fn a_rewrite_superseded_by_a_later_message_is_not_used() {
    let mut projection = MessageProjection::default();
    stream(&mut projection, "Draft one");
    assert!(projection.event(&end_frame("Saved one")).unwrap().is_empty());
    start(&mut projection);
    stream(&mut projection, "Verdict: ok");
    assert!(projection.event(&end_frame("Verdict: ok")).unwrap().is_empty());
    assert!(projection.settle(None, true).unwrap().is_none());
    // A later tool-call message supersedes it too.
    let mut projection = MessageProjection::default();
    stream(&mut projection, "Draft one");
    assert!(projection.event(&end_frame("Saved one")).unwrap().is_empty());
    start(&mut projection);
    stream(&mut projection, "Running");
    assert!(projection.event(&tool_end("Running")).unwrap().is_empty());
    assert!(projection.settle(None, true).unwrap().is_none());
}

#[test]
fn final_text_wins_over_the_pending_rewrite_and_failed_settlement_ignores_it() {
    let mut projection = MessageProjection::default();
    stream(&mut projection, "前半段🌊");
    assert!(projection.event(&end_frame("Saved verdict")).unwrap().is_empty());
    assert!(projection.settle(Some("前半段🌊"), true).unwrap().is_none());
    assert!(projection.settle(None, true).unwrap().is_none());
    let mut projection = MessageProjection::default();
    stream(&mut projection, "前半段🌊");
    projection.event(&end_frame("Saved verdict")).unwrap();
    assert!(projection.settle(None, false).unwrap().is_none());
}

#[test]
fn prompt_and_autonomous_runs_deliver_the_pending_rewrite_once() {
    use crate::run::{RunOutcome, RunTracker};
    let mut run = RunTracker::new(json!(1));
    run.observe(
        &json!({"type":"response","id":1,"success":true,"data":{"accepted":true}}),
        false,
    );
    run.observe(
        &json!({"type":"message_update","eventType":"text_delta","delta":"前半段🌊"}),
        false,
    );
    assert!(run.observe(&end_frame("Saved verdict"), false).deltas.is_empty());
    let settled = run.observe(&json!({"type":"agent_settled","outcome":"completed"}), false);
    assert_eq!(
        settled.deltas,
        vec![json!({"kind":"text","text":"Saved verdict","replaceText":true})]
    );
    assert_eq!(settled.outcome, Some(Ok(RunOutcome::Completed)));

    let mut tracker = crate::external_run::ExternalRunTracker::default();
    let scope = |mut event: Value| {
        event["requestId"] = Value::Null;
        event["executionId"] = json!("exec-1");
        event["lane"] = json!("main");
        event
    };
    tracker.observe(&scope(json!({"type":"execution_started","runId":null})));
    tracker.observe(&scope(
        json!({"type":"message_update","eventType":"text_delta","delta":"前半段🌊"}),
    ));
    assert!(tracker.observe(&scope(end_frame("Saved verdict"))).deltas.is_empty());
    let settled = tracker.observe(&scope(json!({"type":"agent_settled","outcome":"completed"})));
    assert_eq!(
        settled.deltas,
        vec![json!({"kind":"text","text":"Saved verdict","replaceText":true})]
    );
    assert_eq!(settled.outcome, Some(Ok(RunOutcome::Completed)));
}

#[test]
fn autonomous_tool_start_clears_the_fallback_only_for_its_execution() {
    let mut tracker = crate::external_run::ExternalRunTracker::default();
    let scope = |mut event: Value| {
        event["requestId"] = Value::Null;
        event["executionId"] = json!("exec-1");
        event["lane"] = json!("main");
        event
    };
    tracker.observe(&scope(json!({"type":"execution_started","runId":null})));
    tracker.observe(&scope(
        json!({"type":"message_update","eventType":"text_delta","delta":"前半段🌊"}),
    ));
    assert!(tracker.observe(&scope(end_frame("Saved verdict"))).deltas.is_empty());
    tracker.observe(&json!({"type":"tool_execution_start","requestId":null,
        "executionId":"other","lane":"main"}));
    let settled = tracker.observe(&scope(json!({"type":"agent_settled","outcome":"completed"})));
    assert_eq!(settled.deltas[0]["text"], "Saved verdict");

    tracker.observe(&scope(json!({"type":"execution_started","runId":null})));
    tracker.observe(&scope(
        json!({"type":"message_update","eventType":"text_delta","delta":"Draft commentary"}),
    ));
    tracker.observe(&scope(end_frame("Saved commentary")));
    tracker.observe(&scope(json!({"type":"tool_execution_start","toolCallId":"call-1"})));
    let settled = tracker.observe(&scope(json!({"type":"agent_settled","outcome":"completed"})));
    assert!(settled.deltas.is_empty(), "{:?}", settled.deltas);
    assert_eq!(settled.outcome, Some(Ok(crate::run::RunOutcome::Completed)));
}

#[test]
fn only_successful_empty_settlement_replaces_streamed_text() {
    for completed in [false, true] {
        let mut projection = MessageProjection::default();
        stream(&mut projection, "Draft");
        let delta = projection.settle(Some(""), completed).unwrap();
        assert_eq!(delta, completed.then(|| json!({"kind":"text","text":"","replaceText":true})));
    }
}

// Finality never hangs on one stop-reason spelling.

fn native_end(stop: &str, text: &str, tool: bool) -> Value {
    let mut content = vec![json!({"type":"text","text":text})];
    if tool {
        content.push(json!({"type":"toolCall","id":"c","name":"bash","arguments":{}}));
    }
    json!({"type":"message_end","message":{"role":"assistant","stopReason":stop,"content":content}})
}

#[test]
fn a_tool_call_snapshot_is_never_the_fallback_whatever_its_stop_reason() {
    // Native rpi serializes StopReason::ToolUse as "tooluse"; a "length" stop can carry a call.
    let cases = [
        ("tooluse", true),
        ("tooluse", false),
        ("toolUse", false),
        ("length", true),
        ("stop", true),
    ];
    for (stop, tool) in cases {
        let mut projection = MessageProjection::default();
        stream(&mut projection, "Checking the diff first");
        let end = native_end(stop, "Checking the diff.", tool);
        assert!(projection.event(&end).unwrap().is_empty(), "{stop} {tool}");
        assert!(projection.settle(None, true).unwrap().is_none(), "{stop} {tool}");
        assert_eq!(projection.text, "Checking the diff first");
    }
}

#[test]
fn a_stale_same_message_update_after_message_end_keeps_the_fallback() {
    let mut projection = MessageProjection::default();
    let id = |mut event: Value| {
        event["messageId"] = json!("m1");
        event
    };
    projection
        .event(&id(json!({"type":"message_start","message":{"role":"assistant"}})))
        .unwrap();
    projection
        .event(&id(json!({"type":"message_update","eventType":"text_delta","delta":"前半段🌊"})))
        .unwrap();
    assert!(projection.event(&id(end_frame("Saved verdict"))).unwrap().is_empty());
    let stale = json!({"type":"message_update","eventType":"text_delta",
        "message":{"role":"assistant","content":[{"type":"text","text":"前半"}]}});
    assert!(projection.event(&id(stale)).unwrap().is_empty());
    let update = projection.settle(None, true).unwrap().unwrap();
    assert_eq!(update, json!({"kind":"text","text":"Saved verdict","replaceText":true,"messageId":"m1"}));
    assert!(projection.settle(None, true).unwrap().is_none());
}

#[test]
fn a_later_message_end_without_message_start_replaces_the_fallback() {
    // Legacy senders may skip message_start: the latest assistant message_end decides.
    let mut projection = MessageProjection::default();
    stream(&mut projection, "Draft");
    assert!(projection.event(&end_frame("Saved one")).unwrap().is_empty());
    stream(&mut projection, " more");
    assert!(projection.event(&end_frame("Draft more")).unwrap().is_empty());
    assert!(projection.settle(None, true).unwrap().is_none());
    let mut projection = MessageProjection::default();
    stream(&mut projection, "Draft");
    assert!(projection.event(&end_frame("Saved one")).unwrap().is_empty());
    assert!(projection.event(&native_end("tooluse", "Draft", true)).unwrap().is_empty());
    assert!(projection.settle(None, true).unwrap().is_none());
}

#[test]
fn tool_execution_invalidates_an_earlier_rewritten_snapshot() {
    let mut projection = MessageProjection::default();
    stream(&mut projection, "Draft one");
    projection.event(&end_frame("Saved one")).unwrap();
    projection.event(&json!({"type":"tool_execution_start"})).unwrap();
    assert!(projection.settle(None, true).unwrap().is_none());
}
