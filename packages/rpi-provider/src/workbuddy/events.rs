use rpi_ai::{
    types::{DoneReason, ErrorReason},
    AssistantMessage, AssistantMessageEvent as Event,
    AssistantMessageEventStreamProducer as Producer, Content, Model, StopReason,
};
use serde_json::Value;
use std::{
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

pub(super) struct Events {
    out: Producer,
    message: AssistantMessage,
    thinking: Option<bool>,
}
impl Events {
    pub fn new(out: Producer, model: &Model) -> Self {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64;
        Self {
            out,
            message: AssistantMessage::empty(model.api.clone(), super::ID, &model.id, now),
            thinking: None,
        }
    }
    pub async fn start(&mut self) {
        self.out
            .push(Event::Start {
                partial: Arc::new(self.message.clone()),
            })
            .await;
    }
    async fn close(&mut self) {
        if self.thinking.take().is_none() {
            return;
        }
        let content_index = self.message.content.len() - 1;
        let partial = Arc::new(self.message.clone());
        self.out
            .push(match &self.message.content[content_index] {
                Content::Text(t) => Event::TextEnd {
                    content_index,
                    content: t.text.clone(),
                    partial,
                },
                Content::Thinking(t) => Event::ThinkingEnd {
                    content_index,
                    content: t.thinking.clone(),
                    partial,
                },
                _ => unreachable!(),
            })
            .await;
    }
    pub async fn frame(&mut self, frame: Value) -> Result<(), String> {
        if frame["type"] == "usage" {
            let usage = &mut self.message.usage;
            let data = &frame["usage"];
            for (key, field) in [
                ("input_tokens", &mut usage.input),
                ("output_tokens", &mut usage.output),
                ("cache_read_input_tokens", &mut usage.cache_read),
                ("cache_creation_input_tokens", &mut usage.cache_write),
            ] {
                if let Some(n) = data[key].as_i64() {
                    *field = n.max(0);
                }
            }
            usage.total_tokens = usage
                .input
                .saturating_add(usage.output)
                .saturating_add(usage.cache_read)
                .saturating_add(usage.cache_write);
            if let Some(model) = frame["model"].as_str() {
                self.message.response_model = Some(model.into());
            }
            return Ok(());
        }
        let thinking = match frame["type"].as_str() {
            Some("thinking") => true,
            Some("text") => false,
            _ => return Err("Unknown WorkBuddy event".into()),
        };
        let delta = frame["value"]
            .as_str()
            .ok_or("Missing WorkBuddy delta")?
            .to_owned();
        if self.thinking != Some(thinking) {
            self.close().await;
            self.thinking = Some(thinking);
            let content_index = self.message.content.len();
            self.message.content.push(if thinking {
                Content::thinking("")
            } else {
                Content::text("")
            });
            let partial = Arc::new(self.message.clone());
            self.out
                .push(if thinking {
                    Event::ThinkingStart {
                        content_index,
                        partial,
                    }
                } else {
                    Event::TextStart {
                        content_index,
                        partial,
                    }
                })
                .await;
        }
        let content_index = self.message.content.len() - 1;
        match &mut self.message.content[content_index] {
            Content::Text(t) => t.text.push_str(&delta),
            Content::Thinking(t) => t.thinking.push_str(&delta),
            _ => unreachable!(),
        }
        let partial = Arc::new(self.message.clone());
        self.out
            .push(if thinking {
                Event::ThinkingDelta {
                    content_index,
                    delta,
                    partial,
                }
            } else {
                Event::TextDelta {
                    content_index,
                    delta,
                    partial,
                }
            })
            .await;
        Ok(())
    }
    pub async fn tool(&mut self, id: String, name: &str, args: Value) {
        self.close().await;
        let content_index = self.message.content.len();
        let delta = args.to_string();
        self.message
            .content
            .push(Content::tool_call(id, name, serde_json::json!({})));
        self.out
            .push(Event::ToolCallStart {
                content_index,
                partial: Arc::new(self.message.clone()),
            })
            .await;
        let Content::ToolCall(call) = &mut self.message.content[content_index] else {
            unreachable!()
        };
        call.arguments = args;
        let tool_call = call.clone();
        let partial = Arc::new(self.message.clone());
        self.out
            .push(Event::ToolCallDelta {
                content_index,
                delta,
                partial: partial.clone(),
            })
            .await;
        self.out
            .push(Event::ToolCallEnd {
                content_index,
                tool_call,
                partial,
            })
            .await;
    }
    pub async fn finish(mut self, result: Result<DoneReason, String>, aborted: bool) {
        self.close().await;
        let mut message = self.message;
        self.out
            .push(match result {
                Ok(reason) => {
                    message.stop_reason = match reason {
                        DoneReason::ToolUse => StopReason::ToolUse,
                        DoneReason::Length => StopReason::Length,
                        _ => StopReason::Stop,
                    };
                    Event::Done { reason, message }
                }
                Err(error) => {
                    message.stop_reason = if aborted {
                        StopReason::Aborted
                    } else {
                        StopReason::Error
                    };
                    message.error_message = Some(error);
                    Event::Error {
                        reason: if aborted {
                            ErrorReason::Aborted
                        } else {
                            ErrorReason::Error
                        },
                        error: message,
                    }
                }
            })
            .await;
    }
}
