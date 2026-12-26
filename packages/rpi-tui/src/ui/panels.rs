use rpi_tui::tui::{OverlayHandle, OverlayMargin, SizeValue};
use rpi_tui::{
    Component, Container, HStack, OverlayAnchor, OverlayOptions, ScrollView, StackEntryOptions,
    TuiAltScreen, TUI,
};
use serde_json::Value;
use std::sync::Arc;

/// Slots around the main editor belong to this terminal. Specs are snapshots
/// of the native extension mailbox, never executable terminal sequences.
pub(super) struct Panels {
    pub transcript: Arc<HStack>,
    pub above: Arc<Container>,
    pub below: Arc<Container>,
    pub footer: Arc<Container>,
    scroll: Arc<ScrollView>,
    handles: Vec<Arc<dyn OverlayHandle>>,
    specs: Value,
    size: (usize, usize, usize),
}

fn parse_hex_rgb(value: &str) -> Option<(u8, u8, u8)> {
    let hex = value.strip_prefix('#')?;
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some((
        u8::from_str_radix(&hex[0..2], 16).ok()?,
        u8::from_str_radix(&hex[2..4], 16).ok()?,
        u8::from_str_radix(&hex[4..6], 16).ok()?,
    ))
}

fn highlight(line: &str, spec: &Value) -> String {
    let mut rest = line;
    let mut out = String::new();
    let colors = rpi_tui::theme().colors;
    while !rest.is_empty() {
        let first = spec["highlights"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|h| {
                let pattern = h["text"]
                    .as_str()
                    .filter(|s| !s.is_empty() && !s.contains(char::is_control))?;
                let at = rest.find(pattern)?;
                let color = match h["color"].as_str()? {
                    "warning" => colors.warning,
                    "error" => colors.error,
                    hex => {
                        let (r, g, b) = parse_hex_rgb(hex)?;
                        rpi_tui::theme::Color::Rgb(r, g, b)
                    }
                };
                Some((at, pattern, color))
            })
            .min_by_key(|item| item.0);
        let Some((at, pattern, color)) = first else {
            out.push_str(&colors.dim.fg(rest));
            break;
        };
        out.push_str(&colors.dim.fg(&rest[..at]));
        out.push_str(&color.fg(pattern));
        rest = &rest[at + pattern.len()..];
    }
    out
}

// Views are rendered at their allocated width so the same editor slots can
// appear in both halves of a split terminal. Keep theme lookup at draw time.
struct Panel {
    spec: Value,
    align: bool,
}

fn is_left(anchor: &str) -> bool {
    matches!(anchor, "top-left" | "left-center" | "bottom-left")
}

fn panel_width(spec: &Value) -> usize {
    spec["width"].as_u64().unwrap_or(44).clamp(4, 240) as usize
}

