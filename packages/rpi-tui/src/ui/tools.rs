use std::sync::Arc;

use rpi_tui::{
    bash_execution::{BashExecutionComponent, BashTruncation},
    Container, ToolExecutionComponent,
};
use serde_json::Value;

use super::{images::ImageBudget, safe_text};

enum Card {
    Bash(Arc<BashExecutionComponent>),
    Tool(Arc<ToolExecutionComponent>),
}

pub(super) struct ToolRow {
    name: String,
    slot: Arc<Container>,
    card: Card,
    output: Arc<Container>,
    pub(super) finished: bool,
    blocks: String,
    presentation: Option<String>,
}

impl ToolRow {
    pub(super) fn preview_name(block: &Value) -> Option<&str> {
        let name = block["name"].as_str()?.trim();
        if name.is_empty() || super::task_role(Some(name)).is_some() {
            return None;
        }
        if name == "bash" && block["arguments"]["command"].as_str()?.trim().is_empty() {
            return None;
        }
        Some(name)
    }

    pub(super) fn remove_from(self, rows: &Container) {
        let slot: Arc<dyn rpi_tui::Component> = self.slot;
        rows.remove_child(&slot);
    }

    pub(super) fn new(rows: &Container, name: &str, args: &str, expanded: bool) -> Self {
        let row = Arc::new(Container::new());
        rows.add_child(row.clone());
        let output = Arc::new(Container::new());
        let card = if name == "bash" {
            let panel = Arc::new(BashExecutionComponent::new(""));
            row.add_child(panel.clone());
            Card::Bash(panel)
        } else {
            let panel = Arc::new(ToolExecutionComponent::new(&safe_text(name), ""));
            if is_ask_user_tool(name) {
                panel.set_display_title("ASK USER");
            }
            panel.set_running();
            row.add_child(panel.clone());
            Card::Tool(panel)
        };
        let tool = Self {
            name: name.to_owned(),
            slot: row.clone(),
            card,
            output: output.clone(),
            finished: false,
            presentation: None,
            blocks: String::new(),
        };
        tool.set_args(args);
        tool.set_expanded(expanded);
        row.add_child(output);
        tool
    }

    /// A committed native tool result uses the ordinary history component,
    /// including for bash. Keep the live card in its slot until settlement so
    /// partial output, edit previews and timing remain visible during a run.
    pub(super) fn history(
        rows: &Container,
        live: Option<Self>,
        message: &Value,
        args: &str,
        expanded: bool,
        show_images: bool,
    ) -> Arc<ToolExecutionComponent> {
        let name = message["toolName"].as_str().unwrap_or("Tool");
        let presentation = live
            .as_ref()
            .filter(|row| row.name == name)
            .and_then(|row| row.presentation.clone());
        let blocks = live
            .as_ref()
            .filter(|row| row.name == name)
            .map(|row| row.blocks.clone())
            .unwrap_or_default();
        let slot = live.map(|row| row.slot).unwrap_or_else(|| {
            let slot = Arc::new(Container::new());
            rows.add_child(slot.clone());
            slot
        });
        let args = if is_ask_user_tool(name) {
            question_history_args(args)
        } else {
            safe_text(args)
        };
        let card = Arc::new(ToolExecutionComponent::new(&safe_text(name), &args));
        if let Some(title) = presentation {
            card.set_display_title(title);
        }
        card.set_expanded(expanded);
        let mut images = ImageBudget::default();
        let mut output: Vec<Arc<dyn rpi_tui::Component>> = vec![card.clone()];
        if !blocks.is_empty() {
            output.push(Arc::new(rpi_tui::Text::new(blocks, 1, 0)));
        }
        let content = &message["content"];
        let mut text = Vec::new();
        if let Some(plain) = content.as_str() {
            text.push(plain)
        }
        for block in content.as_array().into_iter().flatten() {
            match block["type"].as_str() {
                Some("text") => text.extend(block["text"].as_str()),
                Some("image") => output.push(images.component(block, show_images)),
                _ => {}
            }
        }
        card.set_result(&safe_text(&text.join("\n")), message["isError"] == true);
        card.set_result_markdown(message["details"]["markdown"] == true);
        slot.replace_children(output);
        card
    }

