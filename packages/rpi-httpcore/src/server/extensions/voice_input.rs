//! Built-in host-side API for the `rpi-voice-input` Web extension.
//!
//! Only mounted when the extension's `manifest.json` is discovered under
//! `~/.rpi/agent/extensions/web-assets/rpi_voice_input/`. When the extension
//! is not installed these routes do not exist and rpi-web behaves exactly as
//! before.
//!
//! Config lives in `~/.rpi/agent/voice-input.json` (overridable via
//! `RPI_AGENT_DIR`). Polish accepts any OpenAI-compatible chat endpoint.
//! STT supports OpenAI-compatible `multipart /audio/transcriptions`,
//! DashScope's native multimodal ASR (`qwen-audio-3.1-asr-flash` and other
//! `qwen-audio-*asr*` / `qwen3-asr*` models, since DashScope does not expose
//! `/compatible-mode/v1/audio/transcriptions`), and DeepSeek's native
//! `POST /v1/tools/asr` (file-only multipart accepting 16-bit PCM WAV or Ogg
//! Opus; DeepSeek has no `/audio/transcriptions` route).

use super::AppState;
use crate::security::{self, RequestAuthorization};
use axum::{
    extract::{DefaultBodyLimit, Extension, State},
    response::IntoResponse,
    routing::{get, post},
    Json, Router,
};
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub const EXTENSION_NAME: &str = "rpi-voice-input";

// Self-hosted dictation has no recording duration cap. Base64 inflates payload
// size by 4/3 (~10 MB/min for 16 kHz mono Opus/WebM is far smaller, but raw WAV
// or high-bitrate codecs can reach several MB/min); lift axum's 2 MiB default
// JSON limit on the STT route so long recordings reach the handler and our
// explicit 256 MiB payload guard instead of failing with an opaque 413.
const MAX_AUDIO_BYTES: usize = 256 * 1024 * 1024;
const STT_JSON_BODY_LIMIT: usize = MAX_AUDIO_BYTES * 4 / 3 + 1024 * 1024;
const MAX_TEXT_BYTES: usize = 256 * 1024;
// No client or proxy request timeout is imposed for STT / polish: long
// recordings can take the self-hosted ASR backend several minutes.
// `reqwest::Client` without `.timeout(...)` has no total request deadline.
const DEFAULT_DASHSCOPE_BASE: &str = "https://dashscope.aliyuncs.com/api/v1";
const DASHSCOPE_MULTIMODAL_SUFFIX: &str = "/services/aigc/multimodal-generation/generation";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct EndpointConfig {
    #[serde(rename = "baseUrl")]
    pub base_url: String,
    pub model: String,
    #[serde(rename = "apiKey")]
    pub api_key: String,
    pub headers: HashMap<String, String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub stt: EndpointConfig,
    pub polish: EndpointConfig,
    pub language: String,
    #[serde(rename = "polishPrompt")]
    pub polish_prompt: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            stt: EndpointConfig::default(),
            polish: EndpointConfig::default(),
            language: String::new(),
            polish_prompt: DEFAULT_POLISH_PROMPT.to_owned(),
        }
    }
}

const DEFAULT_POLISH_PROMPT: &str = "You are a prompt editor. Clean up the user's dictation in the SAME language: remove filler words, false starts, repetitions and spoken artifacts; fix punctuation; organize the logic into a clear, natural prompt. Preserve the user's intent, technical terms, code identifiers, file paths and all concrete requirements. Do not answer the prompt, do not add new requirements, and do not wrap the result in markdown fences. Return only the polished prompt text.";

const PRESETS: &[(&str, &str, &str, &str)] = &[
    (
        "qwen",
        "Qwen / DashScope (通义千问)",
        "https://dashscope.aliyuncs.com/compatible-mode/v1",
        "qwen-audio-3.1-asr-flash",
    ),
    (
        "openai",
        "OpenAI",
        "https://api.openai.com/v1",
        "gpt-4o-mini",
    ),
    (
        "deepseek",
        "DeepSeek",
        "https://api.deepseek.com/v1",
        "deepseek-chat",
    ),
];

pub struct EffectiveEndpoint {
    pub base_url: String,
    pub model: String,
    pub api_key: String,
    pub headers: HashMap<String, String>,
}

impl EffectiveEndpoint {
    fn url(&self, suffix: &str) -> Result<String, String> {
        let base = self.base_url.trim().trim_end_matches('/');
        if !base.starts_with("http://") && !base.starts_with("https://") {
            return Err("baseUrl must start with http:// or https://".to_owned());
        }
        Ok(format!("{base}{suffix}"))
    }
}

