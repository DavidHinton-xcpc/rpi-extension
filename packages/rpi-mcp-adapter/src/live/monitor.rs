//! Per-registration configuration and connection supervision. Only the host
//! selects the config. Model arguments cannot enroll a server for startup.
use super::*;
use std::{collections::BTreeSet, io::Read, path::Path, time::Instant};

const SCAN: Duration = Duration::from_secs(1);
const MAX_FILE: u64 = 1024 * 1024;
const MAX_SERVERS: usize = 64;

#[derive(Default)]
struct Retry {
    next: Option<Instant>,
    failures: u32,
    healthy_since: Option<Instant>,
}
impl Retry {
    fn failed(&mut self, now: Instant) {
        self.healthy_since = None;
        let delay = (1_u64 << self.failures.min(6)).min(60);
        self.next = Some(now + Duration::from_secs(delay));
        self.failures = self.failures.saturating_add(1);
    }
    fn ready(&self, now: Instant) -> bool {
        self.next.is_some_and(|deadline| deadline <= now)
    }
    fn connected(&mut self, now: Instant) {
        self.next = None;
        if now.duration_since(*self.healthy_since.get_or_insert(now)) >= Duration::from_secs(30) {
            self.failures = 0;
        }
    }
}

// Never log the source document: it may include environment values and headers.
#[derive(Default)]
struct Plan {
    targets: BTreeMap<Target, Value>,
    automatic: BTreeSet<Target>,
    review: Option<u64>,
}

fn selected(reg: &Registration) -> Option<Plan> {
    let scope = reg
        .call_host(
            rpi_plugin_sdk::RuntimeActionId::GetActiveTools.into(),
            json!({"liveDiscovery":"mcp_list"}),
        )
        .ok()?;
    // Older hosts only return `tools`. Keep their on-demand behavior intact.
    let host = scope.get("liveDiscovery")?;
    let mut plan = Plan {
        review: scope["reviewRevision"].as_u64(),
        ..Plan::default()
    };
    if !host.is_object() {
        return None;
    }
    let _ = plan.load(host);
    Some(plan)
}
impl Plan {
    fn load(&mut self, host: &Value) -> Option<()> {
        let params = json!({HOST_CONTEXT_KEY:host});
        let context = crate::runtime::context(&params);
        if !context.cwd.is_absolute() || host["cwd"].as_str().is_none() {
            return None;
        }
        let resolved = config_path::with_config_path(&params, &context.cwd).ok()?;
        let selected = Path::new(resolved["configPath"].as_str()?);
        let path = selected.canonicalize().ok()?;
        let cwd = context.cwd.canonicalize().ok()?;
        // An ambient project is readable by default. Running a command from it
        // without a foreground call needs an affirmative trust decision.
        let agent_owned = config_path::agent_directory(&params).is_some_and(|dir| {
            selected.starts_with(&dir)
                && dir.canonicalize().is_ok_and(|root| path.starts_with(root))
        });
        let approved = host["projectStartupApproved"] == true
            || agent_owned
            || (!selected.starts_with(&context.cwd) && !path.starts_with(cwd));
        let meta = path.metadata().ok()?;
        if !meta.is_file() || meta.len() > MAX_FILE {
            return None;
        }
        let mut text = String::new();
        std::fs::File::open(&path)
            .ok()?
            .take(MAX_FILE + 1)
            .read_to_string(&mut text)
            .ok()?;
        if text.len() as u64 > MAX_FILE {
            return None;
        }
        let config = crate::McpConfig::parse(&text).ok()?;
        let mut raw: Value = serde_json::from_str(&text).ok()?;
        let entries = raw["mcpServers"].as_object_mut()?;
        let mut targets = BTreeMap::new();
        let mut automatic = BTreeSet::new();
        for (server, definition) in config.servers {
            let (enabled, mode) = match definition {
                crate::McpServerConfig::Stdio(s) => (s.enabled, s.exposure),
                crate::McpServerConfig::Http(s) => (s.enabled, s.exposure),
            };
            if !enabled || !mode.publishes_tools() {
                continue;
            }
            let value = entries.remove(&server)?;
            let target = Target {
                scope: context.scope.clone(),
                cwd: context.cwd.clone(),
                config: path.to_str()?.to_owned(),
                server,
            };
            // Never start a server solely for a missing or disabled program entry.
            if approved
                && value["autoDiscover"] == true
                && automatic.len() < MAX_SERVERS
                && (mode != Exposure::Codemode || host["codeModeAvailable"] == true)
            {
                automatic.insert(target.clone());
            }
            targets.insert(target, value);
        }
        self.targets = targets;
        self.automatic = automatic;
        Some(())
    }
}

