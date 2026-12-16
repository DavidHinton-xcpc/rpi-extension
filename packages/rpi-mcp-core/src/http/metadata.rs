//! Streamable HTTP request metadata derived from the exact outgoing body.
use base64::{engine::general_purpose::STANDARD, Engine};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use serde_json::Value;

pub(super) fn reserved(name: &str) -> bool {
    matches!(
        name,
        "mcp-method" | "mcp-name" | "mcp-protocol-version" | "mcp-session-id" | "last-event-id"
    ) || name.starts_with("mcp-param-")
}

fn encode(value: &str) -> Result<HeaderValue, String> {
    let encoded;
    let value = if value.trim() != value
        || !value.bytes().all(|b| (32..=126).contains(&b))
        || (value.starts_with("=?base64?") && value.ends_with("?="))
    {
        encoded = format!("=?base64?{}?=", STANDARD.encode(value));
        &encoded
    } else {
        value
    };
    HeaderValue::from_str(value).map_err(|_| "invalid MCP header value".into())
}

/// Walk schema and arguments together. Only `properties` edges are eligible;
/// an annotation under a composition, array or reference invalidates the tool.
fn walk(
    schema: &Value,
    arg: Option<&Value>,
    eligible: bool,
    root: bool,
    headers: &mut HeaderMap,
) -> Result<(), String> {
    const INVALID: &str = "invalid MCP parameter header";
    if let Some(annotation) = schema.get("x-mcp-header") {
        let suffix = annotation
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or(INVALID)?;
        let name = HeaderName::from_bytes(format!("mcp-param-{suffix}").as_bytes())
            .map_err(|_| INVALID)?;
        let kind = schema["type"].as_str().ok_or(INVALID)?;
        if !eligible
            || root
            || !matches!(kind, "string" | "integer" | "boolean")
            || headers.contains_key(&name)
            || (arg.is_none() && headers.len() >= 128)
        {
            return Err(INVALID.into());
        }
        let value = match arg {
            None => HeaderValue::from_static(""), // schema-only validation
            Some(Value::Null) => return Ok(()),
            Some(Value::String(s)) if kind == "string" => encode(s)?,
            Some(Value::Bool(b)) if kind == "boolean" => encode(&b.to_string())?,
            Some(n) if kind == "integer" => {
                let n = n
                    .as_i64()
                    .filter(|v| v.unsigned_abs() < (1 << 53))
                    .ok_or(INVALID)?;
                encode(&n.to_string())?
            }
            _ => return Err(INVALID.into()),
        };
        headers.insert(name, value);
    }
    if let Some(map) = schema.as_object() {
        for (key, child) in map {
            if let ("properties", Value::Object(properties)) = (key.as_str(), child) {
                for (prop, sub) in properties {
                    walk(sub, arg.map(|a| &a[prop]), eligible, false, headers)?;
                }
            } else {
                walk(child, None, false, false, headers)?;
            }
        }
    } else if let Some(items) = schema.as_array() {
        for item in items {
            walk(item, None, false, false, headers)?;
        }
    }
    Ok(())
}

pub(super) fn annotations(schema: &Value) -> Result<bool, String> {
    let mut headers = HeaderMap::new();
    walk(schema, None, true, true, &mut headers)?;
    Ok(!headers.is_empty())
}

pub(super) fn headers(body: &Value, schema: Option<&Value>) -> Result<HeaderMap, String> {
    let mut headers = HeaderMap::new();
    let method = body["method"].as_str().ok_or("missing MCP method")?;
    headers.insert(
        "mcp-method",
        HeaderValue::from_str(method).map_err(|_| "invalid MCP method")?,
    );
    let params = &body["params"];
    let name = match method {
        "tools/call" | "prompts/get" => Some(&params["name"]),
        "resources/read" => Some(&params["uri"]),
        _ => None,
    };
    if let Some(name) = name {
        headers.insert(
            "mcp-name",
            encode(name.as_str().ok_or("missing MCP name or URI")?)?,
        );
    }
    if method == "tools/call" {
        if let Some(schema) = schema {
            walk(schema, Some(&params["arguments"]), true, true, &mut headers)?;
        }
    }
    Ok(headers)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn invalid_annotations_and_unsafe_integers_cannot_be_mirrored() {
        for schema in [
            json!({"properties":{"a":{"type":"number","x-mcp-header":"id"}}}),
            json!({"properties":{"a":{"type":"string","x-mcp-header":"bad:name"}}}),
            json!({"properties":{"a":{"type":"integer","x-mcp-header":"Id"},"b":{"type":"string","x-mcp-header":"ID"}}}),
            json!({"oneOf":[{"properties":{"x":{"type":"string","x-mcp-header":"x"}}}]}),
        ] {
            assert!(annotations(&schema).is_err());
        }
        let schema = json!({"properties":{"n":{"type":"integer","x-mcp-header":"N"}}});
        let mut body = json!({"method":"tools/call","params":{"name":"echo","arguments":{"n":9007199254740992u64}}});
        assert!(headers(&body, Some(&schema)).is_err());
        body["params"]["arguments"]["n"] = Value::Null;
        assert!(!headers(&body, Some(&schema))
            .unwrap()
            .contains_key("mcp-param-n"));
        for value in [" padded", "line\r\nbreak", "=?base64?YQ==?="] {
            let encoded = encode(value).unwrap();
            assert_eq!(encoded, format!("=?base64?{}?=", STANDARD.encode(value)));
        }
    }
}
