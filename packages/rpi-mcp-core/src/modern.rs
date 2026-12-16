//! MCP 2026-07-28 client messages. Protocol selection is explicit so starting
//! a legacy server never sends it an unexpected pre-initialize request.
use crate::{connection::response_result, ClientIdentity, Response, ServerInfo};
use serde_json::{json, Value};

pub const MODERN_PROTOCOL_VERSION: &str = "2026-07-28";

pub(crate) fn selected(version: Option<&Value>) -> Result<bool, String> {
    match version {
        None => Ok(false),
        Some(v) if v == MODERN_PROTOCOL_VERSION => Ok(true),
        Some(v) if v == crate::PROTOCOL_VERSION => Ok(false),
        _ => Err("unsupported MCP protocolVersion".into()),
    }
}

pub(crate) fn metadata(client: &ClientIdentity) -> Value {
    json!({
        "io.modelcontextprotocol/protocolVersion": MODERN_PROTOCOL_VERSION,
        "io.modelcontextprotocol/clientCapabilities": {},
        "io.modelcontextprotocol/clientInfo": {"name":client.name, "version":client.version}
    })
}

pub(crate) fn validate(response: Response) -> Result<Response, String> {
    if let Some(result) = &response.result {
        match result["resultType"].as_str() {
            Some("complete") => (),
            Some("input_required") => {
                return Err("unexpected MCP input_required for a non-interactive request".into())
            }
            _ => return Err("missing or unsupported MCP resultType".into()),
        }
    }
    Ok(response)
}

pub(crate) fn discover(response: Response) -> Result<ServerInfo, String> {
    let result = response_result(validate(response)?)?;
    if !result["supportedVersions"]
        .as_array()
        .is_some_and(|versions| versions.iter().any(|v| v == MODERN_PROTOCOL_VERSION))
    {
        return Err("MCP server/discover did not advertise 2026-07-28".into());
    }
    if !result["capabilities"].is_object() {
        return Err("MCP discovery response has no capabilities".into());
    }
    let info = &result["_meta"]["io.modelcontextprotocol/serverInfo"];
    Ok(ServerInfo {
        protocol_version: MODERN_PROTOCOL_VERSION.into(),
        name: info["name"].as_str().unwrap_or("unknown").into(),
        version: info["version"].as_str().unwrap_or("unknown").into(),
    })
}

/// Construct only the next round. Neither local tool parameters nor earlier
/// rounds can supply a continuation token or answers on another invocation.
pub(crate) fn continuation(
    result: &Value,
    control: &crate::Control,
    handler: Option<&mut crate::InputHandler<'_>>,
) -> Result<Value, String> {
    let mut next = json!({});
    if let Some(state) = result.get("requestState") {
        next["requestState"] = json!(state.as_str().ok_or("invalid MCP requestState")?);
    }
    if let Some(requests) = result.get("inputRequests") {
        let requests = requests
            .as_object()
            .filter(|r| !r.is_empty() && r.len() <= 16)
            .ok_or("invalid MCP inputRequests")?;
        let handler = handler.ok_or("MCP client has no interactive input handler")?;
        for request in requests.values() {
            let params = &request["params"];
            if request["method"] != "elicitation/create"
                || params.get("mode").is_some_and(|v| v != "form")
                || !params["message"].is_string()
                || !params["requestedSchema"].is_object()
            {
                return Err("MCP server requested an undeclared input capability".into());
            }
        }
        let mut responses = json!({});
        for (key, request) in requests {
            control.check()?;
            let answer = handler(&request["params"], control)?;
            match answer["action"].as_str() {
                Some("accept") if answer["content"].is_object() => (),
                Some("cancel" | "decline") => (),
                _ => return Err("invalid MCP elicitation answer".into()),
            }
            responses[key] = answer;
        }
        next["inputResponses"] = responses;
    } else if result.get("requestState").is_none() {
        return Err("MCP input_required has neither inputRequests nor requestState".into());
    }
    Ok(next)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modern_discovery_requires_a_shared_version_and_complete_result() {
        let response = |result| Response {
            jsonrpc: "2.0".into(),
            id: 1,
            result: Some(result),
            error: None,
        };
        for result in [
            json!({}),
            json!({"resultType":"input_required"}),
            json!({"resultType":"future"}),
        ] {
            assert!(validate(response(result)).is_err());
        }
        assert!(discover(response(
            json!({"resultType":"complete","supportedVersions":["2099-01-01"],"capabilities":{}})
        ))
        .is_err());
    }
}
