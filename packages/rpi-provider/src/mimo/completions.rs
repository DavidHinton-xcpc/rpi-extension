//! Xiaomi Chat Completions catalog and reasoning settings from pi-ai 1.12.0.
use rpi_ai::{
    model::{OpenaiCompletionsCompat, OpenaiThinkingFormat, StreamingProtocolCompat},
    Api, AssistantMessageEventStream, Context, InputModality, Model, ModelCostRates, Provider,
    SimpleStreamOptions, ThinkingLevel,
};
use rpi_plugin_sdk::provider::ProviderContext;
use std::sync::Arc;

fn apply_defaults(model: &mut Model) {
    let compat = model.compat.get_or_insert_with(|| {
        StreamingProtocolCompat::OpenaiCompletions(OpenaiCompletionsCompat::default())
    });
    if let StreamingProtocolCompat::OpenaiCompletions(compat) = compat {
        compat.supports_strict_mode.get_or_insert(true);
        compat.supports_store.get_or_insert(true);
        compat.supports_reasoning_effort.get_or_insert(false);
        compat
            .requires_reasoning_content
            .get_or_insert(model.reasoning);
        compat
            .thinking_format
            .get_or_insert(OpenaiThinkingFormat::Deepseek);
    }
    if model.reasoning {
        use ThinkingLevel::*;
        model.thinking_level_map.get_or_insert_with(|| {
            [
                (Off, Some("off".into())),
                (Minimal, None),
                (Low, None),
                (Medium, None),
                (High, Some("high".into())),
                (Xhigh, None),
                (Max, None),
            ]
            .into()
        });
    }
}

fn models(provider: &str, base: &str) -> Vec<Model> {
    // USD per million tokens. Token Plan uses subscription credits instead.
    [
        ("mimo-v2.6-flash", "MiMo-V2.6-Flash", 0.14, 0.28, 0.0028),
        ("mimo-v2.6-pro", "MiMo-V2.6-Pro", 0.435, 0.87, 0.0036),
        (
            "mimo-v2.6-pro-ultraspeed",
            "MiMo-V2.6-Pro-UltraSpeed",
            4.35,
            8.7,
            0.036,
        ),
    ]
    .into_iter()
    .map(|(id, name, input, output, cache_read)| {
        let mut model = Model::new(id, name, Api::OpenaiCompletions, provider, base);
        model.input = vec![InputModality::Text, InputModality::Image];
        model.reasoning = true;
        model.context_window = 1_048_576;
        model.max_tokens = 131_072;
        if provider == metered::ID {
            model.cost.rates = ModelCostRates {
                input,
                output,
                cache_read,
                cache_write: 0.0,
            };
        }
        model.cost_configured = true;
        apply_defaults(&mut model);
        model
    })
    .collect()
}

struct Xiaomi {
    model: Model,
    client: reqwest::Client,
}

#[async_trait::async_trait]
impl Provider for Xiaomi {
    fn id(&self) -> &str {
        &self.model.provider
    }
    fn models(&self) -> &[Model] {
        std::slice::from_ref(&self.model)
    }

    async fn stream_simple(
        &self,
        model: &Model,
        context: &Context,
        options: &SimpleStreamOptions,
    ) -> AssistantMessageEventStream {
        let mut model = model.clone();
        apply_defaults(&mut model);
        let context = crate::transport::replay_context(&model, context);
        crate::transport::stream(Some(&self.client), &model, &context, options, false).await
    }
}

fn create(
    context: &ProviderContext,
    model: &Model,
    _: &SimpleStreamOptions,
) -> Result<Arc<dyn Provider>, String> {
    if model.api != Api::OpenaiCompletions {
        return Err("Xiaomi requires openai-completions".into());
    }
    Ok(Arc::new(Xiaomi {
        model: model.clone(),
        client: context.client(&model.base_url)?,
    }))
}

macro_rules! xiaomi_provider {
    ($module:ident, $id:literal, $base:literal, $key:literal) => {
        pub(crate) mod $module {
            pub(super) const ID: &str = $id;
            crate::registration::register_provider!(
                ID, $base, "openai-completions",
                serde_json::json!({"id": ID, "models": super::models(ID, $base),
                    "apiKeyEnv": $key, "requiresAuth": true}),
                super::create
            );
        }
    };
}

xiaomi_provider!(
    metered,
    "xiaomi",
    "https://api.xiaomimimo.com/v1",
    "XIAOMI_API_KEY"
);
xiaomi_provider!(
    cn,
    "xiaomi-token-plan-cn",
    "https://token-plan-cn.xiaomimimo.com/v1",
    "XIAOMI_TOKEN_PLAN_CN_API_KEY"
);
xiaomi_provider!(
    sgp,
    "xiaomi-token-plan-sgp",
    "https://token-plan-sgp.xiaomimimo.com/v1",
    "XIAOMI_TOKEN_PLAN_SGP_API_KEY"
);
xiaomi_provider!(
    ams,
    "xiaomi-token-plan-ams",
    "https://token-plan-ams.xiaomimimo.com/v1",
    "XIAOMI_TOKEN_PLAN_AMS_API_KEY"
);
