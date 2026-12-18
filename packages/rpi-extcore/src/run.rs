//! Native run acceptance, settlement and text repair, independent of a wire protocol.
use crate::message::MessageProjection;
use serde_json::Value;
use tokio::sync::{broadcast, watch, OwnedMutexGuard};

pub struct PromptRun {
    pub events: broadcast::Receiver<Value>,
    pub cancellation: watch::Receiver<u64>,
    pub tracker: RunTracker,
    _lease: OwnedMutexGuard<()>,
}

impl PromptRun {
    pub(crate) fn new(
        events: broadcast::Receiver<Value>,
        cancellation: watch::Receiver<u64>,
        id: Value,
        kind: RunKind,
        lease: OwnedMutexGuard<()>,
    ) -> Self {
        Self {
            events,
            cancellation,
            tracker: RunTracker::for_kind(id, kind),
            _lease: lease,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunKind {
    Prompt,
    Compact,
}

impl RunKind {
    pub(crate) fn command(self) -> &'static str {
        match self {
            Self::Prompt => "prompt",
            Self::Compact => "compact",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunOutcome {
    Completed,
    Cancelled,
    TokenLimit,
}

#[derive(Default)]
pub struct RunProgress {
    /// True on the first successful native acceptance response for this run.
    pub accepted: bool,
    pub deltas: Vec<Value>,
    pub outcome: Option<Result<RunOutcome, String>>,
}

pub struct RunTracker {
    id: Value,
    kind: RunKind,
    compact_settled: bool,
    accepted: bool,
    correlated: bool,
    execution: Option<String>,
    messages: MessageProjection,
    stream_error: Option<String>,
}

impl RunTracker {
    pub fn new(id: Value) -> Self {
        Self::for_kind(id, RunKind::Prompt)
    }

    pub fn for_kind(id: Value, kind: RunKind) -> Self {
        Self {
            id,
            kind,
            compact_settled: false,
            accepted: false,
            correlated: false,
            execution: None,
            messages: MessageProjection::default(),
            stream_error: None,
        }
    }

    /// Require native session-entry identities for prompt message frames.
    /// Compact summaries intentionally have no durable message identity.
    pub fn require_message_ids(&mut self, required: bool) {
        self.messages.require_message_ids(required);
    }

    /// Identify the start frame for this request on a correlated host.
    pub fn starts_execution(&self, event: &Value) -> bool {
        self.correlated
            && event["type"] == "execution_started"
            && event["lane"] == "main"
            && event["requestId"] == self.id
    }

    /// Enable only when advertised by the native ready handshake.
    pub fn require_execution_identity(&mut self, required: bool) {
        self.correlated = required;
    }

    pub fn observe(&mut self, event: &Value, cancelled: bool) -> RunProgress {
        self.observe_with_scope(event, cancelled).0
    }

    /// Observe an event and report whether an adapter can project it as part of
    /// this run. Session-scoped notifications use their own native identities.
    pub fn observe_with_scope(&mut self, event: &Value, cancelled: bool) -> (RunProgress, bool) {
        let mut progress = RunProgress::default();
        if self.compact_settled {
            return (progress, false);
        }
        if event["type"] == "response" && event["id"] == self.id {
            if event["success"] != true {
                progress.outcome = Some(if cancelled {
                    Ok(RunOutcome::Cancelled)
                } else {
                    Err(event["error"]
                        .as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| format!("agent rejected the {}", self.kind.command())))
                });
            } else if event.pointer("/data/accepted") != Some(&Value::Bool(true)) {
                progress.outcome = Some(Err(format!(
                    "rpi did not acknowledge {} acceptance",
                    self.kind.command()
                )));
            } else {
                progress.accepted = !self.accepted;
                self.accepted = true;
            }
            return (progress, false);
        }
        let host_ended = matches!(event["type"].as_str(), Some("host_closed" | "session_end"));
        if self.correlated && !host_ended {
            if event["requestId"] != self.id || event["lane"] != "main" {
                return (progress, false);
            }
            if event["type"] == "execution_started" {
                if let Some(execution) = event["executionId"].as_str() {
                    self.execution = Some(execution.into());
                }
                return (progress, false);
            }
            let execution = event["executionId"].as_str();
            if !self.accepted || self.execution.as_deref() != execution {
                return (progress, false);
            }
            // Native can settle an accepted request that stopped before
            // admission. Progress frames still need a known execution.
            if execution.is_none() && event["type"] != "agent_settled" {
                return (progress, false);
            }
        }
        let is_run_event = !host_ended;
        if self.kind == RunKind::Compact {
            if event["type"] == "agent_settled" && self.accepted {
                self.compact_settled = true;
                let outcome = event["outcome"].as_str().unwrap_or("unknown");
                // Native can settle a cancelled provider request as `failed`
                // (e.g. Request aborted). A locally requested cancellation wins
                // over that failure, but only after authoritative settlement.
                let cancelled_failure = cancelled && outcome == "failed";
                if let Some(summary) = event["summary"]
                    .as_str()
                    .filter(|text| !cancelled_failure && !text.is_empty())
                    .or_else(|| (outcome == "declined").then_some("Nothing to compact yet."))
                {
                    progress
                        .deltas
                        .push(serde_json::json!({"kind":"text","text":summary}));
                }
                progress.outcome = Some(match outcome {
                    "compacted" | "declined" => Ok(RunOutcome::Completed),
                    "aborted" => Ok(RunOutcome::Cancelled),
                    "failed" if cancelled_failure => Ok(RunOutcome::Cancelled),
                    "failed" => Err(event["error"]
                        .as_str()
                        .filter(|text| !text.is_empty())
                        .unwrap_or("rpi compaction failed")
                        .into()),
                    outcome => Err(format!("rpi compaction did not complete: {outcome}")),
                });
            } else if matches!(event["type"].as_str(), Some("session_end" | "host_closed")) {
                progress.outcome =
                    Some(Err("rpi session ended before compaction completed".into()));
            }
            return (progress, is_run_event);
        }
        if event["type"] == "agent_settled" && self.accepted {
            self.compact_settled = true;
            if let Some(error) = self.stream_error.take() {
                progress.outcome = Some(Err(error));
                return (progress, is_run_event);
            }
            let completed = event["outcome"] == "completed";
            match self.messages.settle(event["finalText"].as_str(), completed) {
                Ok(delta) => progress.deltas.extend(delta),
                Err(error) => {
                    progress.outcome = Some(Err(error));
                    return (progress, is_run_event);
                }
            }
            progress.outcome = Some(match event["outcome"].as_str().unwrap_or("unknown") {
                "aborted" => Ok(RunOutcome::Cancelled),
                "failed" => Err(event["error"]
                    .as_str()
                    .filter(|error| !error.is_empty())
                    .map(str::to_owned)
                    .or_else(|| self.messages.error.clone())
                    .unwrap_or_else(|| {
                        "rpi run failed before completing the reply; check the agent stderr log"
                            .into()
                    })),
                "completed" if self.messages.stop_reason.as_deref() == Some("length") => {
                    Ok(RunOutcome::TokenLimit)
                }
                "completed" => Ok(RunOutcome::Completed),
                outcome => Err(format!("rpi run did not complete: {outcome}")),
            });
        } else if matches!(event["type"].as_str(), Some("session_end" | "host_closed")) {
            progress.outcome = Some(Err("rpi session ended before the prompt completed".into()));
        } else if self.stream_error.is_none() {
            // Retain the lease and drain native events after a projection
            // failure, but never emit further chunks from the poisoned stream.
            match self.messages.event(event) {
                Ok(deltas) => progress.deltas = deltas,
                Err(error) => {
                    self.stream_error.get_or_insert(error);
                }
            }
        }
        (progress, is_run_event)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    include!("run_compact_tests.rs");
    include!("run_identity_tests.rs");
    include!("run_execution_tests.rs");

    #[test]
    fn acceptance_is_correlated_and_settlement_repairs_the_tail() {
        let mut run = RunTracker::new(json!("request"));
        let unrelated = run.observe(
            &json!({"type":"response","id":"other","success":true,"data":{"accepted":true}}),
            false,
        );
        assert!(!unrelated.accepted);
        assert!(unrelated.outcome.is_none());
        let invalid = run.observe(
            &json!({"type":"response","id":"request","success":true,"data":{}}),
            false,
        );
        assert!(!invalid.accepted);
        assert!(invalid.outcome.unwrap().is_err());
        assert!(run
            .observe(
                &json!({"type":"agent_settled","outcome":"completed"}),
                false
            )
            .outcome
            .is_none());
        let ack = json!({"type":"response","id":"request","success":true,"data":{"accepted":true}});
        assert!(run.observe(&ack, false).accepted);
        assert!(!run.observe(&ack, false).accepted);
        assert!(run
            .observe(&json!({"type":"agent_end"}), false)
            .outcome
            .is_none());
        let update = run.observe(
            &json!({"type":"message_update","eventType":"text_delta","delta":"你好🌊"}),
            false,
        );
        assert_eq!(
            update.deltas,
            json!([{"kind":"text","text":"你好🌊"}])
                .as_array()
                .unwrap()
                .to_vec()
        );
        let update = run.observe(
            &json!({"type":"agent_settled","outcome":"completed","finalText":"你好🌊，完成。"}),
            false,
        );
        assert_eq!(update.deltas[0]["text"], "，完成。");
        assert_eq!(update.outcome, Some(Ok(RunOutcome::Completed)));
    }

    #[test]
    fn rewritten_final_snapshot_is_sent_as_a_correction_and_the_run_completes() {
        // floorit#41: this used to fail the run and lose the saved reply.
        let mut run = RunTracker::new(json!(1));
        run.observe(
            &json!({"type":"response","id":1,"success":true,"data":{"accepted":true}}),
            false,
        );
        run.observe(
            &json!({"type":"message_update","eventType":"text_delta","delta":"first"}),
            false,
        );
        let update=run.observe(&json!({"type":"message_end","message":{"role":"assistant","content":[{"type":"text","text":"different"}]}}),false);
        assert!(update.outcome.is_none());
        // message_end is provisional (tools may still run); only finalText corrects.
        assert!(update.deltas.is_empty());
        let settled = run.observe(
            &json!({"type":"agent_settled","outcome":"completed","finalText":"different"}),
            false,
        );
        assert_eq!(
            settled.deltas[0],
            json!({"kind":"text","text":"different","replaceText":true})
        );
        assert_eq!(settled.outcome, Some(Ok(RunOutcome::Completed)));
    }
}
