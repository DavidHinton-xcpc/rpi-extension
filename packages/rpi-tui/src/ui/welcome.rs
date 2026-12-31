//! Retained session header with the native responsive brand and live inventory.
use super::layout::ThemedRule;
use super::{safe_text, Screen};
use crate::resource_browser::{Group, ResourceBrowser, SkillVisibility};
use crate::session::Session;
use crate::updates::Notice;
use rpi_tui::{theme, Container, Spacer, Text, TUI};
use std::sync::Arc;

fn label(text: &str) -> String {
    safe_text(text)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[derive(Default)]
struct Listing {
    total: usize,
    names: Vec<String>,
}

impl Listing {
    fn load(list: Option<(usize, Vec<String>)>) -> Option<Self> {
        let (total, names) = list?;
        Some(Self {
            total,
            names: names.iter().map(|name| label(name)).collect(),
        })
    }

    fn row(&self, name: &str) -> Arc<Text> {
        let c = theme().colors;
        let mut value = if self.total == 0 {
            "none".into()
        } else {
            self.names.join(" · ")
        };
        if self.names.len() < self.total {
            value.push_str(" · …")
        }
        Arc::new(Text::new(
            format!(
                "{} {}",
                c.accent.fg(&format!("{name} ({})", self.total)),
                c.muted.fg(&value)
            ),
            1,
            0,
        ))
    }
}

fn welcome(
    tools: Option<Listing>,
    skills: Option<Listing>,
    files: Option<Listing>,
) -> Arc<Container> {
    let c = theme().colors;
    let header = Arc::new(Container::new());
    header.add_child(Arc::new(super::StartupLogo));
    header.add_child(Arc::new(Text::new(
        c.muted.fg("interactive TUI · library-first agent runtime"),
        1,
        0,
    )));
    header.add_child(Arc::new(Text::new(
        c.dim
            .fg("Enter send · Shift+Enter newline · Ctrl+C clear · Esc abort · /help"),
        1,
        0,
    )));
    if let Some(files) = files.filter(|list| list.total > 0) {
        header.add_child(Arc::new(Text::new(
            c.accent.fg(&format!("Context ({})", files.total)),
            1,
            0,
        )));
        for path in &files.names {
            header.add_child(Arc::new(Text::new(c.dim.fg(&format!("  {path}")), 1, 0)));
        }
        if files.names.len() < files.total {
            header.add_child(Arc::new(Text::new(c.dim.fg("  …"), 1, 0)));
        }
    }
    if let Some(list) = tools {
        header.add_child(list.row("Tools"));
    }
    if let Some(list) = skills {
        header.add_child(list.row("Skills"));
    }
    header.add_child(Arc::new(ThemedRule::new()));
    header
}

// Keep the full cards in transcript order. In regular mode the top of a
// resumed session can already be in terminal scrollback when the check ends.
struct UpdateHint(Notice);

impl rpi_tui::Component for UpdateHint {
    fn render(&self, width: usize) -> Vec<String> {
        use rpi_tui::{truncate_to_width, visible_width};
        if width == 0 {
            return vec![];
        }
        let notice = &self.0;
        let action = truncate_to_width(&notice.command, width.saturating_mul(2) / 3, "…");
        let status = format!("Update: {} {} available", notice.name, notice.latest);
        let status = truncate_to_width(
            &status,
            width.saturating_sub(visible_width(&action) + 3),
            "…",
        );
        let colors = theme().colors;
        let line = truncate_to_width(&format!("{status} | {action}"), width, "…");
        vec![colors.muted.fg(&line)]
    }

    fn invalidate(&self) {}

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

fn update_cards(notices: &[Notice]) -> Arc<Container> {
    let cards = Arc::new(Container::new());
    let c = theme().colors;
    for notice in notices {
        let action = c.accent.fg(&notice.command);
        let (title, body) = if notice.name == "rpi" {
            let message = c
                .muted
                .fg(&format!("New version {} is available. Run", notice.latest));
            (
                "Update Available",
                format!("{message} {action}{}", c.muted.fg(".")),
            )
        } else {
            let message = c.muted.fg(&format!(
                "{} {} -> {}",
                notice.name, notice.current, notice.latest
            ));
            (
                "Package Update Available",
                format!("{message}\n{} {action}", c.muted.fg("Run")),
            )
        };
        let heading = c.warning.fg(&rpi_tui::ansi::bold(title));
        cards.add_child(Arc::new(Spacer::new(1)));
        cards.add_child(Arc::new(ThemedRule::with_color(c.warning)));
        cards.add_child(Arc::new(Text::new(format!("{heading}\n{body}"), 1, 0)));
        cards.add_child(Arc::new(ThemedRule::with_color(c.warning)));
    }
    cards
}

impl Screen {
    pub(crate) fn show_updates(&self, notices: Vec<Notice>) {
        let cards = update_cards(&notices);
        let hint = notices.into_iter().next().filter(|_| !self.fullscreen);
        self.terminal.update_components(|| {
            self.updates.replace_children(cards.get_children());
            self.update_hint.clear();
            if let Some(notice) = hint {
                self.update_hint.add_child(Arc::new(UpdateHint(notice)));
            }
        });
        self.terminal.request_render(false);
    }

    pub(crate) async fn welcome(
        &self,
        session: &Session,
        active: Option<&[String]>,
        visibility: &mut SkillVisibility,
    ) {
        let tools = active.map(|names| Listing {
            total: names.len(),
            names: names.iter().map(|v| label(v)).collect(),
        });
        let (skills, files) = tokio::join!(
            visibility.load(session),
            ResourceBrowser::names(session, Group::Files)
        );
        self.header.replace_children(vec![welcome(
            tools,
            Listing::load(skills),
            Listing::load(files.ok()),
        )]);
        self.terminal.request_render(false);
    }

    pub(crate) fn release_notes(&self, version: &str, markdown: &str, collapsed: bool) {
        self.setup.add_child(Arc::new(ThemedRule::new()));
        if collapsed {
            self.setup.add_child(Arc::new(Text::new(
                format!("Updated to v{version}. Use /changelog to view release notes."),
                1,
                0,
            )));
        } else {
            let heading = theme()
                .colors
                .md_heading
                .fg(&rpi_tui::ansi::bold("What's New"));
            self.setup.add_child(Arc::new(Text::new(heading, 1, 0)));
            self.setup.add_child(Arc::new(Spacer::new(1)));
            self.setup
                .add_child(Arc::new(rpi_tui::Markdown::new(safe_text(markdown), 1, 0)));
            self.setup.add_child(Arc::new(Spacer::new(1)));
        }
        self.setup.add_child(Arc::new(ThemedRule::new()));
        self.setup.add_child(Arc::new(Spacer::new(1)));
        self.terminal.request_render(false);
    }

    pub(crate) fn first_launch(&self) {
        let Some(dir) = crate::appearance::agent_dir() else {
            return;
        };
        let path = dir.join(".setup_done");
        if path.exists() {
            return;
        }
        let c = theme().colors;
        self.setup
            .add_child(Arc::new(ThemedRule::with_color(c.accent)));
        for text in [
            c.accent.fg(&rpi_tui::ansi::bold("Welcome to rpi!")),
            c.muted
                .fg("Pick a theme with /theme (dark/light/monochrome)."),
            c.muted.fg("Type /help for commands."),
        ] {
            self.setup.add_child(Arc::new(Text::new(text, 1, 0)));
        }
        self.setup
            .add_child(Arc::new(ThemedRule::with_color(c.accent)));
        self.setup.add_child(Arc::new(Spacer::new(1)));
        if let Ok(mut file) = std::fs::File::create_new(path) {
            use std::io::Write;
            let _ = file.write_all(b"1");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rpi_tui::Component;
    #[test]
    fn compact_update_hint_keeps_the_action_on_a_single_line() {
        let hint = UpdateHint(Notice {
            name: "rpi-tui".into(),
            current: "0.24.4".into(),
            latest: "1.0.0".into(),
            command: "rpi extension update rpi-tui".into(),
        });
        assert_eq!(
            rpi_tui::strip_ansi(&hint.render(100)[0]),
            "Update: rpi-tui 1.0.0 available | rpi extension update rpi-tui"
        );
        assert!(rpi_tui::strip_ansi(&hint.render(48)[0]).ends_with("rpi extension update rpi-tui"));
        assert!(hint.render(0).is_empty());
        for width in 1..80 {
            let lines = hint.render(width);
            assert_eq!(lines.len(), 1);
            assert!(rpi_tui::visible_width(&lines[0]) <= width);
        }
    }

    #[test]
    fn native_header_fits_a_standard_terminal() {
        let header = welcome(
            Some(Listing {
                names: vec!["read".into(), "bash".into()],
                total: 2,
            }),
            Some(Listing::default()),
            None,
        );
        let lines = header.render(80);
        let logo_rows = super::super::brand::ROWS;
        assert_eq!(lines.len(), logo_rows + 5);
        assert_eq!(
            rpi_tui::strip_ansi(&lines[logo_rows + 2]),
            " Tools (2) read · bash"
        );
    }
}
