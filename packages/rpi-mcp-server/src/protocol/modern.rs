//! Per-request MCP metadata. Never update legacy initialization or capabilities.
use super::*;

pub(crate) const VERSION: &str = "2026-07-28";
pub(crate) const VERSION_KEY: &str = "io.modelcontextprotocol/protocolVersion";
const CAPABILITIES: &str = "io.modelcontextprotocol/clientCapabilities";
const SERVER_INFO: &str = "io.modelcontextprotocol/serverInfo";

pub(crate) fn is_modern(method: &str, params: &Value) -> bool {
    let meta = &params["_meta"];
    matches!(method, "server/discover" | "subscriptions/listen")
        || meta.get(VERSION_KEY).is_some()
        || meta.get(CAPABILITIES).is_some()
}

pub(crate) fn complete(mut result: Value, cacheable: bool) -> Value {
    result["resultType"] = json!("complete");
    result["_meta"][SERVER_INFO] = json!({"name":SERVER_NAME,"version":env!("CARGO_PKG_VERSION")});
    if cacheable {
        result["ttlMs"] = json!(0);
        result["cacheScope"] = json!("private");
    }
    result
}

fn versions() -> Value {
    json!(std::iter::once(VERSION)
        .chain(SUPPORTED_PROTOCOLS.iter().copied())
        .collect::<Vec<_>>())
}

/// Return a terminal response for metadata errors and host-independent methods.
/// Only tool execution and resource reads need a native backend.
pub(crate) fn preflight(id: &Value, method: &str, params: &Value) -> Option<Value> {
    let invalid = |message| {
        Some(error_response(
            id.clone(),
            RpcError::invalid_params(message),
        ))
    };
    if !(id.is_string() || id.is_i64() || id.is_u64()) {
        return Some(error_response(
            Value::Null,
            RpcError::invalid_request("invalid request ID"),
        ));
    }
    let meta = &params["_meta"];
    let Some(version) = meta[VERSION_KEY].as_str() else {
        return invalid("missing protocolVersion in params._meta");
    };
    if !meta[CAPABILITIES].is_object() {
        return invalid("missing clientCapabilities in params._meta");
    }
    if version != VERSION {
        return Some(json!({"jsonrpc":"2.0","id":id,"error":{
            "code":-32022,"message":"Unsupported protocol version",
            "data":{"requested":version,"supported":versions()}
        }}));
    }
    if (params.get("inputResponses").is_some() || params.get("requestState").is_some())
        && (method != "tools/call" || !params["requestState"].is_string())
    {
        return invalid("invalid MCP continuation");
    }
    let result = match method {
        "server/discover" => {
            json!({"supportedVersions":versions(),"capabilities":{"tools":{},"resources":{"subscribe":true}}})
        }
        "tools/list" => json!({"tools":tool_definitions()}),
        "resources/list" => json!({"resources":resource_definitions()}),
        "resources/templates/list" => json!({"resourceTemplates":[]}),
        "tools/call" | "resources/read" | "subscriptions/listen" => return None,
        _ => {
            return Some(error_response(
                id.clone(),
                RpcError::method_not_found(method),
            ))
        }
    };
    Some(ok_response(id.clone(), complete(result, true)))
}

pub(crate) const SUB_ID: &str = "io.modelcontextprotocol/subscriptionId";

pub(crate) fn filter(params: &Value) -> Result<Vec<String>, RpcError> {
    let filter = params["notifications"]
        .as_object()
        .ok_or_else(|| RpcError::invalid_params("notifications must be an object"))?;
    for key in [
        "resourcesListChanged",
        "toolsListChanged",
        "promptsListChanged",
    ] {
        if filter.get(key).is_some_and(|v| !v.is_boolean()) {
            return Err(RpcError::invalid_params("list filters must be boolean"));
        }
    }
    let mut accepted = Vec::new();
    if let Some(uris) = filter.get("resourceSubscriptions") {
        for uri in uris
            .as_array()
            .ok_or_else(|| RpcError::invalid_params("expected a resource URI list"))?
        {
            let uri = uri
                .as_str()
                .ok_or_else(|| RpcError::invalid_params("invalid resource URI"))?;
            if matches!(uri, STATE_URI | TRANSCRIPT_URI) && !accepted.iter().any(|s| s == uri) {
                accepted.push(uri.to_owned());
            }
        }
    }
    Ok(accepted)
}

pub(crate) fn ack(id: &Value, uris: &[String]) -> Value {
    let mut filter = json!({});
    if !uris.is_empty() {
        filter["resourceSubscriptions"] = json!(uris);
    }
    json!({"jsonrpc":"2.0","method":"notifications/subscriptions/acknowledged",
        "params":{"_meta":{(SUB_ID):id},"notifications":filter}})
}

pub(crate) fn update(id: &Value, uri: &str) -> Value {
    json!({"jsonrpc":"2.0","method":"notifications/resources/updated",
        "params":{"uri":uri,"_meta":{(SUB_ID):id}}})
}

pub(crate) fn end(id: &Value) -> [Value; 2] {
    [
        json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":id,"_meta":{(SUB_ID):id}}}),
        ok_response(id.clone(), complete(json!({"_meta":{(SUB_ID):id}}), false)),
    ]
}

impl McpServer {
    pub(super) async fn listen(
        self: &Arc<Self>,
        id: Value,
        params: &Value,
        out: &ReplySink,
        listeners: &mut JoinSet<()>,
    ) -> Result<(), RpcError> {
        if listeners.len() >= 64 {
            return Err(RpcError::new(-32603, "too many subscriptions"));
        }
        let uris = filter(params)?;
        let (guard, mut cancel) = self.register_tool_call(&id)?;
        let mut events = self.session.subscribe();
        out.send(ack(&id, &uris))
            .await
            .map_err(|_| RpcError::new(-32603, "listener closed"))?;
        let out = out.clone();
        listeners.spawn(async move {
            let _guard = guard;
            loop {
                tokio::select! {
                    biased;
                    _ = cancel.changed() => return,
                    event=events.recv()=> match event {
                        Ok(event) if event.value["type"]=="agent_settled" => (),
                        Err(broadcast::error::RecvError::Lagged(_))=>(),
                        Err(broadcast::error::RecvError::Closed)=>break,
                        _=>continue,
                    }
                }
                for uri in &uris {
                    tokio::select! {
                        biased;
                        _ = cancel.changed()=>return,
                        sent=out.send(update(&id,uri))=> if sent.is_err(){return;}
                    }
                }
            }
            for frame in end(&id) {
                let _ = out.send(frame).await;
            }
        });
        Ok(())
    }
}
