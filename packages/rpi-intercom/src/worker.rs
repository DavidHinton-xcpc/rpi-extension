//! One thread owns one native host and its transcript for the entire conversation.
use crate::{lock, saved::Checkpoint, Owner};
use rpi_extcore::{
    host::{HostSession, SessionOptions},
    resources::{ResourceSelection, ResourceStartup, ResourceTools},
    run::RunOutcome,
};
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};
use tokio::sync::{mpsc, watch};
use uuid::Uuid;

pub const MAX_TEXT: usize = 16000;
pub const REPORT_LIMIT: usize = 8192;

pub struct Config {
    pub role: String,
    pub project: PathBuf,
    pub provider: String,
    pub model: String,
    pub read: bool,
    pub checkout: Option<crate::worktree::Checkout>,
}

enum Operation {
    Changes(Option<String>),
    Check(crate::checks::Check, u64),
    #[cfg(unix)]
    Integrate(crate::integration::Plan),
}
struct Review {
    operation: Operation,
    tx: tokio::sync::oneshot::Sender<Result<Value, String>>,
}
struct Job {
    text: String,
    timeout: Duration,
}

#[derive(PartialEq, Eq, Debug, Clone, Copy)]
enum Phase {
    Starting,
    Restoring,
    Idle,
    Running,
    Checking,
    #[cfg(unix)]
    Integrating,
    Failed,
    Stopping,
}

struct State {
    phase: Phase,
    turn: u64,
    report: Option<Value>,
    notification: &'static str,
    last_check: Option<Value>,
    integration_cancel: Option<watch::Sender<bool>>,
}

impl State {
    fn ready(&mut self) {
        // The first message may already be waiting while the native host starts.
        if self.phase == Phase::Restoring {
            self.notification = "restored";
        }
        if matches!(self.phase, Phase::Starting | Phase::Restoring) {
            self.phase = Phase::Idle;
        }
    }

    fn submit(&mut self, tx: &mpsc::Sender<Job>, job: Job) -> Result<u64, String> {
        if !matches!(self.phase, Phase::Idle | Phase::Starting) {
            return Err("worker is busy or closed, check intercom_list".into());
        }
        if self.turn >= u64::MAX - 2 {
            return Err("worker turn limit reached".into());
        }
        tx.try_send(job).map_err(|_| "worker unavailable")?;
        self.turn += 1;
        self.last_check = None;
        self.phase = Phase::Running;
        Ok(self.turn)
    }
}

// Reservations refer only to worker state, never the channel that owns the plan.
#[cfg(unix)]
pub struct Reservation(Arc<Mutex<State>>);
#[cfg(unix)]
impl Drop for Reservation {
    fn drop(&mut self) {
        let mut state = lock(&self.0);
        state.integration_cancel = None;
        if state.phase == Phase::Integrating {
            state.phase = Phase::Idle;
        }
    }
}

pub struct Worker {
    pub id: String,
    pub config: Config,
    persistent: bool,
    state: Arc<Mutex<State>>,
    tx: mpsc::Sender<Job>,
    stop: watch::Sender<bool>,
    review: mpsc::Sender<Review>,
    base: std::sync::OnceLock<String>,
}

