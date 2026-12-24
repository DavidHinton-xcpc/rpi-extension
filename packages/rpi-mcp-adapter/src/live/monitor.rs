//! Per-registration configuration and connection supervision. Only the host
//! selects the config. Model arguments cannot enroll a server for startup.
use super::*;
use std::{
    collections::BTreeSet,
    io::Read,
    path::{Path, PathBuf},
    time::Instant,
};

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
    automatic: BTreeMap<Target, PathBuf>,
    review: Option<u64>,
}

enum Selection {
    Legacy,
    Denied,
    Active(Plan),
}

fn selected(scope: &Value) -> Selection {
    match scope.get("liveDiscovery") {
        // Older hosts only return `tools`. Keep their on-demand behavior intact.
        None => Selection::Legacy,
        Some(host) if host.is_object() => {
            let mut plan = Plan {
                review: scope["reviewRevision"].as_u64(),
                ..Plan::default()
            };
            let _ = plan.load(host);
            Selection::Active(plan)
        }
        Some(_) => Selection::Denied,
    }
}

fn launch_directory(
    server: &crate::McpServerConfig,
    workspace: &Path,
    config: &Path,
    trusted: bool,
) -> Option<PathBuf> {
    if !trusted {
        if let crate::McpServerConfig::Stdio(stdio) = server {
            let base = config.parent()?;
            // An explicit cwd is config-relative. Never silently reinterpret a
            // configured path inside an unapproved project, including symlinks.
            let directory = base
                .join(stdio.cwd.as_deref().unwrap_or("."))
                .canonicalize()
                .ok()?;
            if directory.starts_with(workspace.canonicalize().ok()?) {
                return None;
            }
            return Some(base.to_owned());
        }
    }
    Some(workspace.to_owned())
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
        let mut automatic = BTreeMap::new();
        for (server, definition) in config.servers {
            let (enabled, mode) = match &definition {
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
                if let Some(directory) = launch_directory(
                    &definition,
                    &context.cwd,
                    &path,
                    host["projectStartupApproved"] == true,
                ) {
                    automatic.insert(target.clone(), directory);
                }
            }
            targets.insert(target, value);
        }
        self.targets = targets;
        self.automatic = automatic;
        Some(())
    }
}

// A single owned worker can wait on a transport while the observer keeps
// polling host authorization. Cancellation reaches both lock and I/O waits.
struct Pending {
    target: Target,
    discovering: bool,
    cancel: Control,
    worker: JoinHandle<()>,
}
impl Pending {
    fn stop(self) {
        self.cancel.cancel();
        let _ = self.worker.join();
    }
}

