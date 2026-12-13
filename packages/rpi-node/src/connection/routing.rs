//! Monotonic, per-connection schedule. A dial ends before any application data.
use serde::{Deserialize, Serialize};

pub const DIRECT_MS: u32 = 2_000;
pub const ROAM_MS: u32 = 30_000;
pub const ATTEMPT_MS: u32 = 5_000;
const RETRY_MS: u32 = 120;

#[derive(Deserialize, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Schedule {
    pub routes: u8,
    pub preferred: Option<u8>,
    pub budget_ms: u32,
    // Opaque continuation for the mobile adapter. Elapsed time includes time
    // spent waiting for other connections sharing the same tunnel.
    #[serde(default)]
    attempted: u8,
    #[serde(default)]
    until: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Event {
    Begin,
    Opened,
    Unavailable,
    Timeout,
    NotReady,
    Abort,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Action {
    Open { index: u8, timeout_ms: u32 },
    Connect { delay_ms: u32, timeout_ms: u32 },
    Stop,
}

impl Schedule {
    pub fn new(routes: u8, preferred: Option<u8>, budget_ms: u32) -> Self {
        Self {
            routes,
            preferred,
            budget_ms,
            ..Self::default()
        }
    }

    /// Start after a failed direct dial. A TLS identity error or cancellation
    /// must terminate the dial, even when other routes are still available.
    pub fn next(&mut self, event: Event, elapsed_ms: u32) -> Action {
        if matches!(event, Event::Abort)
            || usize::from(self.routes) > rpi_node_discovery::MAX_CONTACTS
            || elapsed_ms >= self.budget_ms
        {
            self.attempted = self.routes;
            self.until = 0;
            return Action::Stop;
        }
        if matches!(event, Event::Opened | Event::Timeout | Event::NotReady) {
            let delay_ms = if matches!(event, Event::NotReady) {
                RETRY_MS
            } else {
                0
            };
            let left = self
                .until
                .min(self.budget_ms)
                .saturating_sub(elapsed_ms)
                .saturating_sub(delay_ms);
            if left > 0 {
                return Action::Connect {
                    delay_ms,
                    timeout_ms: left.min(ATTEMPT_MS),
                };
            }
        }
        let remaining = self.routes.saturating_sub(self.attempted);
        if remaining == 0 {
            self.until = 0;
            return Action::Stop;
        }
        // Try the previous verified endpoint once, then retain caller order.
        let index = match self.preferred.filter(|&i| i < self.routes) {
            Some(best) if self.attempted == 0 => best,
            Some(best) if self.attempted <= best => self.attempted - 1,
            _ => self.attempted,
        };
        let timeout_ms = (self.budget_ms - elapsed_ms).div_ceil(u32::from(remaining));
        self.until = elapsed_ms + timeout_ms;
        self.attempted += 1;
        Action::Open { index, timeout_ms }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preferred_is_never_tried_twice_and_unused_time_is_shared() {
        let mut plan = Schedule::new(3, Some(2), ROAM_MS);
        assert_eq!(
            plan.next(Event::Begin, 3000),
            Action::Open {
                index: 2,
                timeout_ms: 9000
            }
        );
        assert_eq!(
            plan.next(Event::Opened, 3200),
            Action::Connect {
                delay_ms: 0,
                timeout_ms: 5000
            }
        );
        assert_eq!(
            plan.next(Event::Timeout, 8200),
            Action::Connect {
                delay_ms: 0,
                timeout_ms: 3800
            }
        );
        assert_eq!(
            plan.next(Event::NotReady, 11990),
            Action::Open {
                index: 0,
                timeout_ms: 9005
            }
        );
        assert_eq!(
            plan.next(Event::Unavailable, 12000),
            Action::Open {
                index: 1,
                timeout_ms: 18000
            }
        );
        assert_eq!(plan.next(Event::Unavailable, 12040), Action::Stop);
    }

    #[test]
    fn abort_and_deadline_stop_without_more_attempts() {
        let mut plan = Schedule::new(2, None, 1000);
        plan.next(Event::Begin, 0);
        assert_eq!(
            plan.next(Event::NotReady, 100),
            Action::Connect {
                delay_ms: 120,
                timeout_ms: 280
            }
        );
        assert_eq!(plan.next(Event::Abort, 100), Action::Stop);
        assert_eq!(plan.next(Event::Unavailable, 120), Action::Stop);
        assert_eq!(
            Schedule::new(2, None, 1000).next(Event::Begin, 1000),
            Action::Stop
        );
        assert_eq!(
            Schedule::new(0, None, 1000).next(Event::Begin, 0),
            Action::Stop
        );
    }
}
