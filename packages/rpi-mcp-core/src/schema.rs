//! Offline validation of modern MCP tools and form answers. Reject references
//! outside the received document even if Cargo feature unification enables a
//! resolver in another package. Limit expanded work before invoking validation.
use jsonschema::{Draft, JSONSchema};
use serde_json::Value;
use std::collections::HashMap;

fn check(root: &Value, v: &Value, depth: usize, remaining: &mut usize) -> Result<(), String> {
    if depth > 40 || *remaining == 0 {
        return Err("MCP schema expansion exceeds validation limits".into());
    }
    *remaining -= 1;
    if let Some(map) = v.as_object() {
        for (key, value) in map {
            match key.as_str() {
                "$schema"
                    if value != "https://json-schema.org/draft/2020-12/schema"
                        && value != "https://json-schema.org/draft/2020-12/schema#" =>
                {
                    return Err(
                        "unsupported MCP schema dialect (expected JSON Schema 2020-12)".into(),
                    )
                }
                "$ref" | "$dynamicRef" | "$recursiveRef" => {
                    let pointer = value
                        .as_str()
                        .and_then(|s| s.strip_prefix('#'))
                        .filter(|p| p.starts_with('/') && !p.contains('%'))
                        .ok_or("MCP schema requires a local JSON Pointer reference")?;
                    let target = root
                        .pointer(pointer)
                        .ok_or("unresolved MCP schema reference")?;
                    check(root, target, depth + 1, remaining)?;
                }
                _ => check(root, value, depth + 1, remaining)?,
            }
        }
    } else if let Some(items) = v.as_array() {
        for item in items {
            check(root, item, depth + 1, remaining)?;
        }
    }
    Ok(())
}

fn compile(schema: &Value) -> Result<JSONSchema, String> {
    if !schema.is_object() {
        return Err("MCP schema must be an object".into());
    }
    check(schema, schema, 0, &mut 8192)?;
    JSONSchema::options()
        .with_draft(Draft::Draft202012)
        .compile(schema)
        .map_err(|_| "invalid MCP JSON Schema".into())
}

/// Validate a form response before asking the user for final confirmation.
pub fn valid_form(schema: &Value, content: &Value) -> bool {
    compile(schema).is_ok_and(|s| s.is_valid(content))
}

#[derive(Default)]
pub(crate) struct Schemas(HashMap<String, (JSONSchema, Option<JSONSchema>)>);
impl std::fmt::Debug for Schemas {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Schemas")
            .field("tools", &self.0.len())
            .finish()
    }
}
impl Schemas {
    pub fn page(&mut self, result: &Value) -> Result<(), String> {
        for tool in result["tools"].as_array().ok_or("invalid MCP catalog")? {
            let name = tool["name"].as_str().ok_or("missing MCP tool name")?;
            let input = compile(&tool["inputSchema"])?;
            let output = tool.get("outputSchema").map(compile).transpose()?;
            if self.0.insert(name.to_owned(), (input, output)).is_some() {
                return Err("duplicate MCP tool".into());
            }
        }
        Ok(())
    }
    pub fn arguments(&self, params: &Value) -> Result<(), String> {
        let name = params["name"].as_str().ok_or("missing MCP tool name")?;
        if !self
            .0
            .get(name)
            .is_some_and(|(input, _)| input.is_valid(&params["arguments"]))
        {
            return Err("MCP tool arguments do not match the discovered schema".into());
        }
        Ok(())
    }
    pub fn output(&self, params: &Value, result: &Value) -> Result<(), String> {
        if let Some((_, Some(schema))) = params["name"].as_str().and_then(|n| self.0.get(n)) {
            if result["isError"] != true
                && !result
                    .get("structuredContent")
                    .is_some_and(|content| schema.is_valid(content))
            {
                return Err("MCP structured content does not match outputSchema".into());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn local_refs_and_composition_validate_without_external_io() {
        let schema = json!({"$defs":{"id":{"type":"integer","minimum":1}},"allOf":[{"required":["key"],"properties":{"key":{"$ref":"#/$defs/id"}}}]});
        assert!(valid_form(&schema, &json!({"key":1})));
        assert!(!valid_form(&schema, &json!({"key":0})));
        for bad in [
            json!({"$schema":"unsupported"}),
            json!({"$ref":"file:///schema"}),
            json!({"$ref":"https://example.invalid/"}),
            json!({"$defs":{"loop":{"$ref":"#/$defs/loop"}}}),
        ] {
            assert!(compile(&bad).is_err());
        }
    }
    #[test]
    fn structured_outputs_can_be_arrays() {
        let mut schemas = Schemas::default();
        schemas.page(&json!({"tools":[{"name":"list","inputSchema":{},"outputSchema":{"type":"array"}}]})).unwrap();
        let p = json!({"name":"list"});
        assert!(schemas
            .output(&p, &json!({"structuredContent":[1,2]}))
            .is_ok());
        assert!(schemas
            .output(&p, &json!({"structuredContent":{}}))
            .is_err());
    }
}
