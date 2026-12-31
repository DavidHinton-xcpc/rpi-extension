//! Render the host's data-only voice stage inside the primary scroll view.
//! Geometry follows rpi-cli interactive_tui/pet.rs. The host owns animation,
//! caption wrapping and status. Only local theme colors reach the terminal.
use rpi_tui::{component::RenderedDocument, utils::truncate_to_width, visible_width, Component};
use serde_json::Value;
use std::sync::{Arc, Mutex};

pub(super) struct Document {
    transcript: Arc<dyn Component>,
    frame: Mutex<Option<Frame>>,
    selection: Mutex<Option<Arc<RenderedDocument>>>,
}

struct Frame {
    side: bool,
    height: usize,
    lines: Vec<String>,
}

impl Document {
    pub fn new(transcript: Arc<dyn Component>) -> Self {
        Self {
            transcript,
            frame: Mutex::default(),
            selection: Mutex::default(),
        }
    }

    /// Retain the painted row blocks for a drag. RPC updates still update
    /// the live components, which become visible again on button release.
    pub fn hold_selection(&self, rows: Option<Arc<RenderedDocument>>) {
        *self.selection.lock().unwrap() = rows;
    }

    pub fn update(&self, frame: &Value, height: usize) {
        *self.frame.lock().unwrap() = frame["side"].as_bool().and_then(|side| {
            let lines = frame["lines"]
                .as_array()?
                .iter()
                .take(100)
                .map(|line| {
                    super::safe_text(line.as_str().unwrap_or_default()).replace(['\t', '\n'], " ")
                })
                .collect::<Vec<_>>();
            (!lines.is_empty()).then_some(Frame {
                side,
                height: height.clamp(1, 100),
                lines,
            })
        });
    }
}

impl Frame {
    fn styled(&self, width: usize) -> Vec<String> {
        let colors = rpi_tui::theme().colors;
        // The frame contains a header, blank padding, the illustration and
        // name, followed by a mood, captions, hint and command legend.
        let art = self
            .lines
            .iter()
            .enumerate()
            .skip(1)
            .find(|(_, s)| !s.is_empty())
            .map_or(self.lines.len(), |(n, _)| n);
        let mood = art + if width < 20 || self.height < 14 { 2 } else { 7 };
        let end = self.lines.len().saturating_sub(1);
        let hint = end.saturating_sub(1);
        self.lines
            .iter()
            .enumerate()
            .map(|(i, line)| {
                let line = truncate_to_width(line, width, "");
                if i == 0 {
                    return colors.accent.fg(&line);
                }
                if (art..mood).contains(&i) {
                    let trimmed = line.trim_start_matches(' ');
                    // The leading centering space is outside the foreground span.
                    let indent = if i + 1 == mood || mood == art + 2 {
                        0
                    } else {
                        [5, 2, 1, 0, 5, 4][i - art]
                    };
                    let padding = (line.len() - trimmed.len()).saturating_sub(indent);
                    return format!("{}{}", &line[..padding], colors.accent.fg(&line[padding..]));
                }
                if i > mood && (i == end || (i == hint && self.lines.len() < self.height)) {
                    return colors.muted.fg(&line);
                }
                line
            })
            .collect()
    }
}

impl Component for Document {
    fn render(&self, width: usize) -> Vec<String> {
        let locked = self.frame.lock().unwrap();
        let Some(frame) = locked.as_ref() else {
            return self.transcript.render(width);
        };
        if !frame.side || width < 31 {
            return frame.styled(width);
        }
        let chat_width = width - 31;
        let document = self.transcript.render_document(chat_width);
        let chat = document.lines(document.len().saturating_sub(frame.height), frame.height);
        let stage = frame.styled(28);
        (0..frame.height)
            .map(|i| {
                let left = chat.get(i).map(String::as_str).unwrap_or("");
                let right = stage.get(i).map(String::as_str).unwrap_or("");
                format!(
                    "{}{} │ {}",
                    truncate_to_width(left, chat_width, ""),
                    " ".repeat(chat_width.saturating_sub(visible_width(left))),
                    right
                )
            })
            .collect()
    }

    fn render_document(&self, width: usize) -> RenderedDocument {
        if let Some(rows) = self.selection.lock().unwrap().as_ref() {
            return rows.as_ref().clone();
        }
        if self.frame.lock().unwrap().is_none() {
            self.transcript.render_document(width)
        } else {
            RenderedDocument::from_lines(self.render(width))
        }
    }
    fn invalidate(&self) {
        self.transcript.invalidate();
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}
