//! Dedicated side workspace. Only the main editor participates in the draft
//! subscription. The native session owns thread IDs, turns and admission.
use super::*;
use rpi_tui::scroll_view::{FollowMode, OverscrollMode, ScrollViewOptions, ScrollbarMode};
use rpi_tui::{HStack, StackEntryOptions, UserMessageComponent};

struct Turn {
    user: Arc<UserMessageComponent>,
    assistant: Arc<AssistantMessageComponent>,
    text: String,
}

pub(super) struct Side {
    pub workspace: Arc<HStack>,
    main: Arc<VStack>,
    root: Arc<VStack>,
    header: Arc<Text>,
    content: Arc<Container>,
    scroll: Arc<ScrollView>,
    editor: Arc<Editor>,
    queued: Arc<Text>,
    notice: Arc<Text>,
    turns: HashMap<String, Turn>,
    pending: VecDeque<String>,
    thread: Option<String>,
    revision: u64,
    visible: bool,
    focused: bool,
    geometry: Option<(usize, usize, bool)>,
}

struct RegularView(Arc<VStack>, usize);
impl Component for RegularView {
    fn render(&self, width: usize) -> Vec<String> {
        rpi_tui::layout::render_layout_frame(self.0.clone(), width, self.1).lines
    }
    fn invalidate(&self) {
        self.0.invalidate();
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

impl Side {
    pub fn new(
        main: Arc<VStack>,
        panels: &panels::Panels,
        footer: Arc<crate::footer::Footer>,
        keys: Arc<Keybindings>,
    ) -> Self {
        let workspace = Arc::new(HStack::from_entries(vec![StackEntry::new(main.clone())
            .basis(0)
            .grow(1)
            .min_size(1)]));
        let header = Arc::new(Text::new("BTW", 0, 0));
        let queued = Arc::new(Text::new("", 0, 0));
        let notice = Arc::new(Text::new("", 0, 0));
        let content = Arc::new(Container::new());
        let scroll = Arc::new(ScrollView::new(
            content.clone(),
            ScrollViewOptions {
                follow: FollowMode::End,
                primary: false,
                overscroll: OverscrollMode::Contain,
                scrollbar: ScrollbarMode::Always,
                preserve_manual_position: true,
                ..Default::default()
            },
        ));
        let editor = Arc::new(Editor::new(
            EditorOptions::default(),
            EditorStyle::default(),
            keys,
        ));
        let root = Arc::new(VStack::from_entries(vec![
            StackEntry::new(header.clone()).shrink(0).max_size(1),
            StackEntry::new(scroll.clone()).basis(0).grow(1).min_size(1),
            StackEntry::new(queued.clone()).max_size(3),
            StackEntry::new(notice.clone()).max_size(2),
            StackEntry::new(Arc::new(Text::new(
                "Enter ask · PgUp/PgDn · Ctrl+End latest · Esc hide · Ctrl+C cancel",
                0,
                0,
            )))
            .shrink(0)
            .max_size(1),
            StackEntry::new(panels.above.clone()),
            StackEntry::new(editor.clone()).min_size(3).max_size(8),
            StackEntry::new(panels.below.clone()),
            StackEntry::new(footer),
            StackEntry::new(panels.footer.clone()),
        ]));
        Self {
            workspace,
            main,
            root,
            header,
            content,
            scroll,
            editor,
            queued,
            notice,
            turns: HashMap::new(),
            pending: VecDeque::new(),
            thread: None,
            revision: 0,
            visible: false,
            focused: false,
            geometry: None,
        }
    }

    pub fn reset(&mut self) {
        self.thread = None;
        self.visible = false;
        self.focused = false;
        self.editor.clear();
        self.editor.set_working(None);
        self.turns.clear();
        self.pending.clear();
        self.content.clear();
        self.notice.set_text("");
        self.queued.set_text("");
        self.scroll.scroll_to_end();
    }

    pub fn update(&mut self, view: &Value, progress: bool) {
        let Some(id) = view["threadId"].as_str() else {
            self.visible = false;
            self.focused = false;
            return;
        };
        if self.thread.as_deref() != Some(id) {
            self.reset();
            self.thread = Some(id.to_owned());
        }
        let revision = view["focusRevision"].as_u64().unwrap_or_default();
        if !self.visible || revision != self.revision {
            self.focused = true;
        }
        self.visible = true;
        self.revision = revision;
        let status = safe_text(view["status"].as_str().unwrap_or("idle"));
        let history = if view["historyTruncated"] == true {
            " · recent history only"
        } else {
            ""
        };
        self.header.set_text(format!("BTW · {status}{history}"));
        let running = progress && status == "running";
        if running != self.editor.working().is_some() {
            self.editor
                .set_working(running.then(|| rpi_tui::editor::WorkingState {
                    started_at: std::time::Instant::now(),
                    message: "Working…".into(),
                }));
        }
        // RPC supplies the queue length. Keep only admitted, still-queued
        // labels from this terminal, never infer another client's text.
        let count = view["queued"].as_u64().unwrap_or_default() as usize;
        while self.pending.len() > count {
            self.pending.pop_front();
        }
        let queued = self.pending.iter().take(2).cloned().collect::<Vec<_>>();
        self.queued.set_text(if count == 0 {
            String::new()
        } else if count == queued.len() || queued.len() == 2 {
            format!("Queued ({count}): {}", queued.join(" · "))
        } else {
            format!("Queued ({count})")
        });

        let mut old = std::mem::take(&mut self.turns);
        let mut rows: Vec<Arc<dyn Component>> = Vec::new();
        for turn in view["turns"].as_array().into_iter().flatten() {
            let Some(id) = turn["requestId"].as_str() else {
                continue;
            };
            let mut entry = old.remove(id).unwrap_or_else(|| {
                let assistant = Arc::new(AssistantMessageComponent::default());
                assistant.set_trailing_spacing(1);
                Turn {
                    user: Arc::new(UserMessageComponent::new(safe_text(
                        turn["question"].as_str().unwrap_or(""),
                    ))),
                    assistant,
                    text: String::new(),
                }
            });
            let text = safe_text(turn["text"].as_str().unwrap_or(""));
            if entry.text != text {
                entry.assistant.update_text(&text);
                entry.text = text;
            }
            entry.assistant.set_streaming(turn["status"] == "running");
            rows.push(entry.user.clone());
            rows.push(entry.assistant.clone());
            if let Some(error) = turn["error"].as_str() {
                rows.push(Arc::new(Text::new(safe_text(error), 1, 0)));
            }
            self.turns.insert(id.to_owned(), entry);
        }
        if rows.is_empty() {
            rows.push(Arc::new(Text::new(
                "Ask a side question below. The main task continues independently.",
                1,
                1,
            )));
        }
        self.content.replace_children(rows);
    }

    pub fn result(&mut self, question: &str, result: Result<Value, String>) {
        match result {
            Err(error) => self.notice.set_text(safe_text(&error)),
            Ok(value) if !question.is_empty() => {
                if self.editor.get_expanded_text().trim() == question {
                    self.editor.clear();
                }
                if value["status"] == "queued" {
                    self.pending
                        .push_back(safe_text(question).replace('\n', " "));
                    self.notice.set_text("Question queued.");
                } else {
                    self.notice.set_text("");
                }
            }
            _ => {}
        }
    }

    fn active(&self) -> bool {
        self.visible && self.geometry.is_some_and(|(_, _, active)| active)
    }
    pub fn focused(&self) -> bool {
        self.active() && self.focused
    }
    pub fn animating(&self) -> bool {
        self.active() && self.editor.working().is_some()
    }

    pub fn sync(&mut self, screen: &Screen, suspended: bool) {
        let tui = &screen.terminal;
        let width = tui.width();
        let regular = !screen.fullscreen;
        let height = if regular { tui.terminal().rows() } else { 0 };
        let show = self.visible && !suspended;
        let geometry = (width, height, show);
        let split = !regular && width >= 100;
        if show && !split {
            self.focused = true;
        }
        if self.geometry != Some(geometry) {
            let changed = show || self.geometry.is_some_and(|(_, _, was)| was);
            self.geometry = Some(geometry);
            if changed {
                self.workspace.clear();
                let fill = StackEntryOptions {
                    basis: Some(0),
                    grow: 1,
                    min_size: 1,
                    ..Default::default()
                };
                if show {
                    if split {
                        let fixed = |size| StackEntryOptions {
                            basis: Some(size),
                            shrink: 0,
                            ..Default::default()
                        };
                        self.workspace
                            .add_child_with_options(self.main.clone(), fixed(width / 2));
                        self.workspace
                            .add_child_with_options(Arc::new(Text::new("│", 0, 0)), fixed(1));
                    }
                    let side: Arc<dyn Component> = if regular {
                        Arc::new(RegularView(self.root.clone(), height))
                    } else {
                        self.root.clone()
                    };
                    self.workspace.add_child_with_options(side, fill);
                } else {
                    self.workspace
                        .add_child_with_options(self.main.clone(), fill);
                }
                tui.request_render(false);
            }
        }
        let side = show && self.focused;
        if self.editor.is_focused() != side {
            self.editor.set_focused(side);
            if !suspended {
                screen.editor.set_focused(!side);
                tui.set_focus(Some(if side {
                    self.editor.clone()
                } else {
                    screen.editor.clone()
                }));
            }
            tui.request_render(false);
        }
    }

    // The nested option distinguishes an unhandled event from a local edit.
    pub fn input(&mut self, screen: &Screen, event: &Event) -> Option<Option<Input>> {
        if !self.active() {
            return None;
        }
        let width = screen.terminal.width();
        let split = screen.fullscreen && width >= 100;
        let mut action = None;
        match event {
            Event::Mouse(mouse) => {
                let over = !split || mouse.column as usize > width / 2;
                match mouse.kind {
                    MouseEventKind::Down(MouseButton::Left) => {
                        self.focused = over;
                        self.sync(screen, false);
                        // The left pane also owns the press that focuses it.
                        // Pass it through so it can pair a click or start a drag.
                        if split && (mouse.column as usize) < width / 2 {
                            return None;
                        }
                    }
                    MouseEventKind::ScrollUp | MouseEventKind::ScrollDown if over => {
                        self.scroll
                            .scroll_by(if mouse.kind == MouseEventKind::ScrollUp {
                                -3
                            } else {
                                3
                            });
                    }
                    _ if !over => return None,
                    _ => {}
                }
            }
            Event::Key(key)
                if key.kind != KeyEventKind::Release
                    && key.code == KeyCode::Tab
                    && key.modifiers.is_empty()
                    && split =>
            {
                self.focused = !self.focused;
                self.sync(screen, false);
            }
            Event::Key(key) if self.focused => {
                if key.kind == KeyEventKind::Release {
                    return Some(None);
                }
                if screen.bound(key, keys::EXIT) && self.editor.get_expanded_text().is_empty() {
                    return Some(Some(Input::Shortcut(Shortcut::Exit)));
                }
                match (key.modifiers, key.code) {
                    (KeyModifiers::NONE, KeyCode::Enter | KeyCode::Char('\n' | '\r')) => {
                        action = Some(Input::Submit {
                            text: self.editor.get_expanded_text().trim().to_owned(),
                            follow_up: false,
                        });
                    }
                    (KeyModifiers::NONE, KeyCode::Esc) => action = Some(Input::Escape),
                    (KeyModifiers::CONTROL, KeyCode::Char('c')) => action = Some(Input::Interrupt),
                    (KeyModifiers::CONTROL, KeyCode::Char('z')) => return None,
                    (KeyModifiers::CONTROL, KeyCode::Home) => self.scroll.scroll_to_start(),
                    (KeyModifiers::CONTROL, KeyCode::End) => self.scroll.scroll_to_end(),
                    (KeyModifiers::NONE, KeyCode::PageUp | KeyCode::PageDown) => {
                        let page = self.scroll.viewport_height().max(1) as i32;
                        self.scroll.scroll_by(if key.code == KeyCode::PageUp {
                            -page
                        } else {
                            page
                        });
                    }
                    _ => {
                        self.editor.handle_key(*key);
                    }
                }
            }
            Event::Paste(text) if self.focused => self.editor.handle_paste(&safe_text(text)),
            _ => return None,
        }
        screen.terminal.request_render(false);
        Some(action)
    }
}