#[derive(Default)]
pub(super) struct Monitor {
    last: Option<Instant>,
    plan: Plan,
    retries: BTreeMap<Target, Retry>,
    authorized: bool,
}
impl Monitor {
    pub(super) fn tick(&mut self, reg: &Registration) {
        let live = &reg.live;
        let now = Instant::now();
        let mut changed = BTreeSet::new();
        if self
            .last
            .is_none_or(|last| now.duration_since(last) >= SCAN)
        {
            self.last = Some(now);
            let next = selected(reg);
            self.authorized = next.is_some();
            if let Some(new) = next {
                for target in self.plan.automatic.difference(&new.automatic) {
                    retire(reg, target);
                }
                self.retries
                    .retain(|target, _| new.automatic.contains(target));
                for target in &new.automatic {
                    if self.plan.targets.get(target) != new.targets.get(target)
                        || !self.retries.contains_key(target)
                    {
                        self.retries.insert(
                            target.clone(),
                            Retry {
                                next: Some(now),
                                ..Retry::default()
                            },
                        );
                    }
                }
                let existing: Vec<_> = live.servers.lock().unwrap().keys().cloned().collect();
                for target in existing {
                    if (self.plan.review != new.review && new.automatic.contains(&target))
                        || self.plan.targets.get(&target) != new.targets.get(&target)
                    {
                        changed.insert(target);
                    }
                }
                self.plan = new;
            }
        }
        {
            let servers = live.servers.lock().unwrap();
            changed.extend(
                servers
                    .iter()
                    .filter(|(_, s)| s.lease.changed())
                    .map(|(t, _)| t.clone()),
            );
        }
        for target in changed {
            if live.stop.check().is_err() {
                return;
            }
            sync(reg, target, &live.stop);
        }
        if !self.authorized {
            return;
        }
        // One network attempt per tick. A failed endpoint backs off so other
        // endpoints, withdrawals and shutdown can run between attempts.
        let mut due = None;
        for (target, retry) in &mut self.retries {
            if live.paused.lock().unwrap().contains(target) {
                continue;
            }
            if live.servers.lock().unwrap().contains_key(target) {
                retry.connected(now);
                continue;
            }
            if retry.next.is_none() {
                retry.failed(now);
            }
            if retry.ready(now) && due.as_ref().is_none_or(|(when, _)| retry.next < *when) {
                due = Some((retry.next, target.clone()));
            }
        }
        let Some((_, target)) = due else { return };
        if live.stop.check().is_err() {
            return;
        }
        let Some(expected) = self.plan.targets.get(&target) else {
            return;
        };
        let context = target.context();
        let result = reg.runtime.discover_automatic(
            &context,
            Path::new(&target.config),
            &target.server,
            expected,
            &live.stop,
        );
        if live.stop.check().is_err() {
            return;
        }
        if live.paused.lock().unwrap().contains(&target) {
            retire(reg, &target);
            return;
        }
        if result.is_ok() {
            sync(reg, target.clone(), &live.stop);
        }
        let retry = self.retries.get_mut(&target).expect("scheduled target");
        if live.servers.lock().unwrap().contains_key(&target) {
            retry.connected(now);
        } else {
            retry.failed(Instant::now());
        }
    }
}

fn retire(reg: &Registration, target: &Target) {
    let _ = reg
        .runtime
        .close_catalog(&target.context(), Path::new(&target.config), &target.server);
    sync(reg, target.clone(), &reg.live.stop);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failures_back_off_and_only_stable_recovery_resets_the_budget() {
        let mut retry = Retry::default();
        let now = Instant::now();
        for delay in [1, 2, 4, 8, 16, 32, 60, 60] {
            retry.failed(now);
            assert!(!retry.ready(now + Duration::from_secs(delay - 1)));
            assert!(retry.ready(now + Duration::from_secs(delay)));
            retry.connected(now);
        }
        retry.connected(now + Duration::from_secs(31));
        retry.failed(now + Duration::from_secs(32));
        assert!(retry.ready(now + Duration::from_secs(33)));
    }
}