impl Worker {
    pub fn start(
        id: Uuid,
        config: Config,
        checkpoint: Option<Checkpoint>,
        owner: Arc<Owner>,
    ) -> Result<(Arc<Self>, thread::JoinHandle<()>), String> {
        let (tx, rx) = mpsc::channel(1);
        let (review, reviews) = mpsc::channel(1);
        let (stop, stop_rx) = watch::channel(false);
        let (turn, report, restoring) = checkpoint
            .as_ref()
            .map(Checkpoint::initial)
            .unwrap_or_default();
        let worker = Arc::new(Self {
            id: id.to_string(),
            persistent: checkpoint.is_some(),
            review,
            base: std::sync::OnceLock::new(),
            config,
            tx,
            stop,
            state: Arc::new(Mutex::new(State {
                phase: if restoring {
                    Phase::Restoring
                } else {
                    Phase::Starting
                },
                turn,
                report,
                notification: "none",
                last_check: None,
                integration_cancel: None,
            })),
        });
        let task = worker.clone();
        let handle = thread::Builder::new()
            .name("intercom-worker".into())
            .spawn(move || {
                let result = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|e| e.to_string())
                    .and_then(|runtime| {
                        runtime.block_on(task.serve(&owner, rx, stop_rx, checkpoint, reviews))
                    });
                if let Err(error) = result {
                    let _ = task.publish(&owner, Err(error), None);
                }
            })
            .map_err(|e| e.to_string())?;
        Ok((worker, handle))
    }

    pub fn submit(&self, text: String, timeout: u64) -> Result<u64, String> {
        lock(&self.state).submit(
            &self.tx,
            Job {
                text,
                timeout: Duration::from_secs(timeout),
            },
        )
    }

    pub fn changes(&self, path: Option<String>) -> Result<crate::Receipt, String> {
        if self.config.checkout.is_none() || lock(&self.state).phase != Phase::Idle {
            return Err("review requires an idle worktree worker".into());
        }
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.review
            .try_send(Review {
                operation: Operation::Changes(path),
                tx,
            })
            .map_err(|_| "worker closed or review busy")?;
        Ok(rx)
    }

    #[cfg(unix)]
    pub fn reserve(
        &self,
        turn: u64,
        cancel: watch::Sender<bool>,
    ) -> Result<(Reservation, String), String> {
        let mut state = lock(&self.state);
        if state.phase != Phase::Idle || state.turn != turn {
            return Err("integration requires idle workers at the requested turns".into());
        }
        let base = self
            .base
            .get()
            .ok_or("integration requires worktree workers")?
            .clone();
        state.phase = Phase::Integrating;
        state.integration_cancel = Some(cancel);
        Ok((Reservation(self.state.clone()), base))
    }

    #[cfg(unix)]
    pub fn integrate(&self, plan: crate::integration::Plan) -> Result<crate::Receipt, String> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.review
            .try_send(Review {
                operation: Operation::Integrate(plan),
                tx,
            })
            .map_err(|_| "worker closed or review busy")?;
        Ok(rx)
    }

    pub fn check(&self, check: crate::checks::Check, turn: u64) -> Result<crate::Receipt, String> {
        let mut state = lock(&self.state);
        if self.config.checkout.is_none() || state.phase != Phase::Idle || state.turn != turn {
            return Err("check requires an idle worktree worker at the expected turn".into());
        }
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.review
            .try_send(Review {
                operation: Operation::Check(check, turn),
                tx,
            })
            .map_err(|_| "worker closed or review busy")?;
        state.phase = Phase::Checking;
        state.last_check = None;
        Ok(rx)
    }

    async fn run_check(&self, check: &crate::checks::Check, turn: u64) -> Result<Value, String> {
        let (tree, base) = self.checked_checkout().await?;
        #[cfg(unix)]
        let inputs = tree.input_hashes()?;
        let mut result = check.run(&tree.root).await?;
        self.checked_checkout().await.map_err(|_| {
            "checkout identity changed during check, discard the result and inspect before retrying"
        })?;
        #[cfg(unix)]
        if tree.input_hashes().as_ref() != Ok(&inputs) {
            result["passed"] = json!(false);
            result["status"] = json!("inputs_changed");
        }
        result["workerId"] = json!(self.id);
        result["turn"] = json!(turn);
        result["base"] = json!(base);
        result["worktree"] = json!(tree.root);
        Ok(result)
    }

    async fn inspect(&self, mut review: Review) {
        match review.operation {
            Operation::Changes(path) => {
                tokio::select! {
                    biased;
                    _ = review.tx.closed() => (),
                    result = self.review_changes(path.as_deref()) => {let _ = review.tx.send(result);}
                }
            }
            #[cfg(unix)]
            Operation::Integrate(plan) => {
                let result = tokio::select! {
                    biased;
                    _ = review.tx.closed() => return,
                    result = plan.run() => result,
                };
                drop(plan);
                let _ = review.tx.send(result);
            }
            Operation::Check(check, turn) => {
                let result = tokio::select! {
                    biased;
                    _ = review.tx.closed() => Err("check cancelled".into()),
                    result = self.run_check(&check, turn) => result,
                };
                // Drop the process guard before accepting another turn. A stop
                // during the check must not resurrect the worker.
                let mut state = lock(&self.state);
                if state.phase == Phase::Checking {
                    state.phase = Phase::Idle;
                    state.last_check = Some(match &result {
                        Ok(data) => {
                            json!({"turn":turn,"name":check.name,"status":data["status"],"exitCode":data["exitCode"]})
                        }
                        Err(_) => json!({"turn":turn,"name":check.name,"status":"unconfirmed"}),
                    });
                    let _ = review.tx.send(result);
                }
            }
        }
    }

    async fn checked_checkout(&self) -> Result<(&crate::worktree::Checkout, &str), String> {
        let tree = self.config.checkout.as_ref().ok_or("no worktree")?;
        let base = self.base.get().ok_or("missing worktree base")?;
        let parent = rpi_extcore::workspace::Project::new(&self.config.project)
            .map_err(|_| "project unavailable")?;
        tree.check(&parent, base).await?;
        Ok((tree, base))
    }

    async fn review_changes(&self, path: Option<&str>) -> Result<Value, String> {
        let (tree, base) = self.checked_checkout().await?;
        tree.review(path, base).await
    }

    pub fn stop(&self) {
        let mut state = lock(&self.state);
        if let Some(cancel) = state.integration_cancel.take() {
            cancel.send_replace(true);
        }
        state.phase = Phase::Stopping;
        self.stop.send_replace(true);
    }

    pub fn view(&self, full: bool) -> Value {
        let state = lock(&self.state);
        let mut row = json!({"workerId":self.id,"role":self.config.role,"provider":self.config.provider,
            "model":self.config.model,"read":self.config.read,"persist":self.persistent,"turn":state.turn,
            "status":match state.phase {
                Phase::Starting => "starting", Phase::Restoring => "restoring", Phase::Idle => "idle", Phase::Running => "running",
                #[cfg(unix)]
                Phase::Integrating => "integrating",
                Phase::Checking => "checking", Phase::Failed => "failed", Phase::Stopping => "stopping",
            }, "notification":state.notification});
        if let Some(checkout) = &self.config.checkout {
            row["worktree"] = json!(checkout.root);
            row["base"] = json!(self.base.get());
            row["lastCheck"] = json!(state.last_check);
            row["writePaths"] = json!(checkout.paths);
        }
        if full {
            row["report"] = if state.phase == Phase::Restoring {
                Value::Null
            } else {
                json!(state.report)
            };
        }
        row
    }

    pub fn notified(&self, turn: u64, status: &'static str) {
        let mut state = lock(&self.state);
        if state.report.as_ref().is_some_and(|r| r["turn"] == turn) {
            state.notification = status;
        }
    }

    fn publish(
        self: &Arc<Self>,
        owner: &Arc<Owner>,
        result: Result<String, String>,
        checkpoint: Option<(&mut Checkpoint, &str)>,
    ) -> Result<(), String> {
        let (turn, restoring) = {
            let state = lock(&self.state);
            (state.turn, state.phase == Phase::Restoring)
        };
        let (ok, text) = match result {
            Ok(t) => (true, t),
            Err(e) => (false, e),
        };
        let report = json!({"workerId":self.id,"role":self.config.role,"turn":turn,
            "ok":ok,"text":bounded(&text),"truncated":text.len()>REPORT_LIMIT});
        // Do not advertise an idle worker until the durable turn is committed.
        if let Some((checkpoint, leaf)) = checkpoint {
            checkpoint.save(turn, Some((&report, leaf)))?;
        }
        {
            let mut state = lock(&self.state);
            if state.phase == Phase::Stopping {
                return Ok(());
            }
            if let Some(cancel) = state.integration_cancel.take() {
                cancel.send_replace(true);
            }
            state.phase = if ok { Phase::Idle } else { Phase::Failed };
            state.report = Some(report.clone());
            state.notification = if restoring { "none" } else { "pending" };
        }
        // Reopening alone must not incur a coordinator model call, even on failure.
        if !restoring {
            owner.deliver(crate::Notification::Worker(self.clone(), turn), report);
        }
        Ok(())
    }

    async fn serve(
        self: &Arc<Self>,
        owner: &Arc<Owner>,
        mut rx: mpsc::Receiver<Job>,
        mut stop: watch::Receiver<bool>,
        mut checkpoint: Option<Checkpoint>,
        mut reviews: mpsc::Receiver<Review>,
    ) -> Result<(), String> {
        let temporary;
        let (home, saved_session) = if let Some(checkpoint) = checkpoint.as_ref() {
            (checkpoint.home().to_owned(), checkpoint.transcript()?)
        } else {
            temporary = tempfile::Builder::new()
                .prefix("rpi-intercom-")
                .tempdir()
                .map_err(|e| e.to_string())?;
            (temporary.path().to_owned(), None)
        };
        let reopening = saved_session.is_some();
        let cfg = &self.config;
        let exact = selection(cfg.read, cfg.checkout.is_some());
        if *stop.borrow() {
            return Ok(());
        }
        let mut project = cfg.project.clone();
        let mut prompt_role = cfg.role.clone();
        if let Some(tree) = &cfg.checkout {
            let base = tree
                .prepare(&cfg.project, checkpoint.as_ref().and_then(Checkpoint::base))
                .await?;
            if let Some(store) = checkpoint.as_mut() {
                store.set_base(base.clone());
            }
            let _ = self.base.set(base);
            project = tree.root.clone();
            prompt_role = format!(
                "{} (independent checkout, edit only the following text paths: {})",
                cfg.role,
                json!(tree.paths)
            );
        }
        if *stop.borrow() {
            return Ok(());
        }
        // Let extcore complete its own bounded startup and cleanup, even if stop races it.
        let host = HostSession::spawn_options(SessionOptions {
            executable: std::env::current_exe().map_err(|e| e.to_string())?,
            project,
            session_id: self.id.clone(),
            session_dir: Some(home.join("sessions")),
            saved_session,
            fork_source: None,
            timings_dir: home.join("timings"),
            model: Some(cfg.model.clone()),
            provider: Some(cfg.provider.clone()),
            permission_gate: false,
            bypass: false,
            resources: Some(ResourceStartup::Exact(exact.clone())),
        })
        .await
        .map_err(|_| {
            "native worker startup failed, check the rpi executable and model configuration"
        })?;
        let mut lifecycle = host.subscribe_raw();
        let result = tokio::select! {
            biased;
            _ = stop.changed() => Ok(()),
            _ = async {
                loop {
                    match lifecycle.recv().await {
                        Ok(event) if event["type"] == "host_closed" => break,
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                        _ => (),
                    }
                }
            } => Err("native worker exited unexpectedly".into()),
            result = async {
                let state = self.verify(&host, &exact).await?;
                if let Some(tree) = &cfg.checkout {
                    tree.configure(&host).await?;
                }
                if let Some(store) = checkpoint.as_mut() {
                    if reopening {
                        store.check_leaf(&state)?;
                    } else {
                        store.save(0, None)?;
                    }
                }
                lock(&self.state).ready();
                loop {
                    let job = tokio::select! {
                        review = reviews.recv() => {
                            let Some(review) = review else { break; };
                            self.inspect(review).await;
                            continue;
                        }
                        job = rx.recv() => {
                            let Some(job) = job else { break; };
                            job
                        }
                    };
                    if cfg.checkout.is_some() {
                        self.checked_checkout().await?;
                    }
                    if let Some(store) = checkpoint.as_mut() {
                        let turn = lock(&self.state).turn;
                        store.save(turn, None)?;
                    }
                    let answer = tokio::time::timeout(job.timeout, run(&host, &prompt_role, &job.text)).await
                        .map_err(|_| "worker timed out and was closed")??;
                    if let Some(store) = checkpoint.as_mut() {
                        let state = host.state().await.map_err(|_| "worker branch unavailable")?;
                        let leaf = crate::field(&state, "leafId", 512)?;
                        self.publish(owner, Ok(answer), Some((store, leaf)))?;
                    } else {
                        self.publish(owner, Ok(answer), None)?;
                    }
                }
                Ok(())
            } => result,
        };
        if result.is_err() || *stop.borrow() {
            let _ = tokio::time::timeout(Duration::from_secs(2), host.abort_run()).await;
        }
        host.shutdown().await;
        result
    }

    async fn verify(
        &self,
        host: &HostSession,
        expected: &ResourceSelection,
    ) -> Result<Value, String> {
        let observation = host
            .resource_state()
            .await
            .map_err(|_| "worker resource check failed")?;
        let body = &observation.body;
        let selected: ResourceSelection = serde_json::from_value(body["selection"].clone())
            .map_err(|_| "missing worker resource selection")?;
        let mut tools = serde_json::from_value::<Vec<String>>(body["modelEffectiveTools"].clone())
            .map_err(|_| "worker did not report active tools")?;
        tools.sort();
        if observation.session_id != self.id
            || selected != *expected
            || tools != tool_names(self.config.read, self.config.checkout.is_some())
            || body["loadedExtensions"] != json!([])
            || body["loadedSkills"] != json!([])
        {
            return Err(
                "worker session or active resources differ from the requested scope".into(),
            );
        }
        let state = host.state().await.map_err(|_| "worker state unavailable")?;
        if state["provider"] != self.config.provider || state["modelId"] != self.config.model {
            return Err("worker model differs from requested binding".into());
        }
        Ok(state)
    }
}

