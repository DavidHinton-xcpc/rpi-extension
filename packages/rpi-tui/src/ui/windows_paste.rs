//! Windows console paste arrives as key records. Classify Enter before handing
//! the editor a paste, so an ordinary submit still follows its keybinding.

use std::time::{Duration, Instant};

use crossterm::event::{Event, KeyEvent, KeyEventKind};
#[cfg(windows)]
use crossterm::event::{KeyCode, KeyModifiers};

const BURST_GAP: Duration = Duration::from_millis(20);
const SHORT_CARRY: Duration = Duration::from_millis(120);
const MATURE_CARRY: Duration = Duration::from_millis(500);
const MATURE_CHARS: usize = 128;
#[cfg(windows)]
const ENTER_PROBE: Duration = Duration::from_millis(4);

struct Tail {
    text: String,
    last_start: usize,
    at: Instant,
    mature: bool,
    last_mature: bool,
}

impl Tail {
    fn fresh(&self, mature: bool, now: Instant) -> bool {
        now.duration_since(self.at) <= if mature { MATURE_CARRY } else { SHORT_CARRY }
    }
}

#[derive(Default)]
struct WindowsPasteRun {
    text: String,
    chars: usize,
    last_at: Option<Instant>,
    single_key: Option<KeyEvent>,
    burst: bool,
    collected: bool,
    tail: Option<Tail>,
}

impl WindowsPasteRun {
    fn remaining(&self, now: Instant) -> Option<Duration> {
        let grace = if self.burst {
            SHORT_CARRY
        } else {
            Duration::from_millis(15)
        };
        self.last_at
            .map(|at| grace.saturating_sub(now.duration_since(at)))
    }

    fn feed(&mut self, ch: char, key: Option<KeyEvent>, now: Instant) {
        self.single_key = if self.text.is_empty() { key } else { None };
        self.burst |= self
            .last_at
            .is_some_and(|at| now.duration_since(at) <= BURST_GAP);
        self.text.push(ch);
        self.chars += 1;
        self.last_at = Some(now);
    }

    fn flush(&mut self, now: Instant) -> Option<Event> {
        let at = self.last_at.take()?;
        let text = std::mem::take(&mut self.text);
        let last_mature = self.chars >= MATURE_CHARS;
        self.tail = if self.burst && self.collected {
            let mut carried = self
                .tail
                .take()
                .filter(|tail| tail.fresh(tail.mature, now))
                .map(|tail| tail.text)
                .unwrap_or_default();
            let last_start = carried.len();
            carried.push_str(&text);
            let mature = last_mature || carried.chars().take(MATURE_CHARS).count() == MATURE_CHARS;
            Some(Tail {
                text: carried,
                last_start,
                mature,
                last_mature,
                at,
            })
        } else {
            None
        };
        self.burst = false;
        self.collected = false;
        self.chars = 0;
        Some(
            self.single_key
                .take()
                .map_or_else(|| Event::Paste(text), Event::Key),
        )
    }

    fn pasted_enter(
        &self,
        queued: bool,
        now: Instant,
        clipboard: impl FnOnce() -> Option<String>,
    ) -> bool {
        if queued {
            return true;
        }
        let tail = self
            .tail
            .as_ref()
            .filter(|tail| tail.fresh(tail.mature, now));
        if tail.is_none() && !self.burst {
            return false;
        }
        let Some(clipboard) = clipboard() else {
            return false;
        };
        let clipboard = clipboard.replace("\r\n", "\n").replace('\r', "\n");
        if clipboard.matches('\n').take(10).count() < 10 {
            return false;
        }

        // Try a continuation of the whole paste, a new paste starting at the
        // last batch, then the live run alone. Never consume unreceived text.
        let prefix_matches = |prefix: &str| {
            clipboard
                .strip_prefix(prefix)
                .and_then(|rest| rest.strip_prefix(&self.text))
                .is_some_and(|rest| rest.starts_with('\n'))
        };
        if let Some(tail) = tail {
            let matches = |prefix: &str, mature| {
                tail.fresh(mature, now)
                    && (!self.text.is_empty()
                        || mature
                        || prefix.contains('\n')
                        || now.duration_since(tail.at) <= BURST_GAP)
                    && prefix_matches(prefix)
            };
            if matches(&tail.text, tail.mature)
                || (tail.last_start != 0
                    && matches(&tail.text[tail.last_start..], tail.last_mature))
            {
                return true;
            }
        }
        !self.text.is_empty()
            && (self.tail.is_some() || self.collected || self.text.contains('\n'))
            && (self.chars >= MATURE_CHARS
                || self.text.contains('\n')
                || self
                    .last_at
                    .is_some_and(|at| now.duration_since(at) <= BURST_GAP))
            && prefix_matches("")
    }
}