impl Config {
    pub fn path() -> PathBuf {
        if let Ok(dir) = std::env::var("RPI_AGENT_DIR") {
            return PathBuf::from(dir).join("voice-input.json");
        }
        let home = if cfg!(windows) {
            std::env::var_os("USERPROFILE")
        } else {
            std::env::var_os("HOME")
        };
        home.map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".rpi")
            .join("agent")
            .join("voice-input.json")
    }

    pub fn load() -> Self {
        let Ok(text) = std::fs::read_to_string(Self::path()) else {
            return Self::default();
        };
        serde_json::from_str(&text).unwrap_or_default()
    }

    pub fn save(&self) -> Result<(), String> {
        save_atomic(
            &Self::path(),
            &serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?,
        )
    }

    fn public(&self) -> Value {
        json!({
            "stt": {
                "baseUrl": self.stt.base_url,
                "model": self.stt.model,
                "hasApiKey": !self.stt.api_key.trim().is_empty(),
                "headers": self.stt.headers,
            },
            "polish": {
                "baseUrl": self.polish.base_url,
                "model": self.polish.model,
                "hasApiKey": !self.polish.api_key.trim().is_empty(),
                "headers": self.polish.headers,
            },
            "language": self.language,
            "polishPrompt": self.polish_prompt,
            "presets": PRESETS.iter().map(|(id, label, base, model)| json!({
                "id": id, "label": label, "baseUrl": base, "model": model
            })).collect::<Vec<_>>(),
            "configPath": Self::path().to_string_lossy(),
        })
    }

    fn effective_stt(&self) -> EffectiveEndpoint {
        let mut endpoint = self.stt.effective(
            "RPI_VOICE_INPUT_STT_BASE_URL",
            "RPI_VOICE_INPUT_STT_MODEL",
            "RPI_VOICE_INPUT_STT_API_KEY",
            "https://api.openai.com/v1",
            "whisper-1",
        );
        let configured_model = !self.stt.model.trim().is_empty()
            || !std::env::var("RPI_VOICE_INPUT_STT_MODEL")
                .unwrap_or_default()
                .trim()
                .is_empty();
        if !configured_model {
            if uses_dashscope_native_asr(&endpoint.base_url, "qwen-audio-3.1-asr-flash") {
                endpoint.model = "qwen-audio-3.1-asr-flash".to_owned();
            } else if is_deepseek_host(&endpoint.base_url) {
                endpoint.model = "deepseek-asr".to_owned();
            }
        }
        endpoint
    }

    fn effective_polish(&self) -> EffectiveEndpoint {
        self.polish.effective(
            "RPI_VOICE_INPUT_POLISH_BASE_URL",
            "RPI_VOICE_INPUT_POLISH_MODEL",
            "RPI_VOICE_INPUT_POLISH_API_KEY",
            "https://dashscope.aliyuncs.com/compatible-mode/v1",
            "qwen-plus",
        )
    }

    fn effective_language(&self) -> Option<String> {
        let configured = self.language.trim();
        let value = if configured.is_empty() {
            std::env::var("RPI_VOICE_INPUT_LANGUAGE").unwrap_or_default()
        } else {
            configured.to_owned()
        };
        let value = value.trim().to_ascii_lowercase();
        (!value.is_empty()).then_some(value)
    }

    fn update(&mut self, value: &Value) -> Result<(), String> {
        let obj = value.as_object().ok_or("config must be a JSON object")?;
        if let Some(stt) = obj.get("stt") {
            merge_endpoint(&mut self.stt, stt, "stt")?;
        }
        if let Some(polish) = obj.get("polish") {
            merge_endpoint(&mut self.polish, polish, "polish")?;
        }
        if let Some(language) = obj.get("language") {
            let v = language.as_str().ok_or("language must be a string")?;
            self.language = v.trim().to_owned();
        }
        if let Some(prompt) = obj.get("polishPrompt") {
            let v = prompt.as_str().ok_or("polishPrompt must be a string")?;
            if v.len() > 4000 {
                return Err("polishPrompt is too long (max 4000 bytes)".to_owned());
            }
            let v = v.trim();
            self.polish_prompt = if v.is_empty() {
                DEFAULT_POLISH_PROMPT.to_owned()
            } else {
                v.to_owned()
            };
        }
        Ok(())
    }
}

impl EndpointConfig {
    fn effective(
        &self,
        env_base: &str,
        env_model: &str,
        env_key: &str,
        default_base: &str,
        default_model: &str,
    ) -> EffectiveEndpoint {
        let pick = |configured: &str, env: &str, default: &str| {
            let value = configured.trim();
            if !value.is_empty() {
                return value.to_owned();
            }
            let from_env = std::env::var(env).unwrap_or_default();
            let from_env = from_env.trim();
            if !from_env.is_empty() {
                return from_env.to_owned();
            }
            default.to_owned()
        };
        EffectiveEndpoint {
            base_url: pick(&self.base_url, env_base, default_base),
            model: pick(&self.model, env_model, default_model),
            api_key: pick(&self.api_key, env_key, ""),
            headers: self.headers.clone(),
        }
    }
}

fn merge_endpoint(target: &mut EndpointConfig, value: &Value, name: &str) -> Result<(), String> {
    let obj = value
        .as_object()
        .ok_or(format!("{name} must be an object"))?;
    if let Some(v) = obj.get("baseUrl") {
        let v = v
            .as_str()
            .ok_or(format!("{name}.baseUrl must be a string"))?
            .trim();
        if v.len() > 1024 {
            return Err(format!("{name}.baseUrl is too long"));
        }
        target.base_url = v.to_owned();
    }
    if let Some(v) = obj.get("model") {
        let v = v
            .as_str()
            .ok_or(format!("{name}.model must be a string"))?
            .trim();
        if v.len() > 256 {
            return Err(format!("{name}.model is too long"));
        }
        target.model = v.to_owned();
    }
    if let Some(v) = obj.get("apiKey") {
        let v = v
            .as_str()
            .ok_or(format!("{name}.apiKey must be a string"))?
            .trim();
        if v.len() > 2048 {
            return Err(format!("{name}.apiKey is too long"));
        }
        target.api_key = v.to_owned();
    }
    if let Some(v) = obj.get("headers") {
        let obj = v
            .as_object()
            .ok_or(format!("{name}.headers must be an object"))?;
        if obj.len() > 16 {
            return Err(format!("{name}.headers allows at most 16 entries"));
        }
        let mut headers = HashMap::new();
        for (key, value) in obj {
            let key_ok = !key.is_empty()
                && key.len() <= 128
                && key
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'));
            if !key_ok {
                return Err(format!("invalid header name in {name}.headers"));
            }
            let value = value
                .as_str()
                .ok_or(format!("{name}.headers.{key} must be a string"))?;
            if value.len() > 1024 || value.chars().any(|c| c.is_control()) {
                return Err(format!("invalid header value in {name}.headers.{key}"));
            }
            headers.insert(key.clone(), value.to_owned());
        }
        target.headers = headers;
    }
    Ok(())
}

fn save_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "voice-input.json".to_owned());
    let temp = path.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
    {
        use std::io::Write as _;
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temp).map_err(|e| e.to_string())?;
        file.write_all(bytes).map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
    }
    std::fs::rename(&temp, path).map_err(|e| {
        let _ = std::fs::remove_file(&temp);
        e.to_string()
    })
}

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/extensions/rpi-voice-input/api/health", get(health))
        .route(
            "/api/v1/extensions/rpi-voice-input/api/config",
            get(get_config).post(set_config),
        )
        .route(
            "/api/v1/extensions/rpi-voice-input/api/stt",
            post(stt).layer(DefaultBodyLimit::max(STT_JSON_BODY_LIMIT)),
        )
        .route(
            "/api/v1/extensions/rpi-voice-input/api/polish",
            post(polish).layer(DefaultBodyLimit::disable()),
        )
}

async fn health() -> Json<Value> {
    Json(json!({"ok": true, "status": 200, "version": env!("CARGO_PKG_VERSION")}))
}

