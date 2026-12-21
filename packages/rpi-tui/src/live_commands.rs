//! Session-local command metadata from `get_commands`. Keep an accepted
//! command ID until the user edits the name or submits the draft.
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub(crate) struct Catalog {
    live: HashMap<String, Binding>,
    seen: HashSet<String>,
    pinned: Option<(String, String)>,
    pub(crate) dirty: bool,
}
struct Binding {
    id: String,
    arguments: Vec<String>,
}

impl Catalog {
    pub(crate) fn update(&mut self, data: &Value) {
        let Some(commands) = data["commands"].as_array() else {
            return;
        };
        self.live.clear();
        for row in commands {
            let (Some(name), Some(id)) = (row["name"].as_str(), row["liveCommandId"].as_str())
            else {
                continue;
            };
            let name = name.trim_start_matches('/');
            if name.is_empty() || name.len() > 96 || id.is_empty() || id.len() > 128 {
                continue;
            }
            let arguments = row["arguments"]
                .as_array()
                .into_iter()
                .flatten()
                .take(32)
                .filter_map(Value::as_str)
                .filter(|arg| arg.len() <= 512 && !arg.chars().any(char::is_control))
                .map(str::to_owned)
                .collect();
            if self.seen.len() < 4096 {
                self.seen.insert(name.into());
            }
            self.live.insert(
                name.into(),
                Binding {
                    id: id.into(),
                    arguments,
                },
            );
        }
        self.dirty = false;
    }
    pub(crate) fn observe_draft(&mut self, draft: &str) {
        let name = draft
            .trim_start()
            .strip_prefix('/')
            .and_then(|s| s.split_whitespace().next());
        if self
            .pinned
            .as_ref()
            .is_some_and(|(previous, _)| Some(previous.as_str()) != name)
        {
            self.pinned = None;
        }
        if let Some(name) = name {
            if let Some(binding) = self.live.get(name) {
                self.pinned
                    .get_or_insert_with(|| (name.into(), binding.id.clone()));
            }
        }
    }
    pub(crate) fn take_selection(&mut self, name: &str) -> Option<String> {
        self.pinned
            .take()
            .filter(|(n, _)| n == name)
            .map(|(_, id)| id)
            .or_else(|| self.live.get(name).map(|b| b.id.clone()))
    }
    pub(crate) fn binding_id(&self, name: &str) -> Option<&str> {
        self.live
            .get(name.trim_start_matches('/'))
            .map(|binding| binding.id.as_str())
    }
    pub(crate) fn contains(&self, name: &str) -> bool {
        self.live.contains_key(name)
    }
    pub(crate) fn withdrawn(&self, name: &str) -> bool {
        self.seen.contains(name) && !self.live.contains_key(name)
    }
    pub(crate) fn resolve(
        &mut self,
        data: &Value,
        name: &str,
        selected: Option<String>,
    ) -> Result<Option<String>, String> {
        if !data["commands"].is_array() && (selected.is_some() || self.seen.contains(name)) {
            return Err("Unable to verify this local command.".into());
        }
        self.update(data);
        let current = self.live.get(name).map(|b| b.id.clone());
        if selected.is_some() && selected != current {
            return Err("This local command changed or was withdrawn. Select it again.".into());
        }
        if current.is_none() && (self.withdrawn(name) || data["wasLiveCommand"] == true) {
            return Err("This local command was withdrawn.".into());
        }
        Ok(current)
    }
    pub(crate) fn arguments(&self, draft: &str, cursor: usize) -> Option<Value> {
        let prefix = draft.get(..cursor)?.strip_prefix('/')?;
        let (name, _) = prefix.split_once(char::is_whitespace)?;
        let binding = self.live.get(name)?;
        let arg = prefix[name.len()..].trim_start();
        if binding.arguments.is_empty() {
            return None;
        }
        let items: Vec<_> = binding
            .arguments
            .iter()
            .filter(|item| item.starts_with(arg) && *item != arg)
            .map(|item| json!({"text":item,"space":true}))
            .collect();
        Some(json!({"start":cursor-arg.len(),"end":cursor,"items":items,"liveArguments":true}))
    }
}

pub(crate) fn execute(name: &str, args: &str, id: Option<&str>) -> Value {
    let mut request = json!({"type":"execute_command","command":name,"args":args});
    if let Some(id) = id {
        request["liveCommandId"] = json!(id);
    }
    request
}

#[cfg(test)]
mod tests {
    use super::*;
    fn rows(id: &str) -> Value {
        json!({"commands":[{"name":"todo-0","liveCommandId":id,"arguments":["show","status","完成","bad\nentry"]}]})
    }
    #[test]
    fn replacement_does_not_inherit_the_selected_row_or_dialog() {
        let mut catalog = Catalog::default();
        catalog.update(&rows("old"));
        catalog.observe_draft("/todo-0");
        catalog.update(&rows("new"));
        catalog.observe_draft("/todo-0 status");
        let selected = catalog.take_selection("todo-0");
        assert_eq!(selected.as_deref(), Some("old"));
        assert!(catalog.resolve(&rows("new"), "todo-0", selected).is_err());
        let current = catalog.resolve(&rows("new"), "todo-0", None).unwrap();
        let reply = execute("/todo-0", r#"{"action":"cancel"}"#, current.as_deref());
        assert_eq!(reply["liveCommandId"], "new");
        assert!(execute("/version", "", None).get("liveCommandId").is_none());
    }
    #[test]
    fn withdrawal_blocks_unknown_prompt_fallback_even_without_a_previous_menu() {
        let mut catalog = Catalog::default();
        let withdrawn = json!({"commands":[],"wasLiveCommand":true});
        assert!(catalog.resolve(&withdrawn, "todo-0", None).is_err());
        catalog.update(&rows("1"));
        let legacy = json!({"commands":[{"name":"stats"}]});
        assert!(catalog.resolve(&legacy, "todo-0", None).is_err());
        assert_eq!(catalog.resolve(&legacy, "stats", None), Ok(None));
        assert_eq!(catalog.resolve(&legacy, "unknown", None), Ok(None));
    }
    #[test]
    fn argument_candidates_respect_byte_offsets_and_skip_full_matches() {
        let mut catalog = Catalog::default();
        catalog.update(&rows("1"));
        let text = "/todo-0　完";
        let frame = catalog.arguments(text, text.len()).unwrap();
        assert_eq!(frame["start"], "/todo-0　".len());
        assert_eq!(frame["items"], json!([{"text":"完成","space":true}]));
        assert!(catalog.arguments(text, text.len() - 1).is_none());
        let exact = "/todo-0 status";
        assert_eq!(
            catalog.arguments(exact, exact.len()).unwrap()["items"],
            json!([])
        );
        assert!(catalog.arguments("/unknown ", 9).is_none());
    }
}
