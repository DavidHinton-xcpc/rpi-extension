//! Forward autonomous main-lane executions through the ACP session writer.
use crate::{diagln, protocol::Writer};
use rpi_extcore::{
    external_run::{initial_user_messages, ExternalRunTracker},
    host::HostSession,
    run::RunOutcome,
};
use serde_json::{json, Value};
use std::{sync::Arc, time::Duration};
use tokio::{
    sync::{broadcast, oneshot, watch, Mutex},
    task::JoinHandle,
};

#[derive(Default)]
pub(crate) struct PumpSlot {
    state: Mutex<PumpState>,
    gate: Arc<Mutex<()>>,
}

#[derive(Default)]
struct PumpState {
    pending: Option<broadcast::Receiver<Value>>,
    running: Option<ExternalRunPump>,
    stopped: bool,
}

impl PumpSlot {
    pub(crate) fn subscribe(host: &HostSession) -> Self {
        Self {
            state: Mutex::new(PumpState {
                pending: host
                    .supports_correlated_execution()
                    .then(|| host.subscribe_raw()),
                ..PumpState::default()
            }),
            ..Self::default()
        }
    }

    /// Block live output while a load prepares and delivers history.
    pub(crate) async fn pause(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.gate.lock().await
    }

    /// Consume the early subscription after new/resume. A successful load
    /// replaces the subscription with the one taken at its replay boundary.
    pub(crate) async fn start(
        &self,
        session_id: &str,
        writer: Arc<Writer>,
        host: Arc<HostSession>,
        replay_events: Option<broadcast::Receiver<Value>>,
    ) {
        let mut state = self.state.lock().await;
        if state.stopped {
            return;
        }
        if replay_events.is_some() {
            state.pending = replay_events;
            if let Some(pump) = state.running.take() {
                pump.stop().await;
            }
        }
        if let Some(events) = state.pending.take() {
            state.running = Some(ExternalRunPump::spawn(
                session_id.to_owned(),
                writer,
                events,
                host,
                Arc::clone(&self.gate),
            ));
        }
    }

    pub(crate) async fn prompt_order(&self) -> Option<PromptOrder> {
        self.state
            .lock()
            .await
            .running
            .as_ref()
            .map(|pump| PromptOrder {
                turns: pump.turns.clone(),
                _done: None,
            })
    }

    pub(crate) async fn stop(&self) {
        let mut state = self.state.lock().await;
        state.stopped = true;
        state.pending = None;
        if let Some(pump) = state.running.take() {
            pump.stop().await;
        }
    }
}

/// The pump acknowledges an owned execution after publishing any preceding
/// autonomous output. The prompt holds the completion sender until its own
/// output has been written, so a subsequent autonomous execution waits too.
pub(crate) struct PromptOrder {
    turns: watch::Receiver<Option<Arc<OwnedTurn>>>,
    _done: Option<oneshot::Sender<()>>,
}

impl PromptOrder {
    pub(crate) async fn enter(&mut self, execution: &str) {
        let Ok(turn) = self
            .turns
            .wait_for(|turn| {
                turn.as_ref()
                    .is_some_and(|turn| turn.execution == execution)
            })
            .await
        else {
            return;
        };
        self._done = turn
            .as_ref()
            .and_then(|turn| turn.done.lock().unwrap().take());
    }
}

struct OwnedTurn {
    execution: String,
    done: std::sync::Mutex<Option<oneshot::Sender<()>>>,
}

struct ExternalRunPump {
    writer: Arc<Writer>,
    stop: watch::Sender<bool>,
    turns: watch::Receiver<Option<Arc<OwnedTurn>>>,
    handle: JoinHandle<()>,
}

impl ExternalRunPump {
    fn spawn(
        session_id: String,
        writer: Arc<Writer>,
        events: broadcast::Receiver<Value>,
        host: Arc<HostSession>,
        gate: Arc<Mutex<()>>,
    ) -> Self {
        let (stop, cancelled) = watch::channel(false);
        let (published, turns) = watch::channel(None);
        let handle = tokio::spawn(run_pump(
            session_id,
            writer.clone(),
            events,
            host,
            gate,
            cancelled,
            published,
        ));
        Self {
            writer,
            stop,
            turns,
            handle,
        }
    }

    async fn stop(mut self) {
        self.stop.send_replace(true);
        if tokio::time::timeout(Duration::from_secs(2), &mut self.handle)
            .await
            .is_err()
        {
            // A partially written JSONL frame makes the connection terminal.
            self.writer.close();
            self.handle.abort();
            let _ = (&mut self.handle).await;
        }
    }
}

impl Drop for ExternalRunPump {
    fn drop(&mut self) {
        self.handle.abort();
    }
}