async fn get_config() -> Json<Value> {
    let config = Config::load();
    Json(json!({"ok": true, "status": 200, "config": config.public()}))
}

async fn set_config(
    State(state): State<AppState>,
    Extension(authorization): Extension<RequestAuthorization>,
    Json(value): Json<Value>,
) -> axum::response::Response {
    let Some(_fence) = security::commit_fence(&state.security, &authorization).await else {
        return security::unauthorized_response();
    };
    let mut config = Config::load();
    if let Err(error) = config.update(&value) {
        return error_response(axum::http::StatusCode::BAD_REQUEST, &error);
    }
    if let Err(error) = config.save() {
        return error_response(
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            &format!("could not save config: {error}"),
        );
    }
    Json(json!({"ok": true, "status": 200, "config": config.public()})).into_response()
}

async fn stt(
    State(state): State<AppState>,
    Extension(authorization): Extension<RequestAuthorization>,
    Json(request): Json<Value>,
) -> axum::response::Response {
    let Some(_fence) = security::commit_fence(&state.security, &authorization).await else {
        return security::unauthorized_response();
    };
    let audio_b64 = match request.get("audio").and_then(Value::as_str) {
        Some(value) if !value.is_empty() => value,
        _ => return bad_request("missing audio (base64)"),
    };
    let audio = match base64::engine::general_purpose::STANDARD.decode(audio_b64) {
        Ok(bytes) if !bytes.is_empty() => bytes,
        Ok(_) => return bad_request("empty audio"),
        Err(error) => return bad_request(&format!("invalid base64 audio: {error}")),
    };
    if audio.len() > MAX_AUDIO_BYTES {
        return error_response(
            axum::http::StatusCode::PAYLOAD_TOO_LARGE,
            "audio exceeds the 256 MiB size limit",
        );
    }
    let mime = request
        .get("mimeType")
        .and_then(Value::as_str)
        .unwrap_or("audio/webm")
        .trim();
    if mime.is_empty()
        || mime.len() > 96
        || !mime.starts_with("audio/")
        || mime.chars().any(|c| c.is_control() || c == '"')
    {
        return bad_request("invalid audio mimeType");
    }
    let filename = match mime {
        "audio/webm" => "audio.webm",
        "audio/mp4" | "audio/m4a" | "audio/x-m4a" => "audio.m4a",
        "audio/ogg" => "audio.ogg",
        "audio/wav" | "audio/wave" | "audio/x-wav" => "audio.wav",
        "audio/mpeg" | "audio/mp3" => "audio.mp3",
        _ => "audio.webm",
    };
    let config = Config::load();
    let language = request
        .get("language")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| config.effective_language());
    let endpoint = config.effective_stt();
    // No `.timeout(...)` on the HTTP client or server route: long recordings
    // are never interrupted by a fixed recognition deadline.
    let client = match reqwest::Client::builder().build() {
        Ok(client) => client,
        Err(error) => {
            return error_response(
                axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                &format!("HTTP client error: {error}"),
            );
        }
    };

    if uses_dashscope_native_asr(&endpoint.base_url, &endpoint.model) {
        if endpoint.api_key.is_empty() {
            return bad_request(
                "DashScope ASR requires an API key (stt.apiKey or RPI_VOICE_INPUT_STT_API_KEY)",
            );
        }
        let url = match dashscope_native_url(&endpoint.base_url) {
            Ok(url) => url,
            Err(error) => return bad_request(&error),
        };
        let payload =
            build_dashscope_asr_payload(&endpoint.model, audio_b64, mime, language.as_deref());
        let mut builder = client
            .post(&url)
            .bearer_auth(&endpoint.api_key)
            .header("X-DashScope-SSE", "disable")
            .json(&payload);
        builder = apply_headers(builder, &endpoint.headers);
        let response = match builder.send().await {
            Ok(response) => response,
            Err(error) => {
                return error_response(
                    axum::http::StatusCode::BAD_GATEWAY,
                    &format!("DashScope ASR request failed: {error}"),
                );
            }
        };
        let status = response.status();
        let text = response.text().await.unwrap_or_default();
        if !status.is_success() {
            if text.contains("DECODE_ERROR") {
                return error_response(
                    axum::http::StatusCode::BAD_GATEWAY,
                    "DECODE_ERROR: audio could not be decoded (recording too short or unsupported codec)",
                );
            }
            return error_response(
                axum::http::StatusCode::BAD_GATEWAY,
                &format!("DashScope ASR error ({status}): {}", truncate(&text, 400)),
            );
        }
        return match extract_dashscope_transcript(&text) {
            Ok(transcript) => {
                Json(json!({"ok": true, "status": 200, "text": transcript})).into_response()
            }
            Err(error) => error_response(
                axum::http::StatusCode::BAD_GATEWAY,
                &format!("DashScope ASR returned an invalid response: {error}"),
            ),
        };
    }

    // DeepSeek's speech-to-text API lives at `/v1/tools/asr` and accepts a
    // file-only multipart upload; it does not implement OpenAI's
    // `/audio/transcriptions` endpoint (404).
    let deepseek_asr = uses_deepseek_asr(&endpoint.base_url, &endpoint.model);
    let url = if deepseek_asr {
        match deepseek_asr_url(&endpoint.base_url) {
            Ok(url) => url,
            Err(error) => return bad_request(&error),
        }
    } else {
        match endpoint.url("/audio/transcriptions") {
            Ok(url) => url,
            Err(error) => return bad_request(&error),
        }
    };
    let part = match reqwest::multipart::Part::bytes(audio)
        .file_name(filename.to_owned())
        .mime_str(mime)
    {
        Ok(part) => part,
        Err(error) => return bad_request(&format!("invalid audio part: {error}")),
    };
    let mut form = reqwest::multipart::Form::new();
    if !deepseek_asr {
        form = form.text("model", endpoint.model.clone());
    }
    form = form.part("file", part);
    if let Some(language) = language {
        if !deepseek_asr {
            form = form.text("language", language);
        }
    }
    let mut builder = client.post(&url).multipart(form);
    if !endpoint.api_key.is_empty() {
        builder = builder.bearer_auth(&endpoint.api_key);
    }
    builder = apply_headers(builder, &endpoint.headers);
    let response = match builder.send().await {
        Ok(response) => response,
        Err(error) => {
            return error_response(
                axum::http::StatusCode::BAD_GATEWAY,
                &format!("STT request failed: {error}"),
            );
        }
    };
    let status = response.status();
    let text = response.text().await.unwrap_or_default();
    if !status.is_success() {
        let hint = if deepseek_asr && status.as_u16() == 413 {
            " (DeepSeek ASR accepts files up to 8 MiB)"
        } else if deepseek_asr && (status.as_u16() == 408 || status.as_u16() == 504) {
            " (DeepSeek ASR accepts recordings up to 120 seconds and uploads within 10 minutes)"
        } else {
            ""
        };
        return error_response(
            axum::http::StatusCode::BAD_GATEWAY,
            &format!("STT API error ({status}){hint}: {}", truncate(&text, 400)),
        );
    }
    let parsed: Value = match serde_json::from_str(&text) {
        Ok(value) => value,
        Err(_) => {
            return Json(json!({"ok": true, "status": 200, "text": text.trim()})).into_response();
        }
    };
    let transcript = parsed
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    Json(json!({"ok": true, "status": 200, "text": transcript})).into_response()
}

