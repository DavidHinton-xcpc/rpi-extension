use std::sync::atomic::{AtomicUsize, Ordering};

use axum::body::{to_bytes, Body};
use axum::http::Request;
use tower::ServiceExt;

use super::*;

#[derive(Default)]
struct Fixture(AtomicUsize);

#[async_trait]
impl TaskBackend for Fixture {
    async fn submit(&self, request: SendText) -> Result<Task, BackendError> {
        assert_eq!(request.text, "first\nsecond");
        self.0.fetch_add(1, Ordering::Relaxed);
        Ok(Task {
            id: "task-1".into(),
            state: TaskState::Submitted,
            text: None,
        })
    }

    async fn get(&self, id: &str) -> Result<Task, BackendError> {
        if id != "task-1" {
            return Err(BackendError::NotFound);
        }
        Ok(Task {
            id: id.into(),
            state: TaskState::Completed,
            text: Some("answer".into()),
        })
    }
}

fn app(fixture: Arc<Fixture>) -> Router {
    router(
        AgentConfig {
            name: "Fixture".into(),
            description: "Text test agent".into(),
            endpoint: Url::parse("http://127.0.0.1:9000/a2a").unwrap(),
            bearer_token: "fixture-token".into(),
        },
        fixture,
    )
    .unwrap()
}

async fn post(
    app: &Router,
    token: &str,
    version: &str,
    method: &str,
    params: Value,
) -> (StatusCode, Value) {
    let request = Request::post("/a2a")
        .header("Authorization", format!("Bearer {token}"))
        .header("Content-Type", "application/json")
        .header("A2A-Version", version)
        .body(Body::from(
            json!({"jsonrpc":"2.0", "id": 19, "method": method, "params": params}).to_string(),
        ))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let body = to_bytes(response.into_body(), 65536).await.unwrap();
    (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

#[tokio::test]
async fn card_discovery_and_blocking_and_nonblocking_rpc() {
    let fixture = Arc::new(Fixture::default());
    let app = app(fixture.clone());
    let card = app
        .clone()
        .oneshot(
            Request::get("/.well-known/agent-card.json")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(card.status(), StatusCode::OK);
    let card: Value =
        serde_json::from_slice(&to_bytes(card.into_body(), 65536).await.unwrap()).unwrap();
    assert_eq!(card["supportedInterfaces"][0]["protocolVersion"], "1.0");
    assert_eq!(
        card["securitySchemes"]["bearer"]["httpAuthSecurityScheme"]["scheme"],
        "Bearer"
    );
    assert_eq!(card["capabilities"]["streaming"], false);
    assert!(!card.to_string().contains("fixture-token"));

    let mut params = json!({"message":{"messageId":"m1","role":"ROLE_USER","parts":[{"text":"first"},{"text":"second"}]}});
    assert_eq!(
        post(&app, "other", "1.0", "SendMessage", params.clone())
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    let (_, invalid_version) =
        post(&app, "fixture-token", "0.3", "SendMessage", params.clone()).await;
    assert_eq!(invalid_version["error"]["code"], -32009);
    assert_eq!(fixture.0.load(Ordering::Relaxed), 0);

    let (_, blocking) = post(&app, "fixture-token", "1.0", "SendMessage", params.clone()).await;
    assert_eq!(blocking["id"], 19);
    assert_eq!(
        blocking["result"]["task"]["status"]["state"],
        "TASK_STATE_COMPLETED"
    );
    params["configuration"] = json!({"returnImmediately":true});
    let (_, admitted) = post(&app, "fixture-token", "1.0", "SendMessage", params).await;
    assert_eq!(
        admitted["result"]["task"]["status"]["state"],
        "TASK_STATE_SUBMITTED"
    );
    let (_, get) = post(
        &app,
        "fixture-token",
        "1.0",
        "GetTask",
        json!({"id":"task-1"}),
    )
    .await;
    assert_eq!(get["result"]["artifacts"][0]["parts"][0]["text"], "answer");
    let (_, missing) = post(
        &app,
        "fixture-token",
        "1.0",
        "GetTask",
        json!({"id":"missing"}),
    )
    .await;
    assert_eq!(missing["error"]["code"], -32001);
}
