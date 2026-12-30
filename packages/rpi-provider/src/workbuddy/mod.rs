//! WorkBuddy China. Keep sign-in and requests on Tencent's fixed origin.
mod account;
pub(crate) use account::{valid_token, Account, ORIGIN};
use rpi_ai::{
    model::{MaxTokensField, OpenaiCompletionsCompat, StreamingProtocolCompat},
    providers::anthropic::AnthropicProvider,
    Api, AssistantMessageEventStream, Context, InputModality, Model, Provider, SimpleStreamOptions,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    path::PathBuf,
    sync::Arc,
};

pub(crate) const ID: &str = "workbuddy";
pub(crate) const API: &str = "openai-completions";
const BASE: &str = "https://copilot.tencent.com/v2";
const CATALOG: &str = "models.json";
const MAX_CATALOG: u64 = 256 * 1024;

pub(crate) fn directory() -> Result<PathBuf, String> {
    Ok(crate::oauth::agent_dir()?.join(ID))
}

pub(crate) fn save_catalog(path: &std::path::Path, models: &Value) -> Result<(), String> {
    let bytes = serde_json::to_vec(models).map_err(|_| "Invalid WorkBuddy catalog")?;
    if bytes.len() as u64 > MAX_CATALOG || !models.is_array() {
        return Err("Invalid WorkBuddy catalog".into());
    }
    std::fs::create_dir_all(path).map_err(|_| "Cannot create WorkBuddy directory")?;
    let mut file =
        tempfile::NamedTempFile::new_in(path).map_err(|_| "Cannot create WorkBuddy catalog")?;
    file.write_all(&bytes)
        .map_err(|_| "Cannot write WorkBuddy catalog")?;
    file.persist(path.join(CATALOG))
        .map_err(|_| "Cannot save WorkBuddy catalog")?;
    Ok(())
}

fn models() -> Vec<Model> {
    let mut models = vec![];
    let mut add = |entry: &Value| {
        let Some(id) = entry["id"].as_str() else {
            return;
        };
        if id.is_empty()
            || id.len() > 160
            || id.starts_with('-')
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.:/".contains(&b))
            || models.iter().any(|m: &Model| m.id == id)
        {
            return;
        }
        let name = entry["name"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() < 256 && !s.contains(char::is_control))
            .unwrap_or(id);
        let mut model = Model::new(id, name, Api::OpenaiCompletions, ID, BASE);
        model.context_window = entry["input"]
            .as_u64()
            .filter(|n| (1024..=10_000_000).contains(n))
            .unwrap_or(128_000);
        model.max_tokens = entry["output"]
            .as_u64()
            .filter(|n| *n > 0)
            .unwrap_or(8192)
            .min(model.context_window);
        model.reasoning = entry["reasoning"] == true;
        if entry["images"] == true {
            model.input.push(InputModality::Image);
        }
        configure(&mut model);
        models.push(model);
    };
    add(&json!({"id":"auto", "name":"WorkBuddy Auto"}));
    if let Some(file) = directory()
        .ok()
        .and_then(|dir| std::fs::File::open(dir.join(CATALOG)).ok())
    {
        if let Ok(entries) = serde_json::from_reader::<_, Vec<Value>>(file.take(MAX_CATALOG)) {
            for entry in entries.iter().take(256) {
                add(entry);
            }
        }
    }
    models
}

fn configure(model: &mut Model) {
    model.provider = ID.into();
    model.headers = None;
    if model.id.starts_with("claude-") {
        model.api = Api::AnthropicMessages;
        model.base_url = ORIGIN.into();
        model.compat = None;
    } else {
        model.api = Api::OpenaiCompletions;
        model.base_url = BASE.into();
        model.compat = Some(StreamingProtocolCompat::OpenaiCompletions(
            OpenaiCompletionsCompat {
                supports_store: Some(false),
                supports_developer_role: Some(false),
                max_tokens_field: Some(MaxTokensField::MaxTokens),
                requires_reasoning_content: model.reasoning.then_some(true),
                ..Default::default()
            },
        ));
    }
}

struct WorkBuddy {
    model: Model,
    client: reqwest::Client,
    account: Account,
}

#[async_trait::async_trait]
impl Provider for WorkBuddy {
    fn id(&self) -> &str {
        ID
    }
    fn models(&self) -> &[Model] {
        std::slice::from_ref(&self.model)
    }

    async fn stream_simple(
        &self,
        _: &Model,
        context: &Context,
        options: &SimpleStreamOptions,
    ) -> AssistantMessageEventStream {
        // Only the adapter chooses the destination and auth headers. The host
        // owns the tool loop and replays tool results through the native API.
        let context = crate::transport::replay_context(&self.model, context);
        let mut opts = options.clone();
        let request = uuid::Uuid::new_v4().simple().to_string();
        let conversation = opts
            .session_id
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(|id| format!("{:x}", Sha256::digest(id.as_bytes()))[..32].to_owned())
            .unwrap_or_else(|| request.clone());
        let mut headers = self.account.headers();
        headers.insert("X-Agent-Intent".into(), "craft".into());
        headers.insert("X-Agent-Purpose".into(), "conversation".into());
        headers.insert("X-Agent-Type".into(), "main".into());
        headers.insert("X-Conversation-ID".into(), conversation);
        headers.insert("X-Conversation-Message-ID".into(), request.clone());
        headers.insert("X-Conversation-Request-ID".into(), request.clone());
        headers.insert("X-Request-ID".into(), request);
        opts.headers = Some(headers);
        opts.api_key = None;
        // Closing the consumer must also cancel an idle upstream stream.
        let (mut sink, stream) =
            rpi_ai::event_stream::create_assistant_message_event_stream_with_cancellation(
                &options.signal,
            );
        opts.signal = sink.cancellation_token();
        let mut source = if self.model.api == Api::AnthropicMessages {
            AnthropicProvider::with_models_without_env_api_key(
                None,
                self.client.clone(),
                vec![self.model.clone()],
            )
            .stream_simple(&self.model, &context, &opts)
            .await
        } else {
            crate::transport::stream(Some(&self.client), &self.model, &context, &opts, false).await
        };
        tokio::spawn(async move {
            while let Some(mut event) = source.next().await {
                // An HTTP error body may echo request headers. Forward only
                // the terminal status and a local diagnostic.
                if let rpi_ai::AssistantMessageEvent::Error { error, .. } = &mut event {
                    let message = if error.stop_reason == rpi_ai::StopReason::Aborted {
                        "WorkBuddy request cancelled"
                    } else {
                        "WorkBuddy request failed or reached its idle timeout. Check your account, model and connection."
                    };
                    error.error_message = Some(message.into());
                }
                if !sink.push(event).await && !sink.cancellation_token().is_cancelled() {
                    break;
                }
            }
        });
        stream
    }
}

fn create(
    _: &rpi_plugin_sdk::provider::ProviderContext,
    model: &Model,
    options: &SimpleStreamOptions,
) -> Result<Arc<dyn Provider>, String> {
    let account = Account::decode(options.api_key.as_deref().unwrap_or_default())?;
    let mut model = model.clone();
    configure(&mut model);
    let client = rpi_ai::http::client_builder_for(ORIGIN, None, None)?
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| "Cannot create WorkBuddy client")?;
    Ok(Arc::new(WorkBuddy {
        model,
        client,
        account,
    }))
}

crate::registration::register_provider!(
    ID,
    BASE,
    API,
    serde_json::json!({"id":ID, "models":models(),"requiresAuth":true}),
    create
);

#[cfg(test)]
pub(crate) mod tests;
