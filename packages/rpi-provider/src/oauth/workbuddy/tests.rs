use super::*;
use crate::workbuddy::tests::server;

fn state() -> Value {
    json!({"state":"example", "authUrl":"https://copilot.tencent.com/login?state=example"})
}

fn ok(data: Value) -> String {
    json!({"code":0,"data":data}).to_string()
}

#[test]
fn login_rejects_wrong_state_userinfo_untrusted_origins_and_expired_codes() {
    for url in [
        "http://copilot.tencent.com/?state=example",
        "https://copilot.tencent.com.invalid/?state=example",
        "https://fake@copilot.tencent.com/?state=example",
        "https://copilot.tencent.com:444/?state=example",
        "https://copilot.tencent.com/?state=other",
        "https://copilot.tencent.com/?state=example&state=example",
    ] {
        assert!(Login::new(&json!({"state":"example","authUrl":url})).is_err());
    }
    let root = tempfile::tempdir().unwrap();
    let mut login = Login::new(&state()).unwrap();
    let input = json!({"value":login.code});
    login.deadline = Instant::now();
    let pending = Mutex::new(Some(login));
    assert!(handle(&pending, "exchange", &input, "invalid", root.path()).is_err());
    assert!(pending.lock().unwrap().is_none());
    assert!(access_token(&json!({"domain":"untrusted.invalid", "accessToken":"test"})).is_err());
    assert!(access_token(&json!({"accessToken":"invalid\nheader"})).is_err());
}

#[test]
fn authorization_binds_the_account_only_after_both_checks_and_refreshes_it() {
    let root = tempfile::tempdir().unwrap();
    let token = "GET /v2/plugin/auth/token?state=example";
    let who = "GET /v2/plugin/login/account?state=example";
    let (origin, worker) = server(vec![
        ("POST /v2/plugin/auth/state?platform=workbuddy", ok(state())),
        (token, json!({"code":TOKEN_PENDING}).to_string()),
        (
            token,
            ok(
                json!({"accessToken":"test-access", "refreshToken":"test-refresh", "expiresIn":3600}),
            ),
        ),
        (who, json!({"code":ACCOUNT_PENDING}).to_string()),
        (who, ok(json!({"uid":"example-user","enterpriseId":"team"}))),
        (
            "GET /v3/config",
            ok(
                json!({"agents":[{"name":"cli","models":["use","exclude","private"]}],"models":[
            {"id":"use","maxInputTokens":65536,"maxOutputTokens":8192,"supportsImages":true,"apiKey":"discard"},
            {"id":"exclude","supportsToolCall":false},{"id":"private","configurable":true},{"id":"other"}]}),
            ),
        ),
        (
            "POST /v2/plugin/auth/token/refresh",
            ok(
                json!({"accessToken":"new-access","refreshToken":"new-refresh","expiresAt":4_000_000_000_000_u64}),
            ),
        ),
    ]);
    let active = Mutex::new(None);
    let call = |verb, input| handle(&active, verb, &input, &origin, root.path());
    let begin = call("begin", json!({})).unwrap();
    let input = json!({"value":begin["payload"]["display"]["user_code"]});
    assert!(call("exchange", json!({"value":"other"})).is_err());
    for _ in 0..2 {
        assert_eq!(call("exchange", input.clone()).unwrap(), begin);
        assert!(!root.path().join("models.json").exists());
    }
    let response = call("exchange", input.clone()).unwrap();
    assert_eq!(response["kind"], "credential");
    assert!(call("exchange", input).is_err());
    let catalog = std::fs::read_to_string(root.path().join("models.json")).unwrap();
    assert!(!catalog.contains("discard") && !catalog.contains("test-access"));
    let list: Value = serde_json::from_str(&catalog).unwrap();
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["input"], 65536);
    assert_eq!(list[0]["images"], true);
    let renewed = call("refresh", json!({"credential":response["payload"]})).unwrap();
    let account = Account::decode(renewed["payload"]["access"].as_str().unwrap()).unwrap();
    assert_eq!(account.access, "new-access");
    assert_eq!(account.uid, "example-user");
    assert_eq!(account.enterprise.as_deref(), Some("team"));
    assert_eq!(renewed["payload"]["refresh"], "new-refresh");
    assert_eq!(renewed["payload"]["expires_at"], 4_000_000_000_u64);
    let requests = worker.join().unwrap();
    assert!(!requests[0].0.contains("bearer"));
    assert!(requests[3].0.contains("authorization: bearer test-access"));
    assert!(requests[5].0.contains("x-user-id: example-user"));
    assert!(requests[6].0.contains("x-refresh-token: test-refresh"));
    assert!(!requests[6].0.contains("test-access"));
}

#[test]
fn token_metadata_cannot_switch_accounts_or_disable_expiry_on_parse_error() {
    let account = Account {
        access: "fixture".into(),
        uid: "u1".into(),
        enterprise: Some("team".into()),
    };
    for bad in [
        json!({"uid":"other"}),
        json!({"enterpriseId":"other"}),
        json!({"refreshToken":false}),
        json!({"expiresAt":-1}),
        json!({"expiresIn":"invalid"}),
        json!({"expiresIn":u64::MAX}),
        json!({"expiresAt":1}),
    ] {
        assert!(tokens(&account, &bad, "prior").is_err());
    }
    let kept = tokens(
        &account,
        &json!({"uid":"u1","enterpriseId":"team","expiresIn":3600}),
        "prior",
    )
    .unwrap();
    assert_eq!(kept["payload"]["refresh"], "prior");
    assert!(kept["payload"]["expires_at"].as_i64().unwrap() > 0);
}
