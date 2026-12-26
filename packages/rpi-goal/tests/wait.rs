//! Goal wait across the host's provider-derived prompt and settled events.

#![forbid(unsafe_code)]

mod support;

use rpi_plugin_sdk::EventTag;
use serde_json::json;

const ID: &str = "abcabcabcabcabc0";
const TITLE: &str = "Wait for review";

fn waiting_run() -> String {
    support::install();
    support::fire(EventTag::AgentStart);
    support::set_goal(support::active_goal_state(ID, TITLE));
    wait_for_review(ID)
}

fn wait_for_review(id: &str) -> String {
    support::tool(
        "goal_wait",
        json!({"goal_id": id, "reason": "review pending"}),
    )
    .unwrap();
    last_notice()
}

fn last_notice() -> String {
    support::calls_named("AppendEntry")
        .iter()
        .rev()
        .find_map(|call| call["message"]["content"][0]["text"].as_str())
        .unwrap()
        .to_owned()
}

fn prompt(text: &str) {
    support::fire_data(
        EventTag::BeforeAgentStart,
        &json!({"prompt": text}).to_string(),
    );
}

fn is_waiting() -> bool {
    !support::active_goal().unwrap()["waiting"].is_null()
}

fn notice_does_not_wake(final_text: &str) {
    let _guard = support::serial();
    let notice = waiting_run();
    assert!(notice.contains("Goal waiting"), "{notice}");
    support::fire_turn_end();

    // Both hosts project the notice's sole text block as the latest user
    // prompt, then emit BeforeAgentStart for the post-tool provider request.
    prompt(&notice);
    assert!(is_waiting(), "the notice itself cleared the wait");
    let content = if final_text.is_empty() {
        json!([])
    } else {
        json!([{"type": "text", "text": final_text}])
    };
    support::fire_message(
        EventTag::MessageEnd,
        &json!({"kind": "assistant", "role": "assistant",
                "content": content, "stopReason": "stop"})
        .to_string(),
    );
    support::fire_turn_end();
    support::fire(EventTag::AgentEnd);
    support::fire_settled();
    support::settle_pause();
    assert!(is_waiting());
    assert!(support::calls_named("SendMessage").is_empty());

    // A fresh prompt with identical text is real input once the notice's
    // marker has been consumed, including after the waiting run settles.
    support::fire(EventTag::AgentStart);
    prompt(&notice);
    assert!(!is_waiting());
}

#[test]
fn waiting_survives_its_notice_and_final_text() {
    notice_does_not_wake("Waiting.");
}

#[test]
fn waiting_survives_its_notice_and_empty_reply() {
    notice_does_not_wake("");
}

#[test]
fn queued_input_wakes_in_the_same_run_even_when_it_looks_like_the_notice() {
    let _guard = support::serial();
    let notice = waiting_run();
    let user = format!("{notice} ");
    support::fire_message(
        EventTag::MessageEnd,
        &json!({"kind": "user", "role": "user", "content": user}).to_string(),
    );
    prompt(&user);
    assert!(!is_waiting());
}

#[test]
fn compaction_notice_does_not_wake_but_real_input_does() {
    let _guard = support::serial();
    let notice = waiting_run();
    prompt(&notice);
    assert!(is_waiting());

    support::fire(EventTag::SessionCompact);
    let restored = last_notice();
    assert_ne!(restored, notice);
    assert!(restored.contains("review pending"));
    prompt(&restored);
    assert!(is_waiting());
    prompt("The review finished.");
    assert!(!is_waiting());
}

#[test]
fn pause_resume_and_replacement_do_not_keep_the_old_wait_marker() {
    let _guard = support::serial();
    let old = waiting_run();
    support::tool("goal", json!({"action": "pause"})).unwrap();
    assert_eq!(support::status(), "paused");
    assert!(!is_waiting());
    support::tool("goal", json!({"action": "resume"})).unwrap();
    assert!(!is_waiting());

    let resumed_id = support::active_goal().unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    support::tool(
        "goal_wait",
        json!({"goal_id": resumed_id, "reason": "second review"}),
    )
    .unwrap();
    prompt(&old);
    assert!(!is_waiting());

    let current = wait_for_review(&resumed_id);
    support::tool("goal", json!({"action": "start", "title": "Replacement"})).unwrap();
    assert!(!is_waiting());
    let new_id = support::active_goal().unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_ne!(new_id, resumed_id);
    wait_for_review(&new_id);
    prompt(&current);
    assert!(!is_waiting());
}

#[test]
fn a_session_switch_clears_the_marker_even_for_the_same_persisted_wait() {
    let _guard = support::serial();
    let notice = waiting_run();
    support::fire(EventTag::SessionBeforeSwitch);
    assert!(is_waiting());
    prompt(&notice);
    assert!(!is_waiting());
}

#[test]
fn a_restarted_session_loads_the_wait_without_its_marker() {
    let _guard = support::serial();
    let notice = waiting_run();
    let persisted = support::goal_state().unwrap();
    // Model a new process: lose runtime-only state and reopen the same branch.
    support::reset();
    support::set_goal(persisted);
    support::fire(EventTag::SessionStart);
    support::settle_pause();
    assert!(is_waiting());
    assert!(support::calls_named("SendMessage").is_empty());
    support::fire(EventTag::AgentStart);
    prompt(&notice);
    assert!(!is_waiting());
}

#[test]
fn missing_or_invalid_prompt_data_still_wakes() {
    let _guard = support::serial();
    waiting_run();
    support::fire(EventTag::BeforeAgentStart);
    assert!(!is_waiting());
    for payload in ["not JSON", r#"{"prompt":17}"#] {
        wait_for_review(ID);
        support::fire_data(EventTag::BeforeAgentStart, payload);
        assert!(!is_waiting());
    }
}

