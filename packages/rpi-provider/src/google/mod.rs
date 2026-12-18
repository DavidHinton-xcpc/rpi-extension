//! Google Gemini Developer API provider (`google-generative-ai`).
//!
//! The Developer endpoint is a direct protocol adapter, separate from the
//! Cloud Code Assist envelope used by Antigravity. Credentials and endpoint
//! overrides arrive through the host execution binding.
mod convert;
mod stream;
#[cfg(test)]
mod tests;

use convert::build_request;
use rpi_ai::{
    error::AiError,
    event_stream::{
        create_assistant_message_event_stream_with_cancellation, AssistantMessageEventStream,
        AssistantMessageEventStreamProducer,
    },
    http::ensure_user_agent,
    provider::set_http_header,
    providers::anthropic::{
        retry::{retry_delay, ProviderRequestError},
        sse::SseEventStream,
    },
    types::{ErrorReason, InputModality},
    Api, Context, Model, Provider, SimpleStreamOptions,
};
use rpi_plugin_sdk::provider::ProviderContext;
use serde_json::json;
use std::{
    collections::BTreeMap,
    sync::Arc,
    time::{Duration, SystemTime},
};
use stream::StreamState;

pub const PROVIDER_ID: &str = "google";
pub const API: &str = "google-generative-ai";
pub const BASE_URL: &str = "https://generativelanguage.googleapis.com/v1beta";

/// Seed catalog; prices are intentionally left to models.json overrides.
pub fn models() -> Vec<Model> {
    let entries = [
        ("gemini-3.5-flash", "Gemini 3.5 Flash"),
        ("gemini-flash-latest", "Gemini Flash Latest"),
        ("gemini-3.1-flash-lite", "Gemini 3.1 Flash Lite"),
        ("gemini-flash-lite-latest", "Gemini Flash Lite Latest"),
        ("gemini-2.5-pro", "Gemini 2.5 Pro"),
        ("gemini-2.5-flash", "Gemini 2.5 Flash"),
    ];
    entries
        .into_iter()
        .map(|(id, name)| {
            let mut model = Model::new(id, name, Api::GoogleGenerativeAi, PROVIDER_ID, BASE_URL);
            model.reasoning = true;
            model.input = vec![InputModality::Text, InputModality::Image];
            model.context_window = 1_048_576;
            model.max_tokens = 65_536;
            model
        })
        .collect()
}

pub struct GoogleGenerativeAiProvider {
    api_key: Option<String>,
    models: Vec<Model>,
    client: Option<reqwest::Client>,
}

impl GoogleGenerativeAiProvider {
    pub fn new(api_key: Option<String>) -> Self {
        Self {
            api_key,
            models: models(),
            client: None,
        }
    }

    fn with_client(api_key: Option<String>, client: reqwest::Client) -> Self {
        Self {
            api_key,
            models: models(),
            client: Some(client),
        }
    }
}

#[async_trait::async_trait]
impl Provider for GoogleGenerativeAiProvider {
    fn id(&self) -> &str {
        PROVIDER_ID
    }

    fn models(&self) -> &[Model] {
        &self.models
    }

    async fn stream_simple(
        &self,
        model: &Model,
        context: &Context,
        options: &SimpleStreamOptions,
    ) -> AssistantMessageEventStream {
        let mut model = model.clone();
        if model.base_url.is_empty() {
            model.base_url = BASE_URL.into();
        }
        let mut options = options.clone();
        if options.api_key.is_none() {
            options.api_key = self.api_key.clone();
        }
        let (mut producer, stream) =
            create_assistant_message_event_stream_with_cancellation(&options.signal);
        let client = match &self.client {
            Some(client) => Ok(client.clone()),
            None => rpi_ai::http::build_client(
                &model.base_url,
                options
                    .stream_idle_timeout()
                    .map(|value| value.as_millis() as i64),
                None,
            ),
        };
        let client = match client {
            Ok(client) => client,
            Err(error) => {
                let mut state = StreamState::new(&model);
                producer
                    .push(state.error_event(ErrorReason::Error, error))
                    .await;
                return stream;
            }
        };
        let context = context.clone();
        tokio::spawn(async move {
            drive(client, model, context, options, &mut producer).await;
        });
        stream
    }
}

