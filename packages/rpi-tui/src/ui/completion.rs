use super::{editor_draft, safe_text};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use rpi_tui::{Component, Container, Editor};
use serde_json::Value;
use std::sync::{Arc, Mutex};

struct Candidate {
    live_id: Option<String>,
    text: String,
    label: String,
    description: String,
    space: bool,
    directory: bool,
    matches_token: bool,
}

// The first frame owns the full replacement span and the safe implicit
// matches. The second supplies the native display order for this prefix.
pub(crate) fn merge_path_candidates(frame: &mut Value, mut prefix: Value) {
    if prefix["path"] != true || prefix["start"] != frame["start"] {
        return;
    }
    let (Some(whole), Some(items)) = (frame["items"].as_array(), prefix["items"].as_array_mut())
    else {
        return;
    };
    for item in items.iter_mut().filter(|v| v.is_object()) {
        item["matchesToken"] = Value::Bool(whole.iter().any(|row| row["text"] == item["text"]));
    }
    frame["items"] = prefix["items"].take();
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
    live_arguments: bool,
    selected: usize,
    navigated: bool,
    selection_lost: bool,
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

    /// A menu is up: Tab and Enter belong to it, never to the ghost.
    pub fn is_visible(&self) -> bool {
        self.menu.lock().unwrap().is_some()
    }

    pub fn show(&self, draft: (String, usize), reply: &Value) {
        self.prepare(draft, reply);
        if let Some(menu) = self.menu.lock().unwrap().as_ref() {
            self.paint(menu);
        }
    }

    // Key-driven lookups may be consumed immediately. Do not resize the
    // dock to show a menu between the lookup and the accepting key.
    pub fn prepare(&self, draft: (String, usize), reply: &Value) {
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
                    live_id: item["liveCommandId"].as_str().map(str::to_owned),
                    text: text.to_owned(),
                    label: single_line(item["label"].as_str().unwrap_or(text)),
                    description: single_line(item["description"].as_str().unwrap_or_default()),
                    space: item["space"] == true && item["directory"] != true,
                    directory: item["directory"] == true,
                    matches_token: item["matchesToken"] != false,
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
        // A catalog refresh can move a row or replace it under the same name.
        // Never reinterpret the previously highlighted index as another action.
        let previous_choice = same.filter(|old| old.command_name && reply["commandName"] == true);
        let retained = previous_choice.and_then(|old| {
            let choice = &old.items[old.selected];
            items
                .iter()
                .position(|item| item.text == choice.text && item.live_id == choice.live_id)
        });
        let selection_lost =
            previous_choice.is_some_and(|old| old.selection_lost || retained.is_none());
        let selected =
            retained.unwrap_or_else(|| same.map_or(0, |old| old.selected.min(items.len() - 1)));
        let menu = Menu {
            draft,
            start,
            end,
            items,
            path: reply["path"] == true,
            command_name: reply["commandName"] == true,
            live_arguments: reply["liveArguments"] == true,
            selected,
            navigated: !selection_lost && same.is_some_and(|old| old.navigated),
            selection_lost,
        };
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
            let (prefix, color) = if !menu.selection_lost && i == menu.selected {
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

    fn navigation(key: &KeyEvent) -> Option<isize> {
        match (key.code, key.modifiers) {
            (KeyCode::Up, KeyModifiers::NONE) | (KeyCode::Char('p'), KeyModifiers::ALT) => Some(-1),
            (KeyCode::Down, KeyModifiers::NONE) | (KeyCode::Char('n'), KeyModifiers::ALT) => {
                Some(1)
            }
            _ => None,
        }
    }

    // A single input burst may contain both the prefix and the key that
    // accepts it, before the periodic editor publication paints a popup.
    pub fn needs_lookup(&self, key: &KeyEvent, editor: &Editor) -> bool {
        let enter = key.modifiers.is_empty()
            && matches!(key.code, KeyCode::Enter | KeyCode::Char('\r' | '\n'));
        if !enter && Self::navigation(key).is_none() {
            return false;
        }
        let draft = editor_draft(editor);
        let Some(prefix) = draft.0.get(..draft.1) else {
            return false;
        };
        (prefix.starts_with('/') || prefix.contains('@'))
            && draft.0.len() <= 65_536
            && !self
                .menu
                .lock()
                .unwrap()
                .as_ref()
                .is_some_and(|m| m.draft == draft)
    }

    pub fn key(&self, key: &KeyEvent, editor: &Editor) -> bool {
        let mut slot = self.menu.lock().unwrap();
        let Some(menu) = slot.as_mut() else {
            return false;
        };
        let direction = Self::navigation(key);
        if editor_draft(editor) != menu.draft || (!key.modifiers.is_empty() && direction.is_none())
        {
            *slot = None;
            // Keep the painted rows until the matching completion frame
            // arrives: this branch also fires when the previous frame is
            // still in flight (a fast typist sends the next key first),
            // and blanking here reintroduces the per-key flicker.
            return false;
        }
        let before = &menu.draft.0[..menu.start];
        let path = menu.path && (before.ends_with('@') || before.ends_with("@\""));
        let slash = !menu.path
            && menu.start == 0
            && menu.draft.0.starts_with('/')
            && !menu.draft.0[..menu.draft.1].contains(char::is_whitespace);
        let argument = menu.live_arguments
            || !menu.path
                && menu.draft.0.starts_with('/')
                && menu.draft.0.find(char::is_whitespace) == Some(menu.start)
                && menu.draft.1 > menu.start;
        if let Some(delta) = direction {
            if !(path || slash || argument) {
                return false;
            }
            menu.selected = if menu.selection_lost {
                0
            } else {
                menu.selected
                    .saturating_add_signed(delta)
                    .min(menu.items.len() - 1)
            };
            menu.selection_lost = false;
            menu.navigated = true;
            self.paint(menu);
            return true;
        }
        match key.code {
            KeyCode::Tab | KeyCode::Enter | KeyCode::Char('\r' | '\n') => {
                if menu.selection_lost {
                    menu.selection_lost = false;
                    menu.selected = 0;
                    self.paint(menu);
                    return true;
                }
                let enter = key.code != KeyCode::Tab;
                if menu.path
                    && !menu.items[menu.selected].matches_token
                    && !(enter && menu.navigated)
                {
                    if !enter {
                        self.paint(menu);
                        return true;
                    }
                    *slot = None;
                    self.slot.clear();
                    return false;
                }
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
                // Tab can insert a first argument at the end of the
                // command, before a space or an argument span exists.
                if !menu.path
                    && *add_space
                    && !*directory
                    && !before.is_empty()
                    && !before.ends_with(char::is_whitespace)
                {
                    insert.insert(0, ' ');
                }
                let suffix = &draft[menu.end..];
                let mut cursor =
                    menu.start + insert.len() - usize::from(*directory && insert.ends_with('"'));
                // The native path provider returns a closing quote. Reuse a
                // quote already in the draft, keeping directories editable.
                if menu.path && insert.ends_with('"') && suffix.starts_with('"') {
                    insert.pop();
                }
                if *add_space {
                    if menu.path && !suffix.is_empty() {
                        // Move past an existing separator instead of adding
                        // a gap before the following text or punctuation.
                        if !suffix.starts_with('"') && suffix.is_char_boundary(1) {
                            cursor += 1;
                        }
                    } else if !suffix.starts_with(char::is_whitespace) {
                        insert.push(' ');
                        cursor += 1;
                    }
                }
                draft.replace_range(menu.start..menu.end, &insert);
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
                // Keep the painted popup until the matching completion frame
                // arrives: blanking and repainting every row on each edit is
                // the flicker the native panel holds steady against. The next
                // `show`/`prepare` either re-labels these rows in place or
                // clears the slot when the menu really closes.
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
    use serde_json::json;

    #[test]
    fn refreshed_commands_follow_the_same_row_and_refuse_a_replacement() {
        let editor = Editor::simple();
        editor.set_text("/t");
        editor.set_cursor(0, 2);
        let popup = Completion::new(5);
        let frame = |rows: Vec<(&str, &str)>| json!({"start":0,"end":2,"commandName":true,"items":rows.into_iter().map(|(text,id)|json!({"text":text,"liveCommandId":id})).collect::<Vec<_>>()});
        let show = |rows| popup.show(editor_draft(&editor), &frame(rows));
        show(vec![("/todo-0", "1"), ("/todo-1", "2"), ("/todo-2", "3")]);
        assert!(popup.key(&KeyEvent::new(KeyCode::Down, KeyModifiers::NONE), &editor));
        show(vec![("/todo-1", "2"), ("/todo-2", "3")]);
        assert_eq!(popup.menu.lock().unwrap().as_ref().unwrap().selected, 0);
        show(vec![("/todo-1", "4"), ("/todo-2", "3")]);
        assert!(popup.key(&KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &editor));
        assert_eq!(editor.get_text(), "/t");
    }

    #[test]
    fn lookup_only_defers_uncached_explicit_completion_keys() {
        let popup = Completion::new(5);
        let editor = Editor::simple();
        let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
        let next = KeyEvent::new(KeyCode::Char('n'), KeyModifiers::ALT);
        for text in ["ordinary prompt", "/mod", "看下 @中文"] {
            editor.set_text(text);
            editor.set_cursor(0, text.len());
            assert_eq!(
                popup.needs_lookup(&enter, &editor),
                text != "ordinary prompt"
            );
            assert_eq!(
                popup.needs_lookup(&next, &editor),
                text != "ordinary prompt"
            );
            assert!(!popup.needs_lookup(&KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT), &editor));
        }
        let draft = editor_draft(&editor);
        popup.prepare(
            draft.clone(),
            &json!({"start":"看下 @".len(),"end":draft.1,
            "path":true,"items":[{"text":"中文示例.md"}]}),
        );
        assert!(popup.slot.render(80).is_empty());
        assert!(!popup.needs_lookup(&enter, &editor));
        assert!(popup.key(&enter, &editor));
        assert_eq!(editor.get_text(), "看下 @中文示例.md");
    }

    #[test]
    fn mid_path_navigation_can_override_a_suffix_but_tab_cannot() {
        let editor = Editor::simple();
        let menu = Completion::new(5);
        let text = "查 @中文x keep";
        let draft = (text.to_owned(), "查 @中文".len());
        editor.set_text(text);
        editor.set_cursor(0, draft.1);
        let mut frame = json!({"path":true, "start":"查 @".len(), "end":draft.1+1,
                               "items":[{"text":"中文x.md"}]});
        let prefix = json!({"path":true, "start":"查 @".len(), "end":draft.1,
                            "items":[{"text":"中文x.md"},{"text":"中文示例.md"}]});
        merge_path_candidates(&mut frame, prefix);
        menu.show(draft.clone(), &frame);
        let key = |code| menu.key(&KeyEvent::new(code, KeyModifiers::NONE), &editor);
        assert!(key(KeyCode::Down));
        assert!(key(KeyCode::Tab));
        assert_eq!(editor_draft(&editor), draft);
        assert!(key(KeyCode::Enter));
        assert_eq!(editor.get_text(), "查 @中文示例.md keep");

        editor.set_text(text);
        editor.set_cursor(0, draft.1);
        menu.show(draft, &frame);
        assert!(key(KeyCode::Tab));
        assert_eq!(editor.get_text(), "查 @中文x.md keep");
    }

    #[test]
    fn path_completion_keeps_closing_quotes_and_text_after_the_token() {
        let editor = Editor::simple();
        let menu = Completion::new(5);
        for (left, suffix, item, expected, cursor) in [
            (
                r#"@"xy"#,
                "\" keep",
                "xyz.txt\"",
                "@\"xyz.txt\" keep",
                "@\"xyz.txt\"",
            ),
            ("@xy", " keep", "xyz.txt", "@xyz.txt keep", "@xyz.txt "),
            ("@xy", "）后文", "xyz.txt", "@xyz.txt）后文", "@xyz.txt"),
        ] {
            editor.set_text(&format!("{left}{suffix}"));
            editor.set_cursor(0, left.len());
            menu.show(
                editor_draft(&editor),
                &json!({
                    "path":true, "start":left.len()-2, "end":left.len(),
                    "items":[{"text":item, "space":true}]
                }),
            );
            assert!(menu.key(&KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &editor));
            assert_eq!(editor_draft(&editor), (expected.to_string(), cursor.len()));
        }
    }

    #[test]
    fn typing_in_a_slash_draft_keeps_the_painted_menu_until_the_next_frame() {
        let editor = Editor::simple();
        let completion = Completion::new(5);
        editor.set_text("/");
        editor.set_cursor(0, 1);
        completion.show(
            editor_draft(&editor),
            &json!({"start":0,"end":1,"items":[{"text":"/model"},{"text":"/theme"}]}),
        );
        assert_eq!(completion.slot.render(40).len(), 2);
        // The editor has not consumed the key yet; the popup must keep its
        // rows for this frame instead of blanking them out before redraw.
        assert!(!completion.key(
            &KeyEvent::new(KeyCode::Char('m'), KeyModifiers::NONE),
            &editor
        ));
        let lines = completion.slot.render(40);
        assert_eq!(lines.len(), 2);
        assert!(
            lines.iter().any(|line| line.contains("/model")),
            "{lines:?}"
        );
        assert!(
            lines.iter().any(|line| line.contains("/theme")),
            "{lines:?}"
        );
    }

    #[test]
    fn a_key_that_arrives_before_the_previous_frame_keeps_the_painted_menu() {
        // A fast typist sends the next key before the completion frame for
        // the previous one arrives: the editor already holds the new draft
        // while the painted menu still shows the previous candidates.
        let editor = Editor::simple();
        let completion = Completion::new(5);
        editor.set_text("/");
        editor.set_cursor(0, 1);
        completion.show(
            editor_draft(&editor),
            &json!({"start":0,"end":1,"items":[{"text":"/model"},{"text":"/theme"}]}),
        );
        assert!(!completion.key(
            &KeyEvent::new(KeyCode::Char('m'), KeyModifiers::NONE),
            &editor
        ));
        editor.set_text("/m");
        editor.set_cursor(0, 2);
        assert!(!completion.key(
            &KeyEvent::new(KeyCode::Char('o'), KeyModifiers::NONE),
            &editor
        ));
        let lines = completion.slot.render(40);
        assert_eq!(lines.len(), 2);
        assert!(
            lines.iter().any(|line| line.contains("/model")),
            "painted rows were blanked: {lines:?}"
        );
    }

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
    fn tab_separates_the_first_argument_at_a_command_boundary() {
        let editor = Editor::simple();
        let completion = Completion::new(5);
        let reply = json!({
            "start": 4, "end": 4, "items": [{"text":"apmprod@h", "space":true}]
        });
        editor.set_text("/msg");
        editor.set_cursor(0, 4);
        completion.show(editor_draft(&editor), &reply);
        assert!(!completion.key(&KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &editor));
        assert_eq!(editor.get_text(), "/msg");
        completion.show(editor_draft(&editor), &reply);
        assert!(completion.key(&KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE), &editor));
        let expected = "/msg apmprod@h ";
        assert_eq!(editor_draft(&editor), (expected.to_owned(), expected.len()));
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
