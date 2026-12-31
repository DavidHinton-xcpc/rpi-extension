//! Terminal presentation and input. Native session state lives in extcore.

mod ask;
mod assistant;
mod brand;
mod command;
mod completion;
pub(crate) use completion::merge_path_candidates;
mod document;
mod file_theme;
mod help;
mod images;
mod keybindings;
mod layout;
mod markdown;
mod panels;
mod pointer;
mod provider;
mod side;
mod tidy;
pub(crate) use tidy::Counts as ToolCounts;
mod tool_blocks;
mod tools;
mod welcome;
#[cfg(any(windows, test))]
mod windows_paste;

use std::collections::{HashMap, VecDeque};
use std::io::{self, IsTerminal};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use base64::{engine::general_purpose::STANDARD, Engine};
use crossterm::event::{
    self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent,
    MouseEventKind,
};
use rpi_tui::{
    bash_execution::BashExecutionComponent,
    component::RenderedDocument,
    keybindings::keys,
    program_status::{ProgramState, ProgramStatus, ReplyFilter},
    theme, AltScreenSearch, AssistantBlock, AssistantMessageComponent, Component, Container,
    Editor, EditorOptions, EditorStyle, Focusable, KeybindingId, Keybindings, ProcessTerminal,
    ScrollView, SearchBar, StackChild, StackEntry, Text, TuiAltScreen, VStack, TUI,
};
use serde_json::Value;

use crate::appearance::{resolve_theme, themes, Preferences, ThemeChoice};
use crate::options_picker::PickerView;
use crate::session_menu::SessionMenu;
use assistant::AssistantRow;
use images::{ImageBudget, StagedImages};
use pointer::TranscriptOrigin;
use tools::{safe_excerpt, ToolRow};

pub enum Input {
    Submit { text: String, follow_up: bool },
    Interrupt,
    Escape,
    History(HistoryStep),
    Dequeue,
    Shortcut(Shortcut),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum HistoryStep {
    Older,
    Newer,
    Latest,
}

#[derive(Clone, Copy)]
pub(crate) enum Shortcut {
    Model {
        backwards: bool,
    },
    Thinking,
    CompleteCommand,
    ResolveCompletion(KeyEvent),
    ExtensionKey(KeyEvent),
    ChooseModel,
    BrowsePage {
        older: bool,
    },
    ExternalEditor,
    ToggleToolOutputs,
    ToggleThinkingVisibility,
    Copy,
    Exit,
    #[cfg(unix)]
    Suspend,
}

pub(crate) struct Draft {
    text: String,
    attachments: StagedImages,
}

impl Draft {
    pub fn from_reclaimed(value: &Value) -> Result<Self, String> {
        let text = value["text"]
            .as_str()
            .ok_or("Reclaimed draft has no text")?;
        let images = value["images"]
            .as_array()
            .ok_or("Reclaimed draft has no image list")?;
        Ok(Self {
            text: text.to_owned(),
            attachments: StagedImages::from_reclaimed(images)?,
        })
    }
}

struct StartupLogo;

impl Component for StartupLogo {
    fn render(&self, width: usize) -> Vec<String> {
        brand::lockup(width)
    }