async fn polish(
    State(state): State<AppState>,
    Extension(authorization): Extension<RequestAuthorization>,
    Json(request): Json<Value>,
) -> axum::response::Response {
    let Some(_fence) = security::commit_fence(&state.security, &authorization).await else {
        return security::unauthorized_response();
    };
    let text = match request.get("text").and_then(Value::as_str) {
        Some(value) if !value.trim().is_empty() => value.trim(),
        _ => return bad_request("missing text"),
    };
    if text.len() > MAX_TEXT_BYTES {
        return error_response(
            axum::http::StatusCode::PAYLOAD_TOO_LARGE,
            "text exceeds the 256 KiB limit",
        );
    }
    let config = Config::load();
    let endpoint = config.effective_polish();
    let url = match endpoint.url("/chat/completions") {
        Ok(url) => url,
        Err(error) => return bad_request(&error),
    };
    let client = match reqwest::Client::builder().build() {
        Ok(client) => client,
        Err(error) => {
            return error_response(
                axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                &format!("HTTP client error: {error}"),
            );
        }
    };
    let payload = json!({
        "model": endpoint.model,
        "messages": [
            {"role": "system", "content": config.polish_prompt},
            {"role": "user", "content": text}
        ],
        "temperature": 0.2,
        "stream": false
    });
    let mut builder = client.post(&url).json(&payload);
    if !endpoint.api_key.is_empty() {
        builder = builder.bearer_auth(&endpoint.api_key);
    }
    builder = apply_headers(builder, &endpoint.headers);
    let response = match builder.send().await {
        Ok(response) => response,
        Err(error) => {
            return error_response(
                axum::http::StatusCode::BAD_GATEWAY,
                &format!("polish request failed: {error}"),
            );
        }
    };
    let status = response.status();
    let response_text = response.text().await.unwrap_or_default();
    if !status.is_success() {
        return error_response(
            axum::http::StatusCode::BAD_GATEWAY,
            &format!(
                "polish API error ({status}): {}",
                truncate(&response_text, 400)
            ),
        );
    }
    let parsed: Value = match serde_json::from_str(&response_text) {
        Ok(value) => value,
        Err(error) => {
            return error_response(
                axum::http::StatusCode::BAD_GATEWAY,
                &format!("invalid polish JSON: {error}"),
            );
        }
    };
    let polished = parsed
        .pointer("/choices/0/message/content")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    match polished {
        Some(text) => Json(json!({"ok": true, "status": 200, "text": text})).into_response(),
        None => error_response(
            axum::http::StatusCode::BAD_GATEWAY,
            "polish API returned no content",
        ),
    }
}

/// True for Alibaba Model Studio / DashScope API hosts (standard and workspace MaaS).
fn is_dashscope_host(base_url: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(base_url.trim()) else {
        return false;
    };
    let Some(host) = url.host_str() else {
        return false;
    };
    let host = host.to_ascii_lowercase();
    host == "aliyuncs.com" || host.ends_with(".aliyuncs.com")
}

fn is_default_openai_base(base_url: &str) -> bool {
    let b = base_url.trim().trim_end_matches('/');
    b.is_empty() || b == "https://api.openai.com/v1"
}

fn is_deepseek_host(base_url: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(base_url.trim()) else {
        return false;
    };
    let Some(host) = url.host_str() else {
        return false;
    };
    let host = host.to_ascii_lowercase();
    host == "deepseek.com" || host.ends_with(".deepseek.com")
}

/// DeepSeek speech-to-text is exposed as `POST /v1/tools/asr` with a
/// file-only multipart body (WAV or Ogg Opus); there is no OpenAI-compatible
/// `/audio/transcriptions` route. Also match the `deepseek-asr` model name so
/// local mock endpoints in tests exercise the same code path.
fn uses_deepseek_asr(base_url: &str, model: &str) -> bool {
    let model = model.trim().to_ascii_lowercase();
    is_deepseek_host(base_url) || model.starts_with("deepseek-asr")
}

fn deepseek_asr_url(base_url: &str) -> Result<String, String> {
    let trimmed = base_url.trim().trim_end_matches('/');
    if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
        return Err("baseUrl must start with http:// or https://".to_owned());
    }
    if trimmed.ends_with("/tools/asr") {
        Ok(trimmed.to_owned())
    } else if let Some(root) = trimmed.strip_suffix("/v1") {
        Ok(format!("{root}/v1/tools/asr"))
    } else {
        Ok(format!("{trimmed}/v1/tools/asr"))
    }
}

/// DashScope ASR models do not implement OpenAI `/audio/transcriptions`;
/// `qwen-audio-*asr*` and `qwen3-asr*` use native multimodal-generation.
/// `paraformer-*` keeps multipart unless a native URL is explicitly given.
fn uses_dashscope_native_asr(base_url: &str, model: &str) -> bool {
    let model = model.trim().to_ascii_lowercase();
    let native_model = (model.starts_with("qwen-audio-") && model.contains("asr"))
        || model.starts_with("qwen3-asr");
    native_model && (is_dashscope_host(base_url) || is_default_openai_base(base_url))
}

