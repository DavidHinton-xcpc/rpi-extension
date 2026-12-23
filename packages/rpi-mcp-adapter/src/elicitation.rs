//! Only the host user can supply form answers. Never expose a pending form or
//! its continuation token as model-facing tool arguments.
use super::{kit, registration::Registration, Control};
use rpi_plugin_sdk::RuntimeActionId;
use serde_json::{json, Value};
use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

static NEXT: AtomicU64 = AtomicU64::new(1);

pub(super) fn run(
    reg: &Registration,
    id: &str,
    params: &Value,
    control: &Control,
    resource: bool,
) -> Result<Value, String> {
    let context = reg.context(params);
    let has_url = params.get("url").is_some();
    if !has_url && params.get("server").is_none() {
        return Err("specify a server or url".into());
    }
    if let (true, Some(action @ ("read" | "subscribe" | "unsubscribe"))) =
        (resource, params["action"].as_str())
    {
        if !params["uri"].is_string() {
            return Err(format!("{action} requires a uri string"));
        }
    }
    let params = super::config_path::with_config_path(params, &context.cwd)?;
    if resource
        && has_url
        && params["action"] == "subscribe"
        && params["protocolVersion"] != rpi_mcp_core::MODERN_PROTOCOL_VERSION
    {
        return Err(format!(
            "subscribe with a direct url requires protocolVersion {}",
            rpi_mcp_core::MODERN_PROTOCOL_VERSION
        ));
    }
    let name = if let Some(url) = params["url"].as_str() {
        // Do not display URL query credentials.
        super::http::validate_mcp_url(url)?
            .origin()
            .ascii_serialization()
    } else {
        kit::string_param(&params, "server")?
    };
    let mut handler = |request: &Value, control: &Control| {
        let mut ask = |ui: Value| dialog(reg, &context.scope, id, ui, control);
        form(&name, request, &mut ask)
    };
    if resource {
        let result = reg
            .runtime
            .resources_with_input(&context, &params, control, &mut handler)?;
        Ok(kit::text_result(result.to_string()))
    } else {
        super::jsonrpc::agent_tool_result(&reg.runtime.call_with_input(
            &context,
            &params,
            control,
            super::discovery::validate_arguments,
            &mut handler,
        )?)
    }
}

pub(super) fn dialog(
    reg: &Registration,
    scope: &str,
    tool_call: &str,
    ui: Value,
    control: &Control,
) -> Result<Option<String>, String> {
    let id = format!(
        "mcp-form-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let action = |args| reg.call_host(RuntimeActionId::UiDialog.into(), args);
    let end = Instant::now() + Duration::from_secs(300);
    let mut op = json!({"op":"open","requestId":id,"toolCallId":tool_call,"ui":ui});
    let result = (|| loop {
        control.check()?;
        if reg.active_scope().as_deref() != Some(scope) || Instant::now() >= end {
            return Ok(None);
        }
        let Ok(reply) = action(op) else {
            return Ok(None);
        };
        match reply["status"].as_str() {
            Some("answered") => {
                return Ok(reply["answer"]["values"][0]
                    .as_str()
                    .or_else(|| reply["answer"]["text"].as_str())
                    .map(str::to_owned))
            }
            Some("cancelled" | "failed") => return Ok(None),
            _ => (),
        }
        op = json!({"op":"poll","requestId":id});
        std::thread::sleep(Duration::from_millis(50));
    })();
    if !matches!(result, Ok(Some(_))) {
        let _ = action(json!({"op":"cancel","requestId":id}));
    }
    let _ = action(json!({"op":"forget","requestId":id}));
    result
}

pub(super) fn form(
    name: &str,
    request: &Value,
    ask: &mut impl FnMut(Value) -> Result<Option<String>, String>,
) -> Result<Value, String> {
    let cancel = || json!({"action":"cancel"});
    let decline = || json!({"action":"decline"});
    let schema = &request["requestedSchema"];
    let Some(props) = schema["properties"].as_object().filter(|v| v.len() <= 32) else {
        return Ok(decline());
    };
    if schema["type"] != "object" || request.to_string().len() > 16 * 1024 {
        return Ok(decline());
    }
    let header = format!("MCP · {name}");
    let message = request["message"].as_str().unwrap_or_default();
    let context = format!("{message}\nDo not enter credentials or secrets.\n{schema}");
    let mut previous = String::new();
    loop {
        // A scalar choice is common for native approvals. General forms use
        // editable JSON so booleans, numbers and multiselects retain their type.
        let choice =
            props.len() == 1 && props.contains_key("choice") && props["choice"]["type"] == "string";
        let options = props
            .get("choice")
            .and_then(|v| v["enum"].as_array())
            .filter(|_| choice);
        let select = options
            .is_some_and(|v| !v.is_empty() && v.len() <= 32 && v.iter().all(Value::is_string));
        let entries: Vec<_> = options
            .into_iter()
            .flatten()
            .take(32)
            .map(|v| json!({"title":v}))
            .collect();
        let Some(text) = ask(
            json!({"kind":if select {"selector"} else {"input"},"header":header,"context":context,
            "question":if choice {"Choose or enter a response"}else{"Enter the form fields as a JSON object"},
            "options":if select {entries}else{Vec::new()},"allowFreeform":!select,"suggest":previous,"timeout":300}),
        )?
        else {
            return Ok(cancel());
        };
        let answer = if choice {
            json!({"choice":text})
        } else {
            serde_json::from_str(&text).unwrap_or(Value::Null)
        };
        let valid = rpi_mcp_core::valid_form(schema, &answer)
            && answer
                .as_object()
                .is_some_and(|map| map.keys().all(|k| props.contains_key(k)))
            && schema["required"]
                .as_array()
                .into_iter()
                .flatten()
                .all(|k| k.as_str().is_some_and(|k| answer.get(k).is_some()));
        let mut buttons = vec![json!({"title":"Decline"}), json!({"title":"Edit"})];
        if valid {
            buttons.push(json!({"title":"Send"}));
        }
        let question = if valid {
            "Send this response to the MCP server?"
        } else {
            "Invalid form. Edit or decline?"
        };
        let decision = ask(
            json!({"kind":"selector","header":header,"question":question,"context":format!("{message}\n{answer}"),"options":buttons,"allowFreeform":false,"timeout":300}),
        )?;
        match decision.as_deref() {
            Some("Send") if valid => return Ok(json!({"action":"accept","content":answer})),
            Some("Edit") => previous = text,
            Some("Decline") => return Ok(decline()),
            _ => return Ok(cancel()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_reviewed_form_values_can_leave_the_host() {
        let request = json!({"message":"Approve?","requestedSchema":{"type":"object","properties":{"choice":{"type":"string","enum":["Allow","Deny"]}},"required":["choice"]}});
        for (answers, expected) in [
            (vec!["Allow", "Decline"], json!({"action":"decline"})),
            (vec!["Allow"], json!({"action":"cancel"})),
            (
                vec!["Allow", "Edit", "Deny", "Send"],
                json!({"action":"accept","content":{"choice":"Deny"}}),
            ),
        ] {
            let mut answers = answers.into_iter();
            let result = form("test", &request, &mut |ui| {
                assert_eq!(ui["header"], "MCP · test");
                Ok(answers.next().map(str::to_owned))
            })
            .unwrap();
            assert_eq!(result, expected);
        }
    }
}
