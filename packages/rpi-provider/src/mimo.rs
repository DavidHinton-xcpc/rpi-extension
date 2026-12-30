//! Xiaomi MiMo Chat Completions and the original Anthropic Messages IDs.
pub(crate) mod completions;
use rpi_ai::{
    model::{AnthropicMessagesCompat, StreamingProtocolCompat},
    providers::anthropic::AnthropicProvider,
    Api, AssistantMessageEventStream, Context, InputModality, Model, Provider, SimpleStreamOptions,
};
use rpi_plugin_sdk::provider::ProviderContext;
use std::{borrow::Cow, sync::Arc};

// The pinned 0.31 SDK still sends another model's thinking as text or reasoning.
// Only copy mixed histories, leaving the transcript and same-model requests intact.
fn replay_context<'a>(model: &Model, context: &'a Context) -> Cow<'a, Context> {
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

fn apply_defaults(model: &mut Model) {
    let compat = model.compat.get_or_insert_with(|| {
        StreamingProtocolCompat::AnthropicMessages(AnthropicMessagesCompat::default())
    });
    if let StreamingProtocolCompat::AnthropicMessages(compat) = compat {
        // MiMo can stream an empty signature_delta. Preserve thinking across tool calls.
        compat.allow_empty_signature.get_or_insert(true);
        compat.supports_tool_references.get_or_insert(false);
    }
}

fn models(provider: &str, base: &str) -> Vec<Model> {
    [
        ("mimo-v2.6-pro", "MiMo V2.6 Pro"),
        ("mimo-v2.6-flash", "MiMo V2.6 Flash"),
    ]
    .into_iter()
    .map(|(id, name)| {
        let mut model = Model::new(id, name, Api::AnthropicMessages, provider, base);
        model.input = vec![InputModality::Text, InputModality::Image];
        model.reasoning = true;
        model.context_window = 1_048_576;
        model.max_tokens = 131_072;
        apply_defaults(&mut model);
        model
    })
    .collect()
}

struct MiMoProvider {
    protocol: AnthropicProvider,
}

#[async_trait::async_trait]
impl Provider for MiMoProvider {
    fn id(&self) -> &str {
        &self.models()[0].provider
    }

    fn models(&self) -> &[Model] {
        self.protocol.models()
    }

    async fn stream_simple(
        &self,
        model: &Model,
        context: &Context,
        options: &SimpleStreamOptions,
    ) -> AssistantMessageEventStream {
        // A models.json entry replaces the whole catalog model, including compat.
        let mut model = model.clone();
        apply_defaults(&mut model);
        let mut options = options.clone();
        if let Some(key) = options.api_key.take() {
            // Use MiMo's documented Bearer scheme, with one authoritative credential.
            for headers in [&mut model.headers, &mut options.headers]
                .into_iter()
                .flatten()
            {
                headers.retain(|name, _| {
                    !matches!(
                        name.to_ascii_lowercase().as_str(),
                        "authorization" | "x-api-key" | "api-key"
                    )
                });
            }
            options
                .headers
                .get_or_insert_with(Default::default)
                .insert("Authorization".into(), format!("Bearer {key}"));
        }
        let context = replay_context(&model, context);
        self.protocol
            .stream_simple(&model, &context, &options)
            .await
    }
}

fn create(
    context: &ProviderContext,
    model: &Model,
    _: &SimpleStreamOptions,
) -> Result<Arc<dyn Provider>, String> {
    if model.api != Api::AnthropicMessages {
        return Err("MiMo requires anthropic-messages".into());
    }
    Ok(Arc::new(MiMoProvider {
        protocol: AnthropicProvider::with_models_without_env_api_key(
            None,
            context.client(&model.base_url)?,
            vec![model.clone()],
        ),
    }))
}

pub(crate) mod metered {
    const ID: &str = "mimo";
    const BASE: &str = "https://api.xiaomimimo.com/anthropic";
    crate::registration::register_provider!(
        ID,
        BASE,
        "anthropic-messages",
        serde_json::json!({"id": ID, "models": super::models(ID, BASE),
            "apiKeyEnv": "MIMO_API_KEY", "requiresAuth": true}),
        super::create
    );
}

pub(crate) mod plan {
    const ID: &str = "xiaomi_plan";
    const BASE: &str = "https://token-plan-cn.xiaomimimo.com/anthropic";
    crate::registration::register_provider!(
        ID,
        BASE,
        "anthropic-messages",
        serde_json::json!({"id": ID, "models": super::models(ID, BASE),
            "apiKeyEnv": "XIAOMI_TOKEN_PLAN_API_KEY", "requiresAuth": true}),
        super::create
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_model_compat_takes_precedence() {
        let mut model = Model::new("custom", "Custom", Api::AnthropicMessages, "mimo", "");
        let custom = AnthropicMessagesCompat {
            allow_empty_signature: Some(false),
            supports_tool_references: Some(true),
            supports_temperature: Some(false),
            ..Default::default()
        };
        model.compat = Some(StreamingProtocolCompat::AnthropicMessages(custom.clone()));
        apply_defaults(&mut model);
        assert_eq!(model.compat.unwrap().as_anthropic(), Some(&custom));
    }
}
