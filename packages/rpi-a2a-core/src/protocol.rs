// Wire types and errors follow the tagged A2A v1.0.0 protobuf and JSON-RPC binding.
use std::time::Duration;

use serde::{de::DeserializeOwned, Deserialize};
use serde_json::{json, Map, Value};

use crate::{Agent, BackendError, SendText, Task, TaskBackend, TaskState, VERSION};

const MAX_BATCH: usize = 16;
const MAX_ID_BYTES: usize = 256;
const MAX_PARTS: usize = 64;
const MAX_TEXT_BYTES: usize = 64 * 1024;
const MAX_ARTIFACT_BYTES: usize = 1024 * 1024;
const WAIT_TIMEOUT: Duration = Duration::from_secs(120);
const WAIT_INTERVAL: Duration = Duration::from_millis(400);

struct RpcError {
    code: i32,
    message: &'static str,
    reason: Option<&'static str>,
}

impl RpcError {
    const fn standard(code: i32, message: &'static str) -> Self {
        Self {
            code,
            message,
            reason: None,
        }
    }

    const fn a2a(code: i32, message: &'static str, reason: &'static str) -> Self {
        Self {
            code,
            message,
            reason: Some(reason),
        }
    }

    fn response(self, id: Value) -> Value {
        let mut error = json!({"code": self.code, "message": self.message});
        if let Some(reason) = self.reason {
            let mut detail = json!({
                "@type": "type.googleapis.com/google.rpc.ErrorInfo",
                "reason": reason,
                "domain": "a2a-protocol.org"
            });
            if self.code == -32009 {
                detail["metadata"] = json!({"supportedVersions": VERSION});
            }
            error["data"] = json!([detail]);
        }
        json!({"jsonrpc": "2.0", "id": id, "error": error})
    }
}

const PARSE_ERROR: RpcError = RpcError::standard(-32700, "Invalid JSON payload");
const INVALID_REQUEST: RpcError = RpcError::standard(-32600, "Request payload validation error");
const METHOD_NOT_FOUND: RpcError = RpcError::standard(-32601, "Method not found");
const INVALID_PARAMS: RpcError = RpcError::standard(-32602, "Invalid parameters");
const UNSUPPORTED: RpcError =
    RpcError::a2a(-32004, "Unsupported operation", "UNSUPPORTED_OPERATION");
const PUSH_UNSUPPORTED: RpcError = RpcError::a2a(
    -32003,
    "Push notifications are not supported",
    "PUSH_NOTIFICATION_NOT_SUPPORTED",
);
const CONTENT_UNSUPPORTED: RpcError = RpcError::a2a(
    -32005,
    "Content type is not supported",
    "CONTENT_TYPE_NOT_SUPPORTED",
);
const INVALID_AGENT_RESPONSE: RpcError =
    RpcError::a2a(-32006, "Invalid agent response", "INVALID_AGENT_RESPONSE");
const VERSION_UNSUPPORTED: RpcError = RpcError::a2a(
    -32009,
    "Protocol version is not supported",
    "VERSION_NOT_SUPPORTED",
);

impl From<BackendError> for RpcError {
    fn from(error: BackendError) -> Self {
        match error {
            BackendError::InvalidInput => INVALID_PARAMS,
            BackendError::NotFound => RpcError::a2a(-32001, "Task not found", "TASK_NOT_FOUND"),
            BackendError::Conflict => {
                RpcError::standard(-32000, "Task request conflicts with existing work")
            }
            BackendError::Busy => RpcError::standard(-32000, "Agent is busy"),
            BackendError::Unsupported => UNSUPPORTED,
            BackendError::NotCancelable => {
                RpcError::a2a(-32002, "Task cannot be canceled", "TASK_NOT_CANCELABLE")
            }
            BackendError::Internal => RpcError::standard(-32603, "Internal error"),
        }
    }
}

pub(super) async fn respond(body: &[u8], supported_version: bool, agent: &Agent) -> Option<Value> {
    match serde_json::from_slice::<Value>(body) {
        Ok(Value::Array(items)) if (1..=MAX_BATCH).contains(&items.len()) => {
            let mut responses = Vec::new();
            for item in items {
                if let Some(response) = respond_one(item, supported_version, agent).await {
                    responses.push(response);
                }
            }
            (!responses.is_empty()).then_some(Value::Array(responses))
        }
        Ok(item) => respond_one(item, supported_version, agent).await,
        Err(_) => Some(PARSE_ERROR.response(Value::Null)),
    }
}

