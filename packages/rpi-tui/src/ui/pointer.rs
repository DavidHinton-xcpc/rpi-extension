//! Translate screen cells to the main transcript for hit testing and drag
//! validation. The native selection tracker still receives screen coordinates.
use crossterm::event::MouseEvent;
use rpi_tui::{
    component::RenderedDocument, get_grapheme_segmenter, strip_ansi, visible_width, HStack,
    ScrollView,
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct TranscriptOrigin(usize);

impl TranscriptOrigin {
    /// Panels allocates fixed-width rails before the growing scroll view.
    /// Read those layout entries so hidden and right-hand rails add no inset.
    pub fn from_stack(stack: &HStack) -> Self {
        let left = stack
            .get_children()
            .iter()
            .take_while(|entry| !entry.component.as_any().is::<ScrollView>())
            .map(|entry| entry.options.basis.unwrap_or_default() + stack.gap())
            .sum();
        Self(left)
    }

    pub fn local(self, event: MouseEvent) -> Option<MouseEvent> {
        let column = usize::from(event.column).checked_sub(self.0)?;
        Some(MouseEvent {
            column: column as u16,
            ..event
        })
    }

    /// Compare the current drag, including both endpoints, in document space.
    /// The main transcript starts at row zero. A drag into the dock stops at
    /// the last transcript row. Reverse drags use the same ordered range.
    pub fn unchanged(
        self,
        old: &RenderedDocument,
        current: &RenderedDocument,
        top: usize,
        height: usize,
        anchor: MouseEvent,
        focus: MouseEvent,
    ) -> bool {
        let cell = |event: MouseEvent| {
            (
                usize::from(event.row),
                usize::from(event.column).saturating_sub(self.0),
            )
        };
        let (a, b) = (cell(anchor), cell(focus));
        let ((first, left), (last, right)) = (a.min(b), a.max(b));
        (first..(last + 1).min(height)).all(|row| {
            let (before, after) = (old.line(top + row), current.line(top + row));
            if before == after {
                return true;
            }
            let (Some(before), Some(after)) = (before, after) else {
                return false;
            };
            let start = if row == first { left } else { 0 };
            let end = if row == last { right + 1 } else { usize::MAX };
            selected_cells(before, start, end) == selected_cells(after, start, end)
        })
    }
}

// Native selection includes a whole grapheme even if the pointer hits only
// its second cell. Keep the snapped start too, so shifted wide glyphs differ.
fn selected_cells(line: &str, start: usize, end: usize) -> (usize, String) {
    let plain = strip_ansi(line);
    if start == 0 && end == usize::MAX {
        return (0, plain);
    }
    let mut column = 0;
    let mut snapped = start;
    let mut selected = String::new();
    for glyph in get_grapheme_segmenter().segment(&plain) {
        if column >= end {
            break;
        }
        let next = column + visible_width(glyph.segment);
        if next > start && next > column {
            if selected.is_empty() {
                snapped = column;
            }
            selected.push_str(glyph.segment);
        }
        column = next;
    }
    (snapped, selected)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyModifiers, MouseEventKind};

    fn mouse(row: u16, column: u16) -> MouseEvent {
        MouseEvent {
            kind: MouseEventKind::Moved,
            row,
            column,
            modifiers: KeyModifiers::NONE,
        }
    }

    #[test]
    fn select_visible_cells_only_in_either_direction_with_a_left_rail() {
        let origin = TranscriptOrigin(27);
        let doc = |line: &str| RenderedDocument::from_lines(vec![line.to_owned()]);
        let old = doc("\x1b[32mread 你好.md\x1b[0m 0.8s");
        let tick = doc("\x1b[36mread 你好.md\x1b[0m 1.2s");
        let changed = doc("read 再好.md 1.2s");
        let first = mouse(0, 27 + 6); // Second cell of 你.
        let last = mouse(0, 27 + 11);
        for (a, b) in [(first, last), (last, first)] {
            assert!(origin.unchanged(&old, &tick, 0, 1, a, b));
            assert!(!origin.unchanged(&old, &changed, 0, 1, a, b));
        }
        assert!(!origin.unchanged(&old, &tick, 0, 1, first, mouse(0, 27 + 13)));
        assert_eq!(selected_cells("a中👩‍💻z", 2, 4), (1, "中👩‍💻".to_owned()));
        assert_eq!(
            selected_cells("ae\u{301}z", 1, 2),
            (1, "e\u{301}".to_owned())
        );
    }

    #[test]
    fn multiline_drag_ignores_only_unselected_prefix_and_suffix() {
        let doc = |first: &str, last: &str| {
            RenderedDocument::from_lines(vec![first.into(), "middle".into(), last.into()])
        };
        let old = doc("1s start", "end 1s");
        let a = mouse(0, 3);
        let b = mouse(2, 2);
        for (start, end) in [(a, b), (b, a)] {
            let same = |new: &RenderedDocument| {
                TranscriptOrigin::default().unchanged(&old, new, 0, 3, start, end)
            };
            assert!(same(&doc("2s start", "end 2s")));
            assert!(!same(&doc("2s stale", "end 2s")));
            assert!(!same(&doc("2s start", "new 2s")));
        }
    }

    #[test]
    fn only_fixed_rails_before_the_scroll_view_shift_hits() {
        use rpi_tui::{Container, StackEntryOptions};
        use std::sync::Arc;
        let stack = HStack::new();
        let rail = || {
            stack.add_child_with_options(
                Arc::new(Container::new()),
                StackEntryOptions::with_basis(27),
            )
        };
        let scroll = || stack.add_child(Arc::new(ScrollView::primary(Arc::new(Container::new()))));
        scroll();
        rail();
        assert_eq!(
            TranscriptOrigin::from_stack(&stack).local(mouse(1, 2)),
            Some(mouse(1, 2))
        );
        stack.clear();
        rail();
        scroll();
        let origin = TranscriptOrigin::from_stack(&stack);
        assert!(origin.local(mouse(1, 26)).is_none());
        assert_eq!(origin.local(mouse(1, 29)), Some(mouse(1, 2)));
    }

    #[test]
    fn resumed_selection_validates_only_the_rows_between_its_endpoints() {
        let page = |rows: &[&str]| {
            RenderedDocument::from_lines(rows.iter().map(|s| s.to_string()).collect())
        };
        let original = page(&["above", "tool output", "reply", "below", "● 1.0s"]);
        let tick = page(&["older", "tool output", "reply", "below", "● 1.2s"]);
        let folded = page(&["above", "tool output", "summary", "below", "● 1.0s"]);
        let same = |other: &RenderedDocument, start, end| {
            TranscriptOrigin::default().unchanged(
                &original,
                other,
                1,
                4,
                mouse(start, 0),
                mouse(end, 8),
            )
        };
        assert!(same(&tick, 0, 0));
        assert!(same(&tick, 0, 2));
        assert!(same(&tick, 2, 0));
        assert!(!same(&tick, 0, 3));
        // Reversing from column 0 selects only the unchanged dot on row 3.
        assert!(same(&tick, 3, 0));
        assert!(!TranscriptOrigin::default().unchanged(
            &original,
            &tick,
            1,
            4,
            mouse(3, 8),
            mouse(0, 0)
        ));
        assert!(!same(&folded, 0, 2));
        assert!(!same(&folded, 1, 1));
        assert!(!same(&page(&["above", "tool output"]), 0, 1));
        assert!(TranscriptOrigin::default().unchanged(
            &original,
            &tick,
            1,
            3,
            mouse(0, 0),
            mouse(8, 0)
        ));
    }
}
