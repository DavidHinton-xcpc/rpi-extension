//! A versioned add-only service. No caller-controlled tool or runtime action.
use super::*;

pub(super) fn install(api: &PluginApi) {
    let _ = rpi_plugin_sdk::plugin_services::provide(api, "todo.create", 1, create);
}

rpi_plugin_sdk::string_handler! {
    fn create(input, out, owner) {
        let Some(registration) = lifecycle::callback(owner) else { return 1; };
        let Ok(request) = serde_json::from_str::<Value>(input) else { return 1; };
        let Ok(id) = registration.create_task(&request) else { return 1; };
        i32::from(!out.write(json!({"id":id}).to_string()))
    }
}

impl Registration {
    fn create_task(&self, request: &Value) -> Result<u64, String> {
        let input = request["input"]
            .as_object()
            .ok_or("expected an input object")?;
        let text = input
            .get("text")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.len() <= 4096)
            .ok_or("invalid task text")?;
        if input.len() != 1 || request["service"] != "todo.create" || request["version"] != 1 {
            return Err("invalid request".into());
        }
        let _gate = self.enter()?;
        let (mut next, branch) = self.snapshot()?;
        if branch["scopedAppend"] != true
            || !branch["sessionId"].is_string()
            || branch["sessionId"] != request["sessionId"]
            || branch.get("leafId").is_none()
        {
            return Err("session is not bound".into());
        }
        let id = next.next_id;
        if id > u64::from(u32::MAX) {
            return Err("task ID exhausted".into());
        }
        let expected = json!({"sessionId":branch["sessionId"],"leafId":branch["leafId"],"customType":TODO_ENTRY,"entryId":branch["entries"][0]["id"]});
        candidate(&json!({"action":"add","text":text}), &mut next)?;
        self.commit(next, Some(expected))?;
        Ok(id)
    }
}
