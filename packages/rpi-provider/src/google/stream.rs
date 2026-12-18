//! Gemini streaming response state machine and event mapping.
use rpi_ai::{
    providers::anthropic::cost::calculate_cost,
    types::{
        AssistantMessage, AssistantMessageEvent, AssistantRole, Content, DoneReason, ErrorReason,
        StopReason, TextContent, ThinkingContent, ToolCall, Usage,
    },
    Api, Model,
};
use serde_json::Value;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

static TOOL_CALL_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ActiveBlock {
    Text(usize),
    Thinking(usize),
}

pub struct StreamState {
    model: Model,
    output: AssistantMessage,
    active: Option<ActiveBlock>,
    received_chunks: u64,
    prompt_block_error: Option<String>,
}

impl StreamState {
    pub fn new(model: &Model) -> Self {
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |duration| duration.as_millis() as i64);
        Self {
            model: model.clone(),
            output: AssistantMessage {
                role: AssistantRole,
                content: Vec::new(),
                api: Api::GoogleGenerativeAi,
                provider: model.provider.clone(),
                model: model.id.clone(),
                response_model: None,
                response_id: None,
                usage: Usage::zero(),
                stop_reason: StopReason::Pending,
                deferred: None,
                error_message: None,
                raw_stop_reason: None,
                end_turn: None,
                timestamp,
            },
            active: None,
            received_chunks: 0,
            prompt_block_error: None,
        }
    }

    fn partial(&self) -> Arc<AssistantMessage> {
        Arc::new(self.output.clone())
    }

    pub fn start_event(&self) -> AssistantMessageEvent {
        AssistantMessageEvent::Start {
            partial: self.partial(),
        }
    }

    fn close_active(&mut self, events: &mut Vec<AssistantMessageEvent>) {
        let Some(active) = self.active.take() else {
            return;
        };
        match active {
            ActiveBlock::Text(index) => {
                let content = self
                    .output
                    .content
                    .get(index)
                    .and_then(|block| match block {
                        Content::Text(text) => Some(text.text.clone()),
                        _ => None,
                    })
                    .unwrap_or_default();
                events.push(AssistantMessageEvent::TextEnd {
                    content_index: index,
                    content,
                    partial: self.partial(),
                });
            }
            ActiveBlock::Thinking(index) => {
                let content = self
                    .output
                    .content
                    .get(index)
                    .and_then(|block| match block {
                        Content::Thinking(thinking) => Some(thinking.thinking.clone()),
                        _ => None,
                    })
                    .unwrap_or_default();
                events.push(AssistantMessageEvent::ThinkingEnd {
                    content_index: index,
                    content,
                    partial: self.partial(),
                });
            }
        }
    }

    fn open_text(&mut self, events: &mut Vec<AssistantMessageEvent>) {
        if matches!(self.active, Some(ActiveBlock::Text(_))) {
            return;
        }
        self.close_active(events);
        let index = self.output.content.len();
        self.output.content.push(Content::Text(TextContent {
            kind: Default::default(),
            text: String::new(),
            text_signature: None,
        }));
        self.active = Some(ActiveBlock::Text(index));
        events.push(AssistantMessageEvent::TextStart {
            content_index: index,
            partial: self.partial(),
        });
    }

    fn open_thinking(&mut self, events: &mut Vec<AssistantMessageEvent>) {
        if matches!(self.active, Some(ActiveBlock::Thinking(_))) {
            return;
        }
        self.close_active(events);
        let index = self.output.content.len();
        self.output.content.push(Content::Thinking(ThinkingContent {
            kind: Default::default(),
            thinking: String::new(),
            thinking_signature: None,
            redacted: false,
        }));
        self.active = Some(ActiveBlock::Thinking(index));
        events.push(AssistantMessageEvent::ThinkingStart {
            content_index: index,
            partial: self.partial(),
        });
    }

    fn append_text(
        &mut self,
        text: &str,
        signature: Option<&str>,
        events: &mut Vec<AssistantMessageEvent>,
    ) {
        self.open_text(events);
        let ActiveBlock::Text(index) = self.active.expect("text block is active") else {
            unreachable!();
        };
        if let Some(Content::Text(block)) = self.output.content.get_mut(index) {
            block.text.push_str(text);
            if let Some(signature) = signature.filter(|value| !value.is_empty()) {
                block.text_signature = Some(signature.to_owned());
            }
        }
        events.push(AssistantMessageEvent::TextDelta {
            content_index: index,
            delta: text.to_owned(),
            partial: self.partial(),
        });
    }

    fn append_thinking(
        &mut self,
        text: &str,
        signature: Option<&str>,
        events: &mut Vec<AssistantMessageEvent>,
    ) {
        self.open_thinking(events);
        let ActiveBlock::Thinking(index) = self.active.expect("thinking block is active") else {
            unreachable!();
        };
        if let Some(Content::Thinking(block)) = self.output.content.get_mut(index) {
            block.thinking.push_str(text);
            if let Some(signature) = signature.filter(|value| !value.is_empty()) {
                block.thinking_signature = Some(signature.to_owned());
            }
        }
        events.push(AssistantMessageEvent::ThinkingDelta {
            content_index: index,
            delta: text.to_owned(),
            partial: self.partial(),
        });
    }

    fn append_tool_call(
        &mut self,
        call: &Value,
        signature: Option<&str>,
        events: &mut Vec<AssistantMessageEvent>,
    ) {
        self.close_active(events);
        let name = call.get("name").and_then(Value::as_str).unwrap_or_default();
        let provided_id = call
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty());
        let duplicate = provided_id.is_some_and(|id| {
            self.output
                .content
                .iter()
                .any(|block| matches!(block, Content::ToolCall(existing) if existing.id == id))
        });
        let id = match provided_id {
            Some(id) if !duplicate => id.to_owned(),
            _ => {
                let count = TOOL_CALL_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let timestamp = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(0, |duration| duration.as_millis());
                format!("{name}_{timestamp}_{count}")
            }
        };
        let arguments = call
            .get("args")
            .filter(|value| !value.is_null())
            .cloned()
            .unwrap_or_else(|| serde_json::json!({}));
        let tool_call = ToolCall {
            kind: Default::default(),
            id,
            name: name.to_owned(),
            arguments,
            thought_signature: signature
                .filter(|value| !value.is_empty())
                .map(str::to_owned),
            namespace: None,
            recorded: None,
        };
        let index = self.output.content.len();
        self.output
            .content
            .push(Content::ToolCall(tool_call.clone()));
        events.push(AssistantMessageEvent::ToolCallStart {
            content_index: index,
            partial: self.partial(),
        });
        events.push(AssistantMessageEvent::ToolCallDelta {
            content_index: index,
            delta: serde_json::to_string(&tool_call.arguments).unwrap_or_default(),
            partial: self.partial(),
        });
        events.push(AssistantMessageEvent::ToolCallEnd {
            content_index: index,
            tool_call,
            partial: self.partial(),
        });
    }

    fn update_usage(&mut self, metadata: Option<&Value>) {
        let Some(metadata) = metadata.and_then(Value::as_object) else {
            return;
        };
        let count = |name: &str| metadata.get(name).and_then(Value::as_i64).unwrap_or(0);
        let prompt = count("promptTokenCount");
        let cached = count("cachedContentTokenCount");
        let candidates = count("candidatesTokenCount");
        let thoughts = count("thoughtsTokenCount");
        let total = count("totalTokenCount");
        let mut usage = Usage::zero();
        usage.input = (prompt - cached).max(0);
        usage.output = candidates + thoughts;
        usage.cache_read = cached;
        usage.reasoning = Some(thoughts);
        usage.total_tokens = total;
        usage.cost = calculate_cost(&self.model.cost, &usage);
        self.output.usage = usage;
    }

    pub fn chunk(&mut self, chunk: &Value) -> Result<Vec<AssistantMessageEvent>, String> {
        if chunk.is_null() {
            return Err("Cannot read properties of null (reading 'error')".into());
        }
        if let Some(error) = chunk.get("error").filter(|value| !value.is_null()) {
            let message = error
                .get("message")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .unwrap_or_else(|| error.to_string());
            return Err(message);
        }
        self.received_chunks += 1;
        let mut events = Vec::new();
        if let Some(feedback) = chunk
            .get("promptFeedback")
            .filter(|value| value.is_object())
        {
            if self.prompt_block_error.is_none() {
                if let Some(reason) = feedback.get("blockReason").and_then(Value::as_str) {
                    self.prompt_block_error = Some(format_prompt_block(feedback, reason));
                }
            }
        }
        if self.output.response_id.is_none() {
            if let Some(id) = chunk
                .get("responseId")
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty())
            {
                self.output.response_id = Some(id.to_owned());
            }
        }
        let candidate = chunk.get("candidates").and_then(|value| value.get(0));
        if let Some(parts) = candidate
            .and_then(|candidate| candidate.get("content"))
            .and_then(|content| content.get("parts"))
            .and_then(Value::as_array)
        {
            for part in parts {
                if let Some(text) = part.get("text").and_then(Value::as_str) {
                    let signature = part.get("thoughtSignature").and_then(Value::as_str);
                    if part.get("thought").and_then(Value::as_bool) == Some(true) {
                        self.append_thinking(text, signature, &mut events);
                    } else {
                        self.append_text(text, signature, &mut events);
                    }
                }
                if let Some(call) = part.get("functionCall").filter(|value| value.is_object()) {
                    let signature = part.get("thoughtSignature").and_then(Value::as_str);
                    self.append_tool_call(call, signature, &mut events);
                }
            }
        }
        if let Some(reason) = candidate
            .and_then(|candidate| candidate.get("finishReason"))
            .and_then(Value::as_str)
            .filter(|reason| !reason.is_empty())
        {
            self.output.raw_stop_reason = Some(reason.to_owned());
            self.output.stop_reason = map_finish_reason(reason);
        }
        self.update_usage(chunk.get("usageMetadata"));
        Ok(events)
    }

    pub fn finish(&mut self, cancelled: bool) -> (Vec<AssistantMessageEvent>, Result<(), String>) {
        let mut events = Vec::new();
        self.close_active(&mut events);
        if cancelled {
            return (events, Err("Request was aborted".into()));
        }
        if self.output.stop_reason == StopReason::Pending {
            if let Some(error) = &self.prompt_block_error {
                return (events, Err(error.clone()));
            }
            let label = if self.received_chunks == 1 {
                "chunk"
            } else {
                "chunks"
            };
            return (
                events,
                Err(format!(
                    "Google stream ended without a finish reason after receiving {} {label}",
                    self.received_chunks
                )),
            );
        }
        let has_tool = self
            .output
            .content
            .iter()
            .any(|block| matches!(block, Content::ToolCall(_)));
        if has_tool && self.output.stop_reason == StopReason::Stop {
            self.output.stop_reason = StopReason::ToolUse;
        }
        if matches!(
            self.output.stop_reason,
            StopReason::Error | StopReason::Aborted
        ) {
            return (
                events,
                Err(self.output.raw_stop_reason.as_ref().map_or_else(
                    || "An unknown error occurred".into(),
                    |reason| format!("Provider stopped with: {reason}"),
                )),
            );
        }
        let reason = match self.output.stop_reason {
            StopReason::Stop => DoneReason::Stop,
            StopReason::Length => DoneReason::Length,
            StopReason::ToolUse => DoneReason::ToolUse,
            StopReason::Deferred => DoneReason::Deferred,
            other => {
                return (
                    events,
                    Err(format!("unsupported Google stop reason {other:?}")),
                )
            }
        };
        events.push(AssistantMessageEvent::Done {
            reason,
            message: self.output.clone(),
        });
        (events, Ok(()))
    }

    pub fn error_event(&mut self, reason: ErrorReason, message: String) -> AssistantMessageEvent {
        self.output.stop_reason = match reason {
            ErrorReason::Aborted => StopReason::Aborted,
            ErrorReason::Error => StopReason::Error,
        };
        self.output.error_message = Some(message);
        AssistantMessageEvent::Error {
            reason,
            error: self.output.clone(),
        }
    }
}

fn map_finish_reason(reason: &str) -> StopReason {
    match reason {
        "STOP" => StopReason::Stop,
        "MAX_TOKENS" | "CONTINUATION" => StopReason::Length,
        _ => StopReason::Error,
    }
}

fn format_prompt_block(feedback: &Value, reason: &str) -> String {
    let mut details = vec![format!("Google prompt blocked: {reason}")];
    if let Some(message) = feedback.get("blockReasonMessage").and_then(Value::as_str) {
        details.push(message.to_owned());
    }
    if let Some(ratings) = feedback.get("safetyRatings").and_then(Value::as_array) {
        let ratings: Vec<String> = ratings
            .iter()
            .filter_map(|rating| {
                let category = rating.get("category").and_then(Value::as_str)?;
                let probability = rating.get("probability").and_then(Value::as_str);
                Some(match probability {
                    Some(probability) => format!("{category} ({probability})"),
                    None => category.to_owned(),
                })
            })
            .collect();
        if !ratings.is_empty() {
            let label = if ratings.len() == 1 {
                "Safety rating"
            } else {
                "Safety ratings"
            };
            details.push(format!("{label}: {}", ratings.join(", ")));
        }
    }
    details.join(". ")
}
