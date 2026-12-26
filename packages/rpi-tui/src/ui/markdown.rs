//! Let native Markdown parse tables, style and wrap cells, and handle narrow
//! terminals. Only replace frame glyphs at the grid's column boundaries.
use super::layout;
use rpi_tui::{
    component::RenderedDocument,
    theme::{self, BorderStyle, CornerStyle},
    visible_width, Component, Markdown,
};

pub(super) struct ThemedMarkdown(Markdown);

impl ThemedMarkdown {
    pub(super) fn new(text: String) -> Self {
        Self(Markdown::new(text, 1, 0))
    }
}

fn themed_lines(mut lines: Vec<String>, palette: &theme::Theme) -> Vec<String> {
    let chars = layout::border_chars(palette);
    let (top, middle, bottom, left, right) = match palette.border_style {
        BorderStyle::Double => ("╦", "╬", "╩", "╠", "╣"),
        BorderStyle::Thick => ("┳", "╋", "┻", "┣", "┫"),
        BorderStyle::None => (" ", " ", " ", " ", " "),
        _ => ("┬", "┼", "┴", "├", "┤"),
    };
    let mut i = 0;
    while i < lines.len() {
        let Some(rule) = lines[i]
            .strip_prefix(" ┌")
            .and_then(|line| line.strip_suffix('┐'))
        else {
            i += 1;
            continue;
        };
        let start = i;
        i += 1;
        if rule.is_empty() || !rule.chars().all(|c| matches!(c, '─' | '┬')) {
            continue;
        }
        let divider = format!(" ├{}┤", rule.replace('┬', "┼"));
        let end = format!(" └{}┘", rule.replace('┬', "┴"));
        while i < lines.len()
            && (lines[i] == divider || (lines[i].starts_with(" │ ") && lines[i].ends_with(" │")))
        {
            i += 1;
        }
        if lines.get(i) != Some(&end) || i <= start + 1 {
            continue;
        }
        let edges: Vec<_> = rule
            .split('┬')
            .map(|part| chars.horizontal.repeat(part.chars().count()))
            .collect();
        let mut columns = vec![1];
        for (offset, ch) in rule.chars().enumerate() {
            if ch == '┬' {
                columns.push(offset + 2);
            }
        }
        columns.push(rule.chars().count() + 2);
        lines[start] = format!(" {}{}{}", chars.top_left, edges.join(top), chars.top_right);
        for row in &mut lines[start + 1..i] {
            if *row == divider {
                *row = format!(" {left}{}{right}", edges.join(middle));
            } else if chars.vertical != "│" {
                let mut col = 0;
                let mut previous = 0;
                let mut result = String::new();
                for (pos, glyph) in row.match_indices('│') {
                    let span = &row[previous..pos];
                    col += visible_width(span);
                    result.push_str(span);
                    result.push_str(if columns.binary_search(&col).is_ok() {
                        chars.vertical
                    } else {
                        glyph
                    });
                    previous = pos + glyph.len();
                    col += 1;
                }
                result.push_str(&row[previous..]);
                *row = result;
            }
        }
        lines[i] = format!(
            " {}{}{}",
            chars.bottom_left,
            edges.join(bottom),
            chars.bottom_right
        );
        i += 1;
    }
    lines
}

fn custom_frame() -> Option<theme::Theme> {
    let palette = theme::theme();
    if matches!(
        (palette.border_style, palette.corner_style),
        (BorderStyle::Sharp, CornerStyle::Sharp)
    ) {
        None
    } else {
        Some(palette)
    }
}

pub(super) fn style_lines(lines: Vec<String>) -> Vec<String> {
    match custom_frame() {
        Some(palette) => themed_lines(lines, &palette),
        None => lines,
    }
}

pub(super) fn style_document(doc: RenderedDocument) -> RenderedDocument {
    // Keep native cached blocks shared for default themes and ordinary prose.
    let Some(palette) = custom_frame() else {
        return doc;
    };
    if !(0..doc.len()).any(|i| doc.line(i).is_some_and(|s| s.starts_with(" ┌"))) {
        return doc;
    }
    RenderedDocument::from_lines(themed_lines(doc.lines(0, doc.len()), &palette))
}

