use crate::command::{format_duration, LIFETIME};
use std::collections::BTreeMap;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const MAX_JOBS: usize = 50;
// The native host emits AgentSettled while releasing its admission lease.
const SETTLE_GRACE: Duration = Duration::from_millis(100);

#[derive(Default)]
pub(crate) struct State {
    pub(crate) worker: Option<JoinHandle<()>>,
    pub(crate) closing: bool,
    pub(crate) generation: u64,
    session_id: String,
    next_id: u64,
    jobs: BTreeMap<u64, Job>,
    busy: bool,
    quiet_until: Option<Instant>,
}

struct Job {
    prompt: String,
    interval: Duration,
    next_due: Instant,
    expires_at: Instant,
    last_result: Option<&'static str>,
    dispatching: bool,
}

impl Job {
    fn advance(&mut self, now: Instant) {
        // Coalesce missed ticks while preserving the original cadence.
        let elapsed = now.duration_since(self.next_due);
        let remainder = Duration::new(
            elapsed.as_secs() % self.interval.as_secs(),
            elapsed.subsec_nanos(),
        );
        self.next_due = now + (self.interval - remainder);
    }
}

pub(crate) enum Next {
    Due(u64),
    Wait(Option<Instant>),
}

impl State {
    pub(crate) fn bind(&mut self, session_id: String) {
        if self.session_id != session_id {
            if !self.session_id.is_empty() {
                self.clear();
            }
            self.session_id = session_id;
        }
    }

    pub(crate) fn clear(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.jobs.clear();
    }

    pub(crate) fn start_run(&mut self) {
        self.busy = true;
    }

    pub(crate) fn settle(&mut self, now: Instant) {
        self.busy = false;
        self.quiet_until = Some(now + SETTLE_GRACE);
    }