#[derive(Default)]
pub(super) struct Monitor {
    last: Option<Instant>,
    plan: Plan,
    retries: BTreeMap<Target, Retry>,
    changed: BTreeSet<Target>,
    pending: Option<Pending>,
    denied: bool,
}
impl Drop for Monitor {
    fn drop(&mut self) {
        if let Some(job) = self.pending.take() {
            job.stop();
        }
    }
}
impl Monitor {
    fn update(
        &mut self,
        live: &Live,
        selection: Selection,
        now: Instant,
        mut withdraw: impl FnMut(&Target),
    ) {
        self.denied = matches!(selection, Selection::Denied);
        let new = match selection {
            Selection::Active(plan) => plan,
            Selection::Legacy | Selection::Denied => Plan::default(),
        };
        if self.denied {
            self.changed.clear();
        }
        for (target, cwd) in &self.plan.automatic {
            if new.automatic.get(target) != Some(cwd) {
                self.changed.remove(target);
                self.retries.remove(target);
                if self
                    .pending
                    .as_ref()
                    .is_some_and(|job| &job.target == target)
                {
                    self.pending.take().unwrap().stop();
                }
                withdraw(target);
            }
        }
        if self.denied {
            if let Some(job) = self.pending.take() {
                job.stop();
            }
        }
        for target in new.automatic.keys() {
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
        if !self.denied {
            for target in live.servers.lock().unwrap().keys() {
                if (self.plan.review != new.review && new.automatic.contains_key(target))
                    || self.plan.targets.get(target) != new.targets.get(target)
                {
                    self.changed.insert(target.clone());
                }
            }
        }
        self.plan = new;
    }

    pub(super) fn tick(&mut self, reg: &Arc<Registration>) {
        let live = &reg.live;
        let now = Instant::now();
        if self
            .last
            .is_none_or(|last| now.duration_since(last) >= SCAN)
        {
            self.last = Some(now);
            let selection = reg
                .call_host(
                    rpi_plugin_sdk::RuntimeActionId::GetActiveTools.into(),
                    json!({"liveDiscovery":"mcp_list"}),
                )
                .map_or(Selection::Denied, |scope| selected(&scope));
            self.update(live, selection, now, |target| retire(reg, target));
        }
        if self.denied || live.stop.check().is_err() {
            return;
        }
        if let Some(job) = &self.pending {
            if !job.worker.is_finished() {
                return;
            }
            let job = self.pending.take().unwrap();
            let _ = job.worker.join();
            if job.discovering {
                if let Some(retry) = self.retries.get_mut(&job.target) {
                    if live.servers.lock().unwrap().contains_key(&job.target) {
                        retry.connected(now);
                    } else {
                        retry.failed(now);
                    }
                }
            }
        }
        {
            let servers = live.servers.lock().unwrap();
            self.changed.extend(
                servers
                    .iter()
                    .filter(|(_, s)| s.lease.changed())
                    .map(|(t, _)| t.clone()),
            );
            while let Some(target) = self.changed.pop_first() {
                if let Some(server) = servers.get(&target) {
                    self.schedule(reg, target, server.context.clone(), None);
                    return;
                }
            }
        }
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
        if let Some((_, target)) = due {
            let mut context = target.context();
            context.cwd = self.plan.automatic[&target].clone();
            let expected = self.plan.targets[&target].clone();
            self.schedule(reg, target, context, Some(expected));
        }
    }

    fn schedule(
        &mut self,
        reg: &Arc<Registration>,
        target: Target,
        context: CoreRequestContext,
        expected: Option<Value>,
    ) {
        let reg = reg.clone();
        let cancel = Control::default();
        let control = cancel.clone();
        let discovering = expected.is_some();
        let key = target.clone();
        let worker = std::thread::Builder::new()
            .name("mcp-refresh".into())
            .spawn(move || {
                let mut attempt = Attempt::new(&reg, &key.server);
                if let Some(expected) = expected {
                    let result = reg.runtime.discover_automatic(
                        &context,
                        Path::new(&key.config),
                        &key.server,
                        &expected,
                        &control,
                    );
                    if reg.live.paused.lock().unwrap().contains(&key) {
                        retire(&reg, &key);
                        return;
                    }
                    if result.is_err() {
                        return;
                    }
                }
                attempt.ready = sync(&reg, context, key, &control);
            });
        if let Ok(worker) = worker {
            self.pending = Some(Pending {
                target,
                discovering,
                cancel,
                worker,
            });
        }
    }
}

fn retire(reg: &Registration, target: &Target) {
    let _ = reg
        .runtime
        .close_catalog(&target.context(), Path::new(&target.config), &target.server);
    reconcile(reg, target.clone(), target.context(), None, &reg.live.stop);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explicit_denial_cancels_refresh_withdraws_and_clears_retries() {
        let live = Live::new(crate::EXECUTORS[0].direct);
        let mut monitor = Monitor::default();
        let now = Instant::now();
        monitor.update(
            &live,
            selected(&json!({"tools":[]})),
            now,
            |_| unreachable!(),
        );
        assert!(!monitor.denied, "legacy hosts still watch manual catalogs");
        let target = Target {
            scope: "session:test".into(),
            cwd: PathBuf::new(),
            config: "config".into(),
            server: "demo".into(),
        };
        let mut plan = Plan::default();
        plan.automatic.insert(target.clone(), PathBuf::new());
        monitor.update(&live, Selection::Active(plan), now, |_| unreachable!());
        assert!(monitor.retries.contains_key(&target));
        monitor.changed.insert(target.clone());
        let cancel = Control::default();
        monitor.pending = Some(Pending {
            target: target.clone(),
            discovering: false,
            cancel: cancel.clone(),
            worker: std::thread::spawn(|| {}),
        });
        let mut retired = vec![];
        monitor.update(
            &live,
            selected(&json!({"liveDiscovery":null})),
            now,
            |key| retired.push(key.clone()),
        );
        assert!(retired == [target]);
        assert!(cancel.check().is_err());
        assert!(monitor.denied && monitor.changed.is_empty() && monitor.pending.is_none());
        assert!(monitor.retries.is_empty() && monitor.plan.automatic.is_empty());
    }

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
