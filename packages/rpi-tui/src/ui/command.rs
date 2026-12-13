//! Native command continuations share the swapped editor slot. Their draft
//! is private to the dialog and survives unrelated session updates.
use super::*;
use rpi_tui::{DynamicBorder, Spacer};

impl Screen {
    pub(crate) fn command_dialog(
        &self,
        title: &str,
        value: &Value,
        selector: Option<&Arc<PickerView>>,
    ) {
        let mut question = self.question.lock().expect("question editor");
        if question.as_ref().is_some_and(|q| q.id == "command-dialog") {
            return;
        }
        if let Some(previous) = question.take() {
            previous.editor.focus(false);
        }
        self.dialog.clear();
        self.clear_completion();
        self.editor.set_focused(false);
        let initial = value["initialText"]
            .as_str()
            .or_else(|| value["text"].as_str())
            .map(safe_text);
        let placeholder = value["placeholder"].as_str().map(safe_text);
        let title = safe_text(title);
        let (editor, title, hint) = if let Some(view) = selector {
            (
                DialogEditor::Picker(view.clone()),
                rpi_tui::ansi::bold(&title),
                "↑↓ navigate · Enter select · Esc/Ctrl+C cancel",
            )
        } else if value["kind"] == "editor" {
            let editor = Arc::new(Editor::new(
                EditorOptions {
                    padding_x: 1,
                    autocomplete_max_visible: 0,
                    placeholder,
                    initial_text: initial,
                },
                EditorStyle {
                    prompt: "> ".into(),
                    placeholder: String::new(),
                },
                Arc::new(Keybindings::new()),
            ));
            (
                DialogEditor::Text(editor),
                title,
                "Enter submit · Shift+Enter newline · Esc/Ctrl+C cancel",
            )
        } else {
            let input = Arc::new(
                placeholder
                    .as_deref()
                    .map(rpi_tui::Input::with_placeholder)
                    .unwrap_or_default(),
            );
            if let Some(text) = initial {
                input.set_value(&text);
            }
            (
                DialogEditor::SingleLine(input),
                title,
                "Enter submit · Esc/Ctrl+C cancel",
            )
        };
        editor.focus(true);
        let colors = theme().colors;
        let frame = Arc::new(Container::new());
        frame.add_child(Arc::new(DynamicBorder::new()));
        frame.add_child(Arc::new(Spacer::new(1)));
        frame.add_child(Arc::new(Text::new(colors.accent.fg(&title), 1, 0)));
        frame.add_child(Arc::new(Spacer::new(1)));
        frame.add_child(editor.component());
        frame.add_child(Arc::new(Spacer::new(1)));
        frame.add_child(Arc::new(Text::new(colors.muted.fg(hint), 1, 0)));
        frame.add_child(Arc::new(Spacer::new(1)));
        frame.add_child(Arc::new(DynamicBorder::new()));
        self.editor_slot.replace_children(vec![frame]);
        self.terminal.set_focus(Some(editor.component()));
        *question = Some(Question {
            id: "command-dialog".into(),
            editor,
        });
        self.terminal.request_render(false);
    }

    pub(crate) fn command_markdown(&self, value: &Value) {
        if let Some(lines) = value["lines"].as_array() {
            let text = lines
                .iter()
                .filter_map(Value::as_str)
                .map(safe_text)
                .collect::<Vec<_>>()
                .join("\n");
            self.add_notice_row(Arc::new(Text::new(text, 0, 0)));
        } else if let Some(text) = value["text"].as_str() {
            let component = Arc::new(AssistantMessageComponent::default());
            component.update_blocks(&[AssistantBlock::Text(safe_text(text))]);
            self.add_notice_row(component);
        }
        self.terminal.request_render(false);
    }

    pub(crate) fn close_dialog(&self) {
        self.dialog.clear();
        let Some(previous) = self.question.lock().expect("question editor").take() else {
            return;
        };
        previous.editor.focus(false);
        self.editor_slot.replace_children(vec![self.editor.clone()]);
        self.terminal.set_focus(Some(self.editor.clone()));
        self.editor.set_focused(true);
        self.terminal.request_render(false);
    }
}