async fn run_pump(
    session_id: String,
    writer: Arc<Writer>,
    events: broadcast::Receiver<Value>,
    host: Arc<HostSession>,
    gate: Arc<Mutex<()>>,
    cancelled: watch::Receiver<bool>,
    turns: watch::Sender<Option<Arc<OwnedTurn>>>,
) {
    // The run announced as started, until its end is announced.
    let mut announced_run: Option<String> = None;
    pump_events(
        &session_id,
        &writer,
        events,
        host,
        gate,
        cancelled,
        turns,
        &mut announced_run,
    )
    .await;
    // Whatever ended the pump (host closed, lagged stream, writer failure or a restart on
    // load), do not leave the client waiting for an end that will never be seen. Best effort.
    if let Some(run) = announced_run {
        let _ = writer
            .notify_external_run_state(
                &session_id,
                &run,
                "cancelled",
                Some("rpi-acp stopped following the run"),
            )
            .await;
    }
}

#[allow(clippy::too_many_arguments)]
async fn pump_events(
    session_id: &str,
    writer: &Arc<Writer>,
    mut events: broadcast::Receiver<Value>,
    host: Arc<HostSession>,
    gate: Arc<Mutex<()>>,
    mut cancelled: watch::Receiver<bool>,
    turns: watch::Sender<Option<Arc<OwnedTurn>>>,
    announced_run: &mut Option<String>,
) {
    let mut tracker = ExternalRunTracker::new(host.supports_message_ids());
    let mut looked_up_initial_prompt = false;
    let mut own_output: Option<oneshot::Receiver<()>> = None;
    loop {
        let frame = tokio::select! {
            biased;
            _ = cancelled.changed() => return,
            _ = writer.terminal() => return,
            frame = events.recv() => frame,
        };
        let event = match frame {
            Ok(event) => event,
            Err(broadcast::error::RecvError::Lagged(skipped)) => {
                diagln!("[rpi-acp] session {session_id}: external-run pump lost {skipped} events; load to resynchronize");
                return;
            }
            Err(broadcast::error::RecvError::Closed) => return,
        };
        if matches!(event["type"].as_str(), Some("host_closed" | "session_end")) {
            return;
        }
        if event["type"] == "execution_started" && event["lane"] == "main" {
            if let Some(done) = own_output.take() {
                tokio::select! {
                    biased;
                    _ = cancelled.changed() => return,
                    _ = writer.terminal() => return,
                    _ = done => {},
                }
            }
            if let Some(execution) = event["executionId"]
                .as_str()
                .filter(|_| event["requestId"].is_string())
            {
                let (done, completed) = oneshot::channel();
                own_output = Some(completed);
                turns.send_replace(Some(Arc::new(OwnedTurn {
                    execution: execution.to_owned(),
                    done: std::sync::Mutex::new(Some(done)),
                })));
                continue;
            }
        }
        let _gate = tokio::select! {
            biased;
            _ = cancelled.changed() => return,
            _ = writer.terminal() => return,
            guard = gate.lock() => guard,
        };
        let pinned = tracker.follows(&event);
        let progress = tracker.observe(&event);
        let mut updates = Vec::new();
        if pinned && event["type"] == "agent_start" && announced_run.is_none() {
            let run = event["runId"]
                .as_str()
                .or_else(|| event["executionId"].as_str())
                .unwrap_or("run")
                .to_owned();
            if writer
                .notify_external_run_state(&session_id, &run, "started", None)
                .await
                .is_err()
            {
                return;
            }
            *announced_run = Some(run);
        }
        if pinned && event["type"] == "agent_start" && !looked_up_initial_prompt {
            looked_up_initial_prompt = true;
            if let Some(run_id) = event["runId"].as_str() {
                let messages = tokio::select! {
                    biased;
                    _ = cancelled.changed() => return,
                    _ = writer.terminal() => return,
                    messages = initial_user_messages(&host, run_id) => messages,
                };
                for message in messages {
                    updates.extend(crate::history::live_user_updates(message));
                }
            }
        }
        // Steers arriving during a run each have their own committed end frame.
        if pinned && event["type"] == "message_end" && event["message"]["role"] == "user" {
            let mut message = event["message"].clone();
            if let Some(id) = event["messageId"].as_str() {
                message["entryId"] = json!(id);
            }
            updates.extend(crate::history::live_user_updates(message));
        }
        updates.extend(progress.deltas.into_iter().map(crate::session::text_update));
        if pinned {
            updates.extend(crate::session::external_run_updates(&event));
        }
        for update in updates {
            if *cancelled.borrow()
                || writer
                    .notify_external_run(json!({"sessionId": session_id, "update": update}))
                    .await
                    .is_err()
            {
                return;
            }
        }
        if let Some(outcome) = progress.outcome {
            looked_up_initial_prompt = false;
            let state = match &outcome {
                Ok(RunOutcome::Cancelled) => "cancelled",
                Ok(_) => "completed",
                Err(_) => "failed",
            };
            let mut reason = None;
            if let Err(error) = outcome {
                diagln!("[rpi-acp] session {session_id}: external run did not complete: {error}");
                reason = Some(error);
            }
            if let Some(run) = announced_run.take() {
                if writer
                    .notify_external_run_state(&session_id, &run, state, reason.as_deref())
                    .await
                    .is_err()
                {
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "external_run_pump_live_tests.rs"]
mod live_tests;
