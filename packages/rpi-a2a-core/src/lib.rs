//! Experimental inbound A2A JSON-RPC adapter.

mod protocol;

use std::{hint::black_box, sync::Arc};

use async_trait::async_trait;
use axum::{
    body::Bytes,
    extract::{DefaultBodyLimit, FromRequest, Request, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::sync::Semaphore;
use url::{Host, Url};

const VERSION: &str = "1.0";
const MAX_REQUEST_BYTES: usize = 256 * 1024;
const MAX_TOKEN_BYTES: usize = 4096;

#[async_trait]
pub trait TaskBackend: Send + Sync + 'static {
    async fn submit(&self, request: SendText) -> Result<Task, BackendError>;

    async fn get(&self, task_id: &str) -> Result<Task, BackendError>;

    async fn cancel(&self, _task_id: &str) -> Result<Task, BackendError> {
        Err(BackendError::Unsupported)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendText {
    pub message_id: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    pub id: String,
    pub state: TaskState,
    pub text: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskState {
    Submitted,
    Working,
    Completed,
    Failed,
    Canceled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendError {
    InvalidInput,
    NotFound,
    Conflict,
    Busy,
    Unsupported,
    NotCancelable,
    Internal,
}

pub struct AgentConfig {
    pub name: String,
    pub description: String,
    pub endpoint: Url,
    pub bearer_token: String,
}

struct Agent {
    card: Value,
    token_digest: [u8; 32],
    waiting: Semaphore,
    backend: Arc<dyn TaskBackend>,
}

/// An embeddable router with public discovery and a bearer-protected JSON-RPC endpoint.
/// The published endpoint is the complete externally reachable URL for `POST /a2a`.
pub fn router(config: AgentConfig, backend: Arc<dyn TaskBackend>) -> Result<Router, String> {
    let endpoint = &config.endpoint;
    let loopback = match endpoint.host() {
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        Some(Host::Domain(domain)) => domain.eq_ignore_ascii_case("localhost"),
        None => false,
    };
    if endpoint.host().is_none()
        || !(endpoint.scheme() == "https" || endpoint.scheme() == "http" && loopback)
        || endpoint.authority().contains('@')
        || endpoint.query().is_some()
        || endpoint.fragment().is_some()
    {
        return Err(
            "agent endpoint must be HTTPS or loopback HTTP, without credentials, query or fragment"
                .into(),
        );
    }
    if config.name.trim().is_empty() || config.description.trim().is_empty() {
        return Err("agent name and description are required".into());
    }
    if !valid_token(&config.bearer_token) {
        return Err("invalid agent bearer token".into());
    }
    let agent = Arc::new(Agent {
        card: json!({
            "name": config.name,
            "description": config.description,
            "version": env!("CARGO_PKG_VERSION"),
            "supportedInterfaces": [{
                "url": endpoint.as_str(), "protocolBinding": "JSONRPC", "protocolVersion": VERSION
            }],
            "capabilities": {"streaming": false, "pushNotifications": false, "extendedAgentCard": false},
            "securitySchemes": {"bearer": {"httpAuthSecurityScheme": {"scheme": "Bearer"}}},
            "securityRequirements": [{"schemes": {"bearer": {"list": []}}}],
            "defaultInputModes": ["text/plain"],
            "defaultOutputModes": ["text/plain"],
            "skills": [{
                "id": "text", "name": "Text", "description": "Process a text message", "tags": ["text"]
            }]
        }),
        token_digest: Sha256::digest(config.bearer_token.as_bytes()).into(),
        waiting: Semaphore::new(16),
        backend,
    });
    Ok(Router::new()
        .route("/.well-known/agent-card.json", get(agent_card))
        .route("/a2a", post(handle_rpc))
        .with_state(agent))
}

fn valid_token(token: &str) -> bool {
    let unpadded = token.trim_end_matches('=');
    token.len() <= MAX_TOKEN_BYTES
        && !unpadded.is_empty()
        && unpadded.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'+' | b'/')
        })
}

fn authorized(headers: &HeaderMap, expected_digest: &[u8; 32]) -> bool {
    let mut values = headers.get_all(header::AUTHORIZATION).iter();
    let Some((scheme, token)) = values
        .next()
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split_once(' '))
    else {
        return false;
    };
    let token = token.trim_start_matches(' ');
    if values.next().is_some() || !scheme.eq_ignore_ascii_case("Bearer") || !valid_token(token) {
        return false;
    }
    let digest = Sha256::digest(token.as_bytes());
    let mut difference = 0;
    for (&expected, &received) in expected_digest.iter().zip(digest.iter()) {
        difference |= black_box(expected ^ received);
    }
    difference == 0
}

async fn agent_card(State(agent): State<Arc<Agent>>) -> Json<Value> {
    Json(agent.card.clone())
}

async fn handle_rpc(State(agent): State<Arc<Agent>>, mut request: Request) -> Response {
    let headers = request.headers();
    if !authorized(headers, &agent.token_digest) {
        return (
            StatusCode::UNAUTHORIZED,
            [(header::WWW_AUTHENTICATE, "Bearer")],
        )
            .into_response();
    }
    let mut versions = headers.get_all("a2a-version").iter();
    let supported_version =
        versions.next().is_some_and(|value| value == VERSION) && versions.next().is_none();
    let mut media_types = headers.get_all(header::CONTENT_TYPE).iter();
    let json_content = media_types
        .next()
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|value| value.trim().eq_ignore_ascii_case("application/json"));
    if !json_content || media_types.next().is_some() {
        return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
    }
    DefaultBodyLimit::max(MAX_REQUEST_BYTES).apply(&mut request);
    let body = match Bytes::from_request(request, &()).await {
        Ok(body) => body,
        Err(error) => return error.into_response(),
    };
    match protocol::respond(&body, supported_version, &agent).await {
        Some(response) => Json(response).into_response(),
        None => StatusCode::NO_CONTENT.into_response(),
    }
}

#[cfg(test)]
mod tests;
