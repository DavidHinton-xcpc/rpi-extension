//! Read-only per-task shortcuts. The command catalog carries no task text.
use super::*;
use rpi_plugin_sdk::live_commands;

pub(super) fn install(api: &PluginApi) -> Option<i64> {
    live_commands::register_handler(api, show).ok()
}

fn status(task: &Todo) -> &'static str {
    if task.done {
        "completed"
    } else if task.in_progress {
        "in_progress"
    } else {
        "pending"
    }
}

// A task number can be reused after a clear or on an alternate branch.
// Keep unchanged local tasks stable, but rotate every binding on an external
// snapshot transition. Command callbacks must verify the identity again.
#[derive(Default)]
pub(super) struct Identities {
    latest: Value,
    entries: std::collections::BTreeMap<u64, Value>,
}
impl Identities {
    pub(super) fn restore(&mut self, state: &TodoState, entry: &Value) {
        if self.latest != *entry || entry.is_null() {
            self.entries.clear();
        }
        self.commit(state, entry);
    }
    pub(super) fn commit(&mut self, state: &TodoState, entry: &Value) {
        self.latest = entry.clone();
        let mut previous = std::mem::take(&mut self.entries);
        if entry.as_str().is_some_and(|s| !s.is_empty()) {
            for task in state.todos.iter().take(64) {
                self.entries.insert(
                    task.id,
                    previous.remove(&task.id).unwrap_or_else(|| entry.clone()),
                );
            }
        }
    }
}

impl Registration {
    pub(super) fn sync_commands(&self, state: &TodoState, identities: &Identities) {
        let Some(key) = self.commands else { return };
        let definitions = state
            .todos
            .iter()
            .take(64)
            .filter_map(|task| {
                let entry=identities.entries.get(&task.id)?;
                Some(json!({
                    "name":format!("todo-{}",task.id),
                    "description":format!("Show Todo #{} ({})",task.id,status(task)),
                    "arguments":["show","status"],"data":{"id":task.id,"entry":entry,"status":status(task)},
                }))
            })
            .collect::<Vec<_>>();
        // Discovery is optional. A full or unavailable catalog must never
        // change the result of an already committed task mutation.
        let _ = live_commands::sync_live_commands(&self.runtime, key, &definitions);
    }

    fn task_message(&self, request: &Value) -> Result<String, String> {
        let id = request["data"]["id"].as_u64().ok_or("missing task ID")?;
        let _guard = self.enter()?;
        let (state, branch) = self.snapshot()?;
        if branch["sessionId"] != request["sessionId"] {
            return Err("session changed".into());
        }
        let task = state
            .todos
            .iter()
            .find(|task| task.id == id)
            .ok_or("task no longer exists")?;
        let current = self.store.lock().unwrap_or_else(|p| p.into_inner());
        if current.commands.entries.get(&id) != Some(&request["data"]["entry"])
            || request["data"]["status"] != status(task)
        {
            return Err("task changed; select its command again".into());
        }
        match request["args"].as_str().unwrap_or_default().trim() {
            "" | "show" => Ok(format!("#{} [{}] {}", id, status(task), task.text)),
            "status" => Ok(format!("#{} {}", id, status(task))),
            _ => Err(format!("Usage /todo-{id} [show|status]")),
        }
    }
}

rpi_plugin_sdk::string_handler! {
    fn show(input, out, owner) {
        let Some(registration) = lifecycle::callback(owner) else { return 1; };
        let Ok(request) = serde_json::from_str::<Value>(input) else { return 1; };
        let reply = match registration.task_message(&request) {
            Ok(text) => json!({"kind":"message", "text":text}),
            Err(error) => json!({"kind":"message", "text":error, "error":error}),
        };
        i32::from(!out.write(reply.to_string()))
    }
}
