//! Shared transport without retaining request credentials in the client pool.
use rpi_ai::{
    event_stream::create_assistant_message_event_stream,
    providers::openai_completions::OpenAiCompletionsProvider, AssistantMessage,
    AssistantMessageEvent, AssistantMessageEventStream, Context, Model, Provider,
    SimpleStreamOptions, StopReason,
};
use std::{borrow::Cow, sync::Arc};

// The pinned 0.31 SDK still sends another model's thinking as text or reasoning.
// Only copy mixed histories, leaving the transcript and same-model requests intact.
pub(crate) fn replay_context<'a>(model: &Model, context: &'a Context) -> Cow<'a, Context> {
    use rpi_ai::{Content, Message};
    let foreign = |msg: &rpi_ai::AssistantMessage| {
        msg.provider != model.provider || msg.api != model.api || msg.model != model.id
    };
    let mut result = Cow::Borrowed(context);
    for (i, message) in context.messages.iter().enumerate() {
        let Message::Assistant(msg) = message else {
            continue;
        };
        if foreign(msg)
            && msg
                .content
                .iter()
                .any(|c| matches!(c, Content::Thinking(_)))
        {
            if let Message::Assistant(copy) = &mut result.to_mut().messages[i] {
                copy.content.retain(|c| !matches!(c, Content::Thinking(_)));
            }
        }
    }
    result
}

pub(crate) async fn stream(
    client: Option<&reqwest::Client>,
    model: &Model,
    context: &Context,
    options: &SimpleStreamOptions,
    anonymous: bool,
) -> AssistantMessageEventStream {
    let protocol: Result<Arc<dyn Provider>, String> = match client {
        Some(client) if anonymous && options.api_key.is_none() => Ok(Arc::new(
            OpenAiCompletionsProvider::with_models_without_auth(
                model.provider.clone(),
                client.clone(),
                vec![model.clone()],
            ),
        )),
        Some(client) => Ok(Arc::new(
            OpenAiCompletionsProvider::with_models_without_env_api_key(
                model.provider.clone(),
                options.api_key.clone(),
                client.clone(),
                vec![model.clone()],
            ),
        )),
        None => rpi_plugin_sdk::provider::completions(model, options, anonymous),
    };
    match protocol {
        Ok(provider) => provider.stream_simple(model, context, options).await,
        Err(error) => {
            let (mut producer, stream) = create_assistant_message_event_stream();
            producer
                .push(AssistantMessageEvent::Error {
                    reason: rpi_ai::types::ErrorReason::Error,
                    error: AssistantMessage::terminal(
                        model.api.clone(),
                        model.provider.clone(),
                        model.id.clone(),
                        StopReason::Error,
                        error,
                        0,
                    ),
                })
                .await;
            stream
        }
    }
}
