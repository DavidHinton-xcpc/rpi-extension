#![forbid(unsafe_code)]

//! `rpi-orchestrator` — DAG subagent orchestration for the rpi Rust agent.
//!
//! A subagent is a child `rpi` process. Three tools share one session-scoped
//! task graph:
//!
//! - `subagent` — run one bounded task (the delegation primitive),
//! - `plan`     — author/edit the DAG,
//! - `dispatch` — run the ready set (one wave per call).
//!
//! The graph lives in this process's memory for the life of a run. Switching
//! sessions clears it — a human decides whether to resume or start over, rather
//! than the extension silently replaying an old branch. `plan`/`dispatch`
//! results still carry the graph in `details` for inspection. Design and
//! stages: `DESIGN.md`.

mod control;
mod dispatch;
mod graph;
mod host;
mod kit;
mod lifecycle;
mod plan;
mod runtime;
mod spawn;
mod subagent;
mod tool_schema;

use runtime::Registration;
use serde_json::Value;
use std::sync::MutexGuard;

/// The orchestration graph owned by one registration.
///
/// The plan is session state: switching sessions must not let session B see or
/// dispatch session A's plan. The host injects `__rpi.sessionId` into every
/// plugin tool call ([`rpi_plugin_sdk::HOST_CONTEXT_KEY`]), so the current
/// session is known without the model supplying it. Sessionless tool calls
/// still use the graph of their registration.
#[derive(Default)]
pub(crate) struct GraphState {
    session: Option<String>,
    graph: graph::Graph,
    generation: u64,
}

/// The session id the host attached to this tool call, if any.
pub(crate) fn session_of(params: &Value) -> Option<String> {
    params
        .get(rpi_plugin_sdk::HOST_CONTEXT_KEY)
        .and_then(|ctx| ctx.get("sessionId"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
}

/// Lock the graph belonging to `params`' session.
///
/// A session change **resets** the graph: whether to resume an old plan or start
/// over is a human decision, not something the extension should silently replay.
/// A poisoned lock is recovered rather than panicking, mirroring the SDK's
/// tool-handle convention.
pub(crate) fn lock_graph<'a>(
    registration: &'a Registration,
    params: &Value,
) -> MutexGuard<'a, GraphState> {
    let session = session_of(params);
    let mut guard = registration.graph.lock().unwrap_or_else(|p| p.into_inner());
    if guard.session != session {
        guard.session = session;
        guard.graph = graph::Graph::default();
        guard.advance_generation();
    }
    guard
}

/// Rejoin a wave without changing the active session or touching a newer plan.
/// The generation also detects A -> B -> A switches with reused node ids.
pub(crate) fn lock_graph_for_wave<'a>(
    registration: &'a Registration,
    params: &Value,
    generation: u64,
) -> Result<MutexGuard<'a, GraphState>, String> {
    let guard = registration.graph.lock().unwrap_or_else(|p| p.into_inner());
    if guard.session != session_of(params) || guard.generation != generation {
        return Err(
            "plan or session changed while dispatch was running; stale results discarded".into(),
        );
    }
    Ok(guard)
}

impl GraphState {
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    pub(crate) fn advance_generation(&mut self) {
        self.generation = self
            .generation
            .checked_add(1)
            .expect("graph generation exhausted");
    }

    pub(crate) fn is_running(&self) -> bool {
        self.graph
            .nodes
            .iter()
            .any(|node| node.status == graph::Status::Running)
    }

    #[cfg(test)]
    pub(crate) fn graph(&self) -> &graph::Graph {
        &self.graph
    }

    pub(crate) fn graph_mut(&mut self) -> &mut graph::Graph {
        &mut self.graph
    }
}

/// Optional override for the orchestration guidance injected into the system
/// prompt. Guidance is **on by default whenever a goal is active** — `/goal`
/// implies orchestration, so no variable is needed. This only forces the decision:
/// `0/false/no/off` disables it even with a goal, `1/true/yes/on` enables it even
/// without one. When the host reports a tool inventory, the guide also
/// requires both `plan` and `dispatch` regardless of this override.
pub const GUIDE_ENV: &str = "RPI_ORCHESTRATOR_GUIDE";