impl Component for Panel {
    fn render(&self, available: usize) -> Vec<String> {
        let spec = &self.spec;
        let width = panel_width(spec).min(available);
        if width < 4
            || (self.align && available < spec["minScreenWidth"].as_u64().unwrap_or(0) as usize)
        {
            return vec![];
        }
        let height = spec["maxHeight"].as_u64().unwrap_or(16).clamp(1, 80) as usize;
        let border = spec["border"] == true;
        let inner = width.saturating_sub(if border { 4 } else { 0 });
        let border = border && height >= 2;
        let palette = rpi_tui::theme();
        let color = palette.colors.dim;
        let chars = super::layout::border_chars(&palette);
        let lines = spec["title"]
            .as_str()
            .filter(|s| !s.is_empty())
            .into_iter()
            .chain(
                spec["lines"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str),
            );
        let mut rows = Vec::new();
        if border {
            rows.push(color.fg(&format!(
                "{}{}{}",
                chars.top_left,
                chars.horizontal.repeat(width - 2),
                chars.top_right
            )));
        }
        for text in lines.take(height - if border { 2 } else { 0 }) {
            let clean: String = rpi_tui::strip_ansi(text)
                .chars()
                .filter(|ch| !ch.is_control())
                .collect();
            let row = rpi_tui::utils::truncate_to_width(&highlight(&clean, spec), inner, "");
            rows.push(if border {
                let padding = " ".repeat(inner.saturating_sub(rpi_tui::visible_width(&row)));
                format!(
                    "{}{row}{}",
                    color.fg(&format!("{} ", chars.vertical)),
                    color.fg(&format!("{padding} {}", chars.vertical))
                )
            } else {
                row
            });
        }
        if border {
            rows.push(color.fg(&format!(
                "{}{}{}",
                chars.bottom_left,
                chars.horizontal.repeat(width - 2),
                chars.bottom_right
            )));
        }
        if self.align {
            let anchor = spec["anchor"].as_str().unwrap_or("top-right");
            if !is_left(anchor) {
                for row in &mut rows {
                    let remaining = available.saturating_sub(rpi_tui::visible_width(row));
                    let pad = if matches!(anchor, "center" | "top-center" | "bottom-center") {
                        remaining / 2
                    } else {
                        remaining
                    };
                    row.insert_str(0, &" ".repeat(pad));
                }
            }
        }
        rows
    }
    fn invalidate(&self) {}
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

struct Rail {
    panels: Vec<Arc<Panel>>,
    left: bool,
    height: usize,
}
impl Component for Rail {
    fn render(&self, width: usize) -> Vec<String> {
        if width < 6 || self.panels.is_empty() {
            return vec![];
        }
        let mut rows = Vec::new();
        for panel in &self.panels {
            if !rows.is_empty() {
                rows.push(String::new());
            }
            for row in panel.render(width - 2) {
                let pad = " ".repeat((width - 2).saturating_sub(rpi_tui::visible_width(&row)));
                rows.push(if self.left {
                    format!("{row}{pad} │")
                } else {
                    format!("│ {row}{pad}")
                });
            }
        }
        rows.truncate(self.height);
        if let [panel] = self.panels.as_slice() {
            let free = self.height - rows.len();
            let offset = panel.spec["offsetY"]
                .as_i64()
                .unwrap_or(0)
                .clamp(-1000, 1000);
            let start = match panel.spec["anchor"].as_str() {
                Some("bottom-left" | "bottom-center" | "bottom-right") => free,
                Some("left-center" | "center" | "right-center") => free / 2,
                _ => 0,
            };
            rows.splice(
                0..0,
                std::iter::repeat_n(
                    String::new(),
                    (start as i64 + offset).clamp(0, free as i64) as usize,
                ),
            );
        }
        rows
    }
    fn invalidate(&self) {}
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

impl Panels {
    pub fn new(scroll: Arc<ScrollView>) -> Self {
        let transcript = Arc::new(HStack::new());
        transcript.add_child_with_options(
            scroll.clone(),
            StackEntryOptions {
                basis: Some(0),
                grow: 1,
                min_size: 1,
                ..Default::default()
            },
        );
        Self {
            transcript,
            scroll,
            above: Arc::new(Container::new()),
            below: Arc::new(Container::new()),
            footer: Arc::new(Container::new()),
            handles: vec![],
            specs: Value::Null,
            size: (0, 0, 0),
        }
    }

    pub fn replace(&mut self, specs: Value, tui: &TuiAltScreen, fullscreen: bool) {
        self.specs = specs;
        self.size = (0, 0, 0);
        self.reflow(tui, fullscreen);
    }

    pub fn reflow(&mut self, tui: &TuiAltScreen, fullscreen: bool) {
        let size = (
            tui.width(),
            tui.terminal().rows(),
            self.scroll.viewport_height(),
        );
        if size == self.size {
            return;
        }
        // The layout measures the dock before painting it. Replacing a panel
        // between those passes can push the editor and footer off the screen.
        tui.update_components(|| self.rebuild(tui, fullscreen, size));
        tui.request_render(false);
    }