pub fn tool_names(read: bool, write: bool) -> Vec<String> {
    if write {
        vec!["edit".into(), "read".into(), "write".into()]
    } else if read {
        vec!["read".into()]
    } else {
        vec![]
    }
}
fn selection(read: bool, write: bool) -> ResourceSelection {
    ResourceSelection {
        version: 1,
        main_package: None,
        skills: vec![],
        extensions: vec![],
        instructions: vec![],
        tools: if read || write {
            ResourceTools::Only {
                names: tool_names(read, write),
            }
        } else {
            ResourceTools::None {}
        },
    }
}

fn bounded(text: &str) -> &str {
    let mut end = text.len().min(REPORT_LIMIT);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

async fn run(host: &HostSession, role: &str, text: &str) -> Result<String, String> {
    let prompt = format!(
        "You are the {role} worker. Return a concise final report to your coordinator.\n\n{text}"
    );
    let mut run = host
        .begin_prompt(prompt)
        .await
        .map_err(|_| "native worker did not accept the request")?;
    loop {
        let event = run
            .events
            .recv()
            .await
            .map_err(|_| "lost native worker events")?;
        match run.tracker.observe(&event, false).outcome {
            None => continue,
            Some(Ok(RunOutcome::Completed)) => {
                return event["finalText"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .map(str::to_owned)
                    .ok_or_else(|| "worker settled without a report".into())
            }
            Some(Ok(RunOutcome::Cancelled)) => return Err("worker cancelled".into()),
            Some(Ok(RunOutcome::TokenLimit)) => {
                return Err("worker reached the model output limit".into())
            }
            Some(Err(_)) => return Err("native worker run failed".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(phase: Phase) -> State {
        State {
            phase,
            turn: 0,
            report: None,
            notification: "none",
            last_check: None,
            integration_cancel: None,
        }
    }
    fn job() -> Job {
        Job {
            text: "hello".into(),
            timeout: Duration::from_secs(1),
        }
    }

    #[test]
    fn submitting_during_startup_reserves_the_first_turn() {
        let (tx, mut rx) = mpsc::channel(1);
        let mut s = state(Phase::Starting);
        assert_eq!(s.submit(&tx, job()), Ok(1));
        s.ready();
        assert_eq!(s.phase, Phase::Running);
        assert_eq!(rx.try_recv().unwrap().text, "hello");
        assert!(s.submit(&tx, job()).is_err());
        assert_eq!(s.turn, 1);
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn unavailable_worker_never_acknowledges_a_turn() {
        let (tx, rx) = mpsc::channel(1);
        for phase in [
            Phase::Stopping,
            Phase::Failed,
            Phase::Checking,
            #[cfg(unix)]
            Phase::Integrating,
        ] {
            let mut s = state(phase);
            s.ready();
            assert!(s.submit(&tx, job()).is_err());
            assert_eq!(s.phase, phase);
        }
        drop(rx);
        let mut s = state(Phase::Idle);
        assert!(s.submit(&tx, job()).is_err());
        assert_eq!(s.turn, 0);
    }

    #[test]
    #[cfg(unix)]
    fn integration_release_cannot_revive_a_stopped_worker() {
        for (before, after) in [
            (Phase::Integrating, Phase::Idle),
            (Phase::Stopping, Phase::Stopping),
        ] {
            let state = Arc::new(Mutex::new(state(before)));
            drop(Reservation(state.clone()));
            assert_eq!(lock(&state).phase, after);
        }
    }

    #[test]
    fn report_limit_preserves_utf8() {
        let prefix = "x".repeat(REPORT_LIMIT - 1);
        assert_eq!(bounded(&format!("{prefix}中文")), prefix);
        assert_eq!(bounded(&format!("{prefix}y")).len(), REPORT_LIMIT);
    }

    #[test]
    fn workers_have_exact_scope_and_cannot_recurse() {
        for read in [true, false] {
            let scope = selection(read, false);
            assert!(scope.extensions.is_empty() && scope.skills.is_empty());
            assert!(scope.main_package.is_none());
            assert_eq!(
                scope.tools,
                if read {
                    ResourceTools::Only {
                        names: vec!["read".into()],
                    }
                } else {
                    ResourceTools::None {}
                }
            );
        }
    }
}
