//! Native two-column command layout (rpi-cli interactive_tui/rendering.rs).
use super::{safe_text, Screen};
use rpi_tui::{Component, Spacer, Text, TUI};
use std::sync::Arc;

struct CommandRows(Vec<(String, String)>);

impl Component for CommandRows {
    fn render(&self, width: usize) -> Vec<String> {
        if width == 0 {
            return Vec::new();
        }

        let colors = rpi_tui::theme().colors;
        let column_limit = width.saturating_sub(8) / 2;
        let longest_label = self
            .0
            .iter()
            .map(|(label, _)| rpi_tui::visible_width(label))
            .filter(|label_width| *label_width <= column_limit)
            .max()
            .unwrap_or(0);

        let mut lines = Vec::new();
        for (label, description) in &self.0 {
            let label_width = rpi_tui::visible_width(label);
            let label = colors.accent.fg(label);
            let description = colors.muted.fg(description);
            let row = if label_width <= longest_label && width >= 8 {
                let padding = " ".repeat(longest_label - label_width);
                let separator = colors.dim.fg("—");
                format!("  {label}{padding}  {separator}  {description}")
            } else if width >= 8 {
                format!("  {label}\n    {description}")
            } else {
                format!("{label}\n{description}")
            };
            lines.extend(Text::new(row, usize::from(width > 1), 0).render(width));
        }
        lines
    }

    fn invalidate(&self) {}

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

impl Screen {
    pub(crate) fn heading(&self, title: &str) {
        let heading = rpi_tui::theme()
            .colors
            .md_heading
            .fg(&rpi_tui::ansi::bold(title));
        self.add_notice_row(Arc::new(Text::new(heading, 1, 0)));
        self.add_notice_row(Arc::new(Spacer::new(1)));
    }
    pub(crate) fn version(&self, version: &str) {
        self.heading("📦 Version Information");
        let colors = rpi_tui::theme().colors;
        self.add_notice_row(Arc::new(Text::new(
            format!(
                "  {} {}",
                colors.muted.fg("rpi-cli"),
                colors.text.fg(&format!("v{}", safe_text(version)))
            ),
            1,
            0,
        )));
        self.add_notice_row(Arc::new(Text::new(
            format!(
                "  {}",
                colors.dim.fg("Rust implementation of pi coding agent TUI")
            ),
            1,
            0,
        )));
        self.add_notice_row(Arc::new(Spacer::new(1)));
        self.terminal.request_render(false);
    }

    pub(crate) fn hotkeys(&self, all: bool) {
        use rpi_tui::keybindings::keys;
        let label = |id| self.binding_label(id);
        self.heading("⌨️  Keyboard Shortcuts");
        let mut rows = vec![
            ("Enter".into(), "Send message"),
            ("Shift+Enter".into(), "New line"),
            ("Tab".into(), "Accept autocomplete suggestion"),
            ("Ctrl+A / Ctrl+E".into(), "Line start / end"),
            (
                "Ctrl+K / Ctrl+U".into(),
                "Kill to end / start of line (Ctrl+Y yanks)",
            ),
            ("Ctrl+- / Ctrl+R".into(), "Undo / redo"),
            ("Ctrl+Y / Alt+Y".into(), "Yank / yank-pop"),
            ("Alt+Backspace".into(), "Kill previous word"),
            (
                label(keys::CLEAR),
                "Clear the editor (press twice quickly to exit)",
            ),
            (
                label(keys::MESSAGE_COPY),
                "Copy the mouse/editor selection or the last reply",
            ),
            (label(keys::INTERRUPT), "Abort a running prompt"),
            (label(keys::MODEL_SELECT), "Open model selector"),
            (
                label(keys::MODEL_CYCLE_FORWARD),
                "Cycle to the next model (live)",
            ),
            (label(keys::TOOLS_EXPAND), "Expand/collapse all tool output"),
            (label(keys::THINKING_TOGGLE), "Show/hide reasoning blocks"),
            (
                match (label(keys::PAGE_UP), label(keys::PAGE_DOWN)) {
                    (up, down) if up == "PageUp" && down == "PageDown" => "PageUp/Down".into(),
                    (up, down) => format!("{up} / {down}"),
                },
                "Scroll transcript by one page",
            ),
            (
                format!("{} / {}", label(keys::TOP), label(keys::BOTTOM)),
                "Jump to transcript start / latest output",
            ),
        ];
        if all {
            rows.extend([
                (label(keys::MESSAGE_FOLLOW_UP), "Queue a follow-up"),
                (label(keys::DEQUEUE), "Recall queued drafts"),
                (
                    label(keys::MODEL_CYCLE_BACKWARD),
                    "Cycle to the previous model",
                ),
                (label(keys::THINKING_CYCLE), "Cycle thinking levels"),
                (label(keys::EXTERNAL_EDITOR), "Open the external editor"),
                (label(keys::SEARCH), "Search the visible transcript"),
                (label(keys::PASTE_IMAGE), "Paste a bitmap"),
                (label(keys::EXIT), "Exit with an empty draft"),
            ]);
        }
        if all && cfg!(unix) {
            rows.push((label(keys::SUSPEND), "Suspend the terminal job"));
        }
        self.add_notice_row(Arc::new(CommandRows(
            rows.into_iter()
                .map(|(key, desc)| (key, desc.to_owned()))
                .collect(),
        )));
        self.add_notice_row(Arc::new(Spacer::new(1)));
        self.terminal.request_render(false);
    }

    pub(crate) fn rows_text(&self, line: &str) {
        self.add_notice_row(Arc::new(Text::new(safe_text(line), 1, 0)));
        self.terminal.request_render(false);
    }

    pub(crate) fn note_lines(&self, lines: &[String]) {
        for line in lines {
            self.rows_text(line);
        }
        self.add_notice_row(Arc::new(Spacer::new(1)));
        self.terminal.request_render(false);
    }

    pub(crate) fn help(&self, commands: &[(String, Option<String>)]) {
        self.heading("📚 Available Commands");
        let rows = commands
            .iter()
            .map(|(name, description)| {
                (
                    safe_text(name),
                    safe_text(description.as_deref().unwrap_or_default()),
                )
            })
            .collect();
        self.add_notice_row(Arc::new(CommandRows(rows)));
        self.add_notice_row(Arc::new(Spacer::new(1)));
        self.terminal.request_render(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn help_description_wraps_at_word_boundaries() {
        let rows = CommandRows(vec![("/deploy".into(), "Use terminal sessions".into())]);
        let lines: Vec<_> = rows
            .render(29)
            .iter()
            .map(|row| rpi_tui::strip_ansi(row).trim().to_owned())
            .collect();
        assert_eq!(lines, ["/deploy  —  Use terminal", "sessions"]);
    }
}
