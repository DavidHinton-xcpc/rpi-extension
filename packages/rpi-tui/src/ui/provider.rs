use super::{safe_text, DialogEditor, Question, Screen};
use crate::provider_auth::{Login, ProviderForm};
use rpi_tui::{
    Container, DynamicBorder, Focusable, Input, SelectItem, SelectList, Spacer, Text, TUI,
};
use std::sync::Arc;

enum Field<'a> {
    Text(&'a str, bool),
    Protocol,
    OAuth(&'a str),
    Waiting,
}

impl Screen {
    pub(crate) fn provider_login(&self, login: &Login) {
        match login {
            Login::Key(provider) => self.provider_frame(
                &format!("Login · {provider}"),
                &format!("API key for {provider}"),
                Field::Text("Paste API key, then press Enter", true),
                "Enter saves to auth.json · Esc cancels",
            ),
            Login::Interaction {
                provider,
                title,
                details,
            } => self.provider_frame(
                &format!("OAuth login · {provider}"),
                title,
                Field::OAuth(details),
                "Enter submits · Esc cancels this OAuth flow",
            ),
            Login::Waiting {
                provider, action, ..
            } => self.provider_frame(
                "Provider authentication",
                &action.status(provider),
                Field::Waiting,
                "OAuth is running · wait for the provider response",
            ),
        }
    }

    pub(crate) fn provider_form(&self, form: &ProviderForm) {
        let (title, question, placeholder) = form.prompt();
        let hint = if form.protocol() {
            "Enter selects · Esc cancels"
        } else {
            "Enter next · Esc cancels (empty Enter also cancels)"
        };
        self.provider_frame(
            &title,
            question,
            if form.protocol() {
                Field::Protocol
            } else {
                Field::Text(placeholder, form.masked())
            },
            hint,
        );
    }

    fn provider_frame(&self, title: &str, prompt: &str, field: Field<'_>, hint: &str) {
        let id = format!("provider:{title}");
        let mut question = self.question.lock().expect("question editor");
        if question.as_ref().is_some_and(|q| q.id == id) {
            return;
        }
        if let Some(previous) = question.take() {
            previous.editor.focus(false);
        }
        self.dialog.clear();
        self.clear_completion();
        self.editor.set_focused(false);
        let mut details = None;
        let editor = match field {
            Field::Protocol => {
                let choices = vec![
                    SelectItem::new("1", "OpenAI Completions")
                        .with_description("OpenAI Chat Completions 兼容接口"),
                    SelectItem::new("2", "Anthropic Messages")
                        .with_description("Anthropic Messages 兼容接口"),
                    SelectItem::new("3", "OpenAI Responses")
                        .with_description("OpenAI Responses 接口"),
                ];
                DialogEditor::Protocol(Arc::new(SelectList::new(choices, 3)))
            }
            Field::Waiting => DialogEditor::Waiting,
            Field::Text(placeholder, masked) => single_line(placeholder, masked),
            Field::OAuth(instructions) => {
                details = Some(instructions);
                single_line("Paste OAuth code or response", true)
            }
        };
        editor.focus(true);
        let frame = Arc::new(Container::new());
        frame.add_child(Arc::new(DynamicBorder::new()));
        frame.add_child(Arc::new(Spacer::new(1)));
        frame.add_child(Arc::new(Text::new(safe_text(title), 0, 0)));
        frame.add_child(Arc::new(Text::new(safe_text(prompt), 0, 0)));
        frame.add_child(Arc::new(Spacer::new(1)));
        if let Some(instructions) = details {
            frame.add_child(Arc::new(Text::new(safe_text(instructions), 0, 0)));
            frame.add_child(Arc::new(Spacer::new(1)));
        }
        frame.add_child(editor.component());
        frame.add_child(Arc::new(Spacer::new(1)));
        frame.add_child(Arc::new(Text::new(hint.to_owned(), 0, 0)));
        frame.add_child(Arc::new(Spacer::new(1)));
        frame.add_child(Arc::new(DynamicBorder::new()));
        self.editor_slot.replace_children(vec![frame]);
        self.terminal
            .set_focus((!matches!(editor, DialogEditor::Waiting)).then(|| editor.component()));
        *question = Some(Question { id, editor });
        self.terminal.request_render(false);
    }
}

fn single_line(placeholder: &str, masked: bool) -> DialogEditor {
    let input = Arc::new(Input::with_placeholder(placeholder));
    input.set_masked(masked);
    DialogEditor::SingleLine(input)
}

// Keep /login arguments in a separate, disposable editing buffer. Only the
// masked projection reaches the main editor, its undo stack, and the terminal.
impl Screen {
    pub(crate) fn entering_login(&self) -> bool {
        self.login_args.lock().unwrap().is_some()
    }

    fn paint_login(&self, field: &rpi_tui::Editor) {
        let value = field.get_text();
        let offset = field.cursor_position().1.min(value.len());
        let prefix = "/login ";
        self.editor
            .set_text(&format!("{prefix}{}", "*".repeat(value.chars().count())));
        self.editor
            .set_cursor(0, prefix.len() + value[..offset].chars().count());
        self.clear_completion();
    }

    pub(super) fn paste_login(&self, text: &str) -> bool {
        let mut buffer = self.login_args.lock().unwrap();
        if buffer.is_none() {
            let prefix = self.editor.get_text();
            if !"/login ".starts_with(prefix.trim_start())
                || self.editor.cursor_position() != (0, prefix.len())
            {
                return false;
            }
            if prefix.trim_start().is_empty() && !text.trim_start().starts_with("/login") {
                return false;
            }
            let line = format!("{prefix}{text}");
            let Some(args) = crate::provider_auth::login_args(&line) else {
                return false;
            };
            let field = rpi_tui::Editor::simple();
            super::set_editor_text_at_end(
                &field,
                &safe_text(args.trim_end()).replace(['\n', '\r'], " "),
            );
            *buffer = Some(field);
        } else if let Some(field) = buffer.as_ref() {
            field.insert(&safe_text(text.trim_end()).replace(['\n', '\r'], " "));
        }
        self.paint_login(buffer.as_ref().unwrap());
        self.terminal.request_render(false);
        true
    }

    pub(super) fn login_key(
        &self,
        key: crossterm::event::KeyEvent,
    ) -> Option<Option<super::Input>> {
        use crossterm::event::KeyCode;
        use rpi_tui::keybindings::keys;
        let mut buffer = self.login_args.lock().unwrap();
        if buffer.is_none() {
            if key.code != KeyCode::Char(' ') || !key.modifiers.is_empty() {
                return None;
            }
            let text = self.editor.get_text();
            if text.trim_start() != "/login" || self.editor.cursor_position() != (0, text.len()) {
                return None;
            }
            *buffer = Some(rpi_tui::Editor::simple());
        } else if self.bound(&key, keys::CLEAR) || self.bound(&key, keys::INTERRUPT) {
            buffer.take();
            self.editor.clear();
        } else if key.modifiers.is_empty()
            && matches!(key.code, KeyCode::Enter | KeyCode::Char('\n' | '\r'))
        {
            let text = format!("/login {}", buffer.take()?.get_text());
            self.editor.clear();
            self.terminal.request_render(false);
            return Some(Some(super::Input::Submit {
                text,
                follow_up: false,
            }));
        } else if let Some(field) = buffer.as_ref() {
            if key.code == KeyCode::Backspace && field.get_text().is_empty() {
                buffer.take();
                super::set_editor_text_at_end(&self.editor, "/login");
            } else if self.bound(&key, keys::PASTE_IMAGE) {
                #[cfg(any(target_os = "linux", target_os = "macos", windows))]
                if let Some(text) = self.clipboard(|c| c.get_text().ok()).flatten() {
                    field.insert(&safe_text(text.trim_end()).replace(['\n', '\r'], " "));
                }
            } else if !matches!(key.code, KeyCode::Enter | KeyCode::Char('\n' | '\r')) {
                field.handle_key(key);
            }
        }
        if let Some(field) = buffer.as_ref() {
            self.paint_login(field);
        }
        self.terminal.request_render(false);
        Some(None)
    }
}
