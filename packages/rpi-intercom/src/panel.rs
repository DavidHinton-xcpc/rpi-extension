//! Optional text widgets. Poll only local state, never a model or a room endpoint.
use crate::{action, lock, Owner, Team, MAX_WAKES};
use rpi_plugin_sdk::{PluginApi, RuntimeActionId};
use serde_json::{json, Value};
use std::{
    fmt::Write,
    sync::{mpsc, Arc},
    thread,
    time::Duration,
};

const SIDEBAR: &str = "rpi-intercom-workers";
const FOOTER: &str = "rpi-intercom-summary";

#[derive(Debug, PartialEq)]
struct Frame {
    footer: String,
    body: String,
}

fn label(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control() && !matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        .take(16)
        .collect()
}

impl Frame {
    fn capture(team: &Team) -> Self {
        let mut running = 0;
        let mut body = String::new();
        for worker in team.workers.values() {
            let row = worker.view(false);
            let status = row["status"].as_str().unwrap_or("unknown");
            running += usize::from(matches!(status, "running" | "checking" | "integrating"));
            let _ = writeln!(body, "{}  {}", &worker.id[..8], label(&worker.config.role));
            let _ = writeln!(
                body,
                "  {status} · turn {} · {}",
                row["turn"],
                row["notification"].as_str().unwrap_or("none")
            );
        }
        if team.workers.is_empty() {
            body.push_str("No local workers\n");
        }
        if let Some(binding) = &team.room {
            let (status, peers, inbox) = binding.room.counts();
            let _ = writeln!(body, "Room · {status}\n{peers} listed · {inbox} in inbox");
        }
        let remaining = MAX_WAKES.saturating_sub(team.wakes);
        let _ = write!(body, "{remaining} automatic wakes left");
        let footer = format!(
            "intercom · {running}/{} running · {remaining} wakes",
            team.workers.len()
        );
        Self { footer, body }
    }
    fn draw(&self, api: PluginApi) -> Result<(), String> {
        component(
            api,
            json!({"op":"update","id":SIDEBAR,"title":"Intercom","text":self.body}),
        )?;
        component(api, json!({"op":"update","id":FOOTER,"text":self.footer}))
    }
}

fn component(api: PluginApi, payload: Value) -> Result<(), String> {
    action(api, RuntimeActionId::UiComponent, payload).map(|_| ())
}

fn register(api: PluginApi) -> Result<(), String> {
    component(
        api,
        json!({
            "op":"register", "id":SIDEBAR, "type":"text", "slot":"sidebar.right",
            "width":42, "maxHeight":18, "minScreenWidth":100, "border":true
        }),
    )?;
    component(
        api,
        json!({
            "op":"register", "id":FOOTER, "type":"text", "slot":"footer.after",
            "width":48, "maxHeight":1, "border":false
        }),
    )
}

fn remove(api: PluginApi) {
    for id in [SIDEBAR, FOOTER] {
        let _ = component(api, json!({"op":"remove","id":id}));
    }
}

impl Owner {
    pub fn show_panel(self: &Arc<Self>) -> Result<String, String> {
        let mut team = lock(&self.team);
        team.reap();
        if team.closing {
            return Err("session is closing".into());
        }
        if team.panel_thread.is_some() {
            return Err("panel already active or closing".into());
        }
        let (stop, rx) = mpsc::channel::<()>();
        let (ready, started) = mpsc::channel();
        let owner = self.clone();
        let mut frame = Frame::capture(&team);
        let handle = thread::Builder::new()
            .name("intercom-panel".into())
            .spawn(move || {
                let api = owner.api;
                let setup = register(api).and_then(|_| frame.draw(api));
                if ready.send(setup.is_ok()).is_ok() && setup.is_ok() {
                    let interval = Duration::from_millis(300);
                    while let Err(mpsc::RecvTimeoutError::Timeout) = rx.recv_timeout(interval) {
                        let next = Frame::capture(&lock(&owner.team));
                        if next != frame {
                            if next.draw(api).is_err() {
                                break;
                            }
                            frame = next;
                        }
                    }
                }
                remove(api);
            })
            .map_err(|e| e.to_string())?;
        team.panel = Some(stop);
        team.panel_thread = Some(handle);
        drop(team);
        if started.recv_timeout(Duration::from_secs(2)) != Ok(true) {
            return Err("panel unavailable, use /intercom list".into());
        }
        Ok("Intercom panel enabled".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn labels_are_single_line_and_bounded() {
        assert_eq!(label("\u{1b}foo\u{202e}\n测\t试"), "foo测试");
        assert_eq!(label(&"中".repeat(25)).chars().count(), 16);
    }
    #[test]
    fn empty_panel_tracks_wake_budget() {
        let mut team = Team::default();
        let before = Frame::capture(&team);
        assert!(before.body.contains("No local workers"));
        team.reserve_wake();
        assert_ne!(before, Frame::capture(&team));
    }
}