    pub(super) fn present(&mut self, event: &Value) {
        let Card::Tool(card) = &self.card else { return };
        if self.finished || is_ask_user_tool(&self.name) || event["toolName"] != self.name {
            return;
        }
        let spec = &event["toolPresentation"];
        let slot = if event["type"] == "tool_execution_start" {
            "call"
        } else {
            "result"
        };
        if spec["version"] != 1
            || spec["slot"] != slot
            || !matches!(spec["shell"].as_str(), Some("default" | "self"))
        {
            return;
        }
        let valid = |s: &str| {
            !s.chars().any(|c| {
                c.is_control() || matches!(c,'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
            })
        };
        let Some(label) = spec["label"]
            .as_str()
            .filter(|s| valid(s) && !s.trim().is_empty() && s.len() <= 96)
        else {
            return;
        };
        let Some(fields) = spec["fields"].as_array().filter(|f| f.len() <= 4) else {
            return;
        };
        let mut summary = safe_text(label);
        for field in fields {
            let Some(key) = field["name"].as_str().filter(|s| valid(s) && s.len() <= 48) else {
                return;
            };
            let Some(value) = field["value"]
                .as_str()
                .filter(|s| valid(s) && s.len() <= 640)
            else {
                return;
            };
            summary.push_str(&format!("  {}={}", safe_text(key), safe_text(value)));
        }
        let name = safe_text(&self.name);
        let title = if spec["shell"] == "self" {
            format!("{summary} [{name}]")
        } else {
            format!("{name} · {summary}")
        };
        card.set_display_title(&title);
        self.presentation = Some(title);
        if slot == "result" {
            self.blocks = super::tool_blocks::display(&spec["blocks"]);
        }
    }

    pub(super) fn set_expanded(&self, expanded: bool) {
        match &self.card {
            Card::Tool(card) => card.set_expanded(expanded),
            Card::Bash(card) => card.set_expanded(expanded),
        }
    }

    pub(super) fn set_args(&self, args: &str) {
        let parsed = || serde_json::from_str::<Value>(args).unwrap_or_default();
        match &self.card {
            Card::Bash(card) => {
                if let Some(command) = parsed()["command"].as_str() {
                    card.set_command(&safe_text(command));
                }
            }
            Card::Tool(card) if is_ask_user_tool(&self.name) => {
                card.set_args(&safe_text(&ask_user_args_display(&parsed())))
            }
            Card::Tool(card) => {
                if self.name == "read" {
                    if let Some(path) = parsed()["path"].as_str() {
                        let mut parts = path.rsplit(['/', '\\']);
                        if parts
                            .next()
                            .is_some_and(|file| file.eq_ignore_ascii_case("SKILL.md"))
                        {
                            if let Some(skill) = parts.next().filter(|s| !s.is_empty()) {
                                card.set_skill_name(safe_text(skill));
                            }
                        }
                    }
                }
                card.set_args(args);
            }
        }
    }

    pub(super) fn result(
        &mut self,
        content: &Value,
        finished: bool,
        details: &Value,
        width: usize,
        error: bool,
        show_images: bool,
    ) {
        let mut text = String::new();
        let mut rows = Vec::new();
        let mut images = ImageBudget::default();
        if let Some(plain) = content.as_str() {
            text = safe_text(plain);
        }
        for block in content.as_array().into_iter().flatten() {
            match block["type"].as_str() {
                Some("text") => {
                    if let Some(part) = block["text"].as_str() {
                        if !text.is_empty() {
                            text.push('\n');
                        }
                        text.push_str(&safe_text(part));
                    }
                }
                Some("image") => rows.push(images.component(block, show_images)),
                _ => {}
            }
        }
        match &self.card {
            Card::Bash(card) => {
                if let Some(command) = details["command"].as_str() {
                    card.set_command(&safe_text(command))
                }
                if !text.is_empty() {
                    card.append_output(&text)
                }
                if finished {
                    let code = details["exitCode"]
                        .as_i64()
                        .and_then(|n| i32::try_from(n).ok())
                        .unwrap_or(i32::from(error));
                    card.set_complete(
                        Some(code),
                        details["cancelled"] == true,
                        BashTruncation {
                            truncated: details["truncation"]["truncated"] == true
                                || details["truncated"] == true,
                            full_output_path: details["full_output_path"]
                                .as_str()
                                .or_else(|| details["fullOutputPath"].as_str())
                                .map(safe_text),
                        },
                    );
                }
            }
            Card::Tool(card) => {
                let question = is_ask_user_tool(&self.name);
                if finished && question && text.trim().is_empty() && !error {
                    text = "Answer recorded.".into()
                }
                if finished || !text.is_empty() {
                    card.set_result_markdown(!question && details["markdown"] == true);
                    card.set_result(&text, error);
                    if !finished && !question {
                        card.set_running()
                    }
                }
                if self.name == "edit" {
                    if let Some(diff) = details["diff"].as_str().filter(|s| !s.is_empty()) {
                        card.set_diff(rpi_tui::diff::render_diff(&safe_text(diff), width));
                    }
                }
            }
        }
        if !self.blocks.is_empty() {
            rows.push(
                Arc::new(rpi_tui::Text::new(&self.blocks, 1, 0)) as Arc<dyn rpi_tui::Component>
            );
        }
        self.finished = finished;
        self.output.replace_children(rows);
    }
}

pub(super) fn safe_excerpt(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return safe_text(text);
    }
    let mut end = limit;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", safe_text(&text[..end]))
}

