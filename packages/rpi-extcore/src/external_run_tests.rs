use super::*;

/// A correlated `execution_started` for an autonomous main-lane run: the
/// native host emits `requestId: null` because no RPC command owns the run.
fn external_started(execution: &str) -> serde_json::Value {
    json!({"type":"execution_started","runId":null,"requestId":null,
        "executionId":execution,"lane":"main"})
}

#[test]
fn idle_by_default_and_foreign_started_pins_the_execution() {
    let mut tracker = ExternalRunTracker::default();
    assert!(!tracker.active());
    let progress = tracker.observe(&external_started("exec-1"));
    assert!(progress.deltas.is_empty());
    assert!(progress.outcome.is_none());
    assert!(tracker.active());
}

#[test]
fn adapter_prompt_started_frames_are_never_pinned() {
    let mut tracker = ExternalRunTracker::default();
    // The adapter's own prompt carries a real (string) request id.
    let progress = tracker.observe(&json!({"type":"execution_started","runId":null,
        "requestId":"rpc-7","executionId":"exec-own","lane":"main"}));
    assert!(progress.deltas.is_empty());
    assert!(progress.outcome.is_none());
    assert!(!tracker.active());
    // A second adapter prompt with a numeric id likewise.
    tracker.observe(&json!({"type":"execution_started","runId":null,
        "requestId":9,"executionId":"exec-own-2","lane":"main"}));
    assert!(!tracker.active());
}

#[test]
fn content_frames_of_the_pinned_execution_project_deltas() {
    let mut tracker = ExternalRunTracker::default();
    tracker.observe(&external_started("exec-1"));
    let start = tracker.observe(&json!({"type":"message_start","requestId":null,
        "executionId":"exec-1","lane":"main",
        "messageId":"m-1","message":{"role":"assistant","content":[]}}));
    assert!(start.deltas.is_empty());
    let delta = tracker.observe(&json!({"type":"message_update","eventType":"text_delta",
        "requestId":null,"executionId":"exec-1","lane":"main","messageId":"m-1",
        "delta":"hello","message":null}));
    assert_eq!(delta.deltas.len(), 1);
    assert_eq!(delta.deltas[0]["kind"], "text");
    assert_eq!(delta.deltas[0]["text"], "hello");
    assert_eq!(delta.deltas[0]["messageId"], "m-1");
}

#[test]
fn frames_of_other_executions_are_ignored() {
    let mut tracker = ExternalRunTracker::default();
    tracker.observe(&external_started("exec-1"));
    let delta = tracker.observe(&json!({"type":"message_update","eventType":"text_delta",
        "requestId":"rpc-7","executionId":"exec-own","lane":"main",
        "delta":"adapter text","message":null}));
    assert!(delta.deltas.is_empty());
    let other = tracker.observe(&json!({"type":"message_update","eventType":"text_delta",
        "requestId":null,"executionId":"exec-2","lane":"main",
        "delta":"another run","message":null}));
    assert!(other.deltas.is_empty());
}

#[test]
fn settle_completes_the_run_and_repairs_the_final_text() {
    let mut tracker = ExternalRunTracker::default();
    tracker.observe(&external_started("exec-1"));
    tracker.observe(&json!({"type":"message_update","eventType":"text_delta",
        "requestId":null,"executionId":"exec-1","lane":"main",
        "delta":"partial","message":null}));
    let settled = tracker.observe(&json!({"type":"agent_settled","requestId":null,
        "executionId":"exec-1","lane":"main","runId":"run-1","outcome":"completed",
        "finalText":"partial done","aborted":false}));
    assert_eq!(settled.deltas.len(), 1);
    assert_eq!(settled.deltas[0]["kind"], "text");
    assert_eq!(settled.deltas[0]["text"], " done");
    assert!(matches!(settled.outcome, Some(Ok(_))));
    assert!(!tracker.active());
}

#[test]
fn autonomous_compaction_settles_normally_without_emitting_a_reply() {
    let mut tracker = ExternalRunTracker::default();
    for outcome in ["compacted", "declined"] {
        tracker.observe(&external_started("exec-1"));
        let settled = tracker.observe(&json!({"type":"agent_settled","requestId":null,
            "executionId":"exec-1","lane":"main","outcome":outcome,"summary":"summary"}));
        assert_eq!(
            settled.outcome,
            Some(Ok(RunOutcome::Completed)),
            "{outcome}"
        );
        assert!(settled.deltas.is_empty());
        assert!(!tracker.active());
    }
}

#[test]
fn aborted_and_failed_settlements_resolve_the_outcome() {
    let mut tracker = ExternalRunTracker::default();
    tracker.observe(&external_started("exec-1"));
    let settled = tracker.observe(&json!({"type":"agent_settled","requestId":null,
        "executionId":"exec-1","lane":"main","outcome":"aborted","aborted":true}));
    assert!(matches!(settled.outcome, Some(Ok(RunOutcome::Cancelled))));
    assert!(!tracker.active());

    let mut tracker = ExternalRunTracker::default();
    tracker.observe(&external_started("exec-2"));
    let settled = tracker.observe(&json!({"type":"agent_settled","requestId":null,
        "executionId":"exec-2","lane":"main","outcome":"failed","error":"provider down"}));
    assert!(matches!(settled.outcome, Some(Err(ref error)) if error == "provider down"));
}

