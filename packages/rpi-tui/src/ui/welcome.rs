//! Retained session header with the native responsive brand and live inventory.
use super::layout::ThemedRule;
use super::{safe_text, Screen};
use crate::resource_browser::{Group, ResourceBrowser, SkillVisibility};
use crate::session::Session;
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

impl Screen {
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