/// Normalize DashScope `baseUrl` (`.../compatible-mode/v1`, `.../api/v1`, host
/// root, or default OpenAI base) to the native multimodal-generation URL.
fn dashscope_native_url(base_url: &str) -> Result<String, String> {
    let trimmed = base_url.trim().trim_end_matches('/');
    if is_dashscope_host(trimmed) {
        if !(trimmed.starts_with("https://") || trimmed.starts_with("http://")) {
            return Err("baseUrl must start with http:// or https://".to_owned());
        }
        if let Some(root) = trimmed.strip_suffix("/api/v1") {
            Ok(format!("{root}/api/v1{DASHSCOPE_MULTIMODAL_SUFFIX}"))
        } else if let Some(origin) = trimmed
            .strip_suffix("/compatible-mode/v1")
            .or_else(|| trimmed.strip_suffix("/compatible-mode"))
        {
            Ok(format!("{origin}/api/v1{DASHSCOPE_MULTIMODAL_SUFFIX}"))
        } else {
            Ok(format!("{trimmed}/api/v1{DASHSCOPE_MULTIMODAL_SUFFIX}"))
        }
    } else {
        Ok(format!(
            "{DEFAULT_DASHSCOPE_BASE}{DASHSCOPE_MULTIMODAL_SUFFIX}"
        ))
    }
}

fn audio_format_for_mime(mime: &str) -> &'static str {
    let base = mime
        .split(';')
        .next()
        .unwrap_or(mime)
        .trim()
        .to_ascii_lowercase();
    match base.as_str() {
        "audio/wav" | "audio/wave" | "audio/x-wav" => "wav",
        "audio/mp4" | "audio/m4a" | "audio/x-m4a" => "mp4",
        "audio/ogg" | "audio/opus" => "ogg",
        "audio/mpeg" | "audio/mp3" => "mp3",
        "audio/aac" => "aac",
        "audio/flac" | "audio/x-flac" => "flac",
        _ => "webm",
    }
}

fn build_dashscope_asr_payload(
    model: &str,
    audio_b64: &str,
    mime: &str,
    language: Option<&str>,
) -> Value {
    let clean_mime = mime
        .split(';')
        .next()
        .unwrap_or(mime)
        .trim()
        .to_ascii_lowercase();
    let data_uri = format!("data:{clean_mime};base64,{audio_b64}");
    let is_qwen3 = model.trim().to_ascii_lowercase().starts_with("qwen3-asr");
    let language = language
        .map(str::trim)
        .filter(|l| !l.is_empty() && *l != "auto");

    if is_qwen3 {
        let mut parameters = json!({});
        if let Some(lang) = language {
            parameters["asr_options"] = json!({ "language": lang });
        }
        json!({
            "model": model.trim(),
            "input": {
                "messages": [
                    {"role": "user", "content": [{"audio": data_uri}]}
                ]
            },
            "parameters": parameters
        })
    } else {
        let mut parameters = json!({ "format": audio_format_for_mime(mime) });
        if let Some(lang) = language {
            parameters["language_hints"] = json!([lang]);
        }
        json!({
            "model": model.trim(),
            "input": {
                "messages": [
                    {
                        "role": "user",
                        "content": [
                            {"type": "input_audio", "input_audio": {"data": data_uri}}
                        ]
                    }
                ]
            },
            "parameters": parameters
        })
    }
}

fn extract_dashscope_transcript(body: &str) -> Result<String, String> {
    let parsed: Value = serde_json::from_str(body).map_err(|e| e.to_string())?;
    let output = parsed.get("output").unwrap_or(&parsed);
    if let Some(text) = output.get("text") {
        if let Some(s) = text.as_str() {
            return Ok(s.trim().to_owned());
        }
        if let Some(arr) = text.as_array() {
            let joined: String = arr.iter().filter_map(Value::as_str).collect();
            return Ok(joined.trim().to_owned());
        }
    }
    if let Some(content) = output.pointer("/choices/0/message/content") {
        if let Some(s) = content.as_str() {
            return Ok(s.trim().to_owned());
        }
        if let Some(arr) = content.as_array() {
            let joined: String = arr
                .iter()
                .filter_map(|item| item.get("text").and_then(Value::as_str))
                .collect();
            return Ok(joined.trim().to_owned());
        }
    }
    Err("missing output.text and choices[0].message.content".to_owned())
}

fn apply_headers(
    mut builder: reqwest::RequestBuilder,
    headers: &HashMap<String, String>,
) -> reqwest::RequestBuilder {
    for (key, value) in headers {
        if let Ok(name) = reqwest::header::HeaderName::from_bytes(key.as_bytes()) {
            if let Ok(header) = reqwest::header::HeaderValue::from_str(value) {
                builder = builder.header(name, header);
            }
        }
    }
    builder
}

fn bad_request(message: &str) -> axum::response::Response {
    error_response(axum::http::StatusCode::BAD_REQUEST, message)
}

fn error_response(status: axum::http::StatusCode, message: &str) -> axum::response::Response {
    (
        status,
        Json(json!({"ok": false, "status": status.as_u16(), "error": message})),
    )
        .into_response()
}