    pub(crate) fn schedule(
        &mut self,
        now: Instant,
        interval: Duration,
        prompt: &str,
    ) -> Result<String, &'static str> {
        self.expire();
        if self.jobs.len() == MAX_JOBS {
            return Err("This session already has 50 loops. Cancel one with /loop cancel <id>");
        }
        self.next_id += 1;
        let id = self.next_id;
        self.jobs.insert(
            id,
            Job {
                prompt: prompt.to_owned(),
                interval,
                next_due: now + interval,
                expires_at: now + LIFETIME,
                last_result: None,
                dispatching: false,
            },
        );
        let interval = format_duration(interval);
        Ok(format!(
            "Loop {id} scheduled every {interval}. First run in {interval}."
        ))
    }

    pub(crate) fn list(&mut self, now: Instant) -> String {
        self.expire();
        if self.jobs.is_empty() {
            return "No scheduled loops. Try /loop 5m check the deploy.".into();
        }
        let mut lines = vec!["Scheduled loops".to_owned()];
        for (id, job) in &self.jobs {
            let when = if job.dispatching {
                "dispatching".into()
            } else if job.next_due <= now {
                "due".into()
            } else {
                let seconds = job.next_due.duration_since(now).as_secs_f64().ceil() as u64;
                format!("next in {}", format_duration(Duration::from_secs(seconds)))
            };
            let last = job
                .last_result
                .as_ref()
                .map(|result| format!(", last {result}"))
                .unwrap_or_default();
            let mut preview: String = job.prompt.chars().take(100).collect();
            if preview.len() < job.prompt.len() {
                preview.push('…');
            }
            let preview = preview.replace(char::is_control, " ");
            let interval = format_duration(job.interval);
            lines.push(format!("{id}. Every {interval} ({when}{last}) · {preview}"));
        }
        lines.join("\n")
    }

    pub(crate) fn cancel(&mut self, id: Option<u64>) -> String {
        if let Some(id) = id {
            return if self.jobs.remove(&id).is_some() {
                format!("Cancelled future runs for loop {id}.")
            } else {
                format!("No scheduled loop with ID {id}.")
            };
        }
        let count = self.jobs.len();
        self.jobs.clear();
        format!("Cancelled {count} scheduled loops.")
    }

    pub(crate) fn next(&mut self, now: Instant) -> Next {
        self.expire();
        let Some((id, job)) = self.jobs.iter().min_by_key(|(_, job)| job.next_due) else {
            return Next::Wait(None);
        };
        if self.busy {
            return Next::Wait(None);
        }
        let ready = self
            .quiet_until
            .map_or(job.next_due, |quiet| quiet.max(job.next_due));
        if ready <= now {
            Next::Due(*id)
        } else {
            Next::Wait(Some(ready))
        }
    }

    pub(crate) fn claim(&mut self, now: Instant, id: u64, session_id: &str) -> Option<String> {
        // Command cancellation and session reset can run during a host lookup.
        self.expire();
        if !self.jobs.contains_key(&id) {
            return None;
        }
        if self.session_id != session_id {
            self.clear();
            return None;
        }
        if self.closing || self.busy || self.quiet_until.is_some_and(|quiet| quiet > now) {
            return None;
        }
        let job = self.jobs.get_mut(&id)?;
        if now < job.next_due {
            return None;
        }
        job.dispatching = true;
        job.advance(now);
        Some(job.prompt.clone())
    }

    pub(crate) fn report(&mut self, id: u64, result: &'static str) {
        if let Some(job) = self.jobs.get_mut(&id) {
            job.last_result = Some(result);
            job.dispatching = false;
        }
    }

    pub(crate) fn session_check_failed(&mut self, now: Instant, id: u64) {
        if let Some(job) = self.jobs.get_mut(&id) {
            job.advance(now);
            job.last_result = Some("session check failed");
        }
    }

    fn expire(&mut self) {
        self.jobs
            .retain(|_, job| job.dispatching || job.next_due <= job.expires_at);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defers_busy_jobs_and_coalesces_missed_intervals() {
        let mut state = State::default();
        let start = Instant::now();
        let interval = Duration::from_secs(60);
        state.bind("session".into());
        state.schedule(start, interval, "prompt").unwrap();
        assert!(matches!(state.next(start), Next::Wait(Some(at)) if at == start + interval));
        state.start_run();
        let settled = start + interval * 3 + Duration::from_secs(5);
        assert!(matches!(state.next(settled), Next::Wait(None)));
        assert_eq!(state.claim(settled, 1, "session"), None);
        state.settle(settled);
        assert_eq!(state.claim(settled, 1, "session"), None);
        let ready = settled + SETTLE_GRACE;
        assert!(matches!(state.next(ready), Next::Due(1)));
        assert_eq!(state.claim(ready, 1, "session").as_deref(), Some("prompt"));
        state.report(1, "completed");
        assert!(matches!(state.next(ready), Next::Wait(Some(at)) if at == start + interval * 4));
    }

    #[test]
    fn cancellation_and_session_changes_invalidate_due_jobs() {
        let mut state = State::default();
        let start = Instant::now();
        let interval = Duration::from_secs(60);
        state.bind("old".into());
        state.schedule(start, interval, "one").unwrap();
        state.schedule(start, interval, "two").unwrap();
        assert!(matches!(state.next(start + interval), Next::Due(1)));
        assert!(state.cancel(Some(1)).contains("Cancelled"));
        assert_eq!(state.claim(start + interval, 1, "old"), None);
        assert_eq!(state.claim(start + interval, 2, "new"), None);
        assert!(matches!(state.next(start + interval), Next::Wait(None)));
    }

    #[test]
    fn expiration_allows_at_most_one_final_run() {
        let mut state = State::default();
        let start = Instant::now();
        state.bind("session".into());
        state.schedule(start, LIFETIME, "prompt").unwrap();
        let now = start + LIFETIME + Duration::from_secs(1);
        assert_eq!(state.claim(now, 1, "session").as_deref(), Some("prompt"));
        state.report(1, "completed");
        assert!(matches!(state.next(now), Next::Wait(None)));
    }
}
