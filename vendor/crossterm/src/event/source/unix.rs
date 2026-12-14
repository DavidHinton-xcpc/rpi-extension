use crate::event::{sys::unix::parse::parse_event, Event, InternalEvent, KeyCode};
use std::collections::VecDeque;

#[cfg(feature = "use-dev-tty")]
pub(crate) mod tty;

#[cfg(not(feature = "use-dev-tty"))]
pub(crate) mod mio;

#[cfg(feature = "use-dev-tty")]
pub(crate) use self::tty::UnixInternalEventSource;

#[cfg(not(feature = "use-dev-tty"))]
pub(crate) use self::mio::UnixInternalEventSource;

#[derive(Debug)]
struct Parser {
    buffer: Vec<u8>,
    internal_events: VecDeque<InternalEvent>,
}

impl Default for Parser {
    fn default() -> Self {
        Parser {
            // This buffer is used for -> 1 <- ANSI escape sequence. Are we
            // aware of any ANSI escape sequence that is bigger? Can we make
            // it smaller?
            //
            // Probably not worth spending more time on this as "there's a plan"
            // to use the anes crate parser.
            buffer: Vec::with_capacity(256),
            // TTY_BUFFER_SIZE is 1_024 bytes. How many ANSI escape sequences can
            // fit? What is an average sequence length? Let's guess here
            // and say that the average ANSI escape sequence length is 8 bytes. Thus
            // the buffer size should be 1024/8=128 to avoid additional allocations
            // when processing large amounts of data.
            //
            // There's no need to make it bigger, because when you look at the `try_read`
            // method implementation, all events are consumed before the next TTY_BUFFER
            // is processed -> events pushed.
            internal_events: VecDeque::with_capacity(128),
        }
    }
}

impl Parser {
    fn advance(&mut self, buffer: &[u8], more: bool) {
        for (idx, byte) in buffer.iter().enumerate() {
            let more = idx + 1 < buffer.len() || more;

            // An ESC cannot continue a pending bare ESC. Emit the first
            // key and parse this byte again as a possible CSI/SS3 prefix.
            // Never split ESC bytes inside a bracketed paste.
            if self.buffer == b"\x1b" && *byte == b'\x1b' {
                self.internal_events
                    .push_back(InternalEvent::Event(Event::Key(KeyCode::Esc.into())));
                self.buffer.clear();
            }
            self.buffer.push(*byte);

            match parse_event(&self.buffer, more) {
                Ok(Some(ie)) => {
                    self.internal_events.push_back(ie);
                    self.buffer.clear();
                }
                Ok(None) => {
                    // Event can't be parsed, because we don't have enough bytes for
                    // the current sequence. Keep the buffer and process next bytes.
                }
                Err(_) => {
                    // Event can't be parsed (not enough parameters, parameter is not a number, ...).
                    // Clear the buffer and continue with another sequence.
                    self.buffer.clear();
                }
            }
        }
    }
}

impl Iterator for Parser {
    type Item = InternalEvent;

    fn next(&mut self) -> Option<Self::Item> {
        self.internal_events.pop_front()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::{KeyEvent, KeyModifiers};

    fn key(code: KeyCode, modifiers: KeyModifiers) -> InternalEvent {
        InternalEvent::Event(Event::Key(KeyEvent::new(code, modifiers)))
    }

    fn esc() -> InternalEvent {
        key(KeyCode::Esc, KeyModifiers::NONE)
    }

    fn check_splits(bytes: &[u8], expected: &[InternalEvent]) {
        // A full tty buffer tells the parser there may be more input.
        // Split at every boundary, including between the two ESC bytes.
        for split in 0..bytes.len() {
            let mut parser = Parser::default();
            parser.advance(&bytes[..split], true);
            parser.advance(&bytes[split..], false);
            assert_eq!(parser.collect::<Vec<_>>(), expected, "split at {split}");
        }
    }

    #[test]
    fn consecutive_bare_escapes_are_individual_keys() {
        check_splits(b"\x1b", &[esc()]);
        check_splits(b"\x1b\x1b", &[esc(), esc()]);
        check_splits(b"\x1b\x1b\x1b", &[esc(), esc(), esc()]);
    }

    #[test]
    fn escape_before_csi_or_ss3_preserves_the_second_prefix() {
        check_splits(
            b"\x1b\x1b[A",
            &[esc(), key(KeyCode::Up, KeyModifiers::NONE)],
        );
        check_splits(
            b"\x1b\x1bOP",
            &[esc(), key(KeyCode::F(1), KeyModifiers::NONE)],
        );
        let mut parser = Parser::default();
        parser.advance(b"\x1b", false);
        assert_eq!(parser.next(), Some(esc()));
        parser.advance(b"\x1b[A", false);
        assert_eq!(parser.next(), Some(key(KeyCode::Up, KeyModifiers::NONE)));
        assert_eq!(parser.next(), None);
    }

    #[test]
    fn alt_shortcuts_still_use_one_prefix() {
        let alt_x = || key(KeyCode::Char('x'), KeyModifiers::ALT);
        check_splits(b"\x1bx", &[alt_x()]);
        check_splits(b"\x1b\x1bx", &[esc(), alt_x()]);
    }

    #[cfg(feature = "bracketed-paste")]
    #[test]
    fn escape_shortcut_and_paste_remain_three_events() {
        check_splits(
            b"\x1b\x1b[102;6u\x1b[200~0.png\x1b[201~",
            &[
                esc(),
                key(
                    KeyCode::Char('f'),
                    KeyModifiers::CONTROL | KeyModifiers::SHIFT,
                ),
                InternalEvent::Event(Event::Paste("0.png".into())),
            ],
        );
    }

    #[cfg(feature = "bracketed-paste")]
    #[test]
    fn escape_before_paste_preserves_literal_escapes_inside() {
        check_splits(
            b"\x1b\x1b[200~a\x1b\x1b[102;6u\x1b[201~",
            &[
                esc(),
                InternalEvent::Event(Event::Paste("a\x1b\x1b[102;6u".into())),
            ],
        );
    }
}