fn truncate(text: &str, max: usize) -> String {
    let cleaned: String = text.chars().filter(|c| !c.is_control()).collect();
    if cleaned.chars().count() <= max {
        cleaned
    } else {
        format!("{}…", cleaned.chars().take(max).collect::<String>())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_config_never_leaks_api_keys() {
        let mut config = Config::default();
        config.stt.api_key = "secret-stt".into();
        config.polish.api_key = "secret-polish".into();
        let public = config.public();
        assert!(!public.to_string().contains("secret-stt"));
        assert!(!public.to_string().contains("secret-polish"));
        assert_eq!(public["polish"]["hasApiKey"], true);
    }

    #[test]
    fn config_update_merges_and_clears_keys() {
        let mut config = Config::default();
        config
            .update(&json!({
                "stt": {"baseUrl": "http://127.0.0.1:9000/v1", "model": "whisper-1", "apiKey": "k1"},
                "polish": {"baseUrl": "https://api.deepseek.com/v1", "model": "deepseek-chat", "apiKey": "k2"}
            }))
            .unwrap();
        assert_eq!(config.effective_stt().base_url, "http://127.0.0.1:9000/v1");
        assert_eq!(config.effective_polish().api_key, "k2");
        config.update(&json!({"stt": {"apiKey": ""}})).unwrap();
        assert_eq!(config.effective_stt().api_key, "");
        assert_eq!(config.effective_polish().api_key, "k2");
    }

    #[test]
    fn endpoint_url_rejects_non_http_schemes() {
        let mut endpoint = EffectiveEndpoint {
            base_url: "ftp://example.com/v1".into(),
            model: "m".into(),
            api_key: String::new(),
            headers: HashMap::new(),
        };
        assert!(endpoint.url("/audio/transcriptions").is_err());
        endpoint.base_url = "https://api.openai.com/v1/".into();
        assert_eq!(
            endpoint.url("/audio/transcriptions").unwrap(),
            "https://api.openai.com/v1/audio/transcriptions"
        );
    }

    #[test]
    fn qwen_preset_selects_latest_qwen_audio_asr() {
        let qwen = PRESETS.iter().find(|(id, _, _, _)| *id == "qwen").unwrap();
        assert_eq!(qwen.3, "qwen-audio-3.1-asr-flash");
        assert_eq!(qwen.2, "https://dashscope.aliyuncs.com/compatible-mode/v1");
    }

    #[test]
    fn dashscope_native_detection_and_url_normalization() {
        assert!(uses_dashscope_native_asr(
            "https://dashscope.aliyuncs.com/compatible-mode/v1",
            "qwen-audio-3.1-asr-flash"
        ));
        assert!(uses_dashscope_native_asr(
            "https://dashscope.aliyuncs.com/api/v1",
            "qwen3-asr-flash"
        ));
        assert!(uses_dashscope_native_asr(
            "https://api.openai.com/v1",
            "qwen-audio-3.1-asr-flash"
        ));
        assert!(!uses_dashscope_native_asr(
            "https://dashscope.aliyuncs.com/compatible-mode/v1",
            "paraformer-v2"
        ));
        assert!(!uses_dashscope_native_asr(
            "https://api.openai.com/v1",
            "whisper-1"
        ));
        assert!(!uses_dashscope_native_asr(
            "http://127.0.0.1:9000/v1",
            "qwen-audio-3.1-asr-flash"
        ));

        assert_eq!(
            dashscope_native_url("https://dashscope.aliyuncs.com/compatible-mode/v1").unwrap(),
            "https://dashscope.aliyuncs.com/api/v1/services/aigc/multimodal-generation/generation"
        );
        assert_eq!(
            dashscope_native_url("https://dashscope.aliyuncs.com/api/v1/").unwrap(),
            "https://dashscope.aliyuncs.com/api/v1/services/aigc/multimodal-generation/generation"
        );
        assert_eq!(
            dashscope_native_url("https://dashscope.aliyuncs.com").unwrap(),
            "https://dashscope.aliyuncs.com/api/v1/services/aigc/multimodal-generation/generation"
        );
        assert_eq!(
            dashscope_native_url("https://ws-abc.cn-beijing.maas.aliyuncs.com/api/v1").unwrap(),
            "https://ws-abc.cn-beijing.maas.aliyuncs.com/api/v1/services/aigc/multimodal-generation/generation"
        );
        assert_eq!(
            dashscope_native_url("https://ws-abc.cn-beijing.maas.aliyuncs.com/compatible-mode/v1")
                .unwrap(),
            "https://ws-abc.cn-beijing.maas.aliyuncs.com/api/v1/services/aigc/multimodal-generation/generation"
        );
        assert_eq!(
            dashscope_native_url("https://api.openai.com/v1").unwrap(),
            "https://dashscope.aliyuncs.com/api/v1/services/aigc/multimodal-generation/generation"
        );
    }

    #[test]
    fn effective_stt_defaults_to_qwen_audio_when_dashscope_base() {
        let mut config = Config::default();
        config.stt.base_url = "https://dashscope.aliyuncs.com/compatible-mode/v1".into();
        assert_eq!(config.effective_stt().model, "qwen-audio-3.1-asr-flash");
        config.stt.model = "qwen-audio-3.1-asr-flash-message".into();
        assert_eq!(
            config.effective_stt().model,
            "qwen-audio-3.1-asr-flash-message"
        );
    }

    #[test]
    fn deepseek_asr_detection_and_url_normalization() {
        assert!(is_deepseek_host("https://api.deepseek.com/v1"));
        assert!(uses_deepseek_asr(
            "https://api.deepseek.com/v1",
            "deepseek-asr"
        ));
        assert!(uses_deepseek_asr("https://api.deepseek.com", "any"));
        assert!(uses_deepseek_asr(
            "http://127.0.0.1:9000/v1",
            "deepseek-asr"
        ));
        assert!(!uses_deepseek_asr("https://api.openai.com/v1", "whisper-1"));
        assert_eq!(
            deepseek_asr_url("https://api.deepseek.com/v1").unwrap(),
            "https://api.deepseek.com/v1/tools/asr"
        );
        assert_eq!(
            deepseek_asr_url("https://api.deepseek.com").unwrap(),
            "https://api.deepseek.com/v1/tools/asr"
        );
        assert_eq!(
            deepseek_asr_url("https://api.deepseek.com/v1/tools/asr").unwrap(),
            "https://api.deepseek.com/v1/tools/asr"
        );
        assert!(deepseek_asr_url("ftp://example.com").is_err());
    }

    #[test]
    fn effective_stt_defaults_to_deepseek_asr_when_deepseek_base() {
        let mut config = Config::default();
        config.stt.base_url = "https://api.deepseek.com/v1".into();
        assert_eq!(config.effective_stt().model, "deepseek-asr");
        config.stt.model = "custom-asr".into();
        assert_eq!(config.effective_stt().model, "custom-asr");
    }

    #[test]
    fn dashscope_payload_shapes_match_qwen_audio_and_qwen3() {
        let p31 = build_dashscope_asr_payload(
            "qwen-audio-3.1-asr-flash",
            "QUJD",
            "audio/webm;codecs=opus",
            Some("zh"),
        );
        assert_eq!(p31["model"], "qwen-audio-3.1-asr-flash");
        assert_eq!(p31["parameters"]["format"], "webm");
        assert_eq!(p31["parameters"]["language_hints"][0], "zh");
        assert_eq!(
            p31["input"]["messages"][0]["content"][0]["input_audio"]["data"],
            "data:audio/webm;base64,QUJD"
        );
        assert_eq!(
            p31["input"]["messages"][0]["content"][0]["type"],
            "input_audio"
        );

        let p3 = build_dashscope_asr_payload("qwen3-asr-flash", "QUJD", "audio/mp4", Some("zh"));
        assert_eq!(
            p3["input"]["messages"][0]["content"][0]["audio"],
            "data:audio/mp4;base64,QUJD"
        );
        assert_eq!(p3["parameters"]["asr_options"]["language"], "zh");
    }

    #[test]
    fn dashscope_transcript_parses_both_response_shapes() {
        let t31 = r#"{"output":{"text":"  你好世界。 ","request_id":"x"}}"#;
        assert_eq!(extract_dashscope_transcript(t31).unwrap(), "你好世界。");

        let t3 = r#"{"output":{"choices":[{"message":{"content":[{"text":"第一段"},{"text":"第二段"}]}}]}}"#;
        assert_eq!(extract_dashscope_transcript(t3).unwrap(), "第一段第二段");

        let t3s = r#"{"output":{"choices":[{"message":{"content":"直接字符串"}}]}}"#;
        assert_eq!(extract_dashscope_transcript(t3s).unwrap(), "直接字符串");

        assert!(extract_dashscope_transcript(r#"{"output":{}}"#).is_err());
        assert!(extract_dashscope_transcript("not json").is_err());
    }

    // Serialize tests that mutate RPI_AGENT_DIR inside this binary.
    static ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    #[tokio::test]
    async fn stt_and_polish_routes_lift_body_and_text_size_caps() {
        use axum::{
            body::Body,
            http::{Request, StatusCode},
        };
        use rpi_extcore::service::{BackendConfig, Service};
        use std::sync::Arc;
        use tower::ServiceExt;

        let _guard = ENV_LOCK.lock().await;

        // Local mock upstream that accepts STT + polish POSTs and returns fixed
        // JSON, so no external network is ever touched by unit tests.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let upstream_base = format!("http://{}", listener.local_addr().unwrap());
        let mock_server = tokio::spawn(async move {
            for _ in 0..2 {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    use tokio::io::{AsyncReadExt, AsyncWriteExt};
                    let mut buf = vec![0u8; 8 * 1024 * 1024];
                    let mut read = 0usize;
                    loop {
                        let n = match stream.read(&mut buf[read..]).await {
                            Ok(0) | Err(_) => break,
                            Ok(n) => n,
                        };
                        read += n;
                        if let Some(header_end) = find_subslice(&buf[..read], b"\r\n\r\n") {
                            let headers = String::from_utf8_lossy(&buf[..header_end]).into_owned();
                            let content_length = headers
                                .lines()
                                .find_map(|line| {
                                    let (k, v) = line.split_once(':')?;
                                    k.eq_ignore_ascii_case("content-length")
                                        .then(|| v.trim().parse::<usize>().ok())?
                                })
                                .unwrap_or(0);
                            if read >= header_end + 4 + content_length {
                                break;
                            }
                        }
                        if read == buf.len() {
                            break;
                        }
                    }
                    let is_polish = find_subslice(&buf[..read], b"/chat/completions").is_some();
                    let body = if is_polish {
                        br#"{"choices":[{"message":{"content":"polished ok"}}]}"#.as_slice()
                    } else {
                        br#"{"text":"transcribed ok"}"#.as_slice()
                    };
                    let head = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(head.as_bytes()).await;
                    let _ = stream.write_all(body).await;
                    let _ = stream.shutdown().await;
                });
            }
        });

        let root = std::env::temp_dir().join(format!("rpi-vi-body-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let config_json = json!({
            "stt": {"baseUrl": format!("{upstream_base}/v1"), "model": "mock-whisper", "apiKey": "k"},
            "polish": {"baseUrl": format!("{upstream_base}/v1"), "model": "mock-chat", "apiKey": "k"}
        });
        std::fs::write(
            root.join("voice-input.json"),
            serde_json::to_vec(&config_json).unwrap(),
        )
        .unwrap();
        std::env::set_var("RPI_AGENT_DIR", &root);

        let backend = Service::new(BackendConfig {
            project: root.clone(),
            registry: root.join("registry.json"),
            session_dir: Some(root.join("sessions")),
            ..BackendConfig::default()
        })
        .unwrap();
        let (_tx, rx) = tokio::sync::watch::channel(false);
        let app_config = crate::config::AppConfig {
            project: root.clone(),
            ..crate::config::AppConfig::default()
        };
        let mut state = super::super::super::app_state(backend, &app_config, rx);
        state.security = Arc::new(security::Security::new(["localhost:3030".to_owned()], None));
        let security = state.security.clone();
        let router = routes()
            .layer(axum::middleware::from_fn_with_state(
                security,
                security::guard,
            ))
            .with_state(state);

        // 2.5 MiB of raw audio -> ~3.4 MiB base64 JSON. Must clear both axum's
        // 2 MiB DefaultBodyLimit and the old 16 MiB cap and round-trip upstream.
        let raw = vec![7u8; 2_500_000];
        let b64 = base64::engine::general_purpose::STANDARD.encode(&raw);
        let stt_body = serde_json::to_vec(&json!({"audio": b64, "mimeType": "audio/wav"})).unwrap();
        assert!(stt_body.len() > 2 * 1024 * 1024);
        let stt_response = router
            .clone()
            .oneshot(
                Request::post("/api/v1/extensions/rpi-voice-input/api/stt")
                    .header("host", "localhost:3030")
                    .header("content-type", "application/json")
                    .header("x-rpi-web", "1")
                    .body(Body::from(stt_body))
                    .unwrap(),
            )
            .await
            .unwrap();
        let stt_status = stt_response.status();
        let stt_bytes = axum::body::to_bytes(stt_response.into_body(), 64 * 1024)
            .await
            .unwrap();
        assert_eq!(
            stt_status,
            StatusCode::OK,
            "STT >2 MiB must reach upstream, got {stt_status}: {}",
            String::from_utf8_lossy(&stt_bytes)
        );
        let stt_json: Value = serde_json::from_slice(&stt_bytes).unwrap();
        assert_eq!(stt_json["text"], "transcribed ok");

        // 100 KiB polish text (above the old 64 KiB cap) must round-trip.
        let text_100k = "a".repeat(100 * 1024);
        let polish_body = serde_json::to_vec(&json!({"text": text_100k})).unwrap();
        let polish_response = router
            .clone()
            .oneshot(
                Request::post("/api/v1/extensions/rpi-voice-input/api/polish")
                    .header("host", "localhost:3030")
                    .header("content-type", "application/json")
                    .header("x-rpi-web", "1")
                    .body(Body::from(polish_body))
                    .unwrap(),
            )
            .await
            .unwrap();
        let polish_status = polish_response.status();
        let polish_bytes = axum::body::to_bytes(polish_response.into_body(), 64 * 1024)
            .await
            .unwrap();
        assert_eq!(
            polish_status,
            StatusCode::OK,
            "polish 100 KiB must succeed, got {polish_status}: {}",
            String::from_utf8_lossy(&polish_bytes)
        );
        let polish_json: Value = serde_json::from_slice(&polish_bytes).unwrap();
        assert_eq!(polish_json["text"], "polished ok");

        // Beyond our explicit 256 KiB polish text guard, return our JSON 413
        // (proves DefaultBodyLimit is raised above 2 MiB on the route too).
        let huge_text = "a".repeat(3 * 1024 * 1024);
        let huge_body = serde_json::to_vec(&json!({"text": huge_text})).unwrap();
        let huge_response = router
            .clone()
            .oneshot(
                Request::post("/api/v1/extensions/rpi-voice-input/api/polish")
                    .header("host", "localhost:3030")
                    .header("content-type", "application/json")
                    .header("x-rpi-web", "1")
                    .body(Body::from(huge_body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(huge_response.status(), StatusCode::PAYLOAD_TOO_LARGE);
        let bytes = axum::body::to_bytes(huge_response.into_body(), 64 * 1024)
            .await
            .unwrap();
        assert!(
            String::from_utf8_lossy(&bytes).contains("256 KiB"),
            "expected our JSON size guard, got: {}",
            String::from_utf8_lossy(&bytes)
        );

        std::env::remove_var("RPI_AGENT_DIR");
        mock_server.abort();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn deepseek_asr_uses_tools_asr_multipart_with_file_only() {
        use axum::{
            body::Body,
            http::{Request, StatusCode},
        };
        use rpi_extcore::service::{BackendConfig, Service};
        use std::sync::Arc;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tower::ServiceExt;

        let _guard = ENV_LOCK.lock().await;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let upstream_base = format!("http://{}", listener.local_addr().unwrap());
        let (captured_tx, captured_rx) = tokio::sync::oneshot::channel::<String>();
        let mock_server = tokio::spawn(async move {
            let Ok((mut stream, _)) = listener.accept().await else {
                return;
            };
            let mut buf = vec![0u8; 1024 * 1024];
            let mut read = 0usize;
            loop {
                let n = match stream.read(&mut buf[read..]).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                read += n;
                if let Some(header_end) = find_subslice(&buf[..read], b"\r\n\r\n") {
                    let headers = String::from_utf8_lossy(&buf[..header_end]).into_owned();
                    let content_length = headers
                        .lines()
                        .find_map(|line| {
                            let (k, v) = line.split_once(':')?;
                            k.eq_ignore_ascii_case("content-length")
                                .then(|| v.trim().parse::<usize>().ok())?
                        })
                        .unwrap_or(0);
                    if read >= header_end + 4 + content_length {
                        break;
                    }
                }
                if read == buf.len() {
                    break;
                }
            }
            let _ = captured_tx.send(String::from_utf8_lossy(&buf[..read]).into_owned());
            let body = br#"{"request_id":"x","text":"deepseek transcript","duration_ms":10}"#;
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(head.as_bytes()).await;
            let _ = stream.write_all(body).await;
            let _ = stream.shutdown().await;
        });

        let root = std::env::temp_dir().join(format!("rpi-vi-ds-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let config_json = json!({
            "stt": {"baseUrl": format!("{upstream_base}/v1"), "model": "deepseek-asr", "apiKey": "k"}
        });
        std::fs::write(
            root.join("voice-input.json"),
            serde_json::to_vec(&config_json).unwrap(),
        )
        .unwrap();
        std::env::set_var("RPI_AGENT_DIR", &root);

        let backend = Service::new(BackendConfig {
            project: root.clone(),
            registry: root.join("registry.json"),
            session_dir: Some(root.join("sessions")),
            ..BackendConfig::default()
        })
        .unwrap();
        let (_tx, rx) = tokio::sync::watch::channel(false);
        let app_config = crate::config::AppConfig {
            project: root.clone(),
            ..crate::config::AppConfig::default()
        };
        let mut state = super::super::super::app_state(backend, &app_config, rx);
        state.security = Arc::new(security::Security::new(["localhost:3030".to_owned()], None));
        let security = state.security.clone();
        let router = routes()
            .layer(axum::middleware::from_fn_with_state(
                security,
                security::guard,
            ))
            .with_state(state);

        let wav = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
        let b64 = base64::engine::general_purpose::STANDARD.encode(&wav);
        let request_body =
            serde_json::to_vec(&json!({"audio": b64, "mimeType": "audio/wav"})).unwrap();
        let response = router
            .oneshot(
                Request::post("/api/v1/extensions/rpi-voice-input/api/stt")
                    .header("host", "localhost:3030")
                    .header("content-type", "application/json")
                    .header("x-rpi-web", "1")
                    .body(Body::from(request_body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .unwrap();
        let json_body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(json_body["text"], "deepseek transcript");

        let request_text = tokio::time::timeout(std::time::Duration::from_secs(5), captured_rx)
            .await
            .unwrap()
            .unwrap();
        assert!(
            request_text.starts_with("POST /v1/tools/asr HTTP/1.1"),
            "unexpected request line: {}",
            request_text.lines().next().unwrap_or("")
        );
        assert!(
            request_text.contains("name=\"file\""),
            "multipart must carry file part"
        );
        assert!(
            !request_text.contains("name=\"model\""),
            "DeepSeek tools/asr expects a file-only multipart body"
        );
        assert!(request_text.contains("filename=\"audio.wav\""));

        std::env::remove_var("RPI_AGENT_DIR");
        mock_server.abort();
        let _ = std::fs::remove_dir_all(&root);
    }

    fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
        haystack.windows(needle.len()).position(|w| w == needle)
    }
}
