//! File layout settings live in the terminal's own native theme. Components
//! read the current display context so a reload cannot affect another screen.
use rpi_tui::theme::{self, BorderChars, BorderStyle, CornerStyle, Theme};
use serde_json::Value;

/// Upper bounds for tool panel padding: a taller panel must never be able
/// to allocate thousands of blank rows inside one render.
const MAX_TOOL_PANEL_PADDING_X: usize = 16;
const MAX_TOOL_PANEL_PADDING_Y: usize = 8;

/// Parsed `layout` block; all fields optional so absent blocks keep defaults.
#[derive(Debug, Default)]
pub struct ThemeLayout {
    pub tool_panel_padding_x: Option<usize>,
    pub tool_panel_padding_y: Option<usize>,
    pub border_style: Option<BorderStyle>,
    pub corner_style: Option<CornerStyle>,
}

impl ThemeLayout {
    /// Parse the `layout` member of a theme JSON object.
    ///
    /// `None` (missing member) yields defaults; unknown keys and malformed
    /// values are errors so a typo never silently changes the UI.
    pub fn parse(value: Option<&Value>) -> Result<Self, String> {
        let Some(value) = value else {
            return Ok(Self::default());
        };
        let obj = value
            .as_object()
            .ok_or_else(|| "\"layout\" must be an object".to_string())?;

        const KEYS: &[&str] = &[
            "toolPanelPaddingX",
            "toolPanelPaddingY",
            "borderStyle",
            "cornerStyle",
        ];
        if let Some(unknown) = obj.keys().find(|key| !KEYS.contains(&key.as_str())) {
            return Err(format!("unknown layout key \"{unknown}\""));
        }

        let mut out = Self::default();
        if let Some(v) = obj.get("toolPanelPaddingX") {
            out.tool_panel_padding_x = Some(parse_bounded(
                "layout.toolPanelPaddingX",
                v,
                MAX_TOOL_PANEL_PADDING_X,
            )?);
        }
        if let Some(v) = obj.get("toolPanelPaddingY") {
            out.tool_panel_padding_y = Some(parse_bounded(
                "layout.toolPanelPaddingY",
                v,
                MAX_TOOL_PANEL_PADDING_Y,
            )?);
        }
        if let Some(v) = obj.get("borderStyle") {
            let s = v
                .as_str()
                .ok_or_else(|| "\"layout.borderStyle\" must be a string".to_string())?;
            out.border_style = Some(match s {
                "rounded" => BorderStyle::Rounded,
                "sharp" => BorderStyle::Sharp,
                "double" => BorderStyle::Double,
                "thick" => BorderStyle::Thick,
                "none" => BorderStyle::None,
                _ => {
                    return Err(format!(
                        "layout.borderStyle: must be \"rounded\", \"sharp\", \"double\", \"thick\", or \"none\", got \"{s}\""
                    ))
                }
            });
        }
        if let Some(v) = obj.get("cornerStyle") {
            let s = v
                .as_str()
                .ok_or_else(|| "\"layout.cornerStyle\" must be a string".to_string())?;
            out.corner_style = Some(match s {
                "rounded" => CornerStyle::Rounded,
                "sharp" => CornerStyle::Sharp,
                _ => {
                    return Err(format!(
                        "layout.cornerStyle: must be \"rounded\" or \"sharp\", got \"{s}\""
                    ))
                }
            });
        }
        Ok(out)
    }

    pub(super) fn apply(&self, theme: &mut Theme) {
        if let Some(x) = self.tool_panel_padding_x {
            theme.spacing.tool_panel_padding_x = x;
        }
        if let Some(y) = self.tool_panel_padding_y {
            theme.spacing.tool_panel_padding_y = y;
        }
        // The pinned widgets historically drew sharp frames even though the
        // unused native enum fields default to rounded.
        theme.border_style = self.border_style.unwrap_or(BorderStyle::Sharp);
        theme.corner_style = self.corner_style.unwrap_or_else(|| {
            if matches!(theme.border_style, BorderStyle::Rounded) {
                CornerStyle::Rounded
            } else {
                CornerStyle::Sharp
            }
        });
    }
}

pub(super) fn set_preset(preset: theme::ThemePreset) {
    let manager = theme::ThemeManager::new();
    manager.apply_preset(preset);
    let mut palette = manager.get();
    ThemeLayout::default().apply(&mut palette);
    theme::set_theme(palette);
}

pub(super) fn border_chars(theme: &Theme) -> BorderChars {
    let mut frame = theme.border_style.chars();
    if matches!(theme.border_style, BorderStyle::None) {
        return frame;
    }
    let corners = match theme.corner_style {
        CornerStyle::Rounded => BorderStyle::Rounded.chars(),
        CornerStyle::Sharp if matches!(theme.border_style, BorderStyle::Rounded) => {
            BorderStyle::Sharp.chars()
        }
        CornerStyle::Sharp => return frame,
    };
    frame.top_left = corners.top_left;
    frame.top_right = corners.top_right;
    frame.bottom_left = corners.bottom_left;
    frame.bottom_right = corners.bottom_right;
    frame
}

