//! Attribute each visible segment once. No text, paths, call IDs or arguments survive collection.
use super::estimate;
use serde_json::Value;
use std::collections::HashMap;

#[derive(Clone, Copy, Default)]
pub(crate) struct Prompt {
    system: Option<u64>,
    skills: u64,
    memory: u64,
    project: u64,
    descriptions: u64,
}

impl Prompt {
    pub(crate) fn parse(text: &str) -> Self {
        let mut prompt = Self::default();
        let mut rest = text;
        let mut plain = 0;
        while !rest.is_empty() {
            // Consume the outer block, including any examples of nested tags in project files.
            let end = rest.find('\n').map_or(rest.len(), |i| i + 1);
            let line = rest[..end].trim_end();
            let block = match line {
                "<project_context>" => Some(("</project_context>", &mut prompt.project)),
                "<available_skills>" => Some(("</available_skills>", &mut prompt.skills)),
                _ => None,
            };
            if let Some((body, tail, close, target)) = block.and_then(|(close, target)| {
                rest.split_once(close)
                    .map(|(body, tail)| (body, tail, close, target))
            }) {
                *target += estimate(&rest[..body.len() + close.len()]);
                rest = tail;
                continue;
            }
            if line == "Available tools:" && rest[end..].starts_with("- ") {
                let mut len = end;
                for row in rest[end..].split_inclusive('\n') {
                    if !row.starts_with("- ") || !row.contains(" — ") {
                        break;
                    }
                    len += row.len();
                }
                if len > end {
                    prompt.descriptions += estimate(&rest[..len]);
                    rest = &rest[len..];
                    continue;
                }
            }
            if line.starts_with("[OptChat memory] ") {
                prompt.memory += estimate(&rest[..end]);
            } else {
                // A quarter-token accumulator avoids rounding every short line upwards.
                plain += units(&rest[..end]);
            }
            rest = &rest[end..];
        }
        prompt.system = Some(plain.div_ceil(4));
        prompt
    }
}

pub(crate) fn units(text: &str) -> u64 {
    text.chars().map(|c| if c.is_ascii() { 1 } else { 4 }).sum()
}

#[derive(Clone, Copy)]
enum ResultKind {
    Skill,
    File,
    Memory,
    Other,
}

fn result_kind(call: &Value, optchat: bool) -> ResultKind {
    let args = &call["arguments"];
    match call["name"].as_str() {
        Some("read" | "read_file") => {
            let name = args["path"]
                .as_str()
                .or_else(|| args["file_path"].as_str())
                .and_then(|s| s.rsplit(['/', '\\']).next());
            match name {
                Some("SKILL.md") => ResultKind::Skill,
                Some("MEMORY.md") => ResultKind::Memory,
                _ => ResultKind::File,
            }
        }
        Some("zoom") if optchat && args["id"].is_u64() => ResultKind::Memory,
        Some("search") if optchat && args["text"].is_string() => ResultKind::Memory,
        _ => ResultKind::Other,
    }
}

#[derive(Default)]
pub(crate) struct Composition {
    prompt: Prompt,
    user: u64,
    assistant: u64,
    files: u64,
    results: u64,
    calls: u64,
    definitions: Option<u64>,
    pub turns: u64,
    pub tool_results: u64,
    pub skipped: u64,
}

impl Composition {
    pub(crate) fn collect(prompt: Prompt, messages: &[Value], tools: &Value) -> Self {
        let mut parts = Self {
            prompt,
            ..Self::default()
        };
        // Only a complete schema array is evidence of serialized tool definitions.
        if let Some(tools) = tools.as_array().filter(|tools| {
            tools.iter().all(|tool| {
                let schema = tool.get("function").unwrap_or(tool);
                schema["name"].is_string()
                    && (schema["parameters"].is_object() || schema["input_schema"].is_object())
            })
        }) {
            parts.definitions = Some(tools.iter().map(|tool| estimate(&tool.to_string())).sum());
        }
        let mut kinds = HashMap::new();
        for msg in messages {
            let role = msg["role"].as_str();
            let target = match role {
                Some("user") => {
                    parts.turns += 1;
                    &mut parts.user
                }
                Some("assistant") => &mut parts.assistant,
                Some("toolResult") => {
                    parts.tool_results += 1;
                    let name = msg["toolName"].as_str();
                    let kind = msg["toolCallId"]
                        .as_str()
                        .and_then(|id| kinds.remove(&(id, name)));
                    match kind {
                        Some(ResultKind::Skill) => &mut parts.prompt.skills,
                        Some(ResultKind::Memory) => &mut parts.prompt.memory,
                        _ if matches!(name, Some("read" | "read_file")) => &mut parts.files,
                        _ => &mut parts.results,
                    }
                }
                _ => {
                    parts.skipped += 1;
                    continue;
                }
            };
            let mut invoked = 0;
            let mut add_text = |text: &str| {
                if role == Some("user")
                    && text.starts_with("<skill name=\"")
                    && text
                        .lines()
                        .next()
                        .is_some_and(|s| s.contains("\" location=\""))
                    && text.contains("</skill>")
                {
                    let (body, tail) = text.split_once("</skill>").expect("checked above");
                    invoked += estimate(&text[..body.len() + "</skill>".len()]);
                    *target += estimate(tail);
                } else {
                    *target += estimate(text);
                }
            };
            match &msg["content"] {
                Value::String(text) => add_text(text),
                Value::Array(blocks) => {
                    for block in blocks {
                        match block["type"].as_str() {
                            Some("text") if block["text"].is_string() => {
                                add_text(block["text"].as_str().unwrap_or_default())
                            }
                            Some("toolCall") if role == Some("assistant") => {
                                let name = block["name"].as_str();
                                if let Some(id) = block["id"].as_str() {
                                    kinds.insert((id, name), result_kind(block, prompt.memory > 0));
                                }
                                parts.calls += estimate(name.unwrap_or_default());
                                if let Some(args) = block.get("arguments") {
                                    parts.calls += estimate(&args.to_string());
                                }
                            }
                            _ => parts.skipped += 1,
                        }
                    }
                }
                _ => parts.skipped += 1,
            }
            parts.prompt.skills += invoked;
        }
        parts
    }