#[test]
fn response_and_lifecycle_frames_are_never_content() {
    let mut tracker = ExternalRunTracker::default();
    let response = tracker.observe(&json!({"type":"response","id":"rpc-7","success":true,
        "command":"prompt","data":{"accepted":true}}));
    assert!(response.deltas.is_empty() && response.outcome.is_none());
    assert!(!tracker.active());
    // A close mid-run ends the trace with a failure, not a hang.
    tracker.observe(&external_started("exec-1"));
    let closed = tracker.observe(&json!({"type":"session_end"}));
    assert!(matches!(closed.outcome, Some(Err(_))));
    assert!(!tracker.active());
}

#[test]
fn a_second_external_run_after_settlement_is_tracked_again() {
    let mut tracker = ExternalRunTracker::default();
    tracker.observe(&external_started("exec-1"));
    tracker.observe(&json!({"type":"agent_settled","requestId":null,
        "executionId":"exec-1","lane":"main","outcome":"completed","finalText":""}));
    tracker.observe(&external_started("exec-2"));
    let delta = tracker.observe(&json!({"type":"message_update","eventType":"text_delta",
        "requestId":null,"executionId":"exec-2","lane":"main","delta":"next","message":null}));
    assert_eq!(delta.deltas[0]["text"], "next");
}

#[test]
fn follows_gates_frames_to_the_pinned_run() {
    let mut tracker = ExternalRunTracker::default();
    assert!(!tracker.follows(&json!({"type":"tool_execution_start","executionId":"exec-1","requestId":null,"lane":"main"})));
    tracker.observe(&external_started("exec-1"));
    assert!(tracker.follows(&json!({"type":"tool_execution_start","executionId":"exec-1","requestId":null,"lane":"main"})));
    assert!(!tracker.follows(&json!({"type":"tool_execution_start","executionId":"exec-2"})));
    assert!(!tracker.follows(&json!({"type":"tool_execution_start"})));
    // Adapter-owned executions never match.
    assert!(!tracker.follows(&json!({"type":"tool_execution_start","executionId":"exec-own"})));
    tracker.observe(&json!({"type":"agent_settled","requestId":null,
        "executionId":"exec-1","lane":"main","outcome":"completed","finalText":""}));
    assert!(!tracker.follows(&json!({"type":"tool_execution_start","executionId":"exec-1","requestId":null,"lane":"main"})));
}

#[test]
fn uncorrelated_or_wrong_lane_frames_never_claim_or_settle_a_run() {
    let mut tracker = ExternalRunTracker::default();
    tracker.observe(&json!({"type":"agent_start","runId":"legacy"}));
    assert!(!tracker.active());
    tracker.observe(&external_started("exec-1"));
    for metadata in [
        json!({"lane":"branch","requestId":null}),
        json!({"lane":"main","requestId":"own"}),
        json!({"lane":"main"}),
    ] {
        let mut event = json!({"type":"agent_settled","executionId":"exec-1"});
        event
            .as_object_mut()
            .unwrap()
            .extend(metadata.as_object().unwrap().clone());
        assert!(tracker.observe(&event).outcome.is_none());
        assert!(tracker.active());
    }
}

#[test]
fn malformed_message_poison_lasts_until_matching_settlement() {
    let mut tracker = ExternalRunTracker::new(true);
    tracker.observe(&external_started("exec"));
    let delta = json!({"type":"message_update","requestId":null,"lane":"main",
        "executionId":"exec","eventType":"text_delta","delta":"bad"});
    assert!(tracker.observe(&delta).outcome.is_none());
    let mut later = delta;
    later["messageId"] = json!("later");
    assert!(tracker.observe(&later).deltas.is_empty());
    let settled = tracker.observe(
        &json!({"type":"agent_settled","requestId":null,"lane":"main",
        "executionId":"exec","outcome":"completed","finalText":"repair"}),
    );
    assert!(settled.deltas.is_empty());
    assert!(matches!(settled.outcome, Some(Err(_))));
    assert!(!tracker.active());
}

#[test]
fn history_recovers_only_the_requested_operation_and_its_user_input() {
    let history = json!({
        "leafId":"later",
        "openOperations":[{"id":"later","lane":"main","intent":{"kind":"run",
            "originalPrompt":[{"role":"user","content":"wrong"}]}}],
        "records":[
            {"type":"operation_started","id":"wanted","lane":"other","intent":{"kind":"run",
                "originalPrompt":[{"role":"user","content":"wrong lane"}]}},
            {"type":"operation_started","id":"wanted","lane":"main","intent":{"kind":"run",
                "initialMessages":[],"originalPrompt":[{"role":"custom","content":"notice"},
                    {"role":"user","isMeta":true,"content":"meta"},
                    {"role":"user","content":"wanted"}]}},
            {"type":"operation_started","id":"continuation","lane":"main","intent":{"kind":"run",
                "originalPrompt":[]}}
        ]
    });
    assert_eq!(
        take_initial_users(history.clone(), "wanted"),
        vec![json!({"role":"user","content":"wanted"})]
    );
    assert!(take_initial_users(history.clone(), "missing").is_empty());
    assert!(take_initial_users(history, "continuation").is_empty());
}