fn parse_usize(field: &str, value: &Value) -> Result<usize, String> {
    let n = value
        .as_u64()
        .ok_or_else(|| format!("{field}: must be a non-negative integer, got {value}"))?;
    usize::try_from(n).map_err(|_| format!("{field}: value too large: {n}"))
}

/// Parse a non-negative integer bounded by `max`: values beyond the safe
/// range are refused so a theme file can never make one render allocate
/// thousands of rows.
fn parse_bounded(field: &str, value: &Value, max: usize) -> Result<usize, String> {
    let n = parse_usize(field, value)?;
    (n <= max)
        .then_some(n)
        .ok_or_else(|| format!("{field}: value must be at most {max}, got {n}"))
}

#[cfg(test)]
pub(super) fn test_display() -> theme_scope::DisplayScope {
    let display = std::sync::Arc::new(theme_scope::DisplayContext::new(Default::default()));
    theme_scope::enter(Some(&display))
}
#[cfg(test)]
use rpi_tui::display_context as theme_scope;

/// A dialog or panel rule that follows the active theme's border style:
/// double themes draw `═`, thick draws `━`.
pub(super) struct ThemedRule {
    color: Option<rpi_tui::theme::Color>,
}

impl ThemedRule {
    pub(super) fn new() -> Self {
        Self { color: None }
    }

    pub(super) fn with_color(color: rpi_tui::theme::Color) -> Self {
        Self { color: Some(color) }
    }
}

impl Default for ThemedRule {
    fn default() -> Self {
        Self::new()
    }
}

impl rpi_tui::Component for ThemedRule {
    fn render(&self, width: usize) -> Vec<String> {
        let palette = theme::theme();
        let rule = palette.border_style.chars().horizontal.repeat(width.max(1));
        let rendered = match &self.color {
            Some(color) => color.fg(&rule),
            // Match DynamicBorder: an uncolored rule is deliberately faint.
            None => format!("\x1b[2m{}\x1b[22m", palette.colors.border_muted.fg(&rule)),
        };
        vec![rendered]
    }

    fn invalidate(&self) {}

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn style_defaults_and_explicit_corner_overrides() {
        for (value, corner, line) in [
            (serde_json::json!({}), "┌", "─"),
            (serde_json::json!({"borderStyle":"rounded"}), "╭", "─"),
            (
                serde_json::json!({"borderStyle":"rounded","cornerStyle":"sharp"}),
                "┌",
                "─",
            ),
            (serde_json::json!({"borderStyle":"double"}), "╔", "═"),
            (
                serde_json::json!({"borderStyle":"thick","cornerStyle":"rounded"}),
                "╭",
                "━",
            ),
            (
                serde_json::json!({"borderStyle":"none","cornerStyle":"rounded"}),
                " ",
                " ",
            ),
        ] {
            let mut theme = Theme::default();
            ThemeLayout::parse(Some(&value)).unwrap().apply(&mut theme);
            let chars = border_chars(&theme);
            assert_eq!((chars.top_left, chars.horizontal), (corner, line));
        }
    }

    #[test]
    fn malformed_values_are_rejected() {
        for (json, fragment) in [
            (r#"{"bogus":1}"#, "bogus"),
            (r#"{"borderStyle":"wavy"}"#, "borderStyle"),
            (r#"{"cornerStyle":"bevel"}"#, "cornerStyle"),
            (r#"{"toolPanelPaddingX":-1}"#, "toolPanelPaddingX"),
            (r#"[]"#, "must be an object"),
        ] {
            let value: Value = serde_json::from_str(json).unwrap();
            let err = ThemeLayout::parse(Some(&value)).unwrap_err();
            assert!(err.contains(fragment), "{json}: {err}");
        }
    }
}

#[cfg(test)]
mod cap_tests {
    use super::*;

    #[test]
    fn oversized_tool_panel_padding_is_refused_at_parse() {
        for (json, field) in [
            (r#"{"toolPanelPaddingX":100000000}"#, "toolPanelPaddingX"),
            (r#"{"toolPanelPaddingY":100000000}"#, "toolPanelPaddingY"),
        ] {
            let root: Value = serde_json::from_str(json).unwrap();
            let err = ThemeLayout::parse(Some(&root)).unwrap_err();
            assert!(err.contains(field), "{json}: {err}");
        }
    }

    #[test]
    fn in_range_padding_is_accepted() {
        let root: Value =
            serde_json::from_str(r#"{"toolPanelPaddingX":16,"toolPanelPaddingY":8}"#).unwrap();
        let layout = ThemeLayout::parse(Some(&root)).unwrap();
        assert_eq!(layout.tool_panel_padding_x, Some(16));
        assert_eq!(layout.tool_panel_padding_y, Some(8));
    }

    #[test]
    fn oversized_value_reported_as_rejected() {
        let root: Value = serde_json::from_str(r#"{"toolPanelPaddingY":99999999999}"#).unwrap();
        let err = ThemeLayout::parse(Some(&root)).unwrap_err();
        assert!(err.contains("toolPanelPaddingY"), "{err}");
    }
}