async fn respond_one(request: Value, supported_version: bool, agent: &Agent) -> Option<Value> {
    let Value::Object(mut fields) = request else {
        return Some(INVALID_REQUEST.response(Value::Null));
    };
    let method = fields.remove("method");
    let id = fields.remove("id");
    if fields.remove("jsonrpc").as_ref().and_then(Value::as_str) != Some("2.0")
        || !matches!(&method, Some(Value::String(_)))
        || !matches!(
            &id,
            None | Some(Value::Null | Value::String(_) | Value::Number(_))
        )
    {
        return Some(INVALID_REQUEST.response(Value::Null));
    }
    let Some(Value::String(method)) = method else {
        unreachable!()
    };
    let result = if supported_version {
        dispatch(&method, fields.remove("params"), agent).await
    } else {
        Err(VERSION_UNSUPPORTED)
    };
    id.map(|id| match result {
        Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
        Err(error) => error.response(id),
    })
}

async fn dispatch(method: &str, params: Option<Value>, agent: &Agent) -> Result<Value, RpcError> {
    let backend = &*agent.backend;
    match method {
        "SendMessage" => {
            let (input, immediate) = parse_params::<SendMessageRequest>(params)?.into_text()?;
            let _permit = if immediate {
                None
            } else {
                Some(
                    agent
                        .waiting
                        .try_acquire()
                        .map_err(|_| BackendError::Busy)?,
                )
            };
            let task = backend.submit(input).await?;
            let task = if immediate {
                task
            } else {
                wait_for_task(backend, task).await?
            };
            Ok(json!({"task": task_value(task, None)?}))
        }
        "GetTask" => {
            let request = parse_params::<GetTaskRequest>(params)?;
            if request.history_length.is_some_and(|length| length < 0) {
                return Err(INVALID_PARAMS);
            }
            let id = task_id(&request.id, &request.tenant)?;
            task_value(backend.get(id).await?, Some(id))
        }
        "CancelTask" => {
            let request = parse_params::<CancelTaskRequest>(params)?;
            let id = task_id(&request.id, &request.tenant)?;
            task_value(backend.cancel(id).await?, Some(id))
        }
        "SendStreamingMessage" | "SubscribeToTask" | "ListTasks" | "GetExtendedAgentCard" => {
            Err(UNSUPPORTED)
        }
        "CreateTaskPushNotificationConfig"
        | "GetTaskPushNotificationConfig"
        | "ListTaskPushNotificationConfigs"
        | "DeleteTaskPushNotificationConfig" => Err(PUSH_UNSUPPORTED),
        _ => Err(METHOD_NOT_FOUND),
    }
}

async fn wait_for_task(backend: &dyn TaskBackend, mut task: Task) -> Result<Task, RpcError> {
    let id = task.id.clone();
    tokio::time::timeout(WAIT_TIMEOUT, async {
        while matches!(task.state, TaskState::Submitted | TaskState::Working) {
            tokio::time::sleep(WAIT_INTERVAL).await;
            match backend.get(&id).await {
                Ok(update) if update.id == id => task = update,
                Ok(_) => return Err(INVALID_AGENT_RESPONSE),
                Err(BackendError::Busy) => continue,
                Err(error) => return Err(error.into()),
            }
        }
        Ok(task)
    })
    .await
    .map_err(|_| {
        RpcError::standard(
            -32000,
            "Task is still running. Retry with the same messageId and returnImmediately enabled",
        )
    })?
}

fn parse_params<T: DeserializeOwned>(params: Option<Value>) -> Result<T, RpcError> {
    match params {
        Some(params @ Value::Object(_)) => {
            serde_json::from_value(params).map_err(|_| INVALID_PARAMS)
        }
        _ => Err(INVALID_PARAMS),
    }
}

fn valid_id(id: &str) -> bool {
    id.len() <= MAX_ID_BYTES && !id.trim().is_empty() && !id.chars().any(char::is_control)
}