    fn invalidate(&self) {}

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

/// A command's transient rows retire together when the native run settles.
/// Never mark committed custom messages, even when styled like a notice.
struct NoticeRow(Arc<dyn Component>);

impl Component for NoticeRow {
    fn render(&self, width: usize) -> Vec<String> {
        self.0.render(width)
    }
    fn invalidate(&self) {
        self.0.invalidate();
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

// The pre-session picker has no chat pane, footer or text-input caret.
// It shares the same selection and filter as the in-session /session menu.
struct ResumeFilter(Arc<PickerView>);
impl Component for ResumeFilter {
    fn render(&self, width: usize) -> Vec<String> {
        Text::new(format!("  Filter: {}", safe_text(&self.0.query())), 0, 0).render(width)
    }
    fn invalidate(&self) {}
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

struct GhostEditor {
    editor: Arc<Editor>,
    ghost: Arc<Mutex<Option<String>>>,
    padding_x: usize,
}

impl Component for GhostEditor {
    fn render(&self, width: usize) -> Vec<String> {
        let mut lines = self.editor.render(width);
        let ghost = self.ghost.lock().ok().and_then(|guard| guard.clone());
        let Some(raw) = ghost else {
            return lines;
        };
        if raw.is_empty() || !self.editor.get_expanded_text().is_empty() {
            return lines;
        }
        let Some(line) = lines.get_mut(1) else {
            return lines;
        };
        let max_width = width.saturating_sub(self.padding_x + 2);
        let mut text = format!("{raw}  (Tab)");
        while rpi_tui::visible_width(&text) > max_width && !text.is_empty() {
            text.pop();
        }
        if text.is_empty() {
            return lines;
        }
        let marker = rpi_tui::CURSOR_MARKER;
        let insert_at = line
            .find(marker)
            .map(|pos| pos + marker.len())
            .unwrap_or_else(|| {
                let prefix_spaces = line.chars().take_while(|ch| *ch == ' ').count();
                let offset_chars = self.padding_x.min(prefix_spaces);
                line.char_indices()
                    .nth(offset_chars)
                    .map(|(idx, _)| idx)
                    .unwrap_or(line.len())
            });
        let (before, after) = line.split_at(insert_at);
        let ghost_width = rpi_tui::visible_width(&text);
        let trailing = after.chars().rev().take_while(|ch| *ch == ' ').count();
        let trim = ghost_width.min(trailing);
        let styled = format!("\x1b[2m{text}\x1b[22m");
        *line = format!("{before}{styled}{}", &after[..after.len() - trim]);
        lines
    }

    fn invalidate(&self) {
        self.editor.invalidate();
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

#[derive(Clone)]
pub(crate) struct GhostHandle {
    ghost: Arc<Mutex<Option<String>>>,
    terminal: Arc<TuiAltScreen>,
    editor: Arc<Editor>,
}

impl GhostHandle {
    pub(crate) fn set(&self, text: Option<String>) {
        // Never install a ghost over an existing draft: if the user is already
        // typing, the late suggestion is simply dropped.
        if text.is_some() && !self.editor.get_expanded_text().is_empty() {
            return;
        }
        let next = text
            .map(|value| safe_text(&value))
            .filter(|value| !value.trim().is_empty());
        let changed = {
            let mut ghost = self
                .ghost
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            if *ghost == next {
                false
            } else {
                *ghost = next;
                true
            }
        };
        if changed {
            self.terminal.request_render(false);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PressPhase {
    Down,
    Dragging(u16, u16),
    Paused(u16, u16),
}

struct MousePress {
    down: MouseEvent,
    origin: TranscriptOrigin,
    // Retain the press frame without pausing output or follow-end. Only a
    // confirmed drag needs a stable document for native selection geometry.
    rows: Option<Arc<RenderedDocument>>,
    top: usize,
    height: usize,
    following: bool,
    phase: PressPhase,
    region: Option<String>,
    last_event: std::time::Instant,
}

pub struct Screen {
    fullscreen: bool,
    active_theme: Mutex<file_theme::Active>,
    discover_themes: bool,
    launch_theme: Option<String>,
    theme_choices: Vec<ThemeChoice>,
    editor_padding: usize,
    verbose: bool,
    show_images: AtomicBool,
    hide_thinking: AtomicBool,
    tool_outputs_expanded: bool,
    auto_copy: AtomicBool,
    terminal_progress: bool,
    terminal: Arc<TuiAltScreen>,
    session_layout: Arc<rpi_tui::HStack>,
    side: Mutex<side::Side>,
    editor: Arc<Editor>,
    ghost: Arc<Mutex<Option<String>>>,
    bindings: Arc<Keybindings>,
    prompt_recall: Mutex<PromptRecall>,
    login_args: Mutex<Option<Editor>>,
    submissions: mpsc::Receiver<String>,
    input: Option<TerminalInput>,
    input_wake: Arc<tokio::sync::Notify>,
    header: Arc<Container>,
    setup: Arc<Container>,
    updates: Arc<Container>,
    update_hint: Arc<Container>,
    tidy_feedback: Arc<Container>,
    rows: Arc<Container>,
    transcript: Arc<tidy::Transcript>,
    mouse_press: Mutex<Option<MousePress>>,
    selected_text: Mutex<Option<String>>,
    durable_notice: Arc<Container>,
    has_notices: AtomicBool,
    search: AltScreenSearch,
    search_pending: AtomicBool,
    completion: completion::Completion,
    panels: Mutex<panels::Panels>,
    document: Arc<document::Document>,
    shortcut_names: Mutex<std::collections::HashSet<String>>,
    claimed_keys: Mutex<std::collections::HashSet<KeyCode>>,
    replay_key: Mutex<Option<KeyEvent>>,
    key_sequence: AtomicUsize,
    search_bar: Arc<SearchBar>,
    pending: Arc<Container>,
    status: Arc<Container>,
    title: Mutex<Option<&'static str>>,
    footer: Arc<crate::footer::Footer>,
    dialog: Arc<Container>,
    editor_slot: Arc<Container>,
    question: Mutex<Option<Question>>,
    attachments: Mutex<StagedImages>,
    attachment_status: Arc<Container>,
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    clipboard: Mutex<Option<arboard::Clipboard>>,
    user_shell: Option<Arc<BashExecutionComponent>>,
    assistant: Option<usize>,
    assistants: Vec<Arc<AssistantRow>>,
    tools: HashMap<String, ToolRow>,
    state_cards: HashMap<&'static str, Arc<rpi_tui::ToolExecutionComponent>>,
    tool_args: HashMap<String, String>,
}

#[derive(Default)]
struct PromptRecall {
    entries: VecDeque<String>,
    position: Option<usize>,
    draft: Option<(String, usize, usize)>,
}

impl PromptRecall {
    fn stop_browsing(&mut self) {
        self.position = None;
        self.draft = None;
    }

    fn remember(&mut self, text: &str) {
        self.stop_browsing();
        let text = text.trim();
        if !text.is_empty()
            && !text.starts_with('/')
            && self.entries.front().is_none_or(|last| last != text)
        {
            self.entries.push_front(text.to_owned());
            self.entries.truncate(100);
        }
    }

    fn navigate(&mut self, editor: &Editor, older: bool) -> bool {
        if self.entries.is_empty() {
            return false;
        }
        let (row, column) = editor.cursor_position();
        let line_count = editor.line_count();
        if line_count > 1 && (if older { row > 0 } else { row + 1 < line_count }) {
            return false;
        }
        if older {
            let next = if let Some(position) = self.position {
                position + 1
            } else {
                let text = editor.get_expanded_text();
                if line_count == 1 && !text.is_empty() {
                    return false;
                }
                self.draft = Some((text, row, column));
                0
            };
            if let Some(text) = self.entries.get(next) {
                self.position = Some(next);
                set_editor_text_at_end(editor, text);
            }
        } else {
            match self.position {
                Some(0) => {
                    if let Some((text, row, column)) = self.draft.take() {
                        editor.set_text(&text);
                        editor.set_cursor(row, column);
                    }
                    self.position = None;
                }
                Some(position) => {
                    self.position = Some(position - 1);
                    set_editor_text_at_end(editor, &self.entries[position - 1]);
                }
                None => return false,
            }
        }
        true
    }
}

fn set_editor_text_at_end(editor: &Editor, text: &str) {
    editor.set_text(text);
    let row = editor.line_count() - 1;
    let column = text.rsplit('\n').next().unwrap_or_default().len();
    editor.set_cursor(row, column);
}

fn editor_draft(editor: &Editor) -> (String, usize) {
    let text = editor.get_text();
    let (row, column) = editor.cursor_position();
    let line_offset: usize = text.split_inclusive('\n').take(row).map(str::len).sum();
    (text, line_offset + column)
}

struct Question {
    id: String,
    editor: DialogEditor,
}

enum DialogEditor {
    Ask(Arc<ask::Answer>),
    Picker(Arc<PickerView>),
    Text(Arc<Editor>),
    SingleLine(Arc<rpi_tui::Input>),
    // Native provider forms hand Ctrl+C to the field and only Esc
    // cancels. Extension inputs and selection lists accept both.
    ProviderField(Arc<rpi_tui::Input>),
    Protocol(Arc<rpi_tui::SelectList>),
    Waiting,
}

impl DialogEditor {
    fn component(&self) -> Arc<dyn Component> {
        match self {
            Self::Picker(view) => view.component(),
            Self::Text(editor) => editor.clone(),
            Self::SingleLine(editor) | Self::ProviderField(editor) => editor.clone(),
            Self::Protocol(list) => list.clone(),
            Self::Waiting => Arc::new(Text::new("Please wait…", 0, 0)),
            Self::Ask(answer) => answer.clone(),
        }
    }

    fn focus(&self, focused: bool) {
        match self {
            Self::Picker(view) => view.focus(focused),
            Self::Text(editor) => editor.set_focused(focused),
            Self::SingleLine(editor) | Self::ProviderField(editor) => editor.set_focused(focused),
            Self::Protocol(_) | Self::Waiting => {}
            Self::Ask(answer) => answer.focus(focused),
        }
    }

    fn value(&self) -> String {
        match self {
            Self::Picker(_) | Self::Waiting => String::new(),
            Self::Text(editor) => editor.get_expanded_text(),
            Self::SingleLine(editor) | Self::ProviderField(editor) => editor.get_value(),
            Self::Protocol(list) => list
                .get_selected_item()
                .map(|item| item.value)
                .unwrap_or_default(),
            Self::Ask(answer) => answer.value(),
        }
    }

    fn clear(&self) {
        match self {
            Self::Picker(_) => {}
            Self::Text(editor) => editor.set_text(""),
            Self::SingleLine(editor) | Self::ProviderField(editor) => editor.clear(),
            Self::Protocol(_) | Self::Waiting => {}
            Self::Ask(answer) => answer.clear(),
        }
    }

    fn key(&self, terminal: &TuiAltScreen, key: crossterm::event::KeyEvent) {
        match self {
            // Filtering changes the height of the dock. Keep the query and
            // its result list stable between layout measurement and paint.
            Self::Picker(view) => terminal.update_components(|| view.key(key)),
            Self::Text(editor) => {
                editor.handle_key(key);
            }
            Self::SingleLine(editor) | Self::ProviderField(editor) => editor.handle_key(key),
            Self::Waiting => {}
            Self::Protocol(list) => match key.code {
                KeyCode::Char(number @ '1'..='3') => {
                    list.set_selected_index((number as usize) - ('1' as usize))
                }
                _ => list.handle_key(key),
            },
            Self::Ask(answer) => answer.key(key),
        }
    }

    fn paste(&self, terminal: &TuiAltScreen, text: &str) {
        let text = safe_text(text);
        match self {
            Self::Picker(view) => terminal.update_components(|| view.paste(&text)),
            Self::Text(editor) => editor.handle_paste(&text),
            Self::SingleLine(editor) | Self::ProviderField(editor) => editor.handle_paste(&text),
            Self::Protocol(_) | Self::Waiting => {}
            Self::Ask(answer) => answer.paste(&text),
        }
    }
}

fn error_row(text: &str) -> Arc<Text> {
    let color = theme().colors.error;
    let mut text = safe_text(text);
    if let Some((end, _)) = text.char_indices().nth(16 * 1024) {
        text.truncate(end);
        text.push('…');
    }
    let message = format!("  {} {}", color.fg("✗"), color.fg(&text));
    Arc::new(Text::new(message, 1, 0))
}

/// Run-level elapsed label: `1h 2m`, `1m 15s`, `12s` or `840ms`.
fn format_run_elapsed(elapsed: Duration) -> String {
    let total = elapsed.as_secs();
    if total >= 3600 {
        format!("{}h {}m", total / 3600, (total % 3600) / 60)
    } else if total >= 60 {
        format!("{}m {}s", total / 60, total % 60)
    } else if total >= 1 {
        format!("{total}s")
    } else {
        format!("{}ms", elapsed.as_millis())
    }
}

// Keep the provider diagnostic separate from assistant content. In particular,
// aborting a streamed turn must not replace its partial reply or thinking.
pub(crate) fn assistant_diagnostic(message: &Value) -> Option<&str> {
    let fallback = match message["stopReason"].as_str()? {
        "aborted" => "Request aborted.",
        "error" => "Provider request failed.",
        "length" => {
            "Response was truncated at the output-token limit (max_tokens) before it finished. \
             Lower the thinking level or raise the model's maxTokens."
        }
        _ => return None,
    };
    Some(
        message["errorMessage"]
            .as_str()
            .filter(|text| !text.trim().is_empty())
            .unwrap_or(fallback),
    )
}

impl Screen {
    fn make_editor(
        bindings: &Arc<Keybindings>,
        editor_padding: usize,
        ghost: Arc<Mutex<Option<String>>>,
    ) -> (Arc<Editor>, mpsc::Receiver<String>) {
        let editor = Arc::new(Editor::new(
            EditorOptions {
                padding_x: editor_padding,
                ..Default::default()
            },
            EditorStyle::default(),
            bindings.clone(),
        ));
        let weak_editor = Arc::downgrade(&editor);
        let weak_ghost = Arc::downgrade(&ghost);
        editor.on_change(Arc::new(move |text| {
            if let Some(editor) = weak_editor.upgrade() {
                editor.set_border_color(
                    text.trim_start()
                        .starts_with('!')
                        .then(|| rpi_tui::theme().colors.bash_mode),
                );
            }
            if !text.is_empty() {
                if let Some(ghost) = weak_ghost.upgrade() {
                    if let Ok(mut ghost) = ghost.lock() {
                        *ghost = None;
                    }
                }
            }
        }));
        let (submit, submissions) = mpsc::channel();
        editor.on_submit(Arc::new(move |text| {
            let _ = submit.send(text.to_owned());
        }));
        (editor, submissions)
    }

    fn editor_view(
        editor: Arc<Editor>,
        ghost: Arc<Mutex<Option<String>>>,
        padding_x: usize,
    ) -> Arc<dyn Component> {
        Arc::new(GhostEditor {
            editor,
            ghost,
            padding_x,
        })
    }

    pub(crate) fn set_ghost_suggestion(&self, text: Option<String>) {
        self.ghost_handle().set(text);
    }

    pub(crate) fn ghost_handle(&self) -> GhostHandle {
        GhostHandle {
            ghost: self.ghost.clone(),
            terminal: self.terminal.clone(),
            editor: self.editor.clone(),
        }
    }

    fn accept_ghost_suggestion(&self) -> bool {
        if !self.editor.get_expanded_text().is_empty() {
            return false;
        }
        let Some(text) = self.ghost.lock().ok().and_then(|guard| guard.clone()) else {
            return false;
        };
        set_editor_text_at_end(&self.editor, &text);
        self.set_ghost_suggestion(None);
        self.clear_completion();
        true
    }

    pub(crate) fn theme_choices(&self) -> &[ThemeChoice] {
        &self.theme_choices
    }

    pub(crate) fn configure_project(
        &mut self,
        directory: Option<std::path::PathBuf>,
    ) -> Preferences {
        let mut prefs = Preferences::startup(directory.as_deref());
        prefs.quiet_startup &= !self.verbose;
        let padding = prefs.editor_padding.min(16);
        if padding != self.editor_padding {
            let (editor, submissions) =
                Self::make_editor(&self.bindings, padding, self.ghost.clone());
            self.editor.set_focused(false);
            editor.set_focused(true);
            self.editor_slot.replace_children(vec![Self::editor_view(
                editor.clone(),
                self.ghost.clone(),
                padding,
            )]);
            self.terminal.set_focus(Some(editor.clone()));
            self.editor = editor;
            self.editor_padding = padding;
            self.submissions = submissions;
        }
        self.completion.set_visible(prefs.autocomplete_items);
        self.terminal_progress = prefs.terminal_progress;
        self.set_tidy_mode(prefs.tui_tidy_mode);
        self.set_image_visibility(prefs.show_images);
        if self.discover_themes {
            self.theme_choices = themes(true, directory.as_deref());
            let spec = self.launch_theme.as_deref().unwrap_or(&prefs.theme);
            if let Err(error) = resolve_theme(spec, self.theme_choices())
                .and_then(|choice| self.apply_theme(&choice, spec))
            {
                // A failed project theme must never retain the previous
                // project's live palette or file watch.
                let _ = self.apply_theme(
                    &crate::appearance::ThemeChoice::Preset("dark", theme::ThemePreset::Dark),
                    "dark",
                );
                self.error(&error);
            }
        }
        prefs
    }

    pub(crate) fn discover_themes(&self) -> bool {
        self.discover_themes
    }

    pub fn open(fullscreen: bool, launch: &crate::launch::LaunchOptions) -> Result<Self, String> {
        if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
            return Err("rpi-tui requires a terminal on stdin and stdout".into());
        }
        layout::set_preset(theme::ThemePreset::Dark);
        let transcript = Arc::new(tidy::Transcript::default());
        let rows = transcript.rows.clone();
        let pending = Arc::new(Container::new());
        let status = Arc::new(Container::new());
        let footer = Arc::new(crate::footer::Footer::new(launch.footer));
        let dialog = Arc::new(Container::new());
        let preferences = Preferences::load();
        let terminal_progress = preferences
            .as_ref()
            .map_or(true, |value| value.terminal_progress);
        let editor_padding = preferences
            .as_ref()
            .map(|value| value.editor_padding.min(16))
            .unwrap_or_default();
        let bindings = Arc::new(keybindings::load());
        let ghost: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let (editor, submissions) = Self::make_editor(&bindings, editor_padding, ghost.clone());
        let editor_slot = Arc::new(Container::new());
        editor_slot.add_child(Self::editor_view(
            editor.clone(),
            ghost.clone(),
            editor_padding,
        ));
        let attachment_status = Arc::new(Container::new());
        let header = Arc::new(Container::new());
        let setup = Arc::new(Container::new());
        let document = Arc::new(Container::new());
        document.add_child(header.clone());
        document.add_child(setup.clone());
        let updates = Arc::new(Container::new());
        let update_hint = Arc::new(Container::new());
        document.add_child(updates.clone());
        document.add_child(transcript.clone());
        // Command feedback is separate from call groups. Retiring a notice
        // must not join two groups that were painted on separate rows.
        let tidy_feedback = Arc::new(Container::new());
        document.add_child(tidy_feedback.clone());
        document.add_child(update_hint.clone());
        let durable_notice = Arc::new(Container::new());
        document.add_child(durable_notice.clone());
        document.add_child(Arc::new(rpi_tui::Spacer::new(1)));
        let document = Arc::new(document::Document::new(document));
        let scroll = Arc::new(ScrollView::new(
            document.clone(),
            rpi_tui::scroll_view::ScrollViewOptions {
                follow: rpi_tui::FollowMode::End,
                primary: true,
                scrollbar: rpi_tui::scroll_view::ScrollbarMode::Hidden,
                ..Default::default()
            },
        ));
        let panels = panels::Panels::new(scroll);
        let search_bar = Arc::new(SearchBar::new());
        let completion =
            completion::Completion::new(preferences.as_ref().map_or(5, |p| p.autocomplete_items));
        let dock = Arc::new(VStack::from_children(vec![
            StackChild::Entry(StackEntry::new(pending.clone())),
            StackChild::Entry(StackEntry::new(status.clone())),
            StackChild::Entry(StackEntry::new(dialog.clone())),
            StackChild::Entry(StackEntry::new(attachment_status.clone())),
            StackChild::Entry(StackEntry::new(completion.slot.clone())),
            StackChild::Entry(StackEntry::new(panels.above.clone())),
            StackChild::Entry(StackEntry::new(editor_slot.clone()).shrink(0).min_size(3)),
            StackChild::Entry(StackEntry::new(panels.below.clone())),
            StackChild::Entry(StackEntry::new(search_bar.clone())),
            StackChild::Entry(StackEntry::new(footer.clone())),
            StackChild::Entry(StackEntry::new(panels.footer.clone())),
        ]));
        let root = Arc::new(VStack::from_children(vec![
            StackChild::Entry(
                StackEntry::new(panels.transcript.clone())
                    .basis(0)
                    .grow(1)
                    .shrink(1)
                    .min_size(1),
            ),
            StackChild::Entry(StackEntry::new(dock).shrink(1)),
        ]));
        let terminal = Arc::new(TuiAltScreen::new(
            Box::new(ProcessTerminal::new()),
            true,
            None,
        ));
        terminal.set_main_screen_mode(!fullscreen);
        let shortcut = bindings
            .get_keys(keys::BOTTOM)
            .iter()
            .map(|combo| combo.display())
            .collect::<Vec<_>>()
            .join("/");
        let jump = if shortcut.is_empty() {
            " ↓ Jump to latest message ".to_owned()
        } else {
            format!(" ↓ Jump to latest message · {shortcut} ")
        };
        terminal.set_scroll_to_end_indicator(Some(Arc::new(move || {
            let colors = theme().colors;
            format!(
                "{}{}{jump}\x1b[39m\x1b[49m",
                colors.selection.to_bg(),
                colors.text.to_fg()
            )
        })));
        let side = side::Side::new(root, &panels, footer.clone(), bindings.clone());
        terminal.set_layout_root(Some(side.workspace.clone()));
        terminal.set_focus(Some(editor.clone()));
        editor.set_focused(true);
        let input_wake = Arc::new(tokio::sync::Notify::new());
        let mut screen = Self {
            fullscreen,
            show_images: AtomicBool::new(true),
            active_theme: Mutex::default(),
            discover_themes: !launch.no_themes,
            launch_theme: launch.theme.clone(),
            theme_choices: themes(!launch.no_themes, None),
            editor_padding,
            verbose: launch.verbose,
            hide_thinking: AtomicBool::new(false),
            tool_outputs_expanded: false,
            auto_copy: AtomicBool::new(true),
            terminal_progress,
            terminal,
            session_layout: side.workspace.clone(),
            side: Mutex::new(side),
            editor,
            ghost,
            bindings,
            prompt_recall: Mutex::default(),
            login_args: Mutex::default(),
            submissions,
            input: None,
            input_wake: input_wake.clone(),
            header,
            setup,
            updates,
            update_hint,
            tidy_feedback,
            rows,
            transcript,
            mouse_press: Mutex::default(),
            selected_text: Mutex::default(),
            durable_notice,
            has_notices: AtomicBool::new(false),
            search: AltScreenSearch::new(),
            search_pending: AtomicBool::new(false),
            completion,
            panels: Mutex::new(panels),
            document,
            shortcut_names: Mutex::default(),
            claimed_keys: Mutex::default(),
            replay_key: Mutex::default(),
            key_sequence: AtomicUsize::new(0),
            search_bar,
            footer,
            pending,
            status,
            title: Mutex::default(),
            dialog,
            editor_slot,
            question: Mutex::new(None),
            attachments: Mutex::default(),
            attachment_status,
            #[cfg(any(target_os = "linux", target_os = "macos", windows))]
            clipboard: Mutex::default(),
            user_shell: None,
            assistant: None,
            assistants: Vec::new(),
            tools: HashMap::new(),
            state_cards: HashMap::new(),
            tool_args: HashMap::new(),
        };
        screen.terminal.start_render_scheduler();
        screen.terminal.start_readerless();
        screen.input = Some(
            TerminalInput::start(
                screen.terminal.clone(),
                terminal_progress,
                screen.input_wake.clone(),
            )
            .map_err(|error| error.to_string())?,
        );
        match preferences {
            Ok(preferences) => {
                screen.set_hide_thinking(preferences.hide_thinking);
                screen.set_copy_on_select(preferences.copy_on_select);
                screen.set_image_visibility(preferences.show_images);
                if screen.discover_themes() {
                    let spec = launch.theme.as_deref().unwrap_or(&preferences.theme);
                    if let Err(error) = resolve_theme(spec, screen.theme_choices())
                        .and_then(|choice| screen.apply_theme(&choice, spec))
                    {
                        screen.notice(&format!("Could not load the terminal theme: {error}"));
                    }
                }
            }
            Err(error) => screen.notice(&format!("Could not load terminal appearance: {error}")),
        }
        Ok(screen)
    }

    fn footer_label(text: &str) -> String {
        safe_text(text)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(1024)
            .collect()
    }

    pub(crate) fn session_footer(
        &self,
        state: &crate::footer::Metrics,
        location: (&str, Option<&str>),
        name: &str,
        model: (&str, Option<&str>),
        extension: &str,
        visibility: crate::footer::AutoVisibility,
    ) {
        let footer = &self.footer.component;
        footer.set_cwd(&Self::footer_label(location.0));
        footer.set_git_branch(location.1.map(Self::footer_label).as_deref());
        footer.set_session_name(Some(&Self::footer_label(name)));
        footer.set_model(&Self::footer_label(model.0));
        footer.set_thinking_level(model.1.map(Self::footer_label).as_deref());
        footer.set_extension_status(&Self::footer_label(extension));
        footer.set_usage(state.usage);
        footer.set_cache_hit_rate(state.hit_rate);
        footer.set_context_usage(state.percent, state.window);
        footer.set_auto_compact(state.auto_compact);
        *self.footer.automatic.lock().unwrap() = visibility;
        self.footer.active.store(true, Ordering::Relaxed);
        self.terminal.request_render(false);
    }

    pub fn status(&self, text: &str) {
        self.footer.active.store(false, Ordering::Relaxed);
        self.status
            .replace_children(vec![Arc::new(Text::new(safe_text(text), 1, 0))]);
        self.terminal.request_render(false);
    }

    pub(crate) fn pending_queue(&self, queue: &Value) {
        let muted = theme().colors.muted;
        let mut rows: Vec<Arc<dyn Component>> = vec![];
        for (name, label) in [("steering", "Steering"), ("followUp", "Follow-up")] {
            for text in queue[name]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                if rows.is_empty() {
                    rows.push(Arc::new(rpi_tui::Spacer::new(1)))
                }
                rows.push(Arc::new(Text::new(
                    muted.fg(&format!("{label}: {}", safe_excerpt(text, 1024))),
                    1,
                    0,
                )));
            }
        }
        if !rows.is_empty() {
            let hint = format!(
                "↳ {} to edit all queued messages",
                self.binding_label(keys::DEQUEUE)
            );
            rows.push(Arc::new(Text::new(muted.fg(&hint), 1, 0)));
        }
        self.pending.replace_children(rows);
        self.terminal.request_render(false);
    }

    pub(crate) fn tick_working(&self, retrying: bool) {
        self.expire_mouse_press();
        self.panels
            .lock()
            .unwrap()
            .reflow(&self.terminal, self.fullscreen);
        self.sync_side();
        if retrying
            || self.editor.working().is_some()
            || self.side.lock().unwrap().animating()
            || self.transcript.transition_due()
        {
            self.terminal.request_render(false);
        }
    }

    pub(crate) fn draft_status(&self, aborting: bool, remaining: Option<Duration>) {
        let label = if aborting {
            "Aborting…".to_owned()
        } else if let Some(delay) = remaining {
            let seconds = delay.as_millis() as f64 / 1000.0;
            format!("Auto-send in {seconds:.1}s · any key to edit")
        } else {
            String::new()
        };
        if self.footer.component.get_status() != label {
            self.footer.component.set_status(&label);
            self.terminal.request_render(false);
        }
    }

    pub(crate) fn program_status(
        &self,
        state: ProgramState,
        running: bool,
        message: Option<&str>,
        retry: Option<&Arc<rpi_tui::StatusIndicator>>,
        aborting: bool,
    ) {
        if let Some(indicator) = retry {
            self.status.replace_children(vec![indicator.clone()]);
        } else {
            self.status.clear();
        }
        // The question overlay blocks input but does not restart the run clock.
        let working = running && self.terminal_progress && retry.is_none() && !aborting;
        if working != self.editor.working().is_some() {
            self.editor
                .set_working(working.then(|| rpi_tui::editor::WorkingState {
                    started_at: std::time::Instant::now(),
                    message: "Working…".into(),
                }));
            self.terminal.request_render(false);
        }
        let title = if retry.is_some() {
            "@ rpi ↻"
        } else if running {
            "@ rpi ⟳"
        } else {
            "@ rpi"
        };
        if self.title.lock().unwrap().replace(title) != Some(title) {
            self.terminal.set_title(title);
        }
        if self.terminal_progress {
            self.terminal.set_program_status(&ProgramStatus {
                state,
                app: Some("rpi-tui"),
                message: message.and_then(|text| text.lines().next()),
            });
        }
    }

    pub(crate) fn resume_picker(&self, view: &Arc<PickerView>) {
        let PickerView::Search(search) = view.as_ref() else {
            return;
        };
        self.options(view);
        let root = Arc::new(Container::new());
        root.add_child(Arc::new(Text::new("Resume session", 2, 1)));
        root.add_child(Arc::new(Text::new(
            "  Type to filter · Tab: all projects · Enter to resume · Esc to cancel",
            0,
            0,
        )));
        root.add_child(Arc::new(rpi_tui::Spacer::new(1)));
        root.add_child(Arc::new(ResumeFilter(view.clone())));
        root.add_child(Arc::new(rpi_tui::Spacer::new(1)));
        root.add_child(search.list().clone());
        self.terminal.set_layout_root(Some(root));
    }

    pub(crate) fn clear_resume_filter(&self, view: &PickerView) -> bool {
        if let PickerView::Search(search) = view {
            if !view.query().is_empty() {
                search.set_search_text("");
                self.terminal.request_render(false);
                return true;
            }
        }
        false
    }

    pub(crate) fn close_resume_picker(&self) {
        self.close_dialog();
        self.terminal
            .set_layout_root(Some(self.session_layout.clone()));
    }

    pub(crate) fn refresh_picker(&self) {
        self.terminal.request_render(false);
    }

    pub(crate) fn options(&self, view: &Arc<PickerView>) {
        let mut question = self.question.lock().expect("question editor");
        if matches!(question.as_ref().map(|q| &q.editor),Some(DialogEditor::Picker(current)) if Arc::ptr_eq(current,view))
        {
            return;
        }
        self.install_dialog(
            &mut question,
            Question {
                id: "native-options".into(),
                editor: DialogEditor::Picker(view.clone()),
            },
            view.component(),
        );
    }

    fn install_dialog(
        &self,
        current: &mut Option<Question>,
        next: Question,
        frame: Arc<dyn Component>,
    ) {
        // A taller or shorter editor changes the space available for the
        // transcript. Swap slots and focus between frames, never between the
        // outer stack measuring the dock and the inner stack painting it.
        self.terminal.update_components(|| {
            if let Some(previous) = current.take() {
                previous.editor.focus(false);
            }
            self.dialog.clear();
            self.completion.clear();
            self.editor.set_focused(false);
            next.editor.focus(true);
            self.editor_slot.replace_children(vec![frame]);
            self.terminal.set_focus(
                (!matches!(next.editor, DialogEditor::Waiting)).then(|| next.editor.component()),
            );
            *current = Some(next);
        });
        self.terminal.request_render(false);
    }

    pub fn restore_prompt_text(&self, text: &str) {
        if text.is_empty() {
            return;
        }
        let current = self.editor.get_expanded_text();
        let restored = if current.is_empty() {
            text.to_owned()
        } else {
            format!("{text}\n{current}")
        };
        self.prepare_prompt(&restored);
    }

    pub(crate) fn prepare_prompt(&self, text: &str) {
        self.login_args.lock().unwrap().take();
        self.prompt_recall
            .lock()
            .expect("prompt history")
            .stop_browsing();
        if crate::provider_auth::login_args(text).is_some() {
            self.editor.clear();
            self.paste_login(text);
        } else {
            set_editor_text_at_end(&self.editor, text);
        }
        self.terminal.request_render(false);
    }

    pub(crate) fn editor_draft(&self) -> (String, usize) {
        editor_draft(&self.editor)
    }

    pub(crate) async fn edit_prompt_externally(&mut self) -> Result<(), String> {
        let file = tempfile::Builder::new()
            .prefix("rpi-draft-")
            .suffix(".md")
            .tempfile()
            .map_err(|error| format!("Could not create editor file: {error}"))?;
        std::fs::write(file.path(), self.editor.get_expanded_text())
            .map_err(|error| format!("Could not write editor file: {error}"))?;
        let editor = ["RPI_EXTERNAL_EDITOR", "VISUAL", "EDITOR"]
            .into_iter()
            .filter_map(std::env::var_os)
            .find(|value| !value.is_empty())
            .unwrap_or_else(|| if cfg!(windows) { "notepad" } else { "nano" }.into());
        drop(self.input.take());
        self.terminal.suspend();
        let result = tokio::process::Command::new(&editor)
            .arg(file.path())
            .kill_on_drop(true)
            .status()
            .await;
        self.resume_terminal_input()?;
        let status =
            result.map_err(|error| format!("Could not launch external editor: {error}"))?;
        if !status.success() {
            return Err(format!("External editor exited with {status}"));
        }
        let text = std::fs::read_to_string(file.path())
            .map_err(|error| format!("Could not read editor file: {error}"))?;
        self.prepare_prompt(&text);
        Ok(())
    }

    fn resume_terminal_input(&mut self) -> Result<(), String> {
        self.terminal.resume();
        self.input = Some(
            TerminalInput::start(
                self.terminal.clone(),
                self.terminal_progress,
                self.input_wake.clone(),
            )
            .map_err(|error| format!("Could not restart terminal input: {error}"))?,
        );
        Ok(())
    }

    #[cfg(unix)]
    pub(crate) fn suspend_job(&mut self) -> Result<(), String> {
        drop(self.input.take());
        self.terminal.suspend();
        // SAFETY: SIGTSTP is a valid signal and raise targets this process.
        #[allow(unsafe_code)]
        let raised = unsafe { libc::raise(libc::SIGTSTP) };
        self.resume_terminal_input()?;
        if raised == 0 {
            Ok(())
        } else {
            Err(format!(
                "Could not suspend the terminal: {}",
                io::Error::last_os_error()
            ))
        }
    }

    pub(crate) fn binding_label(&self, id: KeybindingId) -> String {
        let labels = self.bindings.get_keys(id);
        if labels.is_empty() {
            return "Unbound".into();
        }
        labels
            .iter()
            .map(|key| rpi_tui::format_combo(*key, true))
            .collect::<Vec<_>>()
            .join("/")
    }

    fn bound(&self, key: &KeyEvent, id: KeybindingId) -> bool {
        keybindings::matches(&self.bindings, key, id)
    }

    pub(crate) fn remember_prompt(&self, text: &str) {
        self.tidy_feedback.clear();
        self.clear_mouse_selection();
        self.prompt_recall
            .lock()
            .expect("prompt history")
            .remember(text);
    }

    pub(crate) fn reset_prompt_history(&self) {
        *self.prompt_recall.lock().expect("prompt history") = PromptRecall::default();
    }

    pub(crate) fn apply_editor_edit(&self, mode: &str, text: &str) -> Option<String> {
        self.set_ghost_suggestion(None);
        let text = safe_text(text);
        let text = match mode {
            "append" => {
                let current = self.editor.get_expanded_text();
                if current.trim().is_empty() {
                    text
                } else {
                    format!("{current} {text}")
                }
            }
            "replace" => text,
            _ => return None,
        };
        self.prepare_prompt(&text);
        Some(text)
    }

    pub(crate) fn take_editor_text(&self) -> String {
        self.set_ghost_suggestion(None);
        let text = self.editor.get_expanded_text();
        self.editor.clear();
        self.terminal.request_render(false);
        text
    }

    pub(crate) fn has_prompt_draft(&self) -> bool {
        self.has_attachments() || !self.editor.get_expanded_text().is_empty()
    }

    pub(crate) fn load_draft(&self, mut draft: Draft) {
        let images = draft.attachments.len();
        let mut staged = self.attachments.lock().expect("image attachments");
        draft.attachments.policy = staged.policy;
        *staged = draft.attachments;
        drop(staged);
        if images == 0 {
            self.attachment_status.clear();
        } else {
            self.show_attachment_count(images);
        }
        self.prepare_prompt(&draft.text);
    }

    pub(crate) fn dialog_open(&self) -> bool {
        self.question.lock().expect("question editor").is_some()
    }

    pub fn clear_dialog_input(&self) {
        if let Some(question) = self.question.lock().expect("question editor").as_ref() {
            question.editor.clear();
            self.terminal.request_render(false);
        }
    }

    fn add_notice_row(&self, row: Arc<dyn Component>) {
        self.has_notices.store(true, Ordering::Relaxed);
        self.rows.add_child(Arc::new(NoticeRow(row)));
    }

    pub(crate) fn current_notices(&self) -> Vec<Arc<dyn Component>> {
        self.rows
            .get_children()
            .into_iter()
            .filter_map(|row| {
                row.as_any()
                    .downcast_ref::<NoticeRow>()
                    .map(|n| n.0.clone())
            })
            .collect()
    }

    pub(crate) fn restore_notices(&self, rows: Vec<Arc<dyn Component>>) {
        for row in rows {
            self.add_notice_row(row);
        }
    }

    pub(crate) fn retire_notices(&self) {
        if self.has_notices.swap(false, Ordering::Relaxed) {
            let mut rows = self.rows.get_children();
            rows.retain(|row| !row.as_any().is::<NoticeRow>());
            self.rows.replace_children(rows);
            self.terminal.request_render(false);
        }
    }

    pub fn error(&self, text: &str) {
        self.add_notice_row(error_row(text));
        self.add_notice_row(Arc::new(rpi_tui::Spacer::new(1)));
        self.terminal.request_render(false);
    }

    pub fn skill_activation(&self, name: &str) {
        let c = theme().colors;
        let message = format!(
            "  {} {}",
            c.accent.fg("[skill]"),
            c.text.fg(&format!("Activating {}", safe_text(name))),
        );
        self.add_notice_row(Arc::new(Text::new(message, 1, 0)));
        self.add_notice_row(Arc::new(rpi_tui::Spacer::new(1)));
        self.terminal.request_render(false);
    }

    pub fn notice(&self, text: &str) {
        self.add_notice_row(Self::note_text(text));
        self.add_notice_row(Arc::new(rpi_tui::Spacer::new(1)));
        self.terminal.request_render(false);
    }

    pub(crate) fn cache_miss(&self, tokens: u64, cost: &str) {
        // This belongs to the completed response. A transient command
        // notice could be retired by agent_settled before the next frame.
        let count = match tokens {
            1_000_000.. => format!("{:.1}M", tokens as f64 / 1_000_000.0),
            1_000.. => format!("{:.1}K", tokens as f64 / 1_000.0),
            _ => tokens.to_string(),
        };
        self.history_note(&format!("Cache miss: {count} tokens re-billed{cost}"));
        self.terminal.request_render(false);
    }

    fn history_note(&self, text: &str) {
        self.rows.add_child(Self::note_text(text));
        self.rows.add_child(Arc::new(rpi_tui::Spacer::new(1)));
    }

    /// Collapsed one-line summary appended after a settled run that used tools.
    /// Presentation only: never written into the session, so restored history
    /// keeps its original rows.
    pub fn run_summary(&self, elapsed: Duration, counts: ToolCounts) {
        let tools = counts.total;
        if tools == 0 {
            return;
        }
        let c = theme().colors;
        let label = if tools == 1 {
            "tool call"
        } else {
            "tool calls"
        };
        let line = format!(
            "  {} {} · {tools} {label}",
            c.muted.fg("↻"),
            c.muted
                .fg(&format!("Worked for {}", format_run_elapsed(elapsed))),
        );
        self.transcript.add_summary(line, &counts);
        self.rows.add_child(Arc::new(rpi_tui::Spacer::new(1)));
        self.terminal.request_render(false);
    }

    fn note_text(text: &str) -> Arc<Text> {
        let c = theme().colors;
        let text = safe_text(text);
        let mut lines = text.split('\n');
        let mut formatted = format!(
            "  {} {}",
            c.info.fg("ℹ"),
            c.muted.fg(lines.next().unwrap_or_default())
        );
        for line in lines {
            formatted.push('\n');
            if !line.is_empty() {
                formatted.push_str("    ");
                formatted.push_str(&c.muted.fg(line));
            }
        }
        Arc::new(Text::new(formatted, 1, 0))
    }

    pub(crate) fn thinking_hidden(&self) -> bool {
        self.hide_thinking.load(Ordering::Relaxed)
    }

    pub(crate) fn tool_outputs_expanded(&self) -> bool {
        self.tool_outputs_expanded
    }

    pub(crate) fn tidy_mode(&self) -> bool {
        self.transcript.enabled()
    }

    pub(crate) fn show_tidy_mode(&self) {
        let mode = if self.tidy_mode() { "on" } else { "off" };
        self.tidy_feedback.replace_children(vec![
            Self::note_text(&format!("Tidy mode is {mode}.")),
            Arc::new(rpi_tui::Spacer::new(1)),
        ]);
        self.terminal.request_render(false);
    }

    pub(crate) fn set_tidy_mode(&self, enabled: bool) {
        if self.transcript.enabled() != enabled {
            self.tidy_feedback.clear();
            self.clear_mouse_selection();
            self.transcript
                .configure(enabled, self.tool_outputs_expanded);
            self.terminal.request_render(true);
        }
    }

    pub(crate) fn set_tool_outputs_expanded(&mut self, expanded: bool) {
        // The original selection text is still available for repeat copies.
        if self.terminal.selection_dragged() && self.mouse_press.lock().unwrap().is_none() {
            self.terminal.clear_selection();
        }
        self.transcript
            .configure(self.transcript.enabled(), expanded);
        self.tool_outputs_expanded = expanded;
        for card in self.state_cards.values() {
            card.set_expanded(expanded);
        }
        for child in self.rows.get_children() {
            if let Some(panel) = child.as_any().downcast_ref::<BashExecutionComponent>() {
                panel.set_expanded(expanded);
            }
        }
        self.terminal.request_render(true);
    }

    pub(crate) fn set_hide_thinking(&self, hide: bool) {
        self.hide_thinking.store(hide, Ordering::Relaxed);
        for assistant in &self.assistants {
            assistant.set_hide_thinking(hide);
        }
        self.terminal.request_render(true);
    }

    pub(crate) fn set_copy_on_select(&self, copy: bool) {
        self.auto_copy.store(copy, Ordering::Relaxed);
    }

    pub(crate) fn images_visible(&self) -> bool {
        self.show_images.load(Ordering::Relaxed)
    }

    pub(crate) fn set_image_visibility(&self, visible: bool) {
        self.show_images.store(visible, Ordering::Relaxed);
        let mut pending = self.rows.get_children();
        while let Some(child) = pending.pop() {
            if let Some(container) = child.as_any().downcast_ref::<Container>() {
                pending.extend(container.get_children());
            }
            if let Some(slot) = child.as_any().downcast_ref::<tidy::Slot>() {
                pending.extend(slot.body.get_children());
            }
            if let Some(image) = child.as_any().downcast_ref::<rpi_tui::Image>() {
                image.set_inline_visible(visible);
            }
            if let Some(assistant) = child.as_any().downcast_ref::<AssistantRow>() {
                assistant.set_show_images(visible);
            } else if let Some(assistant) =
                child.as_any().downcast_ref::<AssistantMessageComponent>()
            {
                assistant.set_show_images(visible);
            }
        }
        self.terminal.request_render(true);
    }

    pub(crate) fn markdown(&self, text: &str) {
        self.add_notice_row(Arc::new(markdown::ThemedMarkdown::new(safe_text(text))));
        self.add_notice_row(Arc::new(rpi_tui::Spacer::new(1)));
        self.terminal.request_render(false);
    }

    pub(crate) fn durable_notice(&self, text: Option<&str>) {
        self.durable_notice.clear();
        if let Some(text) = text {
            self.durable_notice.add_child(Self::note_text(text));
            self.durable_notice
                .add_child(Arc::new(rpi_tui::Spacer::new(1)));
        }
        self.terminal.request_render(false);
    }

    pub(crate) fn reset_header(&self) {
        self.tidy_feedback.clear();
        self.clear_mouse_selection();
        self.durable_notice.clear();
        self.header.clear();
        self.setup.clear();
    }

    pub(crate) fn position_history(&self, step: HistoryStep) {
        self.clear_mouse_selection();
        self.search.activate();
        self.close_search();
        if let Some(scroll) = self.terminal.get_primary_scroll_view() {
            scroll.invalidate();
        }
        if step == HistoryStep::Newer {
            self.terminal.scroll_to_top();
        } else {
            self.terminal.scroll_to_bottom();
        }
        self.terminal.request_render(true);
    }

    pub(crate) fn open_search(&self, query: &str) {
        // A completion event can precede its coalesced terminal frame.
        if !self.transcript.enabled() {
            self.terminal.render_now(false);
        }
        self.search.activate();
        self.set_search_query(query);
        self.flush_search();
    }

    pub(crate) fn close_search(&self) {
        if !self.search.is_active() {
            return;
        }
        self.search_pending.store(false, Ordering::Relaxed);
        self.transcript.search("");
        self.search.deactivate();
        self.search_bar.set_visible(false);
        self.terminal.request_render(false);
    }

    fn set_search_query(&self, query: &str) {
        const MAX_QUERY_BYTES: usize = 4096;
        let query = safe_text(query);
        let mut end = query.len().min(MAX_QUERY_BYTES);
        while !query.is_char_boundary(end) {
            end -= 1;
        }
        let query = &query[..end];
        self.search.set_query(query);
        // Coalesce typed characters in one input burst. Enter/Shift+Enter
        // flush immediately so navigation always uses the latest query.
        if self.transcript.enabled() {
            self.search_pending.store(true, Ordering::Relaxed);
        } else {
            self.refresh_search(None);
        }
    }

    fn flush_search(&self) {
        if self.search_pending.load(Ordering::Relaxed) {
            self.refresh_search(None);
        }
    }

    fn refresh_tidy_search(&self) {
        if self.transcript.enabled()
            && self.search.is_active()
            && !self.search.get_query().is_empty()
        {
            self.refresh_search(None);
        }
    }

    fn refresh_search(&self, backwards: Option<bool>) {
        if self.search_pending.swap(false, Ordering::Relaxed) {
            self.transcript.search(&self.search.get_query());
        }
        if self.transcript.enabled() {
            // Search positions must refer to the new folds and latest output.
            self.terminal.render_now(false);
        }
        if let Some(scroll) = self.terminal.get_primary_scroll_view() {
            if let Some(document) = scroll.rendered_document() {
                self.search
                    .update_matches((0..document.len()).filter_map(|row| document.line(row)));
            } else {
                let rows = self.transcript.render(self.terminal.width());
                self.search.update_matches(rows.iter().map(String::as_str));
            }
            if let Some(backwards) = backwards {
                let found = if backwards {
                    self.search.previous_match()
                } else {
                    self.search.next_match()
                };
                if let Some(found) = found {
                    scroll.scroll_to(found.line.saturating_sub(scroll.viewport_height() / 2));
                }
            }
        }
        // A render may run while we scan the transcript. Publish the new
        // query and its counter together, after the scan and any scrolling.
        let query = self.search.get_query();
        let index = self.search.get_match_index();
        let count = self.search.get_match_count();
        self.terminal.update_components(|| {
            self.search_bar.set_query(&query);
            self.search_bar.set_match_info(index, count);
            self.search_bar.set_visible(true);
        });
        self.terminal.request_render(false);
    }

    fn search_key(&self, key: crossterm::event::KeyEvent) {
        if self.bound(&key, keys::SEARCH_CLOSE) || self.bound(&key, keys::CLEAR) {
            self.close_search();
            return;
        }
        if self.bound(&key, keys::SEARCH_PREVIOUS) {
            self.refresh_search(Some(true));
            return;
        }
        if self.bound(&key, keys::SEARCH_NEXT) {
            self.refresh_search(Some(false));
            return;
        }
        match (key.code, key.modifiers) {
            (KeyCode::Backspace, _) => {
                let mut query = self.search.get_query();
                query.pop();
                self.set_search_query(&query);
            }
            (KeyCode::Char(character), KeyModifiers::NONE | KeyModifiers::SHIFT) => {
                let mut query = self.search.get_query();
                query.push(character);
                self.set_search_query(&query);
            }
            _ => {}
        }
    }

    pub fn snapshot(&mut self, messages: &[Value], leading_args: &HashMap<String, String>) {
        let terminal = self.terminal.clone();
        terminal.update_components(|| self.replace_messages(messages, leading_args));
        // A forced render acquires the same lock as update_components.
        terminal.request_render(true);
        self.refresh_tidy_search();
    }

    fn replace_messages(&mut self, messages: &[Value], leading_args: &HashMap<String, String>) {
        self.rows.clear();
        self.has_notices.store(false, Ordering::Relaxed);
        self.assistant = None;
        self.assistants.clear();
        self.tools.clear();
        self.state_cards.clear();
        self.tool_args.clear();
        for message in messages {
            if let (Some(id), Some(args)) = (
                message["toolCallId"].as_str(),
                message["entryId"]
                    .as_str()
                    .and_then(|key| leading_args.get(key)),
            ) {
                self.tool_args.insert(id.to_owned(), args.clone());
            }
            self.message(message, true);
        }
        if let Some(panel) = &self.user_shell {
            self.rows.add_child(panel.clone());
        }
    }

    pub fn start_user_shell(&mut self, command: &str, excluded: bool) {
        let panel = Arc::new(BashExecutionComponent::new_with_context(
            safe_text(command),
            excluded,
        ));
        panel.set_expanded(self.tool_outputs_expanded);
        self.rows.add_child(panel.clone());
        self.user_shell = Some(panel);
        self.terminal.request_render(false);
    }

    pub fn user_shell_progress(&self, output: &str) {
        if let Some(panel) = &self.user_shell {
            panel.append_output(output);
            self.terminal.request_render(false);
        }
    }

    pub fn clear_user_shell(&mut self) {
        if let Some(panel) = self.user_shell.take() {
            let row: Arc<dyn Component> = panel;
            self.rows.remove_child(&row);
            self.terminal.request_render(false);
        }
    }

    pub(crate) fn user_row(&self, text: &str, content: &Value) {
        self.rows
            .add_child(Arc::new(rpi_tui::UserMessageComponent::new(safe_text(
                text,
            ))));
        self.rows.add_child(Arc::new(rpi_tui::Spacer::new(1)));
        let mut images = ImageBudget::default();
        for block in content
            .as_array()
            .into_iter()
            .flatten()
            .filter(|b| b["type"] == "image")
        {
            self.rows
                .add_child(images.component(block, self.images_visible()));
        }
    }

    pub fn message(&mut self, message: &Value, finished: bool) {
        let show_images = self.images_visible();
        match message["role"].as_str() {
            Some("assistant") => {
                let index = *self.assistant.get_or_insert_with(|| {
                    let component = Arc::new(AssistantRow::new(
                        self.assistants.len(),
                        show_images,
                        self.hide_thinking.load(Ordering::Relaxed),
                    ));
                    self.rows.add_child(component.clone());
                    self.assistants.push(component);
                    self.assistants.len() - 1
                });
                let row = &self.assistants[index];
                let mut images = ImageBudget::default();
                let blocks = message["content"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|block| match block["type"].as_str()? {
                        "text" => Some(AssistantBlock::Text(safe_text(
                            block["displayText"]
                                .as_str()
                                .or_else(|| block["text"].as_str())?,
                        ))),
                        "thinking" => Some(AssistantBlock::Thinking(safe_text(
                            block["displayText"]
                                .as_str()
                                .or_else(|| block["thinking"].as_str())?,
                        ))),
                        "image" => images.decode(block).map(AssistantBlock::Image),
                        "toolCall" => {
                            let id = block["id"].as_str().filter(|id| !id.is_empty())?;
                            let args = tool_arguments(block);
                            // Live assistant snapshots precede tool_execution_start. Keep
                            // the same slot through execution, but never mount a running
                            // card from a finished message during history replay.
                            if let Some(tool) = self.tools.get_mut(id) {
                                if !tool.finished && args != "{}" && args != "null" {
                                    tool.set_args(&args);
                                }
                            } else if !finished {
                                if let Some(name) = ToolRow::preview_name(block) {
                                    let tool = ToolRow::new(
                                        &self.rows,
                                        name,
                                        &args,
                                        self.tool_outputs_expanded,
                                    );
                                    self.tools.insert(id.to_owned(), tool);
                                }
                            }
                            self.tool_args.insert(id.to_owned(), args);
                            None
                        }
                        _ => None,
                    })
                    .collect::<Vec<_>>();
                row.update(&blocks, finished);
                if finished {
                    self.assistant = None;
                    if let Some(error) = assistant_diagnostic(message) {
                        self.rows.add_child(error_row(error));
                        self.rows.add_child(Arc::new(rpi_tui::Spacer::new(1)));
                    }
                }
            }
            Some("user") if finished => {
                let content = &message["content"];
                self.user_row(&text_content(content), content);
            }
            // A typed !command is a native custom message. Its streaming
            // panel is removed at completion and the ordinary fallback below
            // renders the journal record (and its context exclusion flag).
            Some("toolResult") if finished => {
                // Successful task tools are restored through their native
                // custom entries, never as a second ordinary tool row.
                if task_role(message["toolName"].as_str()).is_some() && message["isError"] != true {
                    if let Some(id) = message["toolCallId"].as_str() {
                        self.tool_args.remove(id);
                    }
                    return;
                }
                if let Some(id) = message["toolCallId"].as_str() {
                    if let Some(row) = self.tools.get_mut(id) {
                        if !row.finished {
                            row.result(
                                &message["content"],
                                true,
                                &message["details"],
                                self.terminal.width(),
                                message["isError"] == true,
                                show_images,
                            );
                        }
                    } else {
                        self.history_tool(id, message, None);
                    }
                } else {
                    self.history_note(&format!(
                        "{}: {}",
                        message["toolName"].as_str().unwrap_or("Tool"),
                        text_content(&message["content"])
                    ));
                }
            }
            Some(role @ ("plan-mode" | "todo" | "todo-state")) if finished => {
                self.update_state_card(role, &message["data"], "");
            }
            Some("entry") if finished => {
                let text = message["content"].as_str().unwrap_or_default();
                if message["markdown"] == true {
                    self.rows
                        .add_child(Arc::new(markdown::ThemedMarkdown::new(safe_text(text))));
                    self.rows.add_child(Arc::new(rpi_tui::Spacer::new(1)));
                } else {
                    self.history_note(text);
                }
            }
            Some(role) if finished => {
                let text = text_content(&message["content"]);
                let details = &message["data"];
                let body = if !text.is_empty() {
                    text
                } else if let Some(summary) = details["summary"].as_str() {
                    summary.to_owned()
                } else if details.is_null() {
                    String::new()
                } else {
                    details.to_string()
                };
                let note = match role {
                    "compactionSummary" => match details["tokensBefore"].as_i64() {
                        Some(tokens) => format!("Compacted {tokens} tokens: {body}"),
                        None => format!("Compaction summary: {body}"),
                    },
                    "branchSummary" => format!("Branch summary: {body}"),
                    _ => format!("{role}: {body}"),
                };
                self.history_note(&note);
            }
            _ => return,
        }
        self.terminal.request_render(false);
    }

    fn history_tool(&mut self, id: &str, message: &Value, live: Option<ToolRow>) {
        let args = self.tool_args.remove(id).unwrap_or_default();
        ToolRow::history(
            &self.rows,
            live,
            message,
            &args,
            self.tool_outputs_expanded,
            self.images_visible(),
        );
    }

    pub fn settle_tools(&mut self, messages: &[Value]) {
        if self.tools.is_empty() {
            self.tool_args.clear();
            return;
        }
        // A tool id can be reused in another run. Never attach the previous
        // run's output to an interrupted tool with no committed result.
        let mut active = std::mem::take(&mut self.tools);
        for message in messages.iter().rev() {
            if message["role"] != "toolResult" {
                continue;
            }
            if let Some(id) = message["toolCallId"].as_str() {
                if let Some(live) = active.remove(id) {
                    self.history_tool(id, message, Some(live));
                    if active.is_empty() {
                        break;
                    }
                }
            }
        }
        // An interrupted stream can end before a preview ever executes.
        for row in active.into_values().filter(|row| !row.finished) {
            row.remove_from(&self.rows);
        }
        self.tool_args.clear();
        self.refresh_tidy_search();
        self.terminal.request_render(false);
    }

    pub(crate) fn command_plan(&mut self, details: &Value) -> bool {
        details["kind"] == "plan" && self.update_state_card("plan-mode", details, "")
    }

    fn update_state_card(&mut self, role: &str, data: &Value, text: &str) -> bool {
        if data.get("error").is_some() {
            return false;
        }
        let mut panel = |key: &'static str| {
            self.state_cards
                .entry(key)
                .or_insert_with(|| {
                    let card = Arc::new(rpi_tui::ToolExecutionComponent::new(key, ""));
                    card.set_expanded(self.tool_outputs_expanded);
                    self.rows.add_child(card.clone());
                    card
                })
                .clone()
        };
        if role == "plan-mode" {
            let Some(active) = data["active"].as_bool() else {
                return false;
            };
            let plan = match &data["plan"] {
                Value::Null => String::new(),
                Value::String(s) => safe_text(s),
                _ => return false,
            };
            let card = panel("plan_mode_complete");
            card.set_plan_state(plan, active);
            card.set_result("", false);
            if let Some(expanded) = data["expanded"].as_bool() {
                card.set_expanded(expanded);
            }
        } else {
            let Some(items) = data["todos"].as_array() else {
                return false;
            };
            let Some(items) = items
                .iter()
                .map(|item| {
                    let text = safe_text(item["text"].as_str()?);
                    let status = if item["done"] == true {
                        "completed"
                    } else {
                        item["status"].as_str().unwrap_or("pending")
                    };
                    Some((text, safe_text(status)))
                })
                .collect::<Option<Vec<_>>>()
            else {
                return false;
            };
            let card = panel("todo");
            card.set_todo_state(items);
            card.set_result(&safe_text(text), false);
        }
        self.terminal.request_render(false);
        true
    }

    pub fn tool_event(&mut self, event: &Value) {
        let show_images = self.images_visible();
        let Some(id) = event["toolCallId"].as_str() else {
            return;
        };
        if let Some(args) = event
            .get("args")
            .filter(|args| args.as_object().is_some_and(|o| !o.is_empty()))
        {
            let args = safe_excerpt(&args.to_string(), 4096);
            if let Some(tool) = self.tools.get_mut(id) {
                tool.set_args(&args)
            }
            self.tool_args.insert(id.to_owned(), args);
        }
        if let Some(role) = task_role(event["toolName"].as_str()) {
            if event["type"] != "tool_execution_end" {
                return;
            }
            let output = &event["result"];
            if event["isError"] != true
                && self.update_state_card(
                    role,
                    &output["details"],
                    &text_content(&output["content"]),
                )
            {
                self.tool_args.remove(id);
                return;
            }
        }
        let row = self.tools.entry(id.into()).or_insert_with(|| {
            ToolRow::new(
                &self.rows,
                event["toolName"].as_str().unwrap_or("Tool"),
                self.tool_args.get(id).map(String::as_str).unwrap_or(""),
                self.tool_outputs_expanded,
            )
        });
        row.present(event);
        let finished = event["type"] == "tool_execution_end";
        if !row.finished && event["type"] != "tool_execution_start" {
            let output = if finished {
                &event["result"]
            } else {
                &event["partialResult"]
            };
            row.result(
                output.get("content").unwrap_or(output),
                finished,
                &output["details"],
                self.terminal.width(),
                event["isError"] == true,
                show_images,
            );
        }
        if finished {
            self.refresh_tidy_search();
        }
        self.terminal.request_render(false);
    }

    pub fn prompt(&self, text: &str) -> Result<Value, String> {
        self.attachments
            .lock()
            .expect("image attachments")
            .prompt(text)
    }

    pub(crate) fn configure_images(&self, policy: rpi_extcore::prompt::PromptImages) {
        self.attachments.lock().expect("image attachments").policy = policy;
    }

    pub fn clear_attachments(&self) {
        self.attachments.lock().expect("image attachments").clear();
        self.attachment_status.clear();
        self.terminal.request_render(false);
    }

    pub fn has_attachments(&self) -> bool {
        self.attachments.lock().expect("image attachments").len() > 0
    }

    pub fn copy_last_reply(&self, messages: &[Value]) -> Result<(), String> {
        let text = messages
            .iter()
            .rev()
            .filter(|message| message["role"] == "assistant")
            .map(|message| text_content(&message["content"]))
            .find(|text| !text.trim().is_empty())
            .ok_or("Nothing to copy yet — no assistant reply captured.")?;
        self.copy_text(&text).map_err(|_| {
            let preview: String = text.chars().take(200).collect();
            let suffix = if text.len() > preview.len() {
                "…"
            } else {
                ""
            };
            format!("Clipboard unavailable. Last reply: {preview}{suffix}")
        })
    }

    pub(crate) fn copy_selected_text(&self) -> bool {
        if self.copy_mouse_selection(false) {
            return true;
        }
        if self.editor.has_selection() && self.editor.copy_selection() {
            self.notice("Copied!");
            return true;
        }
        false
    }

    fn copy_mouse_selection(&self, automatic: bool) -> bool {
        // Never resolve a completed drag against a later frame. Folding can
        // leave unrelated output at exactly the same content coordinates.
        let active = self
            .mouse_press
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|_| self.terminal.selection_text());
        let saved = self.selected_text.lock().unwrap();
        let Some(text) = active.as_deref().or(saved.as_deref()) else {
            return false;
        };
        // Keep the highlight for repeat copies. A failed selection write also
        // consumes Ctrl+X so it cannot copy a different source instead.
        if self.copy_text(text).is_err() {
            self.notice("Clipboard unavailable. Selection kept; press Ctrl+X to retry.");
        } else if !automatic {
            self.notice("Copied selection to the clipboard.");
        }
        true
    }

    pub(crate) fn copy_text(&self, text: &str) -> Result<(), String> {
        let remote =
            remote_terminal() || std::env::var_os("PI_CLIPBOARD_OSC52").is_some_and(|v| v == "1");
        let headless = linux_needs_osc52_clipboard();
        if remote || headless {
            let configured = std::env::var("RPI_OSC52_MAX_ENCODED_LENGTH").ok();
            let result = osc52_sequence(text, configured.as_deref())
                .ok_or_else(|| "Text is too large for the terminal clipboard".to_owned())
                .and_then(|sequence| {
                    self.terminal
                        .terminal()
                        .write_and_flush(&sequence)
                        .map_err(|error| {
                            format!("Could not write to the terminal clipboard: {error}")
                        })
                });
            if remote || result.is_ok() {
                return result;
            }
        }
        #[cfg(any(target_os = "linux", target_os = "macos", windows))]
        if self
            .clipboard(|clipboard| clipboard.set_text(text.to_owned()).is_ok())
            .unwrap_or(false)
        {
            return Ok(());
        }
        Err("Clipboard unavailable".into())
    }

    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    fn clipboard<T>(&self, read: impl FnOnce(&mut arboard::Clipboard) -> T) -> Option<T> {
        // A remote client supplies its own bracketed paste. Do not read the
        // server desktop's clipboard, including in selectors and login inputs.
        if remote_terminal() {
            return None;
        }
        let mut clipboard = self.clipboard.lock().ok()?;
        if clipboard.is_none() {
            *clipboard = arboard::Clipboard::new().ok();
        }
        clipboard.as_mut().map(read)
    }

    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    fn paste_clipboard(&self, editor: &Editor, allow_images: bool) -> bool {
        if allow_images {
            #[cfg(any(target_os = "macos", windows))]
            if let Some(paths) = self
                .clipboard(|clipboard| clipboard.get().file_list().ok())
                .flatten()
                .filter(|paths| !paths.is_empty())
            {
                let text = paths
                    .iter()
                    .map(|p| p.to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("\n");
                let staged = self
                    .attachments
                    .lock()
                    .expect("image attachments")
                    .stage(&text);
                match staged {
                    Some(Ok(())) => {
                        self.refresh_attachment_count();
                        self.notice("Clipboard images attached to the next prompt.");
                    }
                    Some(Err(error)) => self.notice(&error),
                    None => editor.handle_paste(&safe_text(&text)),
                }
                return true;
            }
            if let Some(bitmap) = self
                .clipboard(|clipboard| clipboard.get_image().ok())
                .flatten()
            {
                let staged = self
                    .attachments
                    .lock()
                    .expect("image attachments")
                    .stage_bitmap(bitmap);
                match staged {
                    Ok(()) => {
                        self.refresh_attachment_count();
                        self.notice("Clipboard image attached to the next prompt.");
                    }
                    Err(error) => self.notice(&error),
                }
                return true;
            }
        }
        if let Some(text) = self
            .clipboard(|clipboard| clipboard.get_text().ok())
            .flatten()
        {
            if allow_images {
                self.paste(&text, true);
            } else {
                editor.handle_paste(&safe_text(&text));
            }
            return true;
        }
        false
    }

    // A fresh drop has its own notice. If a recovered draft already has
    // a persistent counter, keep it in sync as files are added.
    fn refresh_attachment_count(&self) {
        if !self.attachment_status.get_children().is_empty() {
            self.show_staged_image_count();
        }
    }

    pub(crate) fn show_staged_image_count(&self) {
        let count = self.attachments.lock().expect("image attachments").len();
        if count > 0 {
            self.show_attachment_count(count);
        }
    }

    fn show_attachment_count(&self, count: usize) {
        self.attachment_status
            .replace_children(vec![Arc::new(Text::new(
                format!("Images attached: {count}"),
                1,
                0,
            ))]);
        self.terminal.request_render(false);
    }

    fn paste(&self, text: &str, clipboard: bool) {
        if self.paste_login(text) {
            return;
        }
        let mut attachments = self.attachments.lock().expect("image attachments");
        let before = attachments.len();
        let staged = attachments.stage(text);
        let added = attachments.len() - before;
        drop(attachments);
        match staged {
            Some(Ok(())) => {
                self.refresh_attachment_count();
                if clipboard {
                    self.notice(&format!("Attached {added} image(s) to the next prompt."));
                } else {
                    self.notice("Dropped images attached to the next prompt.");
                }
            }
            Some(Err(error)) => self.notice(&error),
            None => self.editor.handle_paste(&safe_text(text)),
        }
    }

    fn clear_mouse_selection(&self) {
        let press = self.mouse_press.lock().unwrap().take();
        self.selected_text.lock().unwrap().take();
        self.release_document(press.as_ref());
    }

    fn release_document(&self, press: Option<&MousePress>) {
        self.document.hold_selection(None);
        self.terminal.clear_selection();
        if let Some(press) =
            press.filter(|p| matches!(p.phase, PressPhase::Dragging(..)) && p.following)
        {
            if let Some(view) = self.terminal.get_primary_scroll_view() {
                if view.scroll_top() == press.top {
                    view.scroll_to_end();
                }
            }
        }
    }

    fn expire_mouse_press(&self) {
        let mut pending = self.mouse_press.lock().unwrap();
        let Some(press) = pending.as_mut() else {
            return;
        };
        let idle = press.last_event.elapsed();
        if idle >= Duration::from_secs(15) {
            drop(pending);
            self.cancel_mouse_press();
            return;
        }
        if let PressPhase::Dragging(column, row) = press.phase {
            if idle < Duration::from_secs(1) {
                return;
            }
            // A stationary pointer may be a lost release. Resume painting
            // without copying anything. A late Up at the same cell still
            // owns the original text, even if a tool has folded by then.
            *self.selected_text.lock().unwrap() = self.terminal.selection_text();
            self.release_document(Some(press));
            press.phase = PressPhase::Paused(column, row);
            drop(pending);
            self.refresh_tidy_search();
            self.terminal.request_render(false);
        }
    }

    fn cancel_mouse_press(&self) {
        if self.mouse_press.lock().unwrap().is_some() {
            self.clear_mouse_selection();
            self.refresh_tidy_search();
            self.terminal.request_render(false);
        }
    }

    // Terminals can coalesce a short drag into Down and Up. Replay the
    // original press only once movement is known, including on that path.
    fn start_drag(&self, press: &mut MousePress, focus: MouseEvent) -> bool {
        if matches!(press.phase, PressPhase::Dragging(..)) {
            return true;
        }
        self.selected_text.lock().unwrap().take();
        if self.transcript_origin() != press.origin {
            return false;
        }
        // Validate and acquire the *current* document between render passes.
        // Never replay movement against a superseded frame, even if the
        // viewport stayed at the same offset while a tool was folding.
        let held = self.terminal.update_components(|| {
            let view = self.terminal.get_primary_scroll_view()?;
            if view.scroll_top() != press.top || view.viewport_height() != press.height {
                return None;
            }
            let rows = view.rendered_document()?;
            if !press.origin.unchanged(
                press.rows.as_deref()?,
                &rows,
                press.top,
                press.height,
                press.down,
                focus,
            ) {
                return None;
            }
            self.document.hold_selection(Some(rows));
            Some(())
        });
        if held.is_none() {
            return false;
        }
        self.terminal.render_now(false);
        self.terminal.handle_selection_mouse_event(&press.down);
        true
    }

    fn transcript_origin(&self) -> TranscriptOrigin {
        TranscriptOrigin::from_stack(&self.panels.lock().unwrap().transcript)
    }

    fn transcript_hit(&self, origin: TranscriptOrigin, mouse: MouseEvent) -> Option<String> {
        self.terminal.thinking_region_hit(&origin.local(mouse)?)
    }

    fn mouse(&self, mouse: MouseEvent) {
        if self
            .terminal
            .handle_scroll_to_end_indicator_mouse_event(&mouse)
        {
            return;
        }
        if mouse.kind == MouseEventKind::Down(MouseButton::Left) && self.fullscreen {
            self.clear_mouse_selection();
            let origin = self.transcript_origin();
            let id = self.transcript_hit(origin, mouse);
            if let Some(row) = id
                .as_deref()
                .and_then(|id| id.strip_prefix("assistant-"))
                .and_then(|i| i.parse::<usize>().ok())
                .and_then(|i| self.assistants.get(i))
            {
                row.toggle_thinking(self.thinking_hidden());
                self.terminal.request_render(false);
                return;
            }
            self.terminal.update_components(|| {
                let view = self.terminal.get_primary_scroll_view();
                *self.mouse_press.lock().unwrap() = Some(MousePress {
                    down: mouse,
                    origin,
                    rows: view.as_ref().and_then(|view| view.rendered_document()),
                    top: view.as_ref().map_or(0, |view| view.scroll_top()),
                    height: view.as_ref().map_or(0, |view| view.viewport_height()),
                    following: view.is_some_and(|view| view.is_following_end()),
                    phase: PressPhase::Down,
                    region: id,
                    last_event: std::time::Instant::now(),
                });
            });
            return;
        }
        match mouse.kind {
            MouseEventKind::ScrollUp => self.terminal.scroll_by(-3),
            MouseEventKind::ScrollDown => self.terminal.scroll_by(3),
            MouseEventKind::Drag(MouseButton::Left) => {
                let mut pending = self.mouse_press.lock().unwrap();
                let Some(press) = pending.as_mut() else {
                    return;
                };
                if !self.start_drag(press, mouse) {
                    *pending = None;
                    return;
                }
                press.last_event = std::time::Instant::now();
                press.phase = PressPhase::Dragging(mouse.column, mouse.row);
                self.terminal.handle_selection_mouse_event(&mouse);
            }
            MouseEventKind::Up(MouseButton::Left) => {
                let Some(mut press) = self.mouse_press.lock().unwrap().take() else {
                    return;
                };
                let at_origin = (mouse.column, mouse.row) == (press.down.column, press.down.row);
                match press.phase {
                    PressPhase::Down if at_origin => {
                        self.click_group(&press);
                        return;
                    }
                    PressPhase::Paused(..) if at_origin => {
                        // A coalesced return to the anchor cancels the drag.
                        self.selected_text.lock().unwrap().take();
                        return;
                    }
                    PressPhase::Paused(x, y) if (x, y) == (mouse.column, mouse.row) => {
                        if self.auto_copy.load(Ordering::Relaxed) {
                            self.copy_mouse_selection(true);
                        }
                        return;
                    }
                    _ => {}
                }
                if !self.start_drag(&mut press, mouse) {
                    return;
                }
                self.terminal.handle_selection_mouse_event(&mouse);
                let dragged = self.terminal.selection_dragged();
                if dragged {
                    *self.selected_text.lock().unwrap() = self.terminal.selection_text();
                }
                self.document.hold_selection(None);
                if dragged {
                    // Publish updates deferred during the drag. Retire a
                    // highlight that would now mark unrelated text.
                    self.terminal.render_now(false);
                    if self.terminal.selection_text().as_deref()
                        != self.selected_text.lock().unwrap().as_deref()
                    {
                        self.terminal.clear_selection();
                    }
                    if self.auto_copy.load(Ordering::Relaxed) {
                        self.copy_mouse_selection(true);
                    }
                }
                self.refresh_tidy_search();
            }
            _ => {}
        }
    }

    fn click_group(&self, press: &MousePress) {
        let Some(id) = &press.region else { return };
        if self.search.is_active()
            || self.dialog_open()
            || self.transcript_origin() != press.origin
            || self.transcript_hit(press.origin, press.down).as_ref() != Some(id)
            || !self.transcript.toggle(id)
        {
            return;
        }
        // Keep the clicked heading reachable on expansion.
        if let Some(scroll) = self.terminal.get_primary_scroll_view() {
            let top = scroll.scroll_top();
            self.terminal.render_now(false);
            if scroll.scroll_top() > top {
                scroll.scroll_to(top);
            }
        }
        self.terminal.request_render(true);
    }

    pub(crate) fn show_completion(&self, draft: (String, usize), reply: &Value) {
        self.completion.show(draft, reply);
        self.terminal.request_render(false);
    }

    pub(crate) fn just_completed(&self, draft: &(String, usize)) -> bool {
        self.completion.just_completed(draft)
    }

    pub(crate) fn prepare_completion(&self, draft: (String, usize), reply: &Value) {
        self.completion.prepare(draft, reply);
    }

    pub(crate) fn accept_completion(&self) {
        self.completion_key(&KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        self.terminal.request_render(false);
    }

    fn completion_key(&self, key: &KeyEvent) -> bool {
        let accepted = self.completion.key(key, &self.editor);
        if accepted && key.code == KeyCode::Tab && self.editor.get_text() == "/login " {
            *self.login_args.lock().unwrap() = Some(Editor::simple());
        }
        accepted
    }

    /// Wakeup handle the input reader notifies after queueing an event.
    /// A permit raised between waits is retained, so a keystroke that lands
    /// before the host loop registers the waiter cannot be lost.
    pub(crate) fn input_wake(&self) -> Arc<tokio::sync::Notify> {
        self.input_wake.clone()
    }

    pub(crate) fn clear_completion(&self) {
        if self.completion.clear() {
            self.terminal.request_render(false);
        }
    }

    fn app_key(&self, key: &KeyEvent) -> Option<Input> {
        if !self.has_prompt_draft() {
            let view = self.terminal.get_primary_scroll_view();
            if self.bound(key, keys::PAGE_UP) && view.as_ref().is_none_or(|v| v.scroll_top() == 0) {
                return Some(Input::History(HistoryStep::Older));
            }
            if self.bound(key, keys::PAGE_DOWN)
                && view.as_ref().is_none_or(|v| {
                    v.scroll_top().saturating_add(v.viewport_height()) >= v.content_height()
                })
            {
                return Some(Input::History(HistoryStep::Newer));
            }
            if self.fullscreen && self.bound(key, keys::BOTTOM) {
                return Some(Input::History(HistoryStep::Latest));
            }
        }
        if self.bound(key, keys::DEQUEUE) {
            return Some(Input::Dequeue);
        }
        if key.code == KeyCode::Tab && key.modifiers.is_empty() {
            let draft = self.editor.get_text();
            if !draft.is_empty() {
                return Some(Input::Shortcut(Shortcut::CompleteCommand));
            }
        }
        [
            (keys::TOOLS_EXPAND, Shortcut::ToggleToolOutputs),
            (keys::THINKING_TOGGLE, Shortcut::ToggleThinkingVisibility),
            (keys::MESSAGE_COPY, Shortcut::Copy),
            (keys::EXTERNAL_EDITOR, Shortcut::ExternalEditor),
            (keys::MODEL_SELECT, Shortcut::ChooseModel),
            (
                keys::MODEL_CYCLE_FORWARD,
                Shortcut::Model { backwards: false },
            ),
            (
                keys::MODEL_CYCLE_BACKWARD,
                Shortcut::Model { backwards: true },
            ),
            (keys::THINKING_CYCLE, Shortcut::Thinking),
            #[cfg(unix)]
            (keys::SUSPEND, Shortcut::Suspend),
        ]
        .into_iter()
        .find(|(id, _)| self.bound(key, id))
        .map(|(_, shortcut)| Input::Shortcut(shortcut))
    }

    fn navigate_key(&self, key: &KeyEvent) -> bool {
        if matches!(key.code, KeyCode::Up | KeyCode::Down)
            && key.modifiers.is_empty()
            && !self.has_attachments()
            && self
                .prompt_recall
                .lock()
                .expect("prompt history")
                .navigate(&self.editor, key.code == KeyCode::Up)
        {
            self.terminal.request_render(false);
            return true;
        }
        if !self.fullscreen || self.has_prompt_draft() {
            return false;
        }
        if self.bound(key, keys::TOP) {
            self.terminal.scroll_to_top();
        } else if self.bound(key, keys::PAGE_DOWN) || self.bound(key, keys::PAGE_UP) {
            let height = self
                .terminal
                .get_primary_scroll_view()
                .map_or(1, |view| view.viewport_height());
            let page = height.saturating_sub(4).clamp(1, i32::MAX as usize) as i32;
            self.terminal.scroll_by(if self.bound(key, keys::PAGE_UP) {
                -page
            } else {
                page
            });
        } else {
            return false;
        }
        true
    }

    pub(crate) fn document_size(&self) -> (usize, usize) {
        (
            self.terminal.width(),
            self.terminal
                .get_primary_scroll_view()
                .map_or(22, |s| s.viewport_height()),
        )
    }
    pub(crate) fn document(&self, frame: &Value) {
        self.document.update(frame, self.document_size().1);
        self.terminal.request_render(false);
    }
    pub(crate) fn reset_side_view(&self) {
        self.side.lock().unwrap().reset();
        self.sync_side();
    }
    pub(crate) fn set_side_view(&self, view: &Value) {
        self.side
            .lock()
            .unwrap()
            .update(view, self.terminal_progress);
        self.sync_side();
        self.terminal.request_render(false);
    }
    pub(crate) fn sync_side(&self) {
        let suspended = self.dialog_open();
        self.side.lock().unwrap().sync(self, suspended);
    }
    pub(crate) fn side_focused(&self) -> bool {
        self.side.lock().unwrap().focused()
    }
    pub(crate) fn side_result(&self, question: &str, result: Result<Value, String>) {
        self.side.lock().unwrap().result(question, result);
        self.terminal.request_render(false);
    }
    pub(crate) fn set_panels(&self, panels: Value) {
        self.panels
            .lock()
            .unwrap()
            .replace(panels, &self.terminal, self.fullscreen);
    }

    pub(crate) fn configure_shortcuts(&self, names: &Value) {
        *self.shortcut_names.lock().unwrap() = names
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        self.claimed_keys.lock().unwrap().clear();
    }

    pub(crate) fn extension_key_payload(key: KeyEvent) -> Value {
        let name = match key.code {
            KeyCode::Char(' ') => "space".into(),
            KeyCode::Esc => "escape".into(),
            KeyCode::Char(ch) => ch.to_ascii_lowercase().to_string(),
            KeyCode::F(n) => format!("f{n}"),
            code => format!("{code:?}").to_ascii_lowercase(),
        };
        serde_json::json!({"type":"extension_key","key":name,
            "kind":match key.kind { KeyEventKind::Press => "press", KeyEventKind::Release => "release", KeyEventKind::Repeat => "repeat" },
            "ctrl":key.modifiers.contains(KeyModifiers::CONTROL),"shift":key.modifiers.contains(KeyModifiers::SHIFT),"alt":key.modifiers.contains(KeyModifiers::ALT)})
    }

    pub(crate) fn finish_extension_key(&self, key: KeyEvent, claimed: bool) {
        if !claimed {
            *self.replay_key.lock().unwrap() = Some(key);
        }
        if claimed && key.kind == KeyEventKind::Press {
            self.claimed_keys.lock().unwrap().insert(key.code);
        }
    }

    pub(crate) fn finish_completion(&self, key: KeyEvent) -> Result<Option<Input>, String> {
        self.handle_terminal_event(false, Event::Key(key), true)
    }

    pub(crate) fn key_sequence(&self) -> usize {
        self.key_sequence.load(Ordering::Relaxed)
    }

    pub fn poll(&self) -> Result<Option<Input>, String> {
        self.poll_input(None)
    }
    pub fn poll_picker(&self, menu: &mut SessionMenu) -> Result<Option<Input>, String> {
        self.poll_input(Some(menu))
    }
    fn poll_input(&self, picker: Option<&mut SessionMenu>) -> Result<Option<Input>, String> {
        let input = self.drain_input(picker)?;
        self.flush_search();
        Ok(input)
    }

    fn drain_input(&self, mut picker: Option<&mut SessionMenu>) -> Result<Option<Input>, String> {
        self.terminal.ensure_size();
        // Do not let subsequent typing overtake a pending confirmation.
        // The caller still advances discovery by one bounded page per tick.
        if let Some(menu) = picker.as_deref_mut() {
            if menu.pending_key.is_some() && menu.has_more() {
                return Ok(None);
            }
            if let Some(key) = menu.pending_key.take() {
                return self.handle_terminal_event(true, Event::Key(key), false);
            }
        }
        let input = self.input.as_ref().ok_or("terminal input is unavailable")?;
        let events = input.events.as_ref().expect("live input reader");
        // Drain a bounded burst of queued edits per tick. Stop at the first
        // action so a submit, dialog transition or shortcut is handled before
        // the next key. Never wait for more input or starve the RPC stream.
        let started = std::time::Instant::now();
        for _ in 0..256 {
            let replay = self.replay_key.lock().unwrap().take();
            let event = if let Some(key) = replay {
                Event::Key(key)
            } else {
                match events.try_recv() {
                    Ok(event) => event.map_err(|error| error.to_string())?,
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        return Err("terminal input reader closed".into())
                    }
                }
            };
            // Editor and modal keys may be consumed without an Input action.
            // Count each physical key once, ignoring releases and replays.
            if replay.is_none()
                && matches!(&event, Event::Key(k) if k.kind != KeyEventKind::Release)
            {
                self.key_sequence.fetch_add(1, Ordering::Relaxed);
            }
            // Only the startup selector owns the wheel. In /session the
            // wheel scrolls the transcript and must never change the target.
            let event = match event {
                Event::Mouse(mouse) if picker.as_ref().is_some_and(|m| m.startup) => {
                    let code = match mouse.kind {
                        MouseEventKind::ScrollUp => KeyCode::Up,
                        MouseEventKind::ScrollDown => KeyCode::Down,
                        _ => continue,
                    };
                    Event::Key(KeyEvent::new(code, KeyModifiers::NONE))
                }
                other => other,
            };
            if let (Some(menu), Event::Key(key)) = (picker.as_deref_mut(), &event) {
                if menu.defer_key(*key) {
                    return Ok(None);
                }
            }
            if let Some(action) =
                self.handle_terminal_event(picker.is_some(), event, replay.is_some())?
            {
                return Ok(Some(action));
            }
            if started.elapsed() >= std::time::Duration::from_millis(5) {
                break;
            }
        }
        Ok(None)
    }

    fn handle_terminal_event(
        &self,
        picker: bool,
        event: Event,
        replay: bool,
    ) -> Result<Option<Input>, String> {
        // A new keyboard interaction supersedes a missing mouse release.
        // Keep a real drag intact for copy and for Ctrl+O during selection.
        match &event {
            Event::Key(key) if key.kind != KeyEventKind::Release => {
                let keep_drag = self
                    .mouse_press
                    .lock()
                    .unwrap()
                    .as_ref()
                    .is_some_and(|p| p.phase != PressPhase::Down)
                    && (self.bound(key, keys::MESSAGE_COPY) || self.bound(key, keys::TOOLS_EXPAND));
                if !keep_drag {
                    self.cancel_mouse_press();
                }
            }
            Event::Paste(_) | Event::FocusLost => self.cancel_mouse_press(),
            _ => {}
        }
        if !picker {
            let side_action = self.side.lock().unwrap().input(self, &event);
            if let Some(action) = side_action {
                // A drag that crosses into the side thread no longer has a
                // valid endpoint in the main transcript. Retire it now.
                if let Event::Mouse(mouse) = &event {
                    if matches!(
                        mouse.kind,
                        MouseEventKind::Down(MouseButton::Left)
                            | MouseEventKind::Drag(MouseButton::Left)
                            | MouseEventKind::Up(MouseButton::Left)
                    ) {
                        self.cancel_mouse_press();
                    }
                }
                return Ok(action);
            }
        }
        if let Event::Key(key) = &event {
            if !self.dialog_open() && !self.search.is_active() && key.kind != KeyEventKind::Release
            {
                if let Some(result) = self.login_key(*key) {
                    return Ok(result);
                }
            }
            if !replay && !self.shortcut_names.lock().unwrap().is_empty() {
                let release = key.kind == KeyEventKind::Release
                    && self.claimed_keys.lock().unwrap().remove(&key.code);
                if release
                    || (!self.dialog_open()
                        && !self.search.is_active()
                        && (self.editor.get_text().is_empty() || matches!(key.code, KeyCode::F(_))))
                {
                    let payload = Self::extension_key_payload(*key);
                    if self
                        .shortcut_names
                        .lock()
                        .unwrap()
                        .contains(payload["key"].as_str().unwrap_or_default())
                    {
                        return Ok(Some(Input::Shortcut(Shortcut::ExtensionKey(*key))));
                    }
                }
            }
        }
        match event {
            Event::Key(key)
                if picker
                    && key.kind == KeyEventKind::Press
                    && key.code == KeyCode::Tab
                    && key.modifiers.is_empty() =>
            {
                return Ok(Some(Input::Shortcut(Shortcut::CompleteCommand)))
            }
            Event::Key(key) if key.kind != KeyEventKind::Release => {
                let question = self.question.lock().expect("question editor");
                if question.is_none() {
                    // Tab accepts a ghost only while the main editor owns the
                    // surface: no dialog, picker, search or completion menu, no
                    // staged attachments, and an empty draft. Search and
                    // completion keep priority over the suggestion.
                    if !picker
                        && key.code == KeyCode::Tab
                        && key.modifiers.is_empty()
                        && !self.search.is_active()
                        && !self.completion.is_visible()
                        && !self.has_attachments()
                        && self.accept_ghost_suggestion()
                    {
                        self.terminal.request_render(false);
                        return Ok(None);
                    }
                    if !picker
                        && !replay
                        && !self.search.is_active()
                        && self.completion.needs_lookup(&key, &self.editor)
                    {
                        return Ok(Some(Input::Shortcut(Shortcut::ResolveCompletion(key))));
                    }
                    if self.completion_key(&key) {
                        self.terminal.request_render(false);
                        return Ok(None);
                    }
                    if self.bound(&key, keys::EXIT) {
                        if !self.has_prompt_draft() {
                            return Ok(Some(Input::Shortcut(Shortcut::Exit)));
                        }
                        self.editor.handle_key(key);
                        self.terminal.request_render(false);
                        return Ok(None);
                    }
                    if self.search.is_active() {
                        self.search_key(key);
                        return Ok(None);
                    }
                    if self.bound(&key, keys::SEARCH) {
                        self.open_search("");
                        return Ok(None);
                    }
                    if self.bound(&key, keys::CLEAR) {
                        return Ok((key.kind != KeyEventKind::Repeat).then_some(Input::Interrupt));
                    }
                    if self.bound(&key, keys::INTERRUPT) {
                        return Ok(Some(Input::Escape));
                    }
                    if let Some(input) = self.app_key(&key) {
                        return Ok(Some(input));
                    }
                } else if let Some(dialog) = question.as_ref() {
                    // Modal keys belong to the focused widget. Rebinding
                    // app.clear or app.interrupt only changes the prompt.
                    if key.code == KeyCode::Esc {
                        return Ok(Some(Input::Escape));
                    }
                    if key.modifiers == KeyModifiers::CONTROL
                        && key.code == KeyCode::Char('c')
                        && !matches!(
                            dialog.editor,
                            DialogEditor::ProviderField(_) | DialogEditor::Protocol(_)
                        )
                    {
                        return Ok((key.kind != KeyEventKind::Repeat).then_some(Input::Interrupt));
                    }
                }
                #[cfg(any(target_os = "linux", target_os = "macos", windows))]
                if self.bound(&key, keys::PASTE_IMAGE) {
                    let pasted = match question.as_ref().map(|question| &question.editor) {
                        Some(editor @ (DialogEditor::Picker(_) | DialogEditor::Ask(_))) => self
                            .clipboard(|c| c.get_text().ok())
                            .flatten()
                            .is_some_and(|text| {
                                editor.paste(&self.terminal, &text);
                                true
                            }),
                        Some(DialogEditor::Protocol(_) | DialogEditor::Waiting) => true,
                        Some(
                            DialogEditor::SingleLine(editor) | DialogEditor::ProviderField(editor),
                        ) => self
                            .clipboard(|clipboard| clipboard.get_text().ok())
                            .flatten()
                            .is_some_and(|text| {
                                editor.handle_paste(&safe_text(&text));
                                true
                            }),
                        Some(DialogEditor::Text(editor)) => self.paste_clipboard(editor, false),
                        None => self.paste_clipboard(&self.editor, true),
                    };
                    if pasted {
                        self.terminal.request_render(false);
                        return Ok(None);
                    }
                }
                if let Some(question) = question.as_ref() {
                    if matches!(&question.editor,DialogEditor::Picker(view) if matches!(view.as_ref(),PickerView::Page(_)))
                        && matches!(key.code, KeyCode::PageUp | KeyCode::PageDown)
                    {
                        return Ok(Some(Input::Shortcut(Shortcut::BrowsePage {
                            older: key.code == KeyCode::PageDown,
                        })));
                    }
                    let activate = key.code == KeyCode::Enter
                        || (key.code == KeyCode::Char(' ')
                            && matches!(&question.editor,DialogEditor::Picker(view) if view.settings_index().is_some()));
                    let picker_enter = key.code == KeyCode::Enter
                        && matches!(&question.editor, DialogEditor::Picker(_));
                    if picker_enter || (activate && key.modifiers.is_empty()) {
                        if matches!(&question.editor,DialogEditor::Ask(answer) if answer.open_freeform())
                        {
                            self.terminal.request_render(false);
                            return Ok(None);
                        }
                        return Ok(Some(Input::Submit {
                            text: question.editor.value(),
                            follow_up: false,
                        }));
                    }
                    question.editor.key(&self.terminal, key);
                } else if self.bound(&key, keys::MESSAGE_FOLLOW_UP) {
                    if self.editor.get_expanded_text().trim().is_empty() && !self.has_attachments()
                    {
                        return Ok(None);
                    }
                    let text = self.take_editor_text();
                    self.prompt_recall
                        .lock()
                        .expect("prompt history")
                        .stop_browsing();
                    return Ok(Some(Input::Submit {
                        text,
                        follow_up: true,
                    }));
                } else if !self.navigate_key(&key) {
                    self.editor.handle_key(key);
                    if self.editor.has_selection() {
                        self.clear_mouse_selection();
                    }
                }
            }
            Event::Paste(text) => {
                let question = self.question.lock().expect("question editor");
                if let Some(question) = question.as_ref() {
                    question.editor.paste(&self.terminal, &text);
                } else if self.search.is_active() {
                    let mut query = self.search.get_query();
                    query.push_str(&text);
                    self.set_search_query(&query);
                } else {
                    self.paste(&text, false);
                }
            }

            Event::Resize(..) => {
                self.clear_mouse_selection();
                self.terminal.note_resize();
                self.terminal.ensure_size();
                self.panels
                    .lock()
                    .unwrap()
                    .reflow(&self.terminal, self.fullscreen);
                self.refresh_tidy_search();
            }
            Event::Mouse(mouse) => self.mouse(mouse),
            _ => return Ok(None),
        }
        self.terminal.request_render(false);
        Ok(self.submissions.try_recv().ok().map(|text| {
            self.clear_completion();
            self.prompt_recall
                .lock()
                .expect("prompt history")
                .stop_browsing();
            Input::Submit {
                text,
                follow_up: false,
            }
        }))
    }
}

// Regular mode stops with CRLF at the hardware cursor, which normally sits
// inside the editor. Let the renderer move to the last painted row using its
// own scrollback ledger. No fixed footer height or absolute row is reliable.
struct ExitLayout(Arc<dyn Component>);

impl Component for ExitLayout {
    fn render(&self, width: usize) -> Vec<String> {
        let mut lines = self.0.render(width);
        if let Some(last) = lines.last_mut() {
            // The main-screen renderer uses the last row with a cursor marker
            // and strips all markers before diffing the text.
            last.insert_str(0, rpi_tui::CURSOR_MARKER);
        }
        lines
    }

    fn invalidate(&self) {
        self.0.invalidate();
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        drop(self.input.take());
        if !self.fullscreen && !std::thread::panicking() {
            if let Some(root) = self.terminal.get_layout_root() {
                self.terminal
                    .set_layout_root(Some(Arc::new(ExitLayout(root))));
                self.terminal.render_now(false);
            }
        }
        self.terminal.stop(Default::default());
    }
}

struct TerminalInput {
    stop: Arc<AtomicBool>,
    events: Option<mpsc::Receiver<io::Result<Event>>>,
    worker: Option<JoinHandle<()>>,
}

impl TerminalInput {
    fn start(
        terminal: Arc<TuiAltScreen>,
        progress: bool,
        waking: Arc<tokio::sync::Notify>,
    ) -> io::Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = stop.clone();
        let (sender, events) = mpsc::sync_channel(64);
        let worker = std::thread::Builder::new()
            .name("rpi-tui-input".into())
            .spawn(move || {
                let mut filter = ReplyFilter::default();
                if progress {
                    match program_status_override(|key| std::env::var_os(key)) {
                        Some(true) => terminal.note_program_status_reply(),
                        Some(false) => {}
                        None => {
                            filter = ReplyFilter::armed(std::time::Instant::now());
                            terminal.probe_program_status();
                        }
                    }
                }
                #[cfg(windows)]
                if let Err(error) =
                    windows_paste::read_loop(&terminal, &mut filter, &stopping, &sender, &waking)
                {
                    let _ = sender.send(Err(error));
                }
                #[cfg(not(windows))]
                while !stopping.load(Ordering::Acquire) {
                    match Self::read_filtered(&terminal, &mut filter, Duration::from_millis(50)) {
                        Ok(None) => continue,
                        Ok(Some(event)) => {
                            if sender.send(Ok(event)).is_err() {
                                return;
                            }
                            waking.notify_one();
                        }
                        Err(error) => {
                            let _ = sender.send(Err(error));
                            return;
                        }
                    }
                }
            })?;
        Ok(Self {
            stop,
            events: Some(events),
            worker: Some(worker),
        })
    }

    fn read_filtered(
        terminal: &TuiAltScreen,
        filter: &mut ReplyFilter,
        timeout: Duration,
    ) -> io::Result<Option<Event>> {
        use std::time::Instant;
        if let Some(event) = filter.pop_ready(Instant::now()) {
            return Ok(Some(event));
        }
        if event::poll(timeout)? && filter.feed(event::read()?, Instant::now()) {
            terminal.note_program_status_reply();
        }
        Ok(filter.pop_ready(Instant::now()))
    }
}

impl Drop for TerminalInput {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        // Release a sender waiting on the bounded queue before joining it.
        drop(self.events.take());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// An explicit RPI setting takes precedence over the legacy PI variable,
/// including when it requests automatic detection.
fn program_status_override(lookup: impl Fn(&str) -> Option<std::ffi::OsString>) -> Option<bool> {
    lookup("RPI_PROGRAM_STATUS")
        .or_else(|| lookup("PI_PROGRAM_STATUS"))
        .and_then(|value| match value.to_string_lossy().as_ref() {
            "1" | "true" | "on" => Some(true),
            "0" | "false" | "off" => Some(false),
            _ => None,
        })
}

fn remote_terminal_with(has_env: impl FnMut(&str) -> bool) -> bool {
    ["SSH_CONNECTION", "SSH_CLIENT", "SSH_TTY", "MOSH_CONNECTION"]
        .into_iter()
        .any(has_env)
}

fn remote_terminal() -> bool {
    remote_terminal_with(|key| std::env::var_os(key).is_some())
}

/// On Linux the native clipboard backend (`arboard`) is X11-only: it is built
/// without Wayland data control. Without a non-empty DISPLAY — headless
/// containers, or pure Wayland without XWayland — the terminal's OSC 52
/// sequence is the only usable clipboard route. Matching the native TUI, an
/// empty DISPLAY counts as missing and Termux keeps its own clipboard.
fn linux_needs_osc52_clipboard() -> bool {
    linux_needs_osc52_clipboard_with(|key| std::env::var_os(key))
}

fn linux_needs_osc52_clipboard_with(
    mut lookup: impl FnMut(&str) -> Option<std::ffi::OsString>,
) -> bool {
    cfg!(target_os = "linux")
        && lookup("DISPLAY").is_none_or(|value| value.is_empty())
        && lookup("TERMUX_VERSION").is_none_or(|value| value.is_empty())
}

fn osc52_sequence(text: &str, configured: Option<&str>) -> Option<String> {
    let limit = configured
        .and_then(|s| s.trim().parse::<usize>().ok())
        .unwrap_or(100_000);
    if limit != 0 && base64::encoded_len(text.len(), true)? > limit {
        return None;
    }
    let mut sequence = String::from("\x1b]52;c;");
    STANDARD.encode_string(text, &mut sequence);
    sequence.push('\x07');
    Some(sequence)
}

pub(crate) fn tool_arguments(block: &Value) -> String {
    safe_excerpt(&block["arguments"].to_string(), 4096)
}

fn task_role(name: Option<&str>) -> Option<&'static str> {
    match name? {
        "todo" => Some("todo"),
        "plan_mode_start" | "plan_mode_complete" => Some("plan-mode"),
        _ => None,
    }
}

fn text_content(value: &Value) -> String {
    if let Some(text) = value.as_str() {
        return text.to_owned();
    }
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|part| part["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

fn safe_text(value: &str) -> String {
    rpi_tui::strip_ansi(value)
        .chars()
        .filter(|ch| !ch.is_control() || matches!(ch, '\n' | '\t'))
        .collect()
}

#[cfg(test)]
mod editor_tests {
    use super::*;

    #[test]
    fn assistant_diagnostics_use_native_error_rows_and_stop_reason_fallbacks() {
        let message = serde_json::json!({
            "stopReason": "aborted",
            "errorMessage": "abort error: Request was aborted"
        });
        let rendered = error_row(assistant_diagnostic(&message).unwrap()).render(80);
        assert_eq!(
            rpi_tui::strip_ansi(&rendered[0]).trim_end(),
            "   ✗ abort error: Request was aborted"
        );
        for (reason, fallback) in [
            ("aborted", "Request aborted."),
            ("error", "Provider request failed."),
            ("length", "Response was truncated at the output-token limit"),
        ] {
            let message = serde_json::json!({"stopReason":reason,"errorMessage":"  "});
            assert!(assistant_diagnostic(&message)
                .unwrap()
                .starts_with(fallback));
        }
        let complete = serde_json::json!({"stopReason":"stop","errorMessage":"stale"});
        assert!(assistant_diagnostic(&complete).is_none());
    }

    #[test]
    fn run_summary_elapsed_label_keeps_compact_units() {
        assert_eq!(format_run_elapsed(Duration::from_millis(840)), "840ms");
        assert_eq!(format_run_elapsed(Duration::from_secs(12)), "12s");
        assert_eq!(format_run_elapsed(Duration::from_secs(75)), "1m 15s");
        assert_eq!(format_run_elapsed(Duration::from_secs(3720)), "1h 2m");
    }

    #[test]
    fn program_status_honors_both_names_and_prefers_rpi() {
        let parse = |rpi: Option<&str>, pi: Option<&str>| {
            program_status_override(|key| match key {
                "RPI_PROGRAM_STATUS" => rpi.map(Into::into),
                "PI_PROGRAM_STATUS" => pi.map(Into::into),
                _ => unreachable!(),
            })
        };
        for (values, enabled) in [(["1", "true", "on"], true), (["0", "false", "off"], false)] {
            for value in values {
                assert_eq!(parse(Some(value), None), Some(enabled));
                assert_eq!(parse(None, Some(value)), Some(enabled));
            }
        }
        assert_eq!(parse(Some("off"), Some("1")), Some(false));
        assert_eq!(parse(Some("auto"), Some("1")), None);
        assert_eq!(parse(None, None), None);
    }

    #[test]
    fn remote_clipboard_detection_includes_ssh_tty_but_not_osc52_preference() {
        for marker in ["SSH_CONNECTION", "SSH_CLIENT", "SSH_TTY", "MOSH_CONNECTION"] {
            assert!(remote_terminal_with(|key| key == marker), "{marker}");
        }
        assert!(!remote_terminal_with(|key| key == "PI_CLIPBOARD_OSC52"));
    }

    #[test]
    fn linux_needs_osc52_clipboard_uses_nonempty_x11_display_and_termux() {
        let check = |display: Option<&str>, termux: Option<&str>| {
            linux_needs_osc52_clipboard_with(|key| match key {
                "DISPLAY" => display.map(Into::into),
                "TERMUX_VERSION" => termux.map(Into::into),
                _ => None,
            })
        };
        if cfg!(target_os = "linux") {
            assert!(check(None, None), "headless Linux needs OSC 52");
            assert!(check(Some(""), None), "an empty DISPLAY is not X11");
            assert!(!check(Some(":0"), None), "X11 keeps the native clipboard");
            assert!(
                !check(None, Some("0.118.0")),
                "Termux keeps its own clipboard"
            );
        } else {
            assert!(!check(None, None));
        }
    }

    #[test]
    fn osc52_limit_counts_encoded_bytes_including_padding() {
        assert_eq!(
            osc52_sequence("甲", Some(" 4 ")).as_deref(),
            Some("\x1b]52;c;55Sy\x07")
        );
        assert!(osc52_sequence("a", Some("3")).is_none());
        assert!(osc52_sequence("abcd", Some("4")).is_none());
        let text = "a".repeat(75_001);
        assert!(osc52_sequence(&text, None).is_none());
        assert!(osc52_sequence(&text, Some("invalid")).is_none());
        assert!(osc52_sequence(&text, Some("0")).is_some());
    }

    #[test]
    fn recall_preserves_a_multiline_draft_and_cursor() {
        let mut history = PromptRecall::default();
        let editor = Editor::simple();
        history.remember("older");
        history.remember("newest");
        editor.set_text("你好\ndraft");
        editor.set_cursor(0, 3);
        assert!(history.navigate(&editor, true));
        assert_eq!(editor.get_text(), "newest");
        assert!(history.navigate(&editor, true));
        assert_eq!(editor.get_text(), "older");
        assert!(history.navigate(&editor, false));
        assert!(history.navigate(&editor, false));
        assert_eq!(editor.get_text(), "你好\ndraft");
        assert_eq!(editor.cursor_position(), (0, 3));
    }

    #[test]
    fn extension_draft_reports_the_utf8_byte_cursor() {
        let editor = Editor::simple();
        editor.set_text("first\n甲乙 xyz");
        editor.set_cursor(1, 3);
        assert_eq!(editor_draft(&editor), ("first\n甲乙 xyz".into(), 9));
    }
    #[test]
    fn ghost_editor_renders_dim_suggestion_only_when_empty() {
        let editor = Arc::new(Editor::simple());
        editor.set_focused(true);
        let ghost = Arc::new(Mutex::new(Some("Run the tests".to_string())));
        let view = GhostEditor {
            editor: editor.clone(),
            ghost: ghost.clone(),
            padding_x: 1,
        };
        let rendered = view.render(40).join("\n");
        assert!(rendered.contains("Run the tests"), "{rendered:?}");
        assert!(
            rendered.contains("\x1b[2m"),
            "ghost must be dim: {rendered:?}"
        );
        for line in view.render(40) {
            assert!(
                rpi_tui::visible_width(&line) <= 40,
                "line wider than width: {line:?}"
            );
        }
        editor.set_text("typed");
        let rendered = view.render(40).join("\n");
        assert!(!rendered.contains("Run the tests"));
        editor.set_text("");
        *ghost.lock().unwrap() = None;
        let rendered = view.render(40).join("\n");
        assert!(!rendered.contains("Run the tests"));
    }
}