// Keep the native question display separate from the transport payload.
fn is_ask_user_tool(tool_name: &str) -> bool {
    matches!(tool_name, "ask_user" | "ask_user_question")
}

// The ordinary history component expects JSON, including when expanded.
// Only pass display fields. Never fall back to the raw transport payload.
fn question_history_args(args: &str) -> String {
    let Ok(value) = serde_json::from_str::<Value>(args) else {
        return String::new();
    };
    let mut fields = question_fields(&value);
    if let Some(questions) = value["questions"].as_array() {
        let questions = questions
            .iter()
            .map(|q| format!("{{{}}}", question_fields(q).join(",")))
            .collect::<Vec<_>>()
            .join(",");
        fields.push(format!(r#""questions":[{questions}]"#));
    }
    safe_text(&format!("{{{}}}", fields.join(",")))
}

fn question_fields(value: &Value) -> Vec<String> {
    let mut fields = Vec::new();
    for key in [
        "type", "id", "header", "question", "summary", "context", "suggest",
    ] {
        if value[key].is_string() {
            fields.push(format!(r#""{key}":{}"#, value[key]));
        }
    }
    for key in ["allowMultiple", "allowFreeform"] {
        if value[key].is_boolean() {
            fields.push(format!(r#""{key}":{}"#, value[key]));
        }
    }
    if let Some(options) = value["options"].as_array() {
        let titles: Vec<_> = options
            .iter()
            .filter_map(|option| option.as_str().or_else(|| option["title"].as_str()))
            .collect();
        fields.push(format!(r#""options":{}"#, serde_json::json!(titles)));
    }
    fields
}

/// Render ask_user tool-call ARGUMENTS as a readable question. The raw
/// transport JSON must never leak into the transcript.
fn ask_user_args_display(args: &Value) -> String {
    if args.is_null() {
        return String::new();
    }
    if let Some(summary) = args
        .get("summary")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
    {
        return format!("Confirmation requested: {summary}");
    }

    let mut lines: Vec<String> = Vec::new();
    let questions: Vec<&Value> = args
        .get("questions")
        .and_then(Value::as_array)
        .filter(|items| !items.is_empty())
        .map(|items| items.iter().collect())
        .unwrap_or_else(|| vec![args]);

    for question in questions {
        let prompt = question
            .get("question")
            .and_then(Value::as_str)
            .or_else(|| args.get("question").and_then(Value::as_str))
            .map(str::trim)
            .unwrap_or_default();
        if prompt.is_empty() {
            continue;
        }
        if let Some(header) = question
            .get("header")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
        {
            lines.push(format!("{header}: {prompt}"));
        } else {
            lines.push(prompt.to_string());
        }
        let context = question
            .get("context")
            .and_then(Value::as_str)
            .or_else(|| args.get("context").and_then(Value::as_str))
            .map(str::trim)
            .filter(|text| !text.is_empty());
        if let Some(context) = context {
            lines.push(format!("  {context}"));
        }
        let options = question
            .get("options")
            .and_then(Value::as_array)
            .or_else(|| args.get("options").and_then(Value::as_array));
        if let Some(options) = options {
            let labels: Vec<String> = options
                .iter()
                .filter_map(|option| {
                    option
                        .get("title")
                        .and_then(Value::as_str)
                        .or_else(|| option.as_str())
                        .map(str::trim)
                        .filter(|label| !label.is_empty())
                        .map(str::to_string)
                })
                .collect();
            if !labels.is_empty() {
                lines.push(format!("Choices: {}", labels.join(", ")));
            }
        }
        if let Some(suggest) = question
            .get("suggest")
            .and_then(Value::as_str)
            .or_else(|| args.get("suggest").and_then(Value::as_str))
            .map(str::trim)
            .filter(|text| !text.is_empty())
        {
            lines.push(format!("Suggestions: {suggest}"));
        }
    }

    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use rpi_tui::Component;
    use serde_json::json;

    #[test]
    fn native_presentation_retains_identity_and_output_across_settlement() {
        let rows = Container::new();
        let mut row = ToolRow::new(&rows, "echo", "{}", true);
        let call = json!({"type":"tool_execution_start","toolName":"echo","toolPresentation":{"version":1,"shell":"self","slot":"call","label":"Echo input","fields":[{"name":"text","value":"hello"}]}});
        row.present(&call);
        let view = rows.render(120).join("\n");
        assert!(
            view.contains("Echo input") && view.contains("hello") && view.contains("echo"),
            "{view}"
        );
        row.present(&json!({"type":"tool_execution_end","toolName":"echo","toolPresentation":{"version":1,"shell":"default","slot":"result","label":"Echo reply","fields":[]}}));
        let message = json!({"role":"toolResult","toolName":"echo","isError":true,"content":"authoritative failure"});
        ToolRow::history(&rows, Some(row), &message, "{}", true, false);
        let view = rows.render(120).join("\n");
        assert!(
            view.contains("Echo reply")
                && view.contains("authoritative failure")
                && view.contains("echo"),
            "{view}"
        );
    }

    #[test]
    fn preview_waits_for_bash_and_leaves_state_panels_to_their_own_renderer() {
        for name in [
            "",
            "  ",
            "todo",
            "plan_mode_start",
            "plan_mode_complete",
            "bash",
        ] {
            assert!(ToolRow::preview_name(&json!({"name":name,"arguments":{}})).is_none());
        }
        let bash = json!({"name":"bash","arguments":{"command":"echo ready"}});
        assert_eq!(ToolRow::preview_name(&bash), Some("bash"));
        assert_eq!(ToolRow::preview_name(&json!({"name":"read"})), Some("read"));
    }

    #[test]
    fn bash_snapshots_replace_output_and_keep_the_command() {
        let rows = Container::new();
        let mut row = ToolRow::new(&rows, "bash", r#"{"command":"echo test"}"#, true);
        row.result(&json!("one"), false, &Value::Null, 80, false, false);
        row.result(
            &json!("one two"),
            true,
            &json!({"exitCode":0}),
            80,
            false,
            false,
        );
        let Card::Bash(card) = row.card else { panic!() };
        assert_eq!(card.get_output(), "one two");
        assert!(rpi_tui::strip_ansi(&rows.render(80).join("\n")).contains("echo test"));
    }

    #[test]
    fn settled_bash_replaces_stream_in_place_and_expands_as_history() {
        let rows = Container::new();
        let args = r#"{"command":"echo test"}"#;
        let mut live = ToolRow::new(&rows, "bash", args, false);
        live.result(&json!("partial"), false, &Value::Null, 80, false, false);
        rows.add_child(Arc::new(rpi_tui::Text::new("later".to_owned(), 0, 0)));
        let message = json!({"toolName":"bash","content":[{"type":"text","text":"result"}]});
        let card = ToolRow::history(&rows, Some(live), &message, args, false, false);
        let text = rpi_tui::strip_ansi(&rows.render(80).join("\n"));
        assert!(text.contains("✓ bash echo test ▸"), "{text}");
        assert!(!text.contains("partial"));
        assert!(text.find("result").unwrap() < text.find("later").unwrap());
        card.set_expanded(true);
        let expanded = rpi_tui::strip_ansi(&rows.render(80).join("\n"));
        assert!(expanded.contains("args: command=echo test"), "{expanded}");
    }

    #[test]
    fn nested_question_history_excludes_transport_values() {
        let args = json!({"questions":[{"id":"choice", "question":"Choose", "private":"hidden",
            "options":[{"title":"One", "value":"hidden"}], "allowMultiple":true}],
            "requestId":"hidden"});
        let display = question_history_args(&args.to_string());
        assert_eq!(
            display,
            r#"{"questions":[{"id":"choice","question":"Choose","allowMultiple":true,"options":["One"]}]}"#
        );
    }

    #[test]
    fn questions_show_choices_without_the_raw_payload() {
        let args =
            json!({"question":"Choose one","private":"hidden","options":[{"title":"Yes"},"No"]});
        let rows = Container::new();
        let _row = ToolRow::new(&rows, "ask_user", &args.to_string(), true);
        let text = rpi_tui::strip_ansi(&rows.render(100).join("\n"));
        assert!(
            text.contains("ASK USER") && text.contains("Choices: Yes, No"),
            "{text}"
        );
        assert!(!text.contains("hidden"));
        let history = Container::new();
        let message = json!({"toolName":"ask_user","content":"Yes"});
        ToolRow::history(&history, None, &message, &args.to_string(), true, false);
        let text = rpi_tui::strip_ansi(&history.render(100).join("\n"));
        assert!(text.contains(r#"✓ ask_user "Choose one""#), "{text}");
        assert!(text.contains(r#"options=["Yes","No"]"#), "{text}");
        assert!(!text.contains("hidden"));
    }
}
