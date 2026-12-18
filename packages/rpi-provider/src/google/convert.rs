//! Google Generative AI request conversion, mirroring pi's `google-shared.ts`.
use rpi_ai::{
    providers::anthropic::build_params::transform_messages,
    types::{Content, InputModality, Message, ThinkingBudgets, ThinkingLevel, UserContent},
    Model, SimpleStreamOptions,
};
use serde_json::{json, Map, Value};
use std::collections::{BTreeSet, HashSet};

/// Whether this model uses Gemini's discrete `thinkingLevel` control instead of
/// token-based `thinkingBudget`.
pub fn uses_thinking_level(id: &str) -> bool {
    let id = id.to_lowercase();
    if id == "gemini-flash-latest" || id == "gemini-flash-lite-latest" {
        return true;
    }
    if id.contains("gemma-4") || id.contains("gemma4") {
        return true;
    }
    if gemini_major_version(&id).is_some_and(|major| major >= 4) {
        return true;
    }
    let Some(index) = id.find("gemini") else {
        return false;
    };
    let rest = &id[index + "gemini".len()..];
    let rest = rest.strip_prefix("-live").unwrap_or(rest);
    let Some(rest) = rest.strip_prefix('-') else {
        return false;
    };
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 || &rest[..digits] != "3" {
        return false;
    }
    let rest = &rest[digits..];
    let rest = if let Some(rest) = rest.strip_prefix('.') {
        let minor = rest.bytes().take_while(u8::is_ascii_digit).count();
        if minor == 0 {
            return false;
        }
        &rest[minor..]
    } else {
        rest
    };
    let rest = rest.strip_prefix('-').unwrap_or(rest);
    rest == "pro" || rest.starts_with("pro-") || rest == "flash" || rest.starts_with("flash-")
}

fn gemini_major_version(id: &str) -> Option<u32> {
    let id = id.to_lowercase();
    let mut search = id.as_str();
    while let Some((_, rest)) = search.split_once("gemini") {
        let rest = rest.strip_prefix("-live").unwrap_or(rest);
        if let Some(version) = rest.strip_prefix('-') {
            let digits: String = version.chars().take_while(char::is_ascii_digit).collect();
            if !digits.is_empty() {
                return digits.parse().ok();
            }
        }
        search = rest;
    }
    None
}

fn requires_tool_call_id(id: &str) -> bool {
    let lower = id.to_lowercase();
    lower.starts_with("claude-")
        || lower.starts_with("gpt-oss-")
        || gemini_major_version(id).is_some_and(|major| major >= 3)
}

fn supports_multimodal_function_response(id: &str) -> bool {
    gemini_major_version(id).is_none_or(|major| major >= 3)
}

fn normalize_tool_call_id(id: &str) -> String {
    id.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .take(64)
        .collect()
}

fn is_valid_thought_signature(signature: &str) -> bool {
    !signature.is_empty()
        && signature.len() % 4 == 0
        && signature
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '_' | '-' | '='))
        && signature.chars().rev().take_while(|c| *c == '=').count() <= 2
}

fn resolve_signature(same: bool, signature: Option<&str>) -> Option<String> {
    same.then(|| signature.filter(|value| is_valid_thought_signature(value)))
        .flatten()
        .map(str::to_owned)
}

fn is_same_model(message: &rpi_ai::AssistantMessage, model: &Model) -> bool {
    message.provider == model.provider && message.model == model.id
}

