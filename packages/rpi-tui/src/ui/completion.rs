use super::{editor_draft, safe_text};
use crossterm::event::{KeyCode, KeyEvent};
use rpi_tui::{Component, Container, Editor};
use serde_json::Value;
use std::sync::{Arc, Mutex};

struct Candidate {
    text: String,
    label: String,
    description: String,
    space: bool,
    directory: bool,
}

struct PopupRow(String);
impl Component for PopupRow {
    fn render(&self, width: usize) -> Vec<String> {
        let padding = usize::from(width > 1);
        let line = rpi_tui::truncate_to_width(&self.0, width - padding, "…");
        vec![format!("{}{line}", " ".repeat(padding))]
    }
    fn invalidate(&self) {}
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

struct Menu {
    draft: (String, usize),
    start: usize,
    end: usize,
    items: Vec<Candidate>,
    path: bool,
    command_name: bool,
    selected: usize,
    navigated: bool,
}

pub(super) struct Completion {
    pub slot: Arc<Container>,
    menu: Mutex<Option<Menu>>,
    accepted_command: Mutex<Option<(String, usize)>>,
    visible: usize,
}

impl Completion {
    pub fn new(visible: usize) -> Self {
        Self {
            slot: Arc::new(Container::new()),
            menu: Mutex::default(),
            accepted_command: Mutex::default(),
            visible: visible.clamp(1, 20),
        }
    }

    pub fn set_visible(&mut self, count: usize) {
        self.visible = count.clamp(1, 20);
        self.clear();
    }

    // The editor still publishes the completed draft to extensions. Do not
    // reopen the same slash popup automatically until the next edit.
    pub fn just_completed(&self, draft: &(String, usize)) -> bool {
        self.accepted_command.lock().unwrap().take().as_ref() == Some(draft)
    }

    pub fn clear(&self) -> bool {
        *self.menu.lock().unwrap() = None;
        *self.accepted_command.lock().unwrap() = None;
        if self.slot.get_children().is_empty() {
            return false;
        }
        self.slot.clear();
        true
    }

    pub fn show(&self, draft: (String, usize), reply: &Value) {
        let mut slot = self.menu.lock().unwrap();
        let previous = slot.take();
        let Some(start) = reply["start"].as_u64().and_then(|n| n.try_into().ok()) else {
            self.slot.clear();
            return;
        };
        let Some(end) = reply["end"].as_u64().and_then(|n| n.try_into().ok()) else {
            self.slot.clear();
            return;
        };
        if start > draft.1 || draft.1 > end || draft.0.get(start..end).is_none() {
            self.slot.clear();
            return;
        }
        let items: Vec<_> = reply["items"]
            .as_array()
            .into_iter()
            .flatten()
            .take(50)
            .filter_map(|item| {
                let text = item["text"].as_str()?;
                if text.contains(char::is_control) {
                    return None;
                }
                let single_line = |s: &str| safe_text(s).replace(['\n', '\t'], " ");
                Some(Candidate {
                    text: text.to_owned(),
                    label: single_line(item["label"].as_str().unwrap_or(text)),
                    description: single_line(item["description"].as_str().unwrap_or_default()),
                    space: item["space"] == true && item["directory"] != true,
                    directory: item["directory"] == true,
                })
            })
            .collect();
        if items.is_empty() {
            self.slot.clear();
            return;
        }
        let same = previous
            .as_ref()
            .filter(|old| old.draft == draft && old.start == start && old.end == end);
        let selected = same.map_or(0, |old| old.selected.min(items.len() - 1));
        let menu = Menu {
            draft,
            start,
            end,
            items,
            path: reply["path"] == true,
            command_name: reply["commandName"] == true,
            selected,
            navigated: same.is_some_and(|old| old.navigated),
        };
        self.paint(&menu);
        *slot = Some(menu);
    }

    fn paint(&self, menu: &Menu) {
        let first = menu
            .selected
            .saturating_sub(self.visible / 2)
            .min(menu.items.len().saturating_sub(self.visible));
        let c = rpi_tui::theme().colors;
        let mut rows: Vec<Arc<dyn Component>> = Vec::new();
        // Pad above narrowed results to keep the transcript stationary while
        // the user edits the same token. Closing the popup releases the space.
        let pad = self
            .slot
            .get_children()
            .len()
            .saturating_sub(menu.items.len().min(self.visible));
        if pad > 0 {
            rows.resize_with(pad, || Arc::new(PopupRow(String::new())));
        }
        for (i, item) in menu.items.iter().enumerate().skip(first).take(self.visible) {
            let (prefix, color) = if i == menu.selected {
                ("→ ", c.accent)
            } else {
                ("  ", c.muted)
            };
            rows.push(Arc::new(PopupRow(format!(
                "{prefix}{} {}",
                color.fg(&item.label),
                c.muted.fg(&item.description)
            ))));
        }
        self.slot.replace_children(rows);
    }