    pub(crate) fn estimates(&self) -> Value {
        serde_json::json!({"system":self.prompt.system, "project":self.prompt.project,
            "skills":self.prompt.skills, "memory":self.prompt.memory,
            "toolDescriptions":self.prompt.descriptions, "toolDefinitions":self.definitions,
            "user":self.user, "assistant":self.assistant, "fileReads":self.files,
            "toolResults":self.results, "toolCalls":self.calls})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn marked_blocks_are_exclusive_and_retrieval_requires_provenance() {
        let prompt = Prompt::parse(
            "base\nAvailable tools:\n- read  — read files\n\n<project_context>\n<available_skills>example</available_skills>\n</project_context>\n<available_skills>\n  <skill>catalog</skill>\n</available_skills>\n[OptChat memory] pointer",
        );
        assert_eq!(
            prompt.skills,
            estimate("<available_skills>\n  <skill>catalog</skill>\n</available_skills>")
        );
        assert_eq!(prompt.system, Some(2));
        assert!(prompt.descriptions > 0 && prompt.project > 0 && prompt.memory > 0);
        let wrapped = "<skill name=\"a\" location=\"b\">private</skill>";
        let rows = json!([
            {"role":"user","content":format!("{wrapped}\n\nok")},
            {"role":"assistant","content":[
                {"type":"toolCall","name":"read","id":"a","arguments":{"path":"/private/SKILL.md"}},
                {"type":"toolCall","name":"search","id":"b","arguments":{"text":"private"}},
                {"type":"toolCall","name":"zoom","id":"c","arguments":{"id":2}}]},
            {"role":"toolResult","toolName":"search","toolCallId":"b","content":"abcd"},
            {"role":"toolResult","toolName":"read","toolCallId":"a","content":"技能"},
            {"role":"toolResult","toolName":"zoom","toolCallId":"c","content":"记忆"},
            {"role":"toolResult","toolName":"search","toolCallId":"other","content":"test"}]);
        let rows = rows.as_array().unwrap();
        let summary = Composition::collect(prompt, rows, &Value::Null).estimates();
        assert_eq!(summary["user"], 1);
        assert_eq!(summary["skills"], prompt.skills + estimate(wrapped) + 2);
        assert_eq!(summary["memory"], prompt.memory + 3);
        assert_eq!(summary["fileReads"], 0);
        assert_eq!(summary["toolResults"], 1);
        assert!(summary["toolDefinitions"].is_null());
        assert!(!summary.to_string().contains("private"));
        let other = Composition::collect(Prompt::default(), rows, &json!(["read"])).estimates();
        assert_eq!(other["memory"], 0);
        assert!(other["toolDefinitions"].is_null());
    }

    #[test]
    fn schemas_are_independent_of_calls_and_descriptions() {
        let defs = json!([{"name":"a","description":"demo","parameters":{"type":"object"}},
            {"type":"function","function":{"name":"b","parameters":{}}}]);
        let summary = Composition::collect(Prompt::default(), &[], &defs).estimates();
        assert_eq!(
            summary["toolDefinitions"],
            defs.as_array()
                .unwrap()
                .iter()
                .map(|d| estimate(&d.to_string()))
                .sum::<u64>()
        );
        assert_eq!(summary["toolCalls"], 0);
        assert_eq!(summary["toolDescriptions"], 0);
        assert_eq!(
            Composition::collect(Prompt::default(), &[], &json!([])).estimates()["toolDefinitions"],
            0
        );
    }
}
