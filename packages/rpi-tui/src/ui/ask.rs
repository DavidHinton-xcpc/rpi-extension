//! Native ask_user frame. Option indices cross the presentation boundary;
//! extcore validates the answer against the original, unmodified RPC titles.
use super::{safe_text, DialogEditor, Question, Screen};
use crossterm::event::{KeyCode, KeyEvent};
use rpi_tui::{
    Component, Container, DynamicBorder, Focusable, Input, Markdown, SelectItem, SelectList,
    Spacer, Text, TUI,
};
use serde_json::Value;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

pub(super) struct Answer {
    frame: Container,
    list: SelectList,
    input: Input,
    freeform: AtomicBool,
    comment: bool,
}

impl Answer {
    fn new(ui: &Value) -> Self {
        let header = ui["header"].as_str().filter(|v| !v.is_empty());
        let question = ["question", "summary", "title"]
            .iter()
            .find_map(|k| ui[*k].as_str())
            .unwrap_or("Input requested");
        let frame = Container::new();
        frame.add_child(Arc::new(DynamicBorder::new()));
        frame.add_child(Arc::new(Spacer::new(1)));
        let title = |text: &str, bold: bool| {
            let text = safe_text(text);
            let text = if bold { format!("**{text}**") } else { text };
            frame.add_child(Arc::new(Markdown::new(text, 1, 0)));
        };
        if let Some(header) = header {
            title(header, true);
        }
        if !question.trim().is_empty() {
            title(question, header.is_none());
        }
        if let Some(ctx) = ui["context"].as_str().filter(|v| !v.is_empty()) {
            title(ctx, false);
        }
        frame.add_child(Arc::new(Spacer::new(1)));

        let multi = ui["allowMultiple"] == true;
        let mut items: Vec<_> = rpi_extcore::dialogs::titles(ui)
            .unwrap_or_default()
            .into_iter()
            .enumerate()
            .map(|(i, title)| {
                let row =
                    SelectItem::new(&(i + 1).to_string(), &crate::options_picker::clean(title));
                match ui["options"][i]["description"].as_str() {
                    Some(desc) => row.with_description(&crate::options_picker::clean(desc)),
                    None => row,
                }
            })
            .collect();
        let freeform = items.is_empty() || ui["kind"] == "input";
        if !freeform && !multi && ui["allowFreeform"] == true {
            items.push(SelectItem::new("other", "Type another answer…"));
        }
        let placeholder = safe_text(ui["suggest"].as_str().unwrap_or("Type your answer…"));
        Self {
            frame,
            list: if multi {
                SelectList::new_multi(items, 10)
            } else {
                SelectList::new(items, 10)
            },
            input: Input::with_placeholder(&placeholder),
            freeform: AtomicBool::new(freeform),
            comment: ui["allowComment"] == true && !freeform,
        }
    }

    fn typing(&self) -> bool {
        self.freeform.load(Ordering::Relaxed) || !self.input.get_value().is_empty()
    }

    pub(super) fn focus(&self, focused: bool) {
        self.input.set_focused(focused)
    }
    pub(super) fn clear(&self) {
        self.input.clear()
    }
    pub(super) fn paste(&self, text: &str) {
        self.input.handle_paste(text)
    }
    pub(super) fn key(&self, key: KeyEvent) {
        if self.typing() {
            self.input.handle_key(key);
        } else if self.comment && key.code == KeyCode::Char('|') {
            self.input.set_value(&format!("{} | ", self.value()));
        } else if matches!(key.code,KeyCode::Char(ch) if ch!=' ')
            && !key
                .modifiers
                .contains(crossterm::event::KeyModifiers::CONTROL)
        {
            // Preserve typed numbers and comma-separated answers.
            self.input.handle_key(key);
        } else {
            self.list.handle_key(key);
        }
    }

    pub(super) fn open_freeform(&self) -> bool {
        if !self.typing()
            && self
                .list
                .get_selected_item()
                .is_some_and(|item| item.value == "other")
        {
            self.freeform.store(true, Ordering::Relaxed);
            return true;
        }
        false
    }

    pub(super) fn value(&self) -> String {
        if self.typing() {
            return self.input.get_value();
        }
        let mut items = self.list.get_selected_items();
        if items.is_empty() {
            items.extend(self.list.get_selected_item())
        }
        items
            .into_iter()
            .map(|item| item.value)
            .collect::<Vec<_>>()
            .join(",")
    }
}

impl Component for Answer {
    fn render(&self, width: usize) -> Vec<String> {
        let mut lines = self.frame.render(width);
        let hint = if self.typing() {
            lines.extend(self.input.render(width));
            "Enter submit · Esc cancel"
        } else {
            lines.extend(self.list.render(width));
            if self.list.is_multi_select() {
                "Space toggle · Enter submit · Esc cancel"
            } else {
                "Enter select · Esc cancel"
            }
        };
        let hint = if self.comment {
            format!("{hint} · | comment")
        } else {
            hint.into()
        };
        lines.extend(Spacer::new(1).render(width));
        lines.extend(Text::new(rpi_tui::theme().colors.muted.fg(&hint), 1, 0).render(width));
        lines.extend(Spacer::new(1).render(width));
        lines.extend(DynamicBorder::new().render(width));
        lines
    }
    fn invalidate(&self) {
        self.frame.invalidate();
        self.list.invalidate();
        self.input.invalidate();
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

impl Screen {
    pub(crate) fn ask(&self, id: &str, ui: &Value) {
        let mut question = self.question.lock().expect("question editor");
        if question
            .as_ref()
            .is_some_and(|q| q.id == id && matches!(q.editor, DialogEditor::Ask(_)))
        {
            return;
        }
        if let Some(previous) = question.take() {
            previous.editor.focus(false);
        }
        self.dialog.clear();
        self.clear_completion();
        self.editor.set_focused(false);
        let answer = Arc::new(Answer::new(ui));
        answer.focus(true);
        self.editor_slot.replace_children(vec![answer.clone()]);
        self.terminal.set_focus(Some(answer.clone()));
        *question = Some(Question {
            id: id.into(),
            editor: DialogEditor::Ask(answer),
        });
        self.terminal.request_render(false);
    }

    pub(crate) fn freeform_answer(&self) -> bool {
        matches!(self.question.lock().expect("question editor").as_ref().map(|q|&q.editor),Some(DialogEditor::Ask(answer)) if answer.freeform.load(Ordering::Relaxed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn answers_use_source_order_and_a_separate_freeform_input() {
        let ask =
            Answer::new(&json!({"question":"Pick","options":["a","b","c"],"allowMultiple":true}));
        let key = |code| KeyEvent::new(code, crossterm::event::KeyModifiers::NONE);
        ask.key(key(KeyCode::Up));
        ask.key(key(KeyCode::Char(' ')));
        ask.key(key(KeyCode::Down));
        ask.key(key(KeyCode::Char(' ')));
        assert_eq!(ask.value(), "1,3");
        let ask = Answer::new(&json!({"question":"Pick","options":["a"],"allowFreeform":true}));
        ask.key(key(KeyCode::Down));
        assert!(ask.open_freeform());
        ask.paste("1");
        assert_eq!(ask.value(), "1");
        assert!(!ask.open_freeform());
    }
}