    fn rebuild(&mut self, tui: &TuiAltScreen, fullscreen: bool, size: (usize, usize, usize)) {
        self.size = size;
        for handle in self.handles.drain(..) {
            handle.hide();
        }
        for slot in [&self.above, &self.below, &self.footer] {
            slot.clear();
        }
        let rail = |left| Rail {
            panels: vec![],
            left,
            height: size.2.max(1),
        };
        let (mut left, mut right) = (rail(true), rail(false));
        let (mut left_width, mut right_width) = (0, 0);
        for p in self.specs.as_array().into_iter().flatten() {
            if p["version"] != 1 || p["minScreenWidth"].as_u64().unwrap_or(0) > size.0 as u64 {
                continue;
            }
            let width = panel_width(p);
            let height = p["maxHeight"].as_u64().unwrap_or(16).clamp(1, 80) as usize;
            let align = match p["layout"].as_str() {
                Some("sidebar") => !fullscreen,
                Some("editor-above" | "editor-below" | "footer") => true,
                _ => false,
            };
            let card = Arc::new(Panel {
                spec: p.clone(),
                align,
            });
            let anchor = match p["anchor"].as_str() {
                Some("top-left") => OverlayAnchor::TopLeft,
                Some("top-center") => OverlayAnchor::TopCenter,
                Some("left-center") => OverlayAnchor::LeftCenter,
                Some("center") => OverlayAnchor::Center,
                Some("right-center") => OverlayAnchor::RightCenter,
                Some("bottom-left") => OverlayAnchor::BottomLeft,
                Some("bottom-center") => OverlayAnchor::BottomCenter,
                Some("bottom-right") => OverlayAnchor::BottomRight,
                _ => OverlayAnchor::TopRight,
            };
            match p["layout"].as_str() {
                Some("editor-above") => self.above.add_child(card),
                Some("editor-below") => self.below.add_child(card),
                Some("footer") => self.footer.add_child(card),
                Some("sidebar") if !fullscreen => self.above.add_child(card),
                Some("sidebar") => {
                    if matches!(
                        anchor,
                        OverlayAnchor::TopLeft
                            | OverlayAnchor::LeftCenter
                            | OverlayAnchor::BottomLeft
                    ) {
                        left_width = left_width.max(width + 2);
                        left.panels.push(card);
                    } else {
                        right_width = right_width.max(width + 2);
                        right.panels.push(card);
                    }
                }
                _ => self.handles.push(tui.show_overlay(
                    card,
                    Some(OverlayOptions {
                        anchor,
                        offset_x: p["offsetX"].as_i64().unwrap_or(0).clamp(-1000, 1000) as i32,
                        offset_y: p["offsetY"].as_i64().unwrap_or(0).clamp(-1000, 1000) as i32,
                        non_capturing: true,
                        width: Some(SizeValue::Absolute(width)),
                        max_height: Some(SizeValue::Absolute(height)),
                        margin: Some(OverlayMargin {
                            bottom: size.1.saturating_sub(self.scroll.viewport_height()),
                            ..Default::default()
                        }),
                        ..Default::default()
                    }),
                )),
            }
        }
        let dock = left_width + right_width + 48 <= size.0;
        self.transcript.clear();
        if dock && left_width > 0 {
            self.transcript.add_child_with_options(
                Arc::new(left),
                StackEntryOptions {
                    basis: Some(left_width),
                    shrink: 0,
                    ..Default::default()
                },
            );
        }
        self.transcript.add_child_with_options(
            self.scroll.clone(),
            StackEntryOptions {
                basis: Some(0),
                grow: 1,
                min_size: 1,
                ..Default::default()
            },
        );
        if dock && right_width > 0 {
            self.transcript.add_child_with_options(
                Arc::new(right),
                StackEntryOptions {
                    basis: Some(right_width),
                    shrink: 0,
                    ..Default::default()
                },
            );
        }
    }
}

impl Drop for Panels {
    fn drop(&mut self) {
        for handle in self.handles.drain(..) {
            handle.hide();
        }
    }
}

#[cfg(test)]
mod hex_color_tests {
    use super::{highlight, parse_hex_rgb};

    #[test]
    fn parses_rrggbb_colors_and_rejects_invalid_values() {
        assert_eq!(parse_hex_rgb("#9333ea"), Some((0x93, 0x33, 0xea)));
        assert_eq!(parse_hex_rgb("#16A34A"), Some((0x16, 0xa3, 0x4a)));
        for bad in ["#123", "#gggggg", "red", "#1234567", "#12zz00"] {
            assert_eq!(parse_hex_rgb(bad), None);
        }
    }

    #[test]
    fn highlight_renders_hex_rgb_and_keeps_unknown_colors_unhighlighted() {
        let spec = serde_json::json!({
            "highlights": [
                {"text": "model", "color": "#9333ea"},
                {"text": "other", "color": "purple"}
            ]
        });
        let out = highlight("model | other", &spec);
        assert!(out.contains(&rpi_tui::theme::Color::Rgb(0x93, 0x33, 0xea).fg("model")));
        let dim_other = rpi_tui::theme().colors.dim.fg(" | other");
        assert!(out.contains(&dim_other));
        assert_eq!(rpi_tui::strip_ansi(&out), "model | other");
    }
}
