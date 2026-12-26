//! WorkBuddy China via Tencent's CodeBuddy Agent SDK, loaded only on use.
mod events;
mod worker;

use events::Events;
use rpi_ai::{
    event_stream::create_assistant_message_event_stream_with_cancellation, Api,
    AssistantMessageEventStream, Context, InputModality, Message, Model, Provider,
    SimpleStreamOptions,
};
use rpi_plugin_sdk::provider::ProviderContext;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    io::{Read, Write},
    path::PathBuf,
    sync::{Arc, Mutex, Weak},
    time::Duration,
};
pub(crate) use worker::Worker;

pub(crate) const ID: &str = "workbuddy";
pub(crate) const API: &str = "codebuddy-agent-sdk";
const BASE: &str = "https://www.codebuddy.cn";
const CATALOG: &str = "models.json";
const MAX_CATALOG: u64 = 256 * 1024;

pub(crate) fn directory() -> Result<PathBuf, String> {
    Ok(crate::oauth::agent_dir()?.join(ID))
}

pub(crate) fn save_catalog(models: &Value) -> Result<(), String> {
    let path = directory()?;
    let bytes = serde_json::to_vec(models).map_err(|_| "Invalid WorkBuddy catalog")?;
    if bytes.len() as u64 > MAX_CATALOG || !models.is_array() {
        return Err("Invalid WorkBuddy catalog".into());
    }
    std::fs::create_dir_all(&path).map_err(|_| "Cannot create WorkBuddy directory")?;
    let mut file =
        tempfile::NamedTempFile::new_in(&path).map_err(|_| "Cannot create WorkBuddy catalog")?;
    file.write_all(&bytes)
        .map_err(|_| "Cannot write WorkBuddy catalog")?;
    file.persist(path.join(CATALOG))
        .map_err(|_| "Cannot save WorkBuddy catalog")?;
    Ok(())
}

fn models() -> Vec<Model> {
    let mut models = vec![];
    let mut add = |entry: &Value| {
        let Some(id) = entry["id"].as_str() else {
            return;
        };
        if id.is_empty()
            || id.len() > 160
            || id.starts_with('-')
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.:/".contains(&b))
            || models.iter().any(|m: &Model| m.id == id)
        {
            return;
        }
        let name = entry["name"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() < 256 && !s.contains(char::is_control))
            .unwrap_or(id);
        let mut model = Model::new(id, name, Api::Other(API.into()), ID, BASE);
        model.context_window = entry["input"]
            .as_u64()
            .filter(|n| (1024..=10_000_000).contains(n))
            .unwrap_or(128_000);
        model.max_tokens = entry["output"]
            .as_u64()
            .filter(|n| *n > 0)
            .unwrap_or(8192)
            .min(model.context_window);
        model.reasoning = entry["reasoning"] == true;
        if entry["images"] == true {
            model.input.push(InputModality::Image);
        }
        models.push(model);
    };
    add(&json!({"id":"auto", "name":"WorkBuddy (SDK default)"}));
    if let Some(file) = directory()
        .ok()
        .and_then(|dir| std::fs::File::open(dir.join(CATALOG)).ok())
    {
        if let Ok(entries) = serde_json::from_reader::<_, Vec<Value>>(file.take(MAX_CATALOG)) {
            for entry in entries.iter().take(256) {
                add(entry);
            }
        }
    }
    models
}

// Each pending MCP callback owns one worker. No long-lived transcript or global SDK session.
struct Pending {
    scope: [u8; 32],
    worker: Worker,
    expiry: tokio::task::JoinHandle<()>,
}

#[derive(Default)]
struct State(Mutex<HashMap<String, Pending>>);

async fn expire(weak: Weak<State>, id: String) {
    tokio::time::sleep(Duration::from_secs(300)).await;
    let Some(state) = weak.upgrade() else {
        return;
    };
    let entry = state
        .0
        .lock()
        .ok()
        .and_then(|mut pending| pending.remove(&id));
    drop(state);
    if let Some(mut entry) = entry {
        entry.worker.shutdown().await;
    }
}

impl State {
    fn park(
        self: &Arc<Self>,
        id: String,
        scope: [u8; 32],
        worker: Worker,
    ) -> Result<(), Box<(String, Worker)>> {
        let mut pending = match self.0.lock() {
            Ok(pending) => pending,
            Err(_) => return Err(Box::new(("WorkBuddy state unavailable".into(), worker))),
        };
        if pending.len() >= 16 {
            return Err(Box::new((
                "Too many pending WorkBuddy tool calls".into(),
                worker,
            )));
        }
        let weak = Arc::downgrade(self);
        let expiry_id = id.clone();
        let expiry = tokio::spawn(expire(weak, expiry_id));
        pending.insert(
            id,
            Pending {
                scope,
                worker,
                expiry,
            },
        );
        Ok(())
    }
}

impl Drop for State {
    fn drop(&mut self) {
        let pending = self.0.get_mut().unwrap_or_else(|error| error.into_inner());
        for entry in pending.values_mut() {
            entry.expiry.abort();
            entry.worker.begin_shutdown();
        }
        pending.clear();
    }
}

struct WorkBuddy {
    model: Model,
    state: Arc<State>,
}