#[test]
fn a_provider_error_wait_also_ignores_its_notice() {
    let _guard = support::serial();
    support::install();
    support::fire(EventTag::AgentStart);
    support::set_goal(support::active_goal_state(ID, TITLE));
    support::fire_message(
        EventTag::MessageEnd,
        &json!({"kind": "assistant", "role": "assistant", "content": [],
                "stopReason": "error", "errorMessage": "provider failed"})
        .to_string(),
    );
    assert_eq!(
        support::active_goal().unwrap()["waiting"]["kind"],
        "provider"
    );
    prompt(&last_notice());
    assert!(is_waiting());
    prompt("Try again now.");
    assert!(!is_waiting());
}

#[test]
fn safety_deadline_fires_after_the_notice_is_ignored() {
    let _guard = support::serial();
    let notice = waiting_run();
    prompt(&notice);
    assert!(is_waiting());

    // Shorten the persisted safety deadline rather than waiting for the tool's
    // ten-second minimum. The worker must wake on its own, without a prompt.
    let mut saved = support::goal_state().unwrap();
    saved["active"]["waiting"]["deadlineMs"] = json!(rpi_goal::state::now_ms() + 500);
    support::set_goal(saved);
    support::fire(EventTag::AgentEnd);
    support::fire_settled();
    let sends = support::wait_for("SendMessage", 1, std::time::Duration::from_secs(3));
    assert_eq!(sends.len(), 1);
    assert!(!is_waiting());
}

#[test]
fn a_request_can_use_the_notice_before_append_returns() {
    let _guard = support::serial();
    support::on_notice_append(|message| {
        prompt(message["content"][0]["text"].as_str().unwrap());
        true
    });
    let notice = waiting_run();
    assert!(is_waiting());
    prompt(&notice);
    assert!(!is_waiting(), "append must not re-arm a consumed marker");
}

#[test]
fn a_failed_append_does_not_leave_its_marker_armed() {
    let _guard = support::serial();
    support::on_notice_append(|_| false);
    let notice = waiting_run();
    assert!(is_waiting());
    prompt(&notice);
    assert!(!is_waiting(), "the host never appended this text");
}

struct InFlightAppend {
    text: String,
    reply: std::sync::mpsc::Sender<bool>,
    caller: std::thread::JoinHandle<()>,
}

impl InFlightAppend {
    fn start(call: impl FnOnce() + Send + 'static) -> Self {
        let (started, entered) = std::sync::mpsc::channel();
        let (reply, result) = std::sync::mpsc::channel();
        support::on_notice_append(move |message| {
            let text = message["content"][0]["text"].as_str().unwrap();
            started.send(text.to_owned()).is_ok()
                && result.recv_timeout(std::time::Duration::from_secs(5)) == Ok(true)
        });
        let caller = std::thread::spawn(call);
        let text = entered
            .recv_timeout(std::time::Duration::from_secs(3))
            .unwrap();
        Self {
            text,
            reply,
            caller,
        }
    }

    fn finish(self, ok: bool) -> String {
        self.reply.send(ok).unwrap();
        self.caller.join().unwrap();
        self.text
    }
}

fn overlapping_wait_notices() -> (InFlightAppend, InFlightAppend) {
    support::install();
    support::fire(EventTag::AgentStart);
    support::set_goal(support::active_goal_state(ID, TITLE));
    let wait = InFlightAppend::start(|| {
        wait_for_review(ID);
    });
    let compact = InFlightAppend::start(|| support::fire(EventTag::SessionCompact));
    assert_ne!(wait.text, compact.text);
    (wait, compact)
}

#[test]
fn overlapping_failed_appends_do_not_restore_a_failed_notice() {
    let _guard = support::serial();
    let (wait, compact) = overlapping_wait_notices();
    let failed = wait.finish(false);
    compact.finish(false);
    prompt(&failed);
    assert!(!is_waiting(), "neither notice reached the host");
}

#[test]
fn an_older_notice_wakes_while_the_latest_append_is_in_flight() {
    let _guard = support::serial();
    let (wait, compact) = overlapping_wait_notices();
    prompt(&wait.finish(true));
    compact.finish(false);
    assert!(!is_waiting());
}

#[test]
fn overlapping_failure_leaves_the_successful_compaction_notice_armed() {
    let _guard = support::serial();
    let (wait, compact) = overlapping_wait_notices();
    let failed = wait.finish(false);
    let committed = compact.finish(true);
    prompt(&committed);
    assert!(is_waiting());
    prompt(&failed);
    assert!(!is_waiting());
}

#[test]
fn late_append_success_cannot_rearm_the_older_notice() {
    let _guard = support::serial();
    let (wait, compact) = overlapping_wait_notices();
    compact.finish(true);
    let first = wait.finish(true);
    prompt(&first);
    assert!(!is_waiting(), "the second send superseded the first");
}

#[test]
fn pasting_a_superseded_budget_notice_wakes_the_goal() {
    let _guard = support::serial();
    let notice = waiting_run();
    prompt(&notice);
    support::fire(EventTag::AgentEnd);
    support::fire_settled();
    assert!(is_waiting());

    support::command("turns 12");
    let first = last_notice();
    support::command("turns 14");
    let second = last_notice();
    assert_ne!(first, second);
    assert!(first.contains("12"), "{first}");
    assert!(second.contains("14"), "{second}");
    assert!(is_waiting());

    support::fire(EventTag::AgentStart);
    prompt(&first);
    assert!(!is_waiting(), "pasting the superseded notice is real input");
}
