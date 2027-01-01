use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::service::MAX_BULK_METADATA_SESSIONS;

pub const SUPPORTED_COMMANDS: &[&str] = &[
    "get_state",
    "get_messages",
    "get_history",
    "get_session_branch",
    "append_entry",
    "get_stats",
    "get_branch_overview",
    "get_queue",
    "queue_message",
    "cancel_queued",
    "clear_queue",
    "navigate",
    "prompt",
    "resume_pending",
    "compact",
    "abort",
    "stop_run",
    "get_available_models",
    "get_auth_status",
    "get_provider_models",
    "test_provider_config",
    "oauth",
    "set_api_key",
    "set_provider_config",
    "update_provider_config",
    "delete_provider_config",
    "set_model",
    "get_available_thinking_levels",
    "set_thinking_level",
    "get_available_tools",
    "set_active_tools",
    "get_compaction_settings",
    "set_compaction_settings",
    // Extension slash commands: the catalog feed and the execute route the
    // native host already serves (pi-rust rpc protocol). The web palette
    // discovers extension-registered commands and runs them server-side.
    "get_commands",
    "execute_command",
    "ui_dialog_response",
    "ping",
    "stop",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiCommand {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub id: Option<Value>,
    #[serde(flatten)]
    pub payload: serde_json::Map<String, Value>,
}

pub fn capabilities() -> Value {
    json!({
        "protocol": "rpi",
        "piCompatibilityTarget": "1.2.0",
        "supportedCommands": SUPPORTED_COMMANDS,
        "optionalCommands": ["get_session_branch", "append_entry", "get_branch_overview"],
        "supportedActions": ["history", "queue", "queue_status", "fork", "clone", "stats", "stats_breakdown", "history_mutation", "provider_auth", "oauth", "session_metadata", "session_bulk_metadata", "projects", "create_project", "session_organization", "files", "git_diff"],
        "optionalActions": [],
        "semantics": {
            "promptResponse": "accepted",
            "settlementEvent": "agent_settled",
            "agentEndIsTerminal": false
        },
        "limits": {
            "maxConcurrentPrompts": 1,
            // Sessions accepted in one bulk metadata request. The Web client
            // chunks its sweeps by this value; above it the service rejects
            // the whole batch, which used to silently disable auto-archiving
            // whenever more sessions expired than one batch can carry.
            "bulkMetadataSessionLimit": MAX_BULK_METADATA_SESSIONS,
        },
        "parityComplete": false
    })
}

pub fn response(id: Option<Value>, command: &str, result: Result<Option<Value>, String>) -> Value {
    let mut value = json!({
        "type": "response",
        "command": command,
        "success": result.is_ok(),
    });
    if let Some(id) = id {
        value["id"] = id;
    }
    match result {
        Ok(Some(data)) => value["data"] = data,
        Ok(None) => {}
        Err(error) => value["error"] = json!(error),
    }
    value
}

pub fn command_id(command: &ApiCommand) -> Value {
    command
        .id
        .clone()
        .unwrap_or_else(|| json!(uuid::Uuid::new_v4().to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capabilities_are_capability_driven() {
        let value = capabilities();
        assert_eq!(value["protocol"], "rpi");
        assert!(value["supportedCommands"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item == "prompt"));
    }

    #[test]
    fn extension_slash_commands_are_forwarded() {
        // The web palette discovers extension-registered commands and routes
        // their execution to the native host; the HTTP bridge must not reject
        // either request as unsupported (the native protocol advertises both).
        for name in ["get_commands", "execute_command"] {
            assert!(SUPPORTED_COMMANDS.contains(&name));
        }
    }

    #[test]
    fn capabilities_expose_the_bulk_metadata_session_limit() {
        // The Web client chunks its sweep by this value; omitting it sends
        // whole batches that the service rejects above the ceiling.
        let value = capabilities();
        assert_eq!(
            value["limits"]["bulkMetadataSessionLimit"]
                .as_u64()
                .unwrap_or(u64::MAX),
            MAX_BULK_METADATA_SESSIONS as u64
        );
    }

    #[test]
    fn command_keeps_payload_fields() {
        let command: ApiCommand = serde_json::from_value(json!({
            "type": "prompt", "id": 1, "message": "hello"
        }))
        .unwrap();
        assert_eq!(command.kind, "prompt");
        assert_eq!(command.payload["message"], "hello");
    }
}
