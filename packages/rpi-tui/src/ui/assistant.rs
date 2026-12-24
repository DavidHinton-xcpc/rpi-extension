use rpi_tui::{component::RenderedDocument, AssistantBlock, AssistantMessageComponent, Component};
use std::sync::Mutex;

/// Closing inline Markdown can hide a delimiter just after it wrapped. Keep
/// that last row available for the next delta so the viewport doesn't bounce.
pub(super) struct AssistantRow {
    message: AssistantMessageComponent,
    // Width and height of the last live render. Settled history has no reserve.
    live_size: Mutex<Option<(usize, usize)>>,
}

impl AssistantRow {
    pub fn new(index: usize, show_images: bool, hide_thinking: bool) -> Self {
        let message = AssistantMessageComponent::default();
        message.set_message_id(&format!("assistant-{index}"));
        message.set_trailing_spacing(1);
        message.set_show_images(show_images);
        message.set_hide_thinking(hide_thinking);
        Self {
            message,
            live_size: Mutex::new(None),
        }
    }

    pub fn update(&self, blocks: &[AssistantBlock], finished: bool) {
        self.message.set_streaming(!finished);
        if !finished {
            self.live_size.lock().unwrap().get_or_insert((0, 0));
        }
        self.message.update_blocks(blocks);
        if finished {
            *self.live_size.lock().unwrap() = None;
        }
    }

    pub fn set_hide_thinking(&self, hide: bool) {
        self.message.set_hide_thinking(hide);
        self.reset_layout();
    }

    pub fn set_show_images(&self, show: bool) {
        self.message.set_show_images(show);
        self.reset_layout();
    }

    pub fn toggle_thinking(&self, globally_hidden: bool) {
        let expanded = self.message.expand_thinking().unwrap_or(!globally_hidden);
        self.message.set_expand_thinking(Some(!expanded));
        self.reset_layout();
    }

    fn reset_layout(&self) {
        if let Some(size) = self.live_size.lock().unwrap().as_mut() {
            *size = (0, 0);
        }
    }

    fn needs_row(&self, width: usize, height: usize) -> bool {
        let mut size = self.live_size.lock().unwrap();
        let Some((old_width, old_height)) = *size else {
            return false;
        };
        // Only absorb a one-row reflow. Never hold a large empty area after
        // a replacement, a cleared message, or a change in terminal width.
        if height > 0 && width == old_width && old_height == height + 1 {
            return true;
        }
        *size = Some((width, height));
        false
    }
}

impl Component for AssistantRow {
    fn render(&self, width: usize) -> Vec<String> {
        let mut rows = super::markdown::style_lines(self.message.render(width));
        if self.needs_row(width, rows.len()) {
            rows.push(String::new());
        }
        rows
    }

    fn render_document(&self, width: usize) -> RenderedDocument {
        let mut document = super::markdown::style_document(self.message.render_document(width));
        if self.needs_row(width, document.len()) {
            document.append(RenderedDocument::from_lines(vec![String::new()]));
        }
        document
    }

    fn invalidate(&self) {
        self.message.invalidate();
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn thinking(suffix: &str) -> AssistantBlock {
        // 116 columns minus the widget's two padding cells. The unmatched
        // opening ** takes the line from 113 to 115 visible cells.
        AssistantBlock::Thinking(format!("ANCHOR {} **thinking{suffix}", "a".repeat(97)))
    }

    #[test]
    fn assistant_markdown_sanitizes_decoded_terminal_controls() {
        let row = AssistantRow::new(0, true, false);
        let blocks = [AssistantBlock::Text("**before &#27;[2J after**".into())];
        for finished in [false, true] {
            row.update(&blocks, finished);
            let rendered = row.render_document(80).lines(0, usize::MAX).join("\n");
            assert!(rendered.contains("\x1b[1m"), "{rendered:?}");
            assert!(!rendered.contains("\x1b[2J"), "{rendered:?}");
            let text = rpi_tui::strip_ansi(&rendered);
            assert!(text.contains("before  after"), "{text:?}");
        }
    }

    #[test]
    fn closing_markdown_preserves_the_live_height_in_both_screen_modes() {
        for document in [false, true] {
            let row = AssistantRow::new(0, true, false);
            let render = || {
                if document {
                    row.render_document(116).lines(0, usize::MAX)
                } else {
                    row.render(116)
                }
            };
            row.update(&[thinking("")], false);
            let height = render().len();
            assert_eq!(height, 3);
            row.update(&[thinking("**")], false);
            assert_eq!(row.message.render(116).len(), 2);
            // Repainting the spinner must keep the same reservation.
            assert_eq!(render().len(), height);
            assert_eq!(render().len(), height);
            row.update(&[thinking("** next words")], false);
            assert_eq!(render().len(), height);
            assert_eq!(render(), row.message.render(116));
        }
    }

    #[test]
    fn final_repaint_and_width_changes_release_the_extra_row() {
        for finish in [false, true] {
            let row = AssistantRow::new(0, true, false);
            row.update(&[thinking("")], false);
            assert_eq!(row.render_document(116).len(), 3);
            row.update(&[thinking("**")], false);
            assert_eq!(row.render_document(116).len(), 3);
            if finish {
                row.update(&[thinking("**")], true);
                assert_eq!(row.render_document(116).len(), 2);
            } else {
                assert_eq!(row.render_document(120).len(), 2);
                assert_eq!(row.render_document(116).len(), 2);
            }
        }
    }

    #[test]
    fn explicit_collapse_and_empty_content_shrink_immediately() {
        let row = AssistantRow::new(0, true, false);
        row.update(&[thinking("")], false);
        assert_eq!(row.render(116).len(), 3);
        row.set_hide_thinking(true);
        assert_eq!(row.render(116).len(), 2);
        row.toggle_thinking(true);
        assert_eq!(row.render(116).len(), 3);
        row.toggle_thinking(true);
        assert_eq!(row.render(116).len(), 2);
        row.update(&[], false);
        assert!(row.render(116).is_empty());
    }

    #[test]
    fn replacing_a_long_reply_does_not_leave_blank_history() {
        let row = AssistantRow::new(0, true, false);
        row.update(
            &[AssistantBlock::Text("long paragraph\n\n".repeat(10))],
            false,
        );
        assert!(row.render(116).len() > 3);
        row.update(&[AssistantBlock::Text("short".into())], false);
        assert_eq!(row.render(116).len(), 2);
    }
}