fn content_text(blocks: &[Content]) -> String {
    blocks
        .iter()
        .filter_map(|block| match block {
            Content::Text(text) => Some(text.text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn inline_image(image: &rpi_ai::ImageContent) -> Value {
    json!({
        "inlineData": {
            "mimeType": image.mime_type,
            "data": image.data.as_ref(),
        }
    })
}

/// Convert rpi `Context` into Gemini `contents` + system/tools/config request body.
pub fn build_request(
    model: &Model,
    context: &rpi_ai::Context,
    options: &SimpleStreamOptions,
    supports_strict_mode: bool,
) -> Result<Value, String> {
    let messages = transform_messages(&context.messages, model);
    let contents = convert_messages(model, &messages)?;
    let mut request = Map::new();
    request.insert("contents".into(), Value::Array(contents));
    if let Some(prompt) = context
        .system_prompt
        .as_deref()
        .filter(|p| !p.trim().is_empty())
    {
        request.insert(
            "systemInstruction".into(),
            json!({"parts": [{"text": prompt}]}),
        );
    }

    let mut strict_used = false;
    if !context.tools.is_empty() {
        let declarations = context
            .tools
            .iter()
            .map(|tool| {
                let strict = supports_strict_mode
                    && matches!(
                        tool.constrained_sampling,
                        Some(rpi_ai::types::ConstrainedSamplingConfig::JsonSchema { .. })
                    );
                let strict_schema = strict.then(|| strict_tool_parameters(tool)).flatten();
                if strict_schema.is_some() {
                    strict_used = true;
                }
                let parameters = rewrite_const_as_enum(
                    &strict_schema.unwrap_or_else(|| wire_parameters(tool.parameters.as_value())),
                );
                json!({
                    "name": tool.name,
                    "description": tool.description,
                    "parametersJsonSchema": parameters,
                })
            })
            .collect::<Vec<_>>();
        request.insert(
            "tools".into(),
            json!([{"functionDeclarations": declarations}]),
        );
        if strict_used {
            request.insert(
                "toolConfig".into(),
                json!({"functionCallingConfig": {"mode": "VALIDATED"}}),
            );
        }
    }

    let mut generation = Map::new();
    if let Some(temperature) = options.temperature {
        generation.insert("temperature".into(), json!(temperature));
    }
    let max_tokens = options.max_tokens.unwrap_or(model.max_tokens);
    if max_tokens > 0 {
        generation.insert("maxOutputTokens".into(), json!(max_tokens));
    }
    if let Some(config) = thinking_config(model, options) {
        generation.insert("thinkingConfig".into(), config);
    }
    if !generation.is_empty() {
        request.insert("generationConfig".into(), Value::Object(generation));
    }
    Ok(Value::Object(request))
}

fn thinking_config(model: &Model, options: &SimpleStreamOptions) -> Option<Value> {
    if !model.reasoning {
        return None;
    }
    let requested = options.reasoning.unwrap_or(ThinkingLevel::Off);
    if requested == ThinkingLevel::Off {
        return Some(disabled_thinking_config(model));
    }
    let clamped = model.clamp_thinking_level(requested);
    if clamped == ThinkingLevel::Off {
        return Some(disabled_thinking_config(model));
    }
    if uses_thinking_level(&model.id) {
        let resolved = resolve_thinking_level(model, clamped)?;
        Some(json!({
            "includeThoughts": true,
            "thinkingLevel": google_level_name(resolved),
        }))
    } else {
        let budget = google_budget(model, clamped, options.thinking_budgets);
        Some(json!({
            "includeThoughts": true,
            "thinkingBudget": budget,
        }))
    }
}

fn disabled_thinking_config(model: &Model) -> Value {
    // Gemini 2.5 Pro cannot turn thinking off. Keep thoughts out of the
    // response and use its minimum valid budget instead.
    if model.id.to_ascii_lowercase().contains("gemini-2.5-pro") {
        return json!({"thinkingBudget": 128, "includeThoughts": false});
    }
    if !uses_thinking_level(&model.id) {
        return json!({"thinkingBudget": 0});
    }
    let fallback = model.clamp_thinking_level(ThinkingLevel::Off);
    if fallback == ThinkingLevel::Off {
        return json!({"thinkingBudget": 0});
    }
    match resolve_thinking_level(model, fallback) {
        Some(level) => json!({"thinkingLevel": google_level_name(level)}),
        None => json!({"thinkingBudget": 0}),
    }
}

fn resolve_thinking_level(model: &Model, level: ThinkingLevel) -> Option<ThinkingLevel> {
    let mapped = model
        .thinking_level_map
        .as_ref()
        .and_then(|map| map.get(&level))
        .and_then(|value| value.as_deref())
        .map(|value| value.to_lowercase());
    let resolved = match mapped.as_deref() {
        Some("minimal") => ThinkingLevel::Minimal,
        Some("low") => ThinkingLevel::Low,
        Some("medium") => ThinkingLevel::Medium,
        Some("high") => ThinkingLevel::High,
        Some("xhigh") => ThinkingLevel::Xhigh,
        Some(_) => return None,
        None => level,
    };
    if resolved == ThinkingLevel::Max {
        return None;
    }
    Some(resolved)
}

fn google_level_name(level: ThinkingLevel) -> &'static str {
    match level {
        ThinkingLevel::Minimal => "MINIMAL",
        ThinkingLevel::Low => "LOW",
        ThinkingLevel::Medium => "MEDIUM",
        ThinkingLevel::High => "HIGH",
        ThinkingLevel::Xhigh => "XHIGH",
        ThinkingLevel::Off => "THINKING_LEVEL_UNSPECIFIED",
        ThinkingLevel::Max => "HIGH",
    }
}

fn google_budget(model: &Model, level: ThinkingLevel, custom: Option<ThinkingBudgets>) -> i64 {
    let budget = custom.map(|b| match level {
        ThinkingLevel::Minimal => b.minimal,
        ThinkingLevel::Low => b.low,
        ThinkingLevel::Medium => b.medium,
        ThinkingLevel::High | ThinkingLevel::Xhigh | ThinkingLevel::Max => b.high,
        ThinkingLevel::Off => None,
    });
    if let Some(Some(value)) = budget {
        let (minimum, maximum) = if model.id.to_ascii_lowercase().contains("gemini-2.5-pro") {
            (128, 32_768)
        } else {
            (0, i64::MAX as u64)
        };
        return value.clamp(minimum, maximum) as i64;
    }
    let id = model.id.as_str();
    let budgets = if id.contains("2.5-pro") {
        [128i64, 2048, 8192, 32768]
    } else if id.contains("2.5-flash-lite") {
        [512, 2048, 8192, 24576]
    } else if id.contains("2.5-flash") {
        [128, 2048, 8192, 24576]
    } else {
        return -1;
    };
    match level {
        ThinkingLevel::Minimal => budgets[0],
        ThinkingLevel::Low => budgets[1],
        ThinkingLevel::Medium => budgets[2],
        ThinkingLevel::High | ThinkingLevel::Xhigh | ThinkingLevel::Max => budgets[3],
        ThinkingLevel::Off => 0,
    }
}

fn convert_messages(model: &Model, messages: &[Message]) -> Result<Vec<Value>, String> {
    let mut contents: Vec<Value> = Vec::new();
    let supports_images = model.input.contains(&InputModality::Image);
    for message in messages {
        match message {
            Message::User(user) => {
                let parts = match &user.content {
                    UserContent::Text(text) => vec![json!({"text": text})],
                    UserContent::Blocks(blocks) => blocks
                        .iter()
                        .filter_map(|block| match block {
                            Content::Text(text) => Some(json!({"text": text.text})),
                            Content::Image(image) => Some(inline_image(image)),
                            _ => None,
                        })
                        .collect(),
                };
                if !parts.is_empty() {
                    contents.push(json!({"role": "user", "parts": parts}));
                }
            }
            Message::Assistant(assistant) => {
                let same = is_same_model(assistant, model);
                let mut parts = Vec::new();
                for block in &assistant.content {
                    match block {
                        Content::Text(text) => {
                            let signature = resolve_signature(same, text.text_signature.as_deref());
                            if text.text.trim().is_empty() && signature.is_none() {
                                continue;
                            }
                            let mut part = json!({"text": text.text});
                            if let Some(signature) = signature {
                                part["thoughtSignature"] = json!(signature);
                            }
                            parts.push(part);
                        }
                        Content::Thinking(thinking) => {
                            if same {
                                let signature =
                                    resolve_signature(same, thinking.thinking_signature.as_deref());
                                if thinking.thinking.trim().is_empty() && signature.is_none() {
                                    continue;
                                }
                                let mut part = json!({"thought": true, "text": thinking.thinking});
                                if let Some(signature) = signature {
                                    part["thoughtSignature"] = json!(signature);
                                }
                                parts.push(part);
                            } else if !thinking.thinking.trim().is_empty() {
                                parts.push(json!({"text": thinking.thinking}));
                            }
                        }
                        Content::ToolCall(tool_call) => {
                            let signature =
                                resolve_signature(same, tool_call.thought_signature.as_deref());
                            let mut function_call = json!({
                                "name": tool_call.name,
                                "args": if tool_call.arguments.is_null() { json!({}) } else { tool_call.arguments.clone() },
                            });
                            if requires_tool_call_id(&model.id) {
                                function_call["id"] = json!(normalize_tool_call_id(&tool_call.id));
                            }
                            let mut part = json!({"functionCall": function_call});
                            if let Some(signature) = signature {
                                part["thoughtSignature"] = json!(signature);
                            }
                            parts.push(part);
                        }
                        Content::Image(_) => {}
                    }
                }
                if !parts.is_empty() {
                    contents.push(json!({"role": "model", "parts": parts}));
                }
            }
            Message::ToolResult(result) => {
                let text = content_text(&result.content);
                let images: Vec<&rpi_ai::ImageContent> = if supports_images {
                    result
                        .content
                        .iter()
                        .filter_map(|block| match block {
                            Content::Image(image) => Some(image),
                            _ => None,
                        })
                        .collect()
                } else {
                    Vec::new()
                };
                let has_text = !text.trim().is_empty();
                let has_images = !images.is_empty();
                let value = if has_text {
                    text
                } else if has_images {
                    "(see attached image)".to_owned()
                } else {
                    String::new()
                };
                let response = if result.is_error {
                    json!({"error": value})
                } else {
                    json!({"output": value})
                };
                let include_id = requires_tool_call_id(&model.id);
                let multimodal = has_images && supports_multimodal_function_response(&model.id);
                let mut function_response = json!({
                    "name": result.tool_name,
                    "response": response,
                });
                if multimodal {
                    function_response["parts"] =
                        Value::Array(images.iter().map(|image| inline_image(image)).collect());
                }
                if include_id {
                    function_response["id"] = json!(normalize_tool_call_id(&result.tool_call_id));
                }
                let part = json!({"functionResponse": function_response});
                let merged = contents.last_mut().is_some_and(|last| {
                    last["role"] == "user"
                        && last["parts"].as_array().is_some_and(|parts| {
                            parts.iter().any(|p| p.get("functionResponse").is_some())
                        })
                });
                if merged {
                    contents
                        .last_mut()
                        .and_then(|last| last["parts"].as_array_mut())
                        .expect("checked function response parts")
                        .push(part);
                } else {
                    contents.push(json!({"role": "user", "parts": [part]}));
                }
                if has_images && !supports_multimodal_function_response(&model.id) {
                    let mut parts = vec![json!({"text": "Tool result image:"})];
                    parts.extend(images.iter().map(|image| inline_image(image)));
                    contents.push(json!({"role": "user", "parts": parts}));
                }
            }
        }
    }
    Ok(contents)
}

fn wire_parameters(schema: &Value) -> Value {
    const TOP_LEVEL_COMBINATORS: [&str; 7] =
        ["allOf", "anyOf", "oneOf", "not", "if", "then", "else"];
    let mut wire = schema.clone();
    let Some(map) = wire.as_object_mut() else {
        return wire;
    };
    if !TOP_LEVEL_COMBINATORS
        .iter()
        .any(|key| map.contains_key(*key))
    {
        return wire;
    }
    let mut pending = vec![(schema, false)];
    let mut visited = HashSet::new();
    let mut alternatives = std::collections::BTreeMap::<&str, Vec<&Value>>::new();
    while let Some((node, predicate)) = pending.pop() {
        if !visited.insert((std::ptr::from_ref(node), predicate)) {
            continue;
        }
        if let Some(props) = node.get("properties").and_then(Value::as_object) {
            for (name, prop) in props {
                let seen = alternatives.entry(name).or_default();
                if !predicate && !seen.contains(&prop) {
                    seen.push(prop);
                }
            }
        }
        if let Some(target) = node
            .get("$ref")
            .and_then(Value::as_str)
            .and_then(|reference| reference.strip_prefix('#'))
            .and_then(|pointer| schema.pointer(pointer))
        {
            pending.push((target, predicate));
        }
        for key in ["else", "then", "if"] {
            if let Some(branch) = node.get(key) {
                pending.push((branch, predicate || key == "if"));
            }
        }
        for key in ["oneOf", "anyOf", "allOf"] {
            if let Some(branches) = node.get(key).and_then(Value::as_array) {
                pending.extend(branches.iter().rev().map(|branch| (branch, predicate)));
            }
        }
    }
    let map = wire.as_object_mut().expect("object checked");
    for key in TOP_LEVEL_COMBINATORS {
        map.remove(key);
    }
    if !alternatives.is_empty() {
        let properties = map
            .entry("properties")
            .or_insert_with(|| Value::Object(Map::new()));
        if let Some(properties) = properties.as_object_mut() {
            for (name, definitions) in alternatives {
                properties
                    .entry(name)
                    .or_insert_with(|| match definitions.as_slice() {
                        [] => json!({}),
                        [only] => (*only).clone(),
                        _ => json!({"anyOf": definitions}),
                    });
            }
        }
    }
    map.entry("type")
        .or_insert_with(|| Value::String("object".into()));
    wire
}

fn rewrite_const_as_enum(schema: &Value) -> Value {
    fn walk(schema: &Value, is_name_map: bool) -> Value {
        match schema {
            Value::Array(values) => {
                Value::Array(values.iter().map(|value| walk(value, false)).collect())
            }
            Value::Object(map) => {
                let mut out = Map::new();
                for (key, value) in map {
                    let is_subschema = matches!(
                        key.as_str(),
                        "additionalProperties"
                            | "unevaluatedProperties"
                            | "propertyNames"
                            | "items"
                            | "prefixItems"
                            | "additionalItems"
                            | "unevaluatedItems"
                            | "contains"
                            | "allOf"
                            | "anyOf"
                            | "oneOf"
                            | "not"
                            | "if"
                            | "then"
                            | "else"
                            | "contentSchema"
                    );
                    let is_property_map = matches!(
                        key.as_str(),
                        "properties"
                            | "patternProperties"
                            | "$defs"
                            | "definitions"
                            | "dependentSchemas"
                            | "dependencies"
                    );
                    if is_name_map {
                        out.insert(key.clone(), walk(value, false));
                    } else if is_property_map {
                        out.insert(key.clone(), walk(value, true));
                    } else if is_subschema {
                        out.insert(key.clone(), walk(value, false));
                    } else {
                        out.insert(key.clone(), value.clone());
                    }
                }
                if !is_name_map {
                    if let Some(Value::String(_) | Value::Number(_)) = out.get("const") {
                        if !out.contains_key("enum") {
                            let value = out.remove("const").expect("checked const");
                            out.insert("enum".into(), Value::Array(vec![value]));
                        }
                    }
                }
                Value::Object(out)
            }
            other => other.clone(),
        }
    }
    walk(schema, false)
}

const UNSUPPORTED_STRICT_SCHEMA_KEYS: &[&str] = &[
    "$ref",
    "$defs",
    "definitions",
    "allOf",
    "oneOf",
    "patternProperties",
    "dependentSchemas",
    "dependencies",
    "unevaluatedProperties",
    "propertyNames",
    "contains",
    "prefixItems",
    "not",
    "if",
    "then",
    "else",
];

fn schema_allows_null(schema: &Value) -> bool {
    let Some(obj) = schema.as_object() else {
        return false;
    };
    if let Some(schema_type) = obj.get("type") {
        match schema_type {
            Value::String(s) if s == "null" => return true,
            Value::Array(items) if items.iter().any(|v| v.as_str() == Some("null")) => return true,
            _ => {}
        }
    }
    if obj.get("const").is_some_and(Value::is_null) {
        return true;
    }
    if obj
        .get("enum")
        .and_then(Value::as_array)
        .is_some_and(|arr| arr.iter().any(Value::is_null))
    {
        return true;
    }
    obj.get("anyOf")
        .and_then(Value::as_array)
        .is_some_and(|arr| arr.iter().any(schema_allows_null))
}

fn is_structured_schema(schema: &Value) -> bool {
    let Some(obj) = schema.as_object() else {
        return false;
    };
    let is_type = |t: &str| match obj.get("type") {
        Some(Value::String(s)) => s == t,
        Some(Value::Array(items)) => items.iter().any(|v| v.as_str() == Some(t)),
        _ => false,
    };
    is_type("object")
        || is_type("array")
        || obj.contains_key("properties")
        || obj.contains_key("items")
}

fn make_strict_node(schema: &mut Value) -> Result<(), ()> {
    let obj = match schema.as_object_mut() {
        Some(obj) => obj,
        None => return Err(()),
    };
    for key in UNSUPPORTED_STRICT_SCHEMA_KEYS {
        if obj.contains_key(*key) {
            return Err(());
        }
    }
    if let Some(any_of) = obj.get_mut("anyOf") {
        let arr = any_of.as_array_mut().ok_or(())?;
        if arr.is_empty() {
            return Err(());
        }
        for variant in arr.iter_mut() {
            if is_structured_schema(variant) {
                return Err(());
            }
            make_strict_node(variant)?;
        }
    }
    if let Some(items) = obj.get_mut("items") {
        if items.is_array() {
            return Err(());
        }
        make_strict_node(items)?;
    }
    let is_object = matches!(obj.get("type"), Some(Value::String(s)) if s == "object");
    if obj.contains_key("properties") && !is_object {
        return Err(());
    }
    if !is_object {
        return Ok(());
    }
    if let Some(additional) = obj.get("additionalProperties") {
        if !matches!(additional, Value::Bool(false)) {
            return Err(());
        }
    }
    let required: BTreeSet<String> = obj
        .get("required")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    let Some(properties) = obj.get_mut("properties") else {
        obj.insert("required".into(), Value::Array(Vec::new()));
        obj.insert("additionalProperties".into(), Value::Bool(false));
        return Ok(());
    };
    let properties = properties.as_object_mut().ok_or(())?;
    let names: Vec<String> = properties.keys().cloned().collect();
    for name in &names {
        let property = properties.get_mut(name).expect("property exists");
        if !required.contains(name) && !schema_allows_null(property) {
            let original = property.clone();
            *property = json!({"anyOf": [original, {"type": "null"}]});
        }
        make_strict_node(property)?;
    }
    obj.insert(
        "required".into(),
        Value::Array(names.into_iter().map(Value::String).collect()),
    );
    obj.insert("additionalProperties".into(), Value::Bool(false));
    Ok(())
}

fn strict_tool_parameters(tool: &rpi_ai::Tool) -> Option<Value> {
    let mut cloned = tool.parameters.as_value().clone();
    make_strict_node(&mut cloned).ok()?;
    matches!(cloned.get("type"), Some(Value::String(s)) if s == "object").then_some(cloned)
}

/// Compute whether a model supports Gemini strict tool sampling.
pub fn supports_strict_mode(model: &Model) -> bool {
    if let Some(rpi_ai::model::StreamingProtocolCompat::Other(value)) = &model.compat {
        if let Some(value) = value.get("supportsStrictMode").and_then(Value::as_bool) {
            return value;
        }
    }
    gemini_major_version(&model.id).is_some_and(|major| major >= 3)
}