fn task_id<'a>(id: &'a str, tenant: &Option<String>) -> Result<&'a str, RpcError> {
    if !valid_id(id) {
        return Err(INVALID_PARAMS);
    }
    if tenant.as_ref().is_some_and(|tenant| !tenant.is_empty()) {
        return Err(UNSUPPORTED);
    }
    Ok(id)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct GetTaskRequest {
    id: String,
    tenant: Option<String>,
    history_length: Option<i32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CancelTaskRequest {
    id: String,
    tenant: Option<String>,
    #[serde(rename = "metadata")]
    _metadata: Option<Map<String, Value>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SendMessageRequest {
    message: Message,
    tenant: Option<String>,
    configuration: Option<SendConfiguration>,
    #[serde(rename = "metadata")]
    _metadata: Option<Map<String, Value>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Message {
    message_id: String,
    role: String,
    parts: Vec<Map<String, Value>>,
    task_id: Option<String>,
    context_id: Option<String>,
    reference_task_ids: Option<Vec<String>>,
    extensions: Option<Vec<String>>,
    #[serde(rename = "metadata")]
    _metadata: Option<Map<String, Value>>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SendConfiguration {
    accepted_output_modes: Option<Vec<String>>,
    task_push_notification_config: Option<Map<String, Value>>,
    history_length: Option<i32>,
    return_immediately: Option<bool>,
}

impl SendMessageRequest {
    fn into_text(self) -> Result<(SendText, bool), RpcError> {
        let message = self.message;
        if message.role != "ROLE_USER" || !(1..=MAX_PARTS).contains(&message.parts.len()) {
            return Err(INVALID_PARAMS);
        }
        task_id(&message.message_id, &self.tenant)?;
        if message.task_id.as_ref().is_some_and(|id| !id.is_empty())
            || message.context_id.as_ref().is_some_and(|id| !id.is_empty())
            || message
                .reference_task_ids
                .is_some_and(|ids| !ids.is_empty())
            || message
                .extensions
                .is_some_and(|extensions| !extensions.is_empty())
        {
            return Err(UNSUPPORTED);
        }
        let configuration = self.configuration.unwrap_or_default();
        if configuration.task_push_notification_config.is_some() {
            return Err(PUSH_UNSUPPORTED);
        }
        if configuration
            .history_length
            .is_some_and(|length| length < 0)
        {
            return Err(INVALID_PARAMS);
        }
        if configuration
            .accepted_output_modes
            .is_some_and(|modes| !modes.is_empty() && !modes.iter().any(|mode| is_plain_text(mode)))
        {
            return Err(CONTENT_UNSUPPORTED);
        }

        let mut text = String::new();
        for (index, mut part) in message.parts.into_iter().enumerate() {
            let content = take_text(&mut part)?;
            if index > 0 {
                text.push('\n');
            }
            if text.len() + content.len() > MAX_TEXT_BYTES {
                return Err(INVALID_PARAMS);
            }
            text.push_str(&content);
        }
        if text.trim().is_empty() {
            return Err(INVALID_PARAMS);
        }
        Ok((
            SendText {
                message_id: message.message_id,
                text,
            },
            configuration.return_immediately.unwrap_or_default(),
        ))
    }
}

fn is_plain_text(media_type: &str) -> bool {
    media_type
        .split(';')
        .next()
        .is_some_and(|media_type| media_type.trim().eq_ignore_ascii_case("text/plain"))
}

fn take_text(part: &mut Map<String, Value>) -> Result<String, RpcError> {
    if part.keys().any(|key| {
        !matches!(
            key.as_str(),
            "text" | "raw" | "url" | "data" | "mediaType" | "metadata" | "filename"
        )
    }) || part
        .get("metadata")
        .is_some_and(|value| !value.is_null() && !value.is_object())
        || part
            .get("filename")
            .is_some_and(|value| !value.is_null() && !value.is_string())
    {
        return Err(INVALID_PARAMS);
    }
    let content_count = ["text", "raw", "url", "data"]
        .iter()
        .filter(|&&key| {
            part.get(key)
                .is_some_and(|value| key == "data" || !value.is_null())
        })
        .count();
    if content_count != 1 {
        return Err(INVALID_PARAMS);
    }
    let text = match part.remove("text") {
        Some(Value::String(text)) => text,
        None | Some(Value::Null) => return Err(CONTENT_UNSUPPORTED),
        _ => return Err(INVALID_PARAMS),
    };
    match part.get("mediaType") {
        None | Some(Value::Null) => Ok(text),
        Some(Value::String(media_type)) if media_type.is_empty() || is_plain_text(media_type) => {
            Ok(text)
        }
        Some(Value::String(_)) => Err(CONTENT_UNSUPPORTED),
        _ => Err(INVALID_PARAMS),
    }
}

fn task_value(task: Task, requested_id: Option<&str>) -> Result<Value, RpcError> {
    if !valid_id(&task.id) || requested_id.is_some_and(|id| id != task.id) {
        return Err(INVALID_AGENT_RESPONSE);
    }
    let state = match task.state {
        TaskState::Submitted => "TASK_STATE_SUBMITTED",
        TaskState::Working => "TASK_STATE_WORKING",
        TaskState::Completed => "TASK_STATE_COMPLETED",
        TaskState::Failed => "TASK_STATE_FAILED",
        TaskState::Canceled => "TASK_STATE_CANCELED",
    };
    let mut value = json!({"id": task.id, "status": {"state": state}});
    if let Some(text) = task.text {
        if text.len() > MAX_ARTIFACT_BYTES {
            return Err(INVALID_AGENT_RESPONSE);
        }
        value["artifacts"] = json!([{"artifactId": "text", "parts": [{"text": text}]}]);
    }
    Ok(value)
}
