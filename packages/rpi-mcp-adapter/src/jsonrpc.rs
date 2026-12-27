use serde_json::Value;

const MAX_ENCODED_IMAGE_BYTES: usize = 4 * 1024 * 1024;

/// Translate the MCP result into the host's AgentToolResult wire shape.
/// Text and images remain native blocks; other MCP blocks stay in details and
/// receive a readable text representation because the host supports text/images.
pub(crate) fn agent_tool_result(result: &Value) -> Result<Value, String> {
    let blocks = result["content"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    // Reject the entire result before formatting errors or copying the raw
    // result into details. A remote call may already have had side effects.
    rpi_mcp_core::jsonrpc::check_tool_images(blocks, MAX_ENCODED_IMAGE_BYTES)?;
    rpi_mcp_core::connection::check_tool_result(result)?;
    let mut content = Vec::new();
    for block in blocks {
        match block.get("type").and_then(Value::as_str) {
            Some("text") => content.push(block.clone()),
            Some("image") => {
                if block.get("data").and_then(Value::as_str).is_none()
                    || block.get("mimeType").and_then(Value::as_str).is_none()
                {
                    return Err("MCP image must contain data and mimeType".into());
                }
                content.push(block.clone());
            }
            _ => content.push(serde_json::json!({"type":"text","text":block.to_string()})),
        }
    }
    if let Some(value) = result.get("structuredContent") {
        content.push(serde_json::json!({"type":"text", "text":value.to_string()}));
    }
    if content.is_empty() {
        content.push(serde_json::json!({"type":"text","text":result.to_string()}));
    }
    let mut output = serde_json::json!({"content":content,"details":{"mcpResult":result}});
    if let Some(value) = result.get("structuredContent") {
        output["structuredContent"] = value.clone();
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn combined_image_limit_precedes_details_and_error_projection() {
        let mut raw = json!({
            "content":[
                {"type":"image","data":"A".repeat(MAX_ENCODED_IMAGE_BYTES - 4),"mimeType":"image/png"},
                {"type":"text","text":"caption"},
                {"type":"image","data":"YQ==","mimeType":"image/png"}
            ],
            "structuredContent":{"value":"private result"}
        });
        let accepted = agent_tool_result(&raw).unwrap();
        assert_eq!(accepted["content"][2], raw["content"][2]);
        assert_eq!(accepted["structuredContent"], raw["structuredContent"]);
        assert_eq!(accepted["details"]["mcpResult"], raw);

        raw["content"][2]["data"] = json!("YWJjZA==");
        for is_error in [false, true] {
            raw["isError"] = json!(is_error);
            let error = agent_tool_result(&raw).unwrap_err();
            assert!(error.contains("smaller images"));
            assert!(!error.contains("private result"));
            assert!(error.len() < 200);
        }
    }
}
