//! Project autonomous main-lane executions from correlated native RPC frames.
use crate::host::HostSession;
use crate::message::MessageProjection;
use crate::run::{RunOutcome, RunProgress};
use serde_json::{json, Value};
use std::time::Duration;

#[derive(Default)]
pub struct ExternalRunTracker {
    execution: Option<String>,
    messages: MessageProjection,
    stream_error: Option<String>,
}

impl ExternalRunTracker {
    pub fn new(message_ids_required: bool) -> Self {
        let mut tracker = Self::default();
        tracker.messages.require_message_ids(message_ids_required);
        tracker
    }

    pub fn active(&self) -> bool {
        self.execution.is_some()
    }

    pub fn follows(&self, event: &Value) -> bool {
        is_autonomous(event)
            && self
                .execution
                .as_deref()
                .is_some_and(|execution| event["executionId"].as_str() == Some(execution))
    }

    pub fn observe(&mut self, event: &Value) -> RunProgress {
        let mut progress = RunProgress::default();
        match event["type"].as_str() {
            Some("host_closed" | "session_end") if self.active() => {
                self.reset();
                progress.outcome = Some(Err("rpi session ended before the run completed".into()));
            }
            Some("execution_started") if !self.active() && is_autonomous(event) => {
                self.execution = event["executionId"].as_str().map(str::to_owned);
            }
            Some("agent_settled") if self.follows(event) => self.settle(event, &mut progress),
            Some("message_start" | "message_update" | "message_end" | "tool_execution_start")
                if self.follows(event) && self.stream_error.is_none() =>
            {
                match self.messages.event(event) {
                    Ok(deltas) => progress.deltas = deltas,
                    Err(error) => self.stream_error = Some(error),
                }
            }
            _ => {}
        }
        progress
    }

    fn settle(&mut self, event: &Value, progress: &mut RunProgress) {
        progress.outcome = Some(self.settle_outcome(event, progress));
        self.reset();
    }

    fn settle_outcome(
        &mut self,
        event: &Value,
        progress: &mut RunProgress,
    ) -> Result<RunOutcome, String> {
        if let Some(error) = self.stream_error.take() {
            return Err(error);
        }
        let completed = event["outcome"] == "completed";
        let final_text = event["finalText"].as_str();
        progress
            .deltas
            .extend(self.messages.settle(final_text, completed)?);
        match event["outcome"].as_str().unwrap_or("unknown") {
            "aborted" => Ok(RunOutcome::Cancelled),
            "completed" if self.messages.stop_reason.as_deref() == Some("length") => {
                Ok(RunOutcome::TokenLimit)
            }
            "completed" | "compacted" | "declined" => Ok(RunOutcome::Completed),
            "failed" => Err(event["error"]
                .as_str()
                .filter(|error| !error.is_empty())
                .map(str::to_owned)
                .or_else(|| self.messages.error.clone())
                .unwrap_or_else(|| "rpi run failed before completing the reply".into())),
            outcome => Err(format!("rpi run did not complete: {outcome}")),
        }
    }

    fn reset(&mut self) {
        *self = Self::new(self.messages.message_ids_required);
    }
}

fn is_autonomous(event: &Value) -> bool {
    event["lane"] == "main" && event.get("requestId") == Some(&Value::Null)
}

/// Native persists initial user input before emitting `agent_start`. That
/// frame's run ID is the operation record's ID. Read a bounded recent page
/// (including open operations) and accept only that exact record. The current
/// leaf and file tail may already belong to an entirely different run.
pub async fn initial_user_messages(host: &HostSession, run_id: &str) -> Vec<Value> {
    if !host.supports_command("get_history") {
        return Vec::new();
    }
    let Ok(history) = host
        .command(
            "get_history",
            json!({"limit":32}),
            Duration::from_millis(500),
        )
        .await
    else {
        return Vec::new();
    };
    take_initial_users(history, run_id)
}

fn take_initial_users(mut history: Value, run_id: &str) -> Vec<Value> {
    for (key, open) in [("openOperations", true), ("records", false)] {
        let Some(records) = history.get_mut(key).and_then(Value::as_array_mut) else {
            continue;
        };
        if let Some(record) = records.iter_mut().find(|record| {
            record["id"] == run_id
                && record["lane"] == "main"
                && (open || record["type"] == "operation_started")
                && record["intent"]["kind"] == "run"
        }) {
            // Provisioned entries carry IDs on hosts that populate this field.
            let intent = &mut record["intent"];
            if let Some(entries) = intent["initialMessages"]
                .as_array()
                .filter(|entries| !entries.is_empty())
            {
                return entries
                    .iter()
                    .filter_map(|entry| {
                        let mut message = entry["message"].clone();
                        if !display_user(&message) {
                            return None;
                        }
                        if let Some(id) = entry["id"].as_str() {
                            message["entryId"] = json!(id);
                        }
                        Some(message)
                    })
                    .collect();
            }
            // Current native RPC exposes the input here but omits its entry ID.
            return match intent["originalPrompt"].take() {
                Value::Array(messages) => messages.into_iter().filter(display_user).collect(),
                _ => Vec::new(),
            };
        }
    }
    Vec::new()
}

fn display_user(message: &Value) -> bool {
    message["role"] == "user" && message["isMeta"] != true
}

#[cfg(test)]
#[path = "external_run_tests.rs"]
mod tests;