/// Project-relative path of `rpi-goal`'s state. An active goal there is what turns
/// the guidance on — a deliberate coupling to `/goal` mode.
const GOALS_FILE: &str = ".rpi/goals.json";

const GUIDE_HEADING: &str = "## Subagent orchestration";

const GUIDE_SECTION: &str = r#"## Subagent orchestration

For work that has several steps, or steps that can run in parallel, use the
`plan` and `dispatch` tools instead of doing everything inline:

1. `plan` with action=set: write the task graph as nodes, each with an `id`, a
   self-contained `task`, and its `deps`.
2. `dispatch`: run the current ready wave. Nodes whose dependencies are done run
   in parallel (up to `maxParallel`).
3. Read the results, then `plan` with action=update (add/remove/re-dep/reset
   nodes) and `dispatch` again until the goal is met.

A subagent starts fresh and cannot see this conversation, so each node's `task`
must contain everything it needs. Prefer this over hand-rolling the whole
workflow with `bash`."#;

/// Tri-state read of [`GUIDE_ENV`]: `Some(true)` force on, `Some(false)` force
/// off, `None` means "decide from the goal state".
fn guide_override(value: Option<&str>) -> Option<bool> {
    match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("1" | "true" | "yes" | "on") => Some(true),
        Some("0" | "false" | "no" | "off") => Some(false),
        _ => None,
    }
}

/// Whether `rpi-goal` has an active goal in this project. Parsed leniently: any
/// read or parse problem simply means "no goal".
fn active_goal_from(text: &str) -> bool {
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return false;
    };
    let Some(active) = value.get("active") else {
        return false;
    };
    !active.is_null() && active.get("status").and_then(Value::as_str) == Some("active")
}

fn active_goal_in_project(cwd: &std::path::Path) -> bool {
    match std::fs::read_to_string(cwd.join(GOALS_FILE)) {
        Ok(text) => active_goal_from(&text),
        Err(_) => false,
    }
}

// The guide describes a complete workflow. If the host can report its
// effective tools, both steps must be available in this session.
fn guide_tools_available(context: &Value) -> bool {
    context["tools"].as_array().is_none_or(|tools| {
        ["plan", "dispatch"]
            .iter()
            .all(|name| tools.iter().any(|tool| tool == *name))
    })
}

fn guide_enabled(registration: &Registration) -> bool {
    // Never inject into a subagent: it has no `plan`/`dispatch`, and telling it to
    // use them would just waste a turn.
    if std::env::var(crate::spawn::SUBAGENT_ENV).is_ok() {
        return false;
    }
    let preference = guide_override(std::env::var(GUIDE_ENV).ok().as_deref());
    if preference == Some(false) {
        return false;
    }
    let context = registration
        .host
        .as_ref()
        .and_then(host::Runtime::event_context)
        .unwrap_or(Value::Null);
    guide_tools_available(&context)
        && preference.unwrap_or_else(|| {
            let cwd = context["cwd"]
                .as_str()
                .map(std::path::PathBuf::from)
                .or_else(|| std::env::current_dir().ok());
            cwd.as_deref().is_some_and(active_goal_in_project)
        })
}

fn write_out(out: &mut rpi_plugin_sdk::callbacks::Output<'_>, value: Value) {
    if out.is_available() {
        out.write(value.to_string());
    }
}

rpi_plugin_sdk::string_handler! {
/// Append the orchestration guidance to the system prompt, only when opted in.
///
/// Replacement contract: the handler reads the base prompt from the event's
/// `systemPrompt` and writes `{"systemPrompt": "..."}` when it changed it, or
/// `{}` (no change) otherwise. A malformed envelope declines rather than
/// replacing the host's prompt with our section alone.
fn on_before_agent_start(event_json, out, owner) {
    if !runtime::callback(owner).as_deref().is_some_and(guide_enabled) {
        write_out(out, serde_json::json!({}));
        return 0;
    }
    let parsed: Value = match serde_json::from_str(event_json) {
        Ok(value) => value,
        Err(_) => {
            write_out(out, serde_json::json!({}));
            return 0;
        }
    };
    let base = parsed
        .get("systemPrompt")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if base.contains(GUIDE_HEADING) {
        write_out(out, serde_json::json!({}));
        return 0;
    }
    let next = format!("{base}\n\n{GUIDE_SECTION}");
    write_out(out, serde_json::json!({"systemPrompt": next}));
    0
}
}