impl Component for ThemedMarkdown {
    fn render(&self, width: usize) -> Vec<String> {
        style_lines(self.0.render(width))
    }

    fn render_document(&self, width: usize) -> RenderedDocument {
        style_document(self.0.render_document(width))
    }

    fn invalidate(&self) {
        self.0.invalidate();
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn apply(border_style: BorderStyle, corner_style: CornerStyle) {
        theme::set_theme(theme::Theme {
            border_style,
            corner_style,
            ..Default::default()
        });
    }

    #[test]
    fn default_preserves_native_markdown_and_width_fallbacks() {
        let _display = layout::test_display();
        layout::set_preset(theme::ThemePreset::Dark);
        let text = "| literal |\nfollowing text\n\n| a | b |\n|---|---|\n| **bold** | `a|b` |\n\n```\n| a | b |\n|---|---|\n```";
        for width in [5, 14, 40] {
            assert_eq!(
                ThemedMarkdown::new(text.into()).render(width),
                Markdown::new(text, 1, 0).render(width)
            );
        }
    }

    #[test]
    fn themed_grid_keeps_cell_text_and_only_changes_frame_glyphs() {
        let _display = layout::test_display();
        let md = ThemedMarkdown::new("| a | b |\n|---|---|\n| 中│文 | `a|b` |".into());
        apply(BorderStyle::Double, CornerStyle::Sharp);
        let text = rpi_tui::strip_ansi(&md.render(50).join("\n"));
        for expected in ["╔═", "╦", "╬", "╚═", "║ 中│文", "a|b"] {
            assert!(text.contains(expected), "{text}");
        }
        apply(BorderStyle::Thick, CornerStyle::Rounded);
        let text = md.render(50).join("\n");
        assert!(text.contains("╭━") && text.contains("━╯"), "{text}");
    }

    #[test]
    fn no_border_and_narrow_views_keep_every_column() {
        let _display = layout::test_display();
        let text = "| First | Second |\n|---|---|\n| Alpha | Beta |";
        let md = ThemedMarkdown::new(text.into());
        let native = Markdown::new(text, 1, 0);
        let content = |lines: &[String]| {
            lines
                .join("")
                .chars()
                .filter(char::is_ascii_alphabetic)
                .collect::<String>()
        };
        for style in [BorderStyle::None, BorderStyle::Sharp, BorderStyle::Double] {
            apply(style, CornerStyle::Sharp);
            for width in [9, 14, 48] {
                let lines = md.render(width);
                assert!(
                    lines.iter().all(|line| visible_width(line) <= width),
                    "{lines:?}"
                );
                assert_eq!(content(&lines), content(&native.render(width)), "{lines:?}");
                let text = lines.join("\n");
                if matches!(style, BorderStyle::None) {
                    assert!(!text.contains(['│', '─', '┌']));
                }
                if width == 48 {
                    assert!(text.contains("Alpha") && text.contains("Beta"));
                }
            }
        }
    }

    #[test]
    fn changing_displays_does_not_leak_a_table_style() {
        let _display = layout::test_display();
        apply(BorderStyle::Double, CornerStyle::Sharp);
        let row = super::super::AssistantRow::new(1, false, false);
        row.update(
            &[rpi_tui::AssistantBlock::Text(
                "| a | b |\n|---|---|\n| first | second |".into(),
            )],
            true,
        );
        let text = || row.render_document(60).lines(0, usize::MAX).join("\n");
        assert!(text().contains('╦'), "{}", text());
        {
            let _nested = layout::test_display();
            apply(BorderStyle::None, CornerStyle::Sharp);
            assert!(text().contains("second") && !text().contains('╦'));
        }
        assert!(text().contains('╦'));
        layout::set_preset(theme::ThemePreset::Dark);
        assert!(text().contains('┬'));
    }
}
