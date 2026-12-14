//! 齿轮里嵌入终端提示符 `>_`，右侧是独立的 rPi 字标。
//! 两种画法都保留 8 行高度，给 80×24 首屏的上下文列表留出空间。

use rpi_tui::theme as current_theme;

const GEAR_COLS: usize = 18;
const WORD_COLS: usize = 25;
const GAP: &str = "    ";
/// 左边距与欢迎页正文一致。
const INSET: &str = " ";
const WORD_WIDTH: usize = INSET.len() + WORD_COLS;
pub const COLS: usize = WORD_WIDTH + GEAR_COLS + GAP.len();
pub const ROWS: usize = 8;

// 两部分只用单宽半块和空格，可以直接按字符数补齐。
const LOGO: [(&str, &str); ROWS] = [
    ("   ▄▄  ████  ▄▄", "          ▄▄▄▄▄▄▄▄    ▄▄▄"),
    ("  █████▀▀▀▀█████", "          ███▀▀▀▀██▄  ▀▀▀"),
    ("  ▄██ ▄▄     ██▄", "███▄▄███  ███    ███  ███"),
    ("████   ▀█▄    ████", "███▀▀     ████████▀   ███"),
    ("████  ▄█▀ ▄▄▄ ████", "███       ███         ███"),
    ("  ▀██        ██▀", "███       ███         ███"),
    ("  █████▄▄▄▄█████", ""),
    ("   ▀▀  ████  ▀▀", ""),
];

// Terminal.app can leave leading between consecutive block glyphs. SSH
// usually strips TERM_PROGRAM, so use cell backgrounds there as well.
// Redraw at one pixel per cell to keep the counters and the i dot open.
const CELLS: [(&str, &str); ROWS] = [
    ("   ##  ####  ##", "          ########    ###"),
    ("  ##############", "          ###    ###"),
    ("  ### ##     ###", "### ##### ###    ###  ###"),
    ("####   ##     ####", "#####     #########   ###"),
    ("####  ##  ### ####", "###       ###         ###"),
    ("  ###        ###", "###       ###         ###"),
    ("  ##############", ""),
    ("   ##  ####  ##", ""),
];

fn paint(pattern: &str, width: usize) -> String {
    let mut row = String::new();
    for run in pattern.as_bytes().chunk_by(|a, b| a == b) {
        let spaces = " ".repeat(run.len());
        if run[0] == b'#' {
            row.push_str(&rpi_tui::ansi::inverse(&spaces));
        } else {
            row.push_str(&spaces);
        }
    }
    row.push_str(&" ".repeat(width - pattern.len()));
    row
}

pub fn lockup(width: usize) -> Vec<String> {
    let cells = matches!(
        std::env::var("TERM_PROGRAM").as_deref(),
        Ok("Apple_Terminal" | "iTerm.app")
    ) || std::env::var_os("TERM_SESSION_ID").is_some()
        || std::env::var_os("SSH_TTY").is_some()
        || super::remote_terminal();
    render(width, cells)
}

fn render(width: usize, cells: bool) -> Vec<String> {
    let colors = current_theme().colors;
    if width < WORD_WIDTH {
        let label = match width {
            0 => return Vec::new(),
            1..=3 => &"rPi"[..width],
            4..=6 => " rPi",
            _ => " >_ rPi",
        };
        return vec![colors.text.fg(label)];
    }

    let span = |pattern: &str, width| {
        if cells {
            paint(pattern, width)
        } else {
            format!("{pattern:width$}")
        }
    };
    let logo = if cells { &CELLS } else { &LOGO };
    logo.iter()
        .filter(|(_, word)| width >= COLS || !word.is_empty())
        .map(|(gear, word)| {
            let mut row = INSET.to_owned();
            if width >= COLS {
                row.push_str(&colors.accent.fg(&span(gear, GEAR_COLS)));
                row.push_str(GAP);
            }
            row.push_str(&colors.text.fg(&span(word, WORD_COLS)));
            row
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rpi_tui::ansi::{strip_ansi, visible_width};

    #[test]
    fn cell_logo_paints_ink_with_spaces_and_resets_each_run() {
        for width in WORD_WIDTH..=COLS {
            let rows = render(width, true);
            assert_eq!(rows.len(), if width < COLS { 6 } else { 8 });
            for row in rows {
                assert_eq!(
                    strip_ansi(&row),
                    " ".repeat(if width < COLS { WORD_WIDTH } else { COLS })
                );
                let runs = row.matches("\x1b[7m").count();
                assert!(runs > 0);
                assert_eq!(runs, row.matches("\x1b[27m").count());
            }
        }
    }

    #[test]
    fn split_pane_keeps_the_complete_wordmark() {
        let full = lockup(COLS);
        let narrow = lockup(WORD_WIDTH);
        assert_eq!(full.len(), ROWS);
        assert_eq!(narrow.len(), 6);
        for (wide, word) in full.iter().zip(&narrow) {
            assert_eq!(visible_width(wide), COLS);
            assert_eq!(visible_width(word), WORD_WIDTH);
            assert!(strip_ansi(wide).ends_with(&strip_ansi(word)));
        }
    }

    #[test]
    fn logo_never_wraps_or_splits_a_glyph() {
        for width in 0..=COLS {
            let rows = lockup(width);
            assert!(rows.iter().all(|row| visible_width(row) <= width));
            if (3..WORD_WIDTH).contains(&width) {
                assert_eq!(rows.len(), 1);
                assert!(strip_ansi(&rows[0]).ends_with("rPi"));
            }
        }
    }
}