fn register(api: &rpi_plugin_sdk::PluginApi, cleanup: Option<lifecycle::Register>) -> i32 {
    let Some(register_tool) = api.register_tool else {
        return 1;
    };
    let slot = match cleanup {
        Some(cleanup) => match runtime::install(api, cleanup) {
            Ok(slot) => slot,
            Err(rc) => return rc,
        },
        None => runtime::LEGACY_SLOT,
    };
    if let Some(register_prompt) = api.register_before_agent_start {
        let rc = register_prompt(
            on_before_agent_start,
            rpi_plugin_sdk::callbacks::free_string,
            runtime::callback_data(slot),
        );
        if rc != 0 {
            return rc;
        }
    }
    let callbacks = kit::callbacks_for(slot);
    for (name, execute) in ["subagent", "plan", "dispatch"]
        .into_iter()
        .zip(callbacks.executes)
    {
        let schema = crate::tool_schema::tool_schema(name);
        let rc = register_tool(
            &schema,
            execute,
            callbacks.poll,
            callbacks.cancel,
            callbacks.destroy,
            crate::kit::plugin_free_string,
        );
        if rc != 0 {
            return rc;
        }
    }
    if cleanup.is_none() {
        runtime::install_legacy(api);
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Mutex, OnceLock};

    fn registration() -> &'static Registration {
        static REGISTRATION: OnceLock<Registration> = OnceLock::new();
        REGISTRATION.get_or_init(Registration::default)
    }

    #[test]
    fn guide_requires_both_workflow_tools_when_known() {
        for tools in [vec![], vec!["plan"], vec!["dispatch"], vec!["subagent"]] {
            assert!(!guide_tools_available(&serde_json::json!({"tools":tools})));
        }
        assert!(guide_tools_available(
            &serde_json::json!({"tools":["dispatch","plan"]})
        ));
        assert!(guide_tools_available(&Value::Null));
        assert!(guide_tools_available(
            &serde_json::json!({"cwd":"/project"})
        ));
    }

    #[test]
    fn guide_env_override_is_tri_state() {
        for value in ["1", "true", "TRUE", "yes", "on", " on "] {
            assert_eq!(guide_override(Some(value)), Some(true), "{value}");
        }
        for value in ["0", "false", "no", "off", " OFF "] {
            assert_eq!(guide_override(Some(value)), Some(false), "{value}");
        }
        assert_eq!(guide_override(None), None);
        assert_eq!(guide_override(Some("")), None);
        assert_eq!(guide_override(Some("whatever")), None);
    }

    #[test]
    fn active_goal_is_detected_from_the_project_state() {
        assert!(active_goal_from(
            r#"{"active":{"status":"active"},"archived":[]}"#
        ));
        assert!(!active_goal_from(r#"{"active":null,"archived":[]}"#));
        assert!(!active_goal_from(r#"{"active":{"status":"paused"}}"#));
        assert!(!active_goal_from(r#"{"active":{"status":"complete"}}"#));
        assert!(!active_goal_from("{}"));
        assert!(!active_goal_from("not json"));
    }

    /// These tests reuse a fixture registration. A failed test still releases its lock.
    static GRAPH_TEST_LOCK: Mutex<()> = Mutex::new(());

    fn graph_test_guard() -> MutexGuard<'static, ()> {
        GRAPH_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn params_for(session: Option<&str>) -> Value {
        match session {
            Some(id) => serde_json::json!({
                rpi_plugin_sdk::HOST_CONTEXT_KEY: { "sessionId": id }
            }),
            None => serde_json::json!({}),
        }
    }

    #[test]
    fn cancellation_before_the_first_chunk_keeps_the_whole_plan_retryable() {
        let _serial = graph_test_guard();
        let mut params = params_for(Some("cancel-before-first-chunk"));
        params["action"] = serde_json::json!("set");
        params["maxParallel"] = serde_json::json!(1);
        params["nodes"] = serde_json::json!([
            {"id":"a", "task":"a"},
            {"id":"b", "task":"b"},
            {"id":"dependent", "task":"dependent", "deps":["a"]}
        ]);
        let control = crate::control::Control::default();
        let progress = std::sync::mpsc::channel().0;
        crate::plan::plan(registration(), &params, &control, &progress).unwrap();
        crate::dispatch::dispatch_with(
            registration(),
            &params,
            &control,
            &progress,
            |graph, ready, parallel, control, progress, parent, cwd| {
                // Cancel after dispatch marks the ready set running, but
                // before run_wave starts its first chunk. No child may run.
                control.cancel();
                crate::dispatch::run_wave(graph, ready, parallel, control, progress, parent, cwd)
            },
        )
        .unwrap();
        {
            let state = lock_graph(registration(), &params);
            for node in &state.graph().nodes {
                assert_eq!(
                    node.status,
                    graph::Status::Pending,
                    "unstarted node {} became {:?}",
                    node.id,
                    node.status
                );
            }
        }
        let control = crate::control::Control::default();
        let fixture = |_: &graph::Graph,
                       ready: &[String],
                       _: usize,
                       _: &crate::control::Control,
                       _: &crate::kit::Progress,
                       _: &crate::host::Selection,
                       _: Option<&std::path::Path>| {
            ready
                .iter()
                .map(|id| (id.clone(), Ok("fixture success".into())))
                .collect()
        };
        // Retrying without resetting the graph completes the independent nodes,
        // then their dependent on the next wave. The fixture launches no child.
        crate::dispatch::dispatch_with(registration(), &params, &control, &progress, fixture)
            .unwrap();
        assert_eq!(
            lock_graph(registration(), &params).graph().ready(),
            vec!["dependent"]
        );
        crate::dispatch::dispatch_with(registration(), &params, &control, &progress, fixture)
            .unwrap();
        assert!(lock_graph(registration(), &params)
            .graph()
            .nodes
            .iter()
            .all(|node| node.status == graph::Status::Done));
    }

    #[test]
    fn verification_keeps_plan_readable_and_does_not_commit_into_a_new_session() {
        use std::time::{Duration, Instant};
        let _serial = graph_test_guard();
        let marker_name = format!(
            "rpi-verify-review-{}-{}.txt",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let marker = std::env::current_dir().unwrap().join(&marker_name);
        #[cfg(windows)]
        let verify = format!("echo started>{marker_name} & ping -n 31 127.0.0.1 >nul");
        #[cfg(unix)]
        let verify = format!(
            "printf started > '{}'; sleep 30",
            marker.to_string_lossy().replace('\'', "'\\''")
        );
        let mut params = params_for(Some("verification-a"));
        params["action"] = serde_json::json!("set");
        params["nodes"] = serde_json::json!([{"id":"x", "task":"original", "verify":verify}]);
        let control = crate::control::Control::default();
        crate::plan::plan(
            registration(),
            &params,
            &control,
            &std::sync::mpsc::channel().0,
        )
        .unwrap();
        let wave_params = params.clone();
        let wave_control = control.clone();
        let wave = std::thread::spawn(move || {
            crate::dispatch::dispatch_with(
                registration(),
                &wave_params,
                &wave_control,
                &std::sync::mpsc::channel().0,
                |_, ready, _, _, _, _, _| {
                    ready
                        .iter()
                        .map(|id| (id.clone(), Ok("fixture result".into())))
                        .collect()
                },
            )
        });
        let setup_deadline = Instant::now() + Duration::from_secs(5);
        while !marker.exists() && Instant::now() < setup_deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let verification_started = marker.exists();
        let (tx, rx) = std::sync::mpsc::channel();
        let show_params = params_for(Some("verification-a"));
        let show = std::thread::spawn(move || {
            let _ = tx.send(crate::plan::plan(
                registration(),
                &show_params,
                &crate::control::Control::default(),
                &std::sync::mpsc::channel().0,
            ));
        });
        let readable = rx.recv_timeout(Duration::from_millis(500));
        let replacement = if matches!(&readable, Ok(Ok(_))) {
            let editing = crate::plan::plan(
                registration(),
                &params,
                &control,
                &std::sync::mpsc::channel().0,
            );
            let mut replacement = params_for(Some("verification-b"));
            replacement["action"] = serde_json::json!("set");
            replacement["nodes"] = serde_json::json!([{"id":"x", "task":"replacement"}]);
            let result = crate::plan::plan(
                registration(),
                &replacement,
                &control,
                &std::sync::mpsc::channel().0,
            );
            Some((editing, result, replacement))
        } else {
            None
        };
        // Clean up both workers before any assertion, including on old code
        // where the show worker is blocked behind the verification command.
        control.cancel();
        let wave_result = wave.join().unwrap();
        show.join().unwrap();
        let _ = std::fs::remove_file(marker);
        assert!(
            verification_started,
            "verification fixture did not start: {wave_result:?}"
        );
        assert!(
            matches!(&readable, Ok(Ok(_))),
            "plan show blocked during verification: {readable:?}"
        );
        let (editing, result, replacement) = replacement.unwrap();
        assert!(editing.unwrap_err().contains("dispatch is running"));
        result.unwrap();
        assert!(wave_result.unwrap_err().contains("stale results discarded"));
        let state = lock_graph(registration(), &replacement);
        assert_eq!(state.graph().get("x").unwrap().task, "replacement");
        assert_eq!(
            state.graph().get("x").unwrap().status,
            graph::Status::Pending
        );
    }

    #[test]
    fn running_wave_rejects_plan_edits_and_overlapping_dispatch() {
        let _serial = graph_test_guard();
        let params = params_for(Some("busy-wave"));
        let control = crate::control::Control::default();
        let progress = std::sync::mpsc::channel().0;
        let mut set = params.clone();
        set["action"] = serde_json::json!("set");
        set["nodes"] = serde_json::json!([{"id":"x", "task":"original"}]);
        crate::plan::plan(registration(), &set, &control, &progress).unwrap();
        let generation = {
            let mut guard = lock_graph(registration(), &params);
            guard.graph_mut().get_mut("x").unwrap().status = graph::Status::Running;
            guard.generation()
        };

        let mut update = params.clone();
        update["action"] = serde_json::json!("update");
        update["reset"] = serde_json::json!(["x"]);
        for edit in [&set, &update] {
            assert!(crate::plan::plan(registration(), edit, &control, &progress)
                .unwrap_err()
                .contains("dispatch is running"));
        }
        assert!(
            crate::plan::plan(registration(), &params, &control, &progress)
                .unwrap()
                .contains("original")
        );
        assert!(
            crate::dispatch::dispatch(registration(), &params, &control, &progress)
                .unwrap_err()
                .contains("already running")
        );
        {
            let mut guard = lock_graph_for_wave(registration(), &params, generation).unwrap();
            assert_eq!(
                guard.graph().get("x").unwrap().status,
                graph::Status::Running
            );
            guard.graph_mut().get_mut("x").unwrap().status = graph::Status::Done;
        }
        crate::plan::plan(registration(), &update, &control, &progress).unwrap();
        assert_eq!(
            lock_graph(registration(), &params)
                .graph()
                .get("x")
                .unwrap()
                .status,
            graph::Status::Pending
        );
        assert!(lock_graph_for_wave(registration(), &params, generation).is_err());
    }

    #[test]
    fn stale_wave_cannot_reset_new_session_or_touch_reused_node_ids() {
        let _serial = graph_test_guard();
        let a = params_for(Some("wave-a"));
        let b = params_for(Some("wave-b"));
        let old_generation = lock_graph(registration(), &a).generation();
        let control = crate::control::Control::default();
        let progress = std::sync::mpsc::channel().0;
        let mut replacement = b.clone();
        replacement["action"] = serde_json::json!("set");
        replacement["nodes"] = serde_json::json!([{"id":"x", "task":"replacement"}]);
        crate::plan::plan(registration(), &replacement, &control, &progress).unwrap();
        assert!(lock_graph_for_wave(registration(), &a, old_generation).is_err());
        {
            // Inspect directly: using lock_graph(registration(), &b) would hide an accidental
            // reset by a stale completion by switching the session back again.
            let guard = registration().graph.lock().unwrap();
            assert_eq!(guard.session, session_of(&b));
            assert_eq!(guard.graph().get("x").unwrap().task, "replacement");
            assert_eq!(
                guard.graph().get("x").unwrap().status,
                graph::Status::Pending
            );
        }
        // Returning to A still must not accept an old A wave's results.
        replacement[rpi_plugin_sdk::HOST_CONTEXT_KEY] = a[rpi_plugin_sdk::HOST_CONTEXT_KEY].clone();
        crate::plan::plan(registration(), &replacement, &control, &progress).unwrap();
        assert!(lock_graph_for_wave(registration(), &a, old_generation).is_err());
        assert_eq!(
            lock_graph(registration(), &a)
                .graph()
                .get("x")
                .unwrap()
                .status,
            graph::Status::Pending
        );
    }

    /// Regression: the graph used to be one process-global value, so session B
    /// saw (and could dispatch) session A's plan. Each session now owns its own
    /// graph, and a switch resets rather than replays.
    #[test]
    fn graphs_are_isolated_per_session() {
        let _serial = graph_test_guard();
        let a = params_for(Some("session-a"));
        let b = params_for(Some("session-b"));

        let result = crate::plan::plan(
            registration(),
            &serde_json::json!({
                "action": "set",
                "nodes": [{"id": "only-a", "task": "a-task"}],
                rpi_plugin_sdk::HOST_CONTEXT_KEY: { "sessionId": "session-a" }
            }),
            &crate::control::Control::default(),
            &std::sync::mpsc::channel().0,
        )
        .unwrap();
        assert!(result.contains("only-a"));

        {
            let guard = lock_graph(registration(), &a);
            assert_eq!(guard.graph().nodes.len(), 1);
            assert!(guard.graph().get("only-a").is_some());
        }
        // A different session must not inherit that plan.
        {
            let guard = lock_graph(registration(), &b);
            assert!(
                guard.graph().nodes.is_empty(),
                "session B saw session A's plan"
            );
        }
    }

    /// Switching back to the first session starts clean rather than replaying:
    /// resuming an old plan is the human's decision.
    #[test]
    fn returning_to_a_session_does_not_resurrect_the_old_plan() {
        let _serial = graph_test_guard();
        let a = params_for(Some("session-a"));
        let b = params_for(Some("session-b"));
        for params in [&a, &b] {
            let mut guard = lock_graph(registration(), params);
            *guard.graph_mut() = graph::Graph::default();
            guard.graph_mut().nodes.push(
                graph::Node::from_value(&serde_json::json!({"id": "x", "task": "t"})).unwrap(),
            );
        }
        // Touch B, then come back to A: A's graph is reset, not restored.
        drop(lock_graph(registration(), &b));
        let guard = lock_graph(registration(), &a);
        assert!(
            guard.graph().nodes.is_empty(),
            "a stale plan survived a session round-trip"
        );
    }

    /// A host without `__rpi` (or an ephemeral session with no id) still works:
    /// it can plan within its registration.
    #[test]
    fn missing_session_id_uses_its_registration_graph() {
        let _serial = graph_test_guard();
        let none = params_for(None);
        assert!(session_of(&none).is_none());
        {
            let mut guard = lock_graph(registration(), &none);
            *guard.graph_mut() = graph::Graph::from_nodes_value(&serde_json::json!([
                {"id": "fallback", "task": "t"}
            ]))
            .unwrap();
        }
        let guard = lock_graph(registration(), &params_for(None));
        assert!(guard.graph().get("fallback").is_some());
    }
}