async fn drive(
    client: reqwest::Client,
    model: Model,
    context: Context,
    options: SimpleStreamOptions,
    producer: &mut AssistantMessageEventStreamProducer,
) {
    let mut state = StreamState::new(&model);
    let result = run_stream(&client, &model, &context, &options, &mut state, producer).await;
    if let Err((reason, message)) = result {
        let event = state.error_event(reason, message);
        producer.push(event).await;
    }
}

async fn run_stream(
    client: &reqwest::Client,
    model: &Model,
    context: &Context,
    options: &SimpleStreamOptions,
    state: &mut StreamState,
    producer: &mut AssistantMessageEventStreamProducer,
) -> Result<(), (ErrorReason, String)> {
    let fail = |reason: ErrorReason, message: String| (reason, message);
    let api_key = options
        .api_key
        .as_deref()
        .filter(|key| !key.trim().is_empty())
        .ok_or_else(|| {
            fail(
                ErrorReason::Error,
                format!("No API key for provider: {}", model.provider),
            )
        })?;
    let body = build_request(
        model,
        context,
        options,
        convert::supports_strict_mode(model),
    )
    .map_err(|error| fail(ErrorReason::Error, error))?;
    let body_bytes = serde_json::to_vec(&body).map_err(|error| {
        fail(
            ErrorReason::Error,
            format!("could not encode Google request: {error}"),
        )
    })?;
    let mut headers = BTreeMap::new();
    for source in [model.headers.as_ref(), options.headers.as_ref()]
        .into_iter()
        .flatten()
    {
        for (name, value) in source {
            set_http_header(&mut headers, name, Some(value));
        }
    }
    set_http_header(&mut headers, "content-type", Some("application/json"));
    set_http_header(&mut headers, "x-goog-api-key", Some(api_key));
    ensure_user_agent(&mut headers);
    let url = format!(
        "{}/models/{}:streamGenerateContent?alt=sse",
        model.base_url.trim_end_matches('/'),
        model.id
    );
    let response = tokio::select! {
        biased;
        _ = options.signal.cancelled() => {
            return Err(fail(ErrorReason::Aborted, "Request aborted".into()));
        }
        result = send_with_retries(client, &url, &headers, &body_bytes, options) => {
            result.map_err(|error| fail(ErrorReason::Error, error.to_string()))?
        }
    };
    if !producer.push(state.start_event()).await {
        return Ok(());
    }
    let mut sse = SseEventStream::new(response, options.signal.clone())
        .with_idle_timeout(options.stream_idle_timeout());
    loop {
        let event = match sse.next_event().await {
            Ok(Some(event)) => event,
            Ok(None) => break,
            Err(error) => {
                let reason = if error.is_abort() || options.signal.is_cancelled() {
                    ErrorReason::Aborted
                } else {
                    ErrorReason::Error
                };
                return Err(fail(reason, error.to_string()));
            }
        };
        if event.event.as_deref() == Some("error") {
            return Err(fail(ErrorReason::Error, error_detail(&event.data)));
        }
        let data = event.data.trim();
        if data.is_empty() || data == "[DONE]" {
            continue;
        }
        let chunk: serde_json::Value = serde_json::from_str(data).map_err(|error| {
            fail(
                ErrorReason::Error,
                format!("invalid Google SSE JSON: {error}"),
            )
        })?;
        let events = state
            .chunk(&chunk)
            .map_err(|error| fail(ErrorReason::Error, error))?;
        for event in events {
            if !producer.push(event).await {
                return Ok(());
            }
        }
    }
    let (events, finished) = state.finish(options.signal.is_cancelled());
    for event in events {
        if !producer.push(event).await {
            return Ok(());
        }
    }
    finished.map_err(|error| {
        fail(
            if options.signal.is_cancelled() {
                ErrorReason::Aborted
            } else {
                ErrorReason::Error
            },
            error,
        )
    })
}