    pub fn key(&self, key: &KeyEvent, editor: &Editor) -> bool {
        let mut slot = self.menu.lock().unwrap();
        let Some(menu) = slot.as_mut() else {
            return false;
        };
        if editor_draft(editor) != menu.draft || !key.modifiers.is_empty() {
            *slot = None;
            self.slot.clear();
            return false;
        }
        match key.code {
            KeyCode::Up | KeyCode::Down => {
                let count = menu.items.len();
                menu.selected = (menu.selected
                    + if key.code == KeyCode::Up {
                        count - 1
                    } else {
                        1
                    })
                    % count;
                menu.navigated = true;
                self.paint(menu);
                true
            }
            KeyCode::Tab | KeyCode::Enter | KeyCode::Char('\r' | '\n') => {
                let enter = key.code != KeyCode::Tab;
                let slash = menu.start == 0 && menu.draft.0.starts_with('/');
                let argument = menu.draft.0.starts_with('/')
                    && menu.draft.0.find(char::is_whitespace) == Some(menu.start)
                    && menu.draft.1 > menu.start;
                let path = menu.path
                    && (menu.draft.0[..menu.start].ends_with('@')
                        || menu.draft.0[..menu.start].ends_with("@\""));
                // Tab can replace the token using its prefix. An implicit Enter
                // must still match the whole typed command before it can run it.
                let matches_typed_command = !menu.command_name
                    || menu.navigated
                    || rpi_tui::autocomplete::slash_command_rank(
                        menu.draft.0[..menu.end].trim_start_matches('/'),
                        menu.items[menu.selected].text.trim_start_matches('/'),
                    )
                    .is_some();
                if enter
                    && !((slash && matches_typed_command)
                        || argument
                        || (path
                            && (menu.navigated
                                || menu.items.len() == 1
                                || menu.items[menu.selected].directory)))
                {
                    *slot = None;
                    self.slot.clear();
                    return false;
                }
                let mut draft = menu.draft.0.clone();
                let Candidate {
                    text,
                    space: add_space,
                    directory,
                    ..
                } = &menu.items[menu.selected];
                let mut insert = text.clone();
                if argument && *add_space {
                    insert.insert(0, ' ');
                }
                if *add_space && !draft[menu.end..].starts_with(char::is_whitespace) {
                    insert.push(' ');
                }
                draft.replace_range(menu.start..menu.end, &insert);
                let cursor =
                    menu.start + insert.len() - usize::from(*directory && insert.ends_with('"'));
                let prefix = &draft[..cursor];
                let row = prefix.bytes().filter(|b| *b == b'\n').count();
                let col = prefix.rsplit('\n').next().unwrap_or_default().len();
                editor.set_text(&draft);
                editor.set_cursor(row, col);
                if menu.command_name && !enter {
                    *self.accepted_command.lock().unwrap() = Some((draft, cursor));
                }
                *slot = None;
                self.slot.clear();
                !(enter && slash)
            }
            KeyCode::Char(_) | KeyCode::Backspace | KeyCode::Delete => {
                *slot = None;
                // Keep the previous height until the next completion frame.
                let height = self.slot.get_children().len();
                self.slot.replace_children(
                    (0..height)
                        .map(|_| Arc::new(PopupRow(String::new())) as Arc<dyn Component>)
                        .collect(),
                );
                false
            }
            _ => {
                *slot = None;
                self.slot.clear();
                key.code == KeyCode::Esc
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::KeyModifiers;
    use serde_json::json;

    #[test]
    fn narrowing_results_stays_anchored_until_closed() {
        let popup = Completion::new(5);
        popup.show(
            ("/".into(), 1),
            &json!({"start":0,"end":1,"items":[{"text":"/model"},{"text":"/theme"}]}),
        );
        popup.show(
            ("/m".into(), 2),
            &json!({"start":0,"end":2,"items":[{"text":"/model"}]}),
        );
        let lines = popup.slot.render(20);
        assert_eq!(lines.len(), 2);
        assert!(lines[0].trim().is_empty());
        assert!(lines[1].contains("/model"));
        popup.clear();
        assert!(popup.slot.render(20).is_empty());
    }

    #[test]
    fn enter_accepts_the_highlighted_fuzzy_skill_and_submits_it() {
        let editor = Editor::simple();
        let completion = Completion::new(5);
        editor.set_text("/ctchk");
        editor.set_cursor(0, 6);
        let reply = json!({
            "start": 0, "end": 6, "commandName": true,
            "items": [{"text":"/skill:context-check", "space":false}]
        });
        completion.show(editor_draft(&editor), &reply);
        assert!(!completion.key(&KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &editor));
        assert_eq!(editor.get_text(), "/skill:context-check");

        editor.set_text("/ctchk");
        editor.set_cursor(0, 6);
        completion.show(editor_draft(&editor), &reply);
        assert!(completion.key(&KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE), &editor));
        let draft = editor_draft(&editor);
        assert_eq!(draft.0, "/skill:context-check");
        assert_eq!(draft.1, draft.0.len());
        assert!(completion.just_completed(&draft));
        assert!(!completion.just_completed(&draft));
    }

    #[test]
    fn tab_replaces_the_whole_command_term_without_touching_arguments() {
        let editor = Editor::simple();
        let completion = Completion::new(5);
        editor.set_text("/cle尾 keep");
        editor.set_cursor(0, 4);
        let reply = json!({
            "start": 0, "end": "/cle尾".len(), "commandName": true,
            "items": [{"text":"/clear", "space":true}]
        });

        completion.show(editor_draft(&editor), &reply);
        assert!(!completion.key(&KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &editor));
        assert_eq!(editor.get_text(), "/cle尾 keep");

        completion.show(editor_draft(&editor), &reply);
        assert!(completion.key(&KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE), &editor));
        assert_eq!(editor.get_text(), "/clear keep");
    }
}
