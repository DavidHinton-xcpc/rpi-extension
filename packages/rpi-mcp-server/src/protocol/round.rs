//! A retry transfers the reply channel to the suspended native operation.
//! Only server-held state authorizes that transfer. The random handle is single-use.
use super::*;

pub(crate) struct Pending {
    accepted: watch::Sender<bool>,
    params: Value,
    id: Value,
    key: String,
    answer: oneshot::Sender<(Value, ReplySink, Value)>,
}

pub(crate) struct Round {
    original: Value,
    route: Mutex<Option<(Value, ReplySink)>>,
}

impl Round {
    pub(super) fn new(id: Value, params: &Value, sink: ReplySink) -> Self {
        Self {
            original: binding(params),
            route: Mutex::new(Some((id, sink))),
        }
    }
    pub(super) async fn send(&self, mut frame: Value) -> Result<(), ()> {
        let (id, out) = self.route.lock().expect("round route").clone().ok_or(())?;
        if frame.get("id").is_some() {
            frame["id"] = id;
        }
        out.send_direct(frame).await
    }
    pub(super) fn messages(&self) -> bool {
        matches!(
            *self.route.lock().expect("round route"),
            Some((_, ReplySink::Stdio(_)))
        )
    }
    pub(super) async fn ask(
        &self,
        server: &McpServer,
        mut params: Value,
        timeout: Duration,
    ) -> Option<Value> {
        if !supports_form(&self.original) {
            return None;
        }
        let (id, out) = self.route.lock().expect("round route").take()?;
        let token = uuid::Uuid::new_v4().to_string();
        let key = uuid::Uuid::new_v4().to_string();
        let (tx, rx) = oneshot::channel();
        server.state.lock().expect("server state").rounds.insert(
            token.clone(),
            Pending {
                accepted: watch::channel(false).0,
                params: self.original.clone(),
                id: id.clone(),
                key: key.clone(),
                answer: tx,
            },
        );
        let _guard = PendingGuard(server, &token);
        params["mode"] = json!("form");
        let mut result = modern::complete(
            json!({"requestState":token,"inputRequests":{(key):{"method":"elicitation/create","params":params}}}),
            false,
        );
        result["resultType"] = json!("input_required");
        let (next, sink, answer) = tokio::time::timeout(timeout, async {
            out.send_direct(ok_response(id, result)).await.ok()?;
            rx.await.ok()
        })
        .await
        .ok()??;
        *self.route.lock().expect("round route") = Some((next, sink));
        Some(answer)
    }
}

fn binding(params: &Value) -> Value {
    let mut params = params.clone();
    if let Some(map) = params.as_object_mut() {
        map.remove("inputResponses");
        map.remove("requestState");
        if let Some(meta) = map.get_mut("_meta").and_then(Value::as_object_mut) {
            meta.retain(|k, _| k.starts_with("io.modelcontextprotocol/"));
        }
    }
    params
}

pub(super) fn supports_form(params: &Value) -> bool {
    params["_meta"]["io.modelcontextprotocol/clientCapabilities"]["elicitation"]
        .as_object()
        .is_some_and(|caps| caps.is_empty() || caps.get("form").is_some_and(Value::is_object))
}

struct PendingGuard<'a>(&'a McpServer, &'a str);
impl Drop for PendingGuard<'_> {
    fn drop(&mut self) {
        self.0
            .state
            .lock()
            .expect("server state")
            .rounds
            .remove(self.1);
    }
}

impl McpServer {
    pub(crate) fn acceptance(&self, token: &str) -> Option<watch::Receiver<bool>> {
        self.state
            .lock()
            .expect("server state")
            .rounds
            .get(token)
            .map(|p| p.accepted.subscribe())
    }
    pub(crate) fn has_round(&self, token: &str) -> bool {
        self.state
            .lock()
            .expect("server state")
            .rounds
            .contains_key(token)
    }
    pub(crate) fn resume(
        &self,
        id: &Value,
        params: &Value,
        out: ReplySink,
    ) -> Result<(), RpcError> {
        let invalid =
            || RpcError::invalid_params("invalid, expired or mismatched MCP continuation");
        let token = params["requestState"].as_str().ok_or_else(invalid)?;
        let mut state = self.state.lock().expect("server state");
        let pending = state.rounds.get(token).ok_or_else(invalid)?;
        if pending.id == *id
            || state.pending_tools.contains_key(id)
            || binding(params) != pending.params
        {
            return Err(invalid());
        }
        let response = &params["inputResponses"][&pending.key];
        match response["action"].as_str() {
            Some("accept") if response["content"]["choice"].is_string() => (),
            Some("cancel" | "decline") => (),
            _ => return Err(invalid()),
        }
        let response = response.clone();
        let pending = state.rounds.remove(token).ok_or_else(invalid)?;
        let cancel = state
            .pending_tools
            .remove(&pending.id)
            .ok_or_else(invalid)?;
        state.pending_tools.insert(id.clone(), cancel);
        if pending.answer.send((id.clone(), out, response)).is_err() {
            state.pending_tools.remove(id);
            return Err(invalid());
        }
        pending.accepted.send_replace(true);
        Ok(())
    }
}