async fn send_with_retries(
    client: &reqwest::Client,
    url: &str,
    headers: &BTreeMap<String, String>,
    body: &[u8],
    options: &SimpleStreamOptions,
) -> Result<reqwest::Response, AiError> {
    let max_retries = options.max_retries.unwrap_or_default();
    let mut attempt = 0;
    loop {
        match send_once(client, url, headers, body, options.request_timeout()).await {
            Ok(response) => return Ok(response),
            Err(error) if attempt < max_retries && error.is_retryable() => {
                tokio::time::sleep(retry_delay(&error, attempt, options.max_retry_delay)?).await;
                attempt += 1;
            }
            Err(error) => {
                return Err(AiError::Http {
                    status: error.status,
                    message: error.message,
                });
            }
        }
    }
}

async fn send_once(
    client: &reqwest::Client,
    url: &str,
    headers: &BTreeMap<String, String>,
    body: &[u8],
    timeout: Duration,
) -> Result<reqwest::Response, ProviderRequestError> {
    let mut builder = client.post(url).timeout(timeout);
    for (name, value) in headers {
        builder = builder.header(name, value);
    }
    let response =
        builder
            .body(body.to_vec())
            .send()
            .await
            .map_err(|error| ProviderRequestError {
                status: None,
                message: error.without_url().to_string(),
                retry_after: None,
                retry_after_ms: None,
                x_should_retry: None,
            })?;
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let header = |name| {
        response
            .headers()
            .get(name)?
            .to_str()
            .ok()
            .map(str::to_owned)
    };
    let retry_after = header("retry-after").map(|value| {
        // The SDK delay calculation accepts seconds. Convert HTTP dates at receipt.
        httpdate::parse_http_date(value.trim()).map_or(value, |date| {
            date.duration_since(SystemTime::now())
                .unwrap_or_default()
                .as_secs_f64()
                .to_string()
        })
    });
    let retry_after_ms = header("retry-after-ms");
    let x_should_retry = header("x-should-retry");
    let body = response.text().await.unwrap_or_default();
    let detail = error_detail(&body);
    Err(ProviderRequestError {
        status: Some(status.as_u16()),
        message: if detail.is_empty() {
            status
                .canonical_reason()
                .unwrap_or("Google request failed")
                .to_owned()
        } else {
            detail
        },
        retry_after,
        retry_after_ms,
        x_should_retry,
    })
}

/// Prefer the JSON `error.message` Google returns, keeping the raw body otherwise,
/// capped without splitting a UTF-8 character.
fn error_detail(body: &str) -> String {
    let message = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|value| value["error"]["message"].as_str().map(str::to_owned))
        .filter(|message| !message.trim().is_empty());
    let message = message.unwrap_or_else(|| body.to_owned());
    truncate_utf8(message, 16 * 1024)
}

fn truncate_utf8(mut text: String, limit: usize) -> String {
    if text.len() <= limit {
        return text;
    }
    let mut end = limit;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    text
}

fn create(
    context: &ProviderContext,
    model: &Model,
    options: &SimpleStreamOptions,
) -> Result<Arc<dyn Provider>, String> {
    let base = if model.base_url.is_empty() {
        BASE_URL
    } else {
        model.base_url.as_str()
    };
    Ok(Arc::new(GoogleGenerativeAiProvider::with_client(
        options.api_key.clone(),
        context.client(base)?,
    )))
}

crate::registration::register_provider!(
    PROVIDER_ID,
    BASE_URL,
    API,
    json!({
        "id": PROVIDER_ID,
        "models": models(),
        "apiKeyEnv": "GEMINI_API_KEY",
        "requiresAuth": true
    }),
    create
);