#[async_trait::async_trait]
impl Provider for WorkBuddy {
    fn id(&self) -> &str {
        ID
    }
    fn models(&self) -> &[Model] {
        std::slice::from_ref(&self.model)
    }
    async fn stream_simple(
        &self,
        model: &Model,
        context: &Context,
        options: &SimpleStreamOptions,
    ) -> AssistantMessageEventStream {
        let (producer, stream) =
            create_assistant_message_event_stream_with_cancellation(&options.signal);
        let cancelled = producer.cancellation_token();
        let mut events = Events::new(producer, model);
        let (model, context, options, state) = (
            model.clone(),
            context.clone(),
            options.clone(),
            self.state.clone(),
        );
        tokio::spawn(async move {
            let result = run(&state, &model, &context, &options, &cancelled, &mut events).await;
            events.finish(result, cancelled.is_cancelled()).await;
        });
        stream
    }
}

async fn run(
    state: &Arc<State>,
    model: &Model,
    context: &Context,
    options: &SimpleStreamOptions,
    cancelled: &tokio_util::sync::CancellationToken,
    events: &mut Events,
) -> Result<rpi_ai::types::DoneReason, String> {
    use rpi_ai::types::DoneReason;
    let binding = options
        .api_key
        .as_deref()
        .filter(|s| s.starts_with("workbuddy-cn-"))
        .ok_or("Sign in with rpi auth login --provider workbuddy")?;
    if context.messages.is_empty() {
        return Err("WorkBuddy needs an input message".into());
    }
    let deadline = tokio::time::Instant::now() + options.request_timeout();
    let scope: [u8; 32] = Sha256::digest(
        serde_json::to_vec(&(
            binding,
            &model.id,
            &options.session_id,
            &context.system_prompt,
            &context.tools,
            options.reasoning,
        ))
        .map_err(|_| "Invalid WorkBuddy context")?,
    )
    .into();
    let mut resumed = None;
    if let Some(Message::ToolResult(result)) = context.messages.last() {
        let entry = {
            let mut pending = state.0.lock().map_err(|_| "WorkBuddy state unavailable")?;
            if pending
                .get(&result.tool_call_id)
                .is_some_and(|entry| entry.scope == scope)
            {
                pending.remove(&result.tool_call_id)
            } else {
                None
            }
        };
        if let Some(entry) = entry {
            entry.expiry.abort();
            resumed = Some((
                entry.worker,
                json!({"type":"result", "toolName":result.tool_name, "content":result.content, "isError":result.is_error}),
            ));
        }
    }
    let (mut worker, request) = match resumed {
        Some(pair) => pair,
        None => (
            Worker::start()?,
            json!({"type":"query", "binding":binding, "model":model.id, "context":context, "effort":options.reasoning}),
        ),
    };
    events.start().await;
    let sent = tokio::select! {
        biased;
        _ = cancelled.cancelled() => Err("WorkBuddy request cancelled".into()),
        _ = tokio::time::sleep_until(deadline) => Err("WorkBuddy request timed out".into()),
        result = worker.send(&request) => result,
    };
    if let Err(error) = sent {
        worker.shutdown().await;
        return Err(error);
    }
    let mut outcome = None;
    while outcome.is_none() {
        let read = async {
            match options.stream_idle_timeout() {
                Some(limit) => match tokio::time::timeout(limit, worker.read()).await {
                    Ok(frame) => frame,
                    Err(_) => Err("WorkBuddy stream idle timeout".into()),
                },
                None => worker.read().await,
            }
        };
        let frame = tokio::select! {
            biased;
            _ = cancelled.cancelled() => Err("WorkBuddy request cancelled".into()),
            _ = tokio::time::sleep_until(deadline) => Err("WorkBuddy request timed out".into()),
            frame = read => frame,
        };
        let frame = match frame {
            Ok(frame) => frame,
            Err(error) => {
                outcome = Some(Err(error));
                break;
            }
        };
        match frame["type"].as_str() {
            Some("tool") => {
                let name = frame["name"]
                    .as_str()
                    .filter(|s| context.tools.iter().any(|t| t.name == *s));
                if !frame["arguments"].is_object() {
                    outcome = Some(Err("Invalid WorkBuddy tool arguments".into()));
                    break;
                } else {
                    let Some(name) = name else {
                        outcome = Some(Err("Unknown WorkBuddy tool".into()));
                        break;
                    };
                    let id = format!("wb_{}", uuid::Uuid::new_v4().simple());
                    events
                        .tool(id.clone(), name, frame["arguments"].clone())
                        .await;
                    return match state.park(id, scope, worker) {
                        Ok(()) => Ok(DoneReason::ToolUse),
                        Err(error) => {
                            let (error, mut worker) = *error;
                            worker.shutdown().await;
                            Err(error)
                        }
                    };
                }
            }
            Some("done") => {
                outcome = Some(Ok(if frame["length"] == true {
                    DoneReason::Length
                } else {
                    DoneReason::Stop
                }));
            }
            _ => {
                if let Err(error) = events.frame(frame).await {
                    outcome = Some(Err(error));
                }
            }
        }
    }
    worker.shutdown().await;
    outcome.expect("loop only exits with a terminal outcome")
}

fn create(
    _: &ProviderContext,
    model: &Model,
    state: Arc<State>,
) -> Result<Arc<dyn Provider>, String> {
    Ok(Arc::new(WorkBuddy {
        model: model.clone(),
        state,
    }))
}

mod streaming {
    crate::registration::register_scoped_provider!(
        super::ID,
        super::BASE,
        super::API,
        serde_json::json!({"id":super::ID, "models":super::models(), "requiresAuth":true}),
        super::State,
        super::create
    );
}

pub(crate) fn register(api: &rpi_plugin_sdk::PluginApi) -> i32 {
    streaming::register(api).map_or_else(|rc| rc, |_| 0)
}