fn probe(
    mut read: impl FnMut() -> std::io::Result<Option<Event>>,
) -> std::io::Result<Option<Event>> {
    loop {
        match read()? {
            Some(Event::Key(key)) if key.kind == KeyEventKind::Release => continue,
            event => return Ok(event),
        }
    }
}

#[cfg(windows)]
pub(super) fn read_loop(
    terminal: &super::TuiAltScreen,
    filter: &mut super::ReplyFilter,
    stopping: &super::AtomicBool,
    sender: &super::mpsc::SyncSender<std::io::Result<Event>>,
    wake: &tokio::sync::Notify,
) -> std::io::Result<()> {
    use crossterm::event::MouseEventKind;
    // Queue an event and wake the host loop so the editor repaints at once
    // instead of waiting for the next periodic tick.
    let send = |event: std::io::Result<Event>| -> bool {
        if sender.send(event).is_err() {
            return false;
        }
        wake.notify_one();
        true
    };

    let mut run = WindowsPasteRun::default();
    let mut pending = None;
    while !stopping.load(super::Ordering::Acquire) {
        let now = Instant::now();
        if run
            .tail
            .as_ref()
            .is_some_and(|tail| !tail.fresh(tail.mature, now))
        {
            run.tail = None;
        }
        let timeout = run.remaining(now).unwrap_or(Duration::from_millis(50));
        if timeout.is_zero() {
            if let Some(chunk) = run.flush(now) {
                if !send(Ok(chunk)) {
                    break;
                }
            }
            continue;
        }
        let event = match pending.take() {
            Some(event) => event,
            None => match super::TerminalInput::read_filtered(terminal, filter, timeout)? {
                Some(event) => event,
                None => continue,
            },
        };
        let mut output = event;
        match output {
            Event::Key(key) if key.kind == KeyEventKind::Release => {
                if !send(Ok(Event::Key(key))) {
                    break;
                }
                continue;
            }
            Event::Key(key) => {
                if let KeyCode::Char(ch) = key.code {
                    if !matches!(ch, '\r' | '\n')
                        && !key
                            .modifiers
                            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
                    {
                        run.feed(ch, Some(key), Instant::now());
                        if run.burst && run.chars >= MATURE_CHARS {
                            // A native drain must never overtake a filtered or stashed event.
                            pending = filter.pop_ready(Instant::now());
                            if pending.is_none() {
                                if let Ok(batch) = rpi_tui::windows_paste::read_text_batch() {
                                    if !batch.is_empty() {
                                        run.chars += batch.chars().count();
                                        run.text.push_str(&batch);
                                        run.last_at = Some(Instant::now());
                                        run.collected = true;
                                    }
                                }
                            }
                        } else {
                            pending = probe(|| {
                                super::TerminalInput::read_filtered(
                                    terminal,
                                    filter,
                                    Duration::ZERO,
                                )
                            })?;
                        }
                        run.collected |= pending.is_some();
                        continue;
                    }
                }
                if key.modifiers.is_empty()
                    && matches!(key.code, KeyCode::Enter | KeyCode::Char('\r' | '\n'))
                {
                    pending = probe(|| {
                        super::TerminalInput::read_filtered(terminal, filter, ENTER_PROBE)
                    })?;
                    let now = Instant::now();
                    if run.pasted_enter(pending.is_some(), now, || {
                        arboard::Clipboard::new().ok()?.get_text().ok()
                    }) {
                        run.feed('\n', None, now);
                        continue;
                    }
                    output = Event::Key(KeyEvent {
                        code: KeyCode::Enter,
                        ..key
                    });
                }
            }
            Event::Paste(_) => {}
            Event::Mouse(mouse) if mouse.kind != MouseEventKind::Moved => {}
            _ => {
                if !send(Ok(output)) {
                    break;
                }
                continue;
            }
        }
        if let Some(chunk) = run.flush(Instant::now()) {
            if !send(Ok(chunk)) {
                break;
            }
        }
        run.tail = None;
        if !send(Ok(output)) {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn delayed_submit_requires_positive_multiline_evidence() {
        let now = Instant::now();
        let mut run = WindowsPasteRun::default();
        for ch in "中文 pasted".chars() {
            run.feed(ch, None, now);
        }
        run.collected = true;
        assert!(!run.pasted_enter(false, now, || Some("unrelated\n".repeat(12))));
        assert!(run.pasted_enter(false, now, || Some(format!(
            "中文 pasted\n{}",
            "row\n".repeat(12)
        ))));
        assert!(run.pasted_enter(true, now, || None));
        assert_eq!(run.flush(now), Some(Event::Paste("中文 pasted".into())));
        assert!(
            !run.pasted_enter(false, now + MATURE_CARRY + SHORT_CARRY, || Some(
                "中文 pasted\n".repeat(12)
            ))
        );
        assert!(run.remaining(now).is_none());
        assert!(probe(|| Ok(None)).unwrap().is_none());
    }
}
