//! Optional local Herdr terminals display the owned RPC Worker's activity.
//! Herdr owns the pane and its shell. Intercom owns the worker and projection.
use crate::{lock, worker::Worker, Owner};
use serde_json::{json, Value};
use std::{
    ffi::{OsStr, OsString},
    io,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{mpsc, Arc},
    thread,
    time::Duration,
};
use tokio::io::AsyncReadExt;
use uuid::Uuid;

struct Client {
    binary: PathBuf,
    socket: OsString,
    workspace: String,
    pane: String,
}

impl Client {
    fn current() -> Result<Self, String> {
        if !cfg!(unix) || std::env::var("HERDR_ENV").as_deref() != Ok("1") {
            return Err("open a local Unix Herdr session first".into());
        }
        let binary = std::env::var_os("HERDR_BIN_PATH")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute() && path.is_file())
            .ok_or("Herdr did not identify its CLI")?;
        let socket = std::env::var_os("HERDR_SOCKET_PATH")
            .filter(|value| Path::new(value).is_absolute())
            .ok_or("Herdr did not identify its local socket")?;
        let workspace =
            std::env::var("HERDR_WORKSPACE_ID").map_err(|_| "missing Herdr workspace")?;
        let pane = std::env::var("HERDR_PANE_ID").map_err(|_| "missing Herdr pane")?;
        if !valid_id(&workspace) || !valid_id(&pane) {
            return Err("invalid Herdr identity".into());
        }
        Ok(Self {
            binary,
            socket,
            workspace,
            pane,
        })
    }

    async fn query(&self, args: &[&OsStr]) -> Result<Vec<u8>, String> {
        let mut child = rpi_extcore::process::background_command(&self.binary)
            .args(args)
            .env("HERDR_SOCKET_PATH", &self.socket)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| "cannot start Herdr CLI")?;
        let output = child.stdout.take().ok_or("missing Herdr response")?;
        let mut bytes = Vec::new();
        let status = tokio::time::timeout(Duration::from_secs(3), async {
            output.take(64 * 1024 + 1).read_to_end(&mut bytes).await?;
            if bytes.len() > 64 * 1024 {
                return Err(io::Error::other("oversized Herdr response"));
            }
            child.wait().await
        })
        .await
        .map_err(|_| "Herdr request timed out; inspect the layout before retrying")?
        .map_err(|_| "Herdr response unavailable; inspect the layout before retrying")?;
        if !status.success() {
            return Err("Herdr rejected the request or its outcome is unknown".into());
        }
        Ok(bytes)
    }

    async fn call(&self, args: &[&str]) -> Result<Value, String> {
        let operation = args.iter().take(2).copied().collect::<Vec<_>>().join(" ");
        let args: Vec<_> = args.iter().map(OsStr::new).collect();
        let output = self
            .query(&args)
            .await
            .map_err(|error| format!("{operation}: {error}"))?;
        let response: Value = serde_json::from_slice(&output)
            .map_err(|_| format!("{operation}: invalid Herdr response"))?;
        if response.get("error").is_some_and(|e| !e.is_null()) || !response["result"].is_object() {
            return Err(format!(
                "{operation}: Herdr did not acknowledge the request"
            ));
        }
        Ok(response["result"].clone())
    }

    async fn pane(&self, id: &str) -> Result<Value, String> {
        let data = self.call(&["pane", "get", id]).await?;
        let pane = &data["pane"];
        if pane["pane_id"] != id || pane["workspace_id"] != self.workspace {
            return Err("Herdr pane does not belong to the coordinator workspace".into());
        }
        Ok(pane.clone())
    }
}

fn valid_id(value: &str) -> bool {
    (1..=128).contains(&value.len())
        && value.as_bytes()[0].is_ascii_alphanumeric()
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.:%".contains(&b))
}

fn quoted(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\"'\"'"))
}

pub struct View {
    worker: Arc<Worker>,
    path: PathBuf,
    marker: String,
    pane: String,
    tab: String,
    terminal: String,
    client: Client,
    directory: tempfile::TempDir,
    projection: Option<(mpsc::Sender<()>, thread::JoinHandle<()>)>,
}

impl View {
    async fn open(worker: Arc<Worker>, placement: &str) -> Result<Self, String> {
        let client = Client::current()?;
        client.pane(&client.pane).await?;
        let directory = tempfile::Builder::new()
            .prefix("rpi-intercom-view-")
            .tempdir()
            .map_err(|_| "cannot create a private terminal projection")?;
        let path = directory.path().join("activity.txt");
        let address = path
            .to_str()
            .filter(|p| !p.chars().any(char::is_control))
            .ok_or("terminal projection path must be UTF-8 text")?;
        let token = Uuid::new_v4().simple().to_string();
        let marker = format!("Intercom {}", &token[..16]);
        let cwd = worker
            .config
            .project
            .to_str()
            .filter(|p| !p.starts_with('-'))
            .ok_or("invalid terminal working directory")?;
        let created = match placement {
            "tab" => {
                client
                    .call(&[
                        "tab",
                        "create",
                        "--workspace",
                        &client.workspace,
                        "--cwd",
                        cwd,
                        "--label",
                        &marker,
                        "--no-focus",
                    ])
                    .await?
            }
            "right" | "down" => {
                client
                    .call(&[
                        "pane",
                        "split",
                        &client.pane,
                        "--direction",
                        placement,
                        "--cwd",
                        cwd,
                        "--no-focus",
                    ])
                    .await?
            }
            _ => return Err("placement must be tab, right or down".into()),
        };
        let id = if placement == "tab" {
            &created["root_pane"]["pane_id"]
        } else {
            &created["pane"]["pane_id"]
        };
        let pane = id
            .as_str()
            .filter(|value| valid_id(value) && *value != client.pane)
            .ok_or("Herdr did not return a new pane identity")?
            .to_owned();
        let details = client.pane(&pane).await?;
        let read_id = |key: &str| {
            details[key]
                .as_str()
                .filter(|id| valid_id(id))
                .map(str::to_owned)
                .ok_or("Herdr did not identify the new pane")
        };
        let tab = read_id("tab_id")?;
        let terminal = read_id("terminal_id")?;
        client.call(&["pane", "rename", &pane, &marker]).await?;
        // The fixed viewer command receives only our quoted temporary path.
        // It exits when the Worker is removed, the coordinator resets or the
        // panel is closed. No model text is interpolated into the command.
        let command = format!(
            "exec /bin/sh -c {} intercom-view {}",
            quoted(
                r#"while [ -f "$1" ]; do printf '\033[H\033[2J'; /bin/cat "$1"; /bin/sleep 1; done"#
            ),
            quoted(address)
        );
        std::fs::write(&path, render(&worker, &marker))
            .map_err(|_| "cannot initialize terminal projection")?;
        // Herdr's CLI acknowledges pane run with its exit status only.
        client
            .query(&["pane", "run", &pane, &command].map(OsStr::new))
            .await
            .map_err(|error| format!("pane run: {error}"))?;
        let mut view = Self {
            worker,
            path,
            marker,
            pane,
            tab,
            terminal,
            client,
            directory,
            projection: None,
        };
        view.refresh()?;
        Ok(view)
    }

    fn refresh(&mut self) -> Result<(), String> {
        let (stop, rx) = mpsc::channel::<()>();
        let (worker, marker, path) = (self.worker.clone(), self.marker.clone(), self.path.clone());
        let folder = self.directory.path().to_owned();
        let handle = thread::Builder::new()
            .name("intercom-herdr-view".into())
            .spawn(move || {
                use std::io::Write;
                while let Err(mpsc::RecvTimeoutError::Timeout) =
                    rx.recv_timeout(Duration::from_millis(350))
                {
                    let output = render(&worker, &marker);
                    let written = tempfile::NamedTempFile::new_in(&folder).and_then(|mut t| {
                        t.write_all(output.as_bytes())?;
                        t.persist(&path).map(|_| ()).map_err(io::Error::other)
                    });
                    if written.is_err() || worker.view(false)["status"] == "stopping" {
                        break;
                    }
                }
                let _ = std::fs::remove_file(path);
            })
            .map_err(|_| "cannot start Herdr projection")?;
        self.projection = Some((stop, handle));
        Ok(())
    }

    async fn close(&self) -> Result<(), String> {
        let pane = self.client.pane(&self.pane).await?;
        if pane["tab_id"] != self.tab
            || pane["terminal_id"] != self.terminal
            || pane["label"] != self.marker
        {
            return Err("Herdr pane ownership changed; close the pane manually".into());
        }
        let output = self
            .client
            .query(&[
                OsStr::new("pane"),
                OsStr::new("read"),
                OsStr::new(&self.pane),
                OsStr::new("--source"),
                OsStr::new("visible"),
            ])
            .await?;
        let owner = String::from_utf8_lossy(&output);
        if !owner.contains(&self.marker) {
            return Err("Herdr viewer is not visibly active; close the pane manually".into());
        }
        self.client.call(&["pane", "close", &self.pane]).await?;
        Ok(())
    }

    fn entry(&self) -> Value {
        json!({"workerId":self.worker.id,"pane":self.pane,"tab":self.tab})
    }
}

impl Drop for View {
    fn drop(&mut self) {
        if let Some((stop, handle)) = self.projection.take() {
            drop(stop);
            let _ = handle.join();
        }
    }
}

fn render(worker: &Worker, marker: &str) -> String {
    use std::fmt::Write;
    let row = worker.view(false);
    let activity = worker.activity(0, 64);
    let mut output = format!(
        "{marker}\nWorker {}\n{} · turn {}\n\n",
        worker.id,
        row["status"].as_str().unwrap_or("unknown"),
        row["turn"]
    );
    if let Some(events) = activity["events"].as_array() {
        for event in events.iter().rev().take(10).rev() {
            let _ = writeln!(
                output,
                "{}ms  {}  {}",
                event["elapsedMs"],
                event["kind"].as_str().unwrap_or(""),
                event["label"].as_str().unwrap_or("")
            );
        }
    }
    output
}

struct Reservation<'a> {
    owner: &'a Owner,
    id: &'a str,
}
impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        lock(&self.owner.team).terminal_requests.remove(self.id);
    }
}

impl Owner {
    fn terminal_request<'a>(&'a self, id: &'a str) -> Result<Reservation<'a>, String> {
        let mut team = lock(&self.team);
        if team.closing || !team.workers.contains_key(id) {
            return Err("worker is unavailable".into());
        }
        if !team.terminal_requests.insert(id.into()) {
            return Err("terminal operation already pending".into());
        }
        Ok(Reservation { owner: self, id })
    }

    pub fn terminal(&self, args: &[&str]) -> Result<String, String> {
        match args {
            ["list"] => Ok(json!(lock(&self.team)
                .terminals
                .values()
                .map(View::entry)
                .collect::<Vec<_>>())
            .to_string()),
            ["open", id, placement] => {
                if !matches!(*placement, "tab" | "right" | "down") {
                    return Err("placement must be tab, right or down".into());
                }
                let _reservation = self.terminal_request(id)?;
                let worker = {
                    let team = lock(&self.team);
                    if team.terminals.contains_key(*id) {
                        return Err("worker already has an open terminal".into());
                    }
                    team.workers.get(*id).cloned().ok_or("unknown workerId")?
                };
                let view = run(View::open(worker.clone(), placement))?;
                let entry = view.entry();
                let mut team = lock(&self.team);
                if team.closing
                    || !team
                        .workers
                        .get(*id)
                        .is_some_and(|w| Arc::ptr_eq(w, &worker))
                {
                    return Err("worker changed during terminal creation".into());
                }
                team.terminals.insert((*id).into(), view);
                Ok(entry.to_string())
            }
            ["close", id] => {
                let _reservation = self.terminal_request(id)?;
                let view = lock(&self.team)
                    .terminals
                    .remove(*id)
                    .ok_or("no owned terminal for this Worker")?;
                if let Err(error) = run(view.close()) {
                    let mut team = lock(&self.team);
                    if !team.closing
                        && team
                            .workers
                            .get(*id)
                            .is_some_and(|w| Arc::ptr_eq(w, &view.worker))
                    {
                        team.terminals.insert((*id).into(), view);
                    }
                    return Err(error);
                }
                Ok(json!({"workerId":id,"status":"closed"}).to_string())
            }
            _ => Err(
                "/intercom terminal list | open <workerId> <tab|right|down> | close <workerId>"
                    .into(),
            ),
        }
    }
}

fn run<T>(future: impl std::future::Future<Output = Result<T, String>>) -> Result<T, String> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| "Herdr runtime unavailable")?
        .block_on(future)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quotes_paths_and_refuses_option_like_or_control_ids() {
        assert_eq!(quoted("a'b"), "'a'\"'\"'b'");
        assert!(valid_id("p-123"));
        assert!(!valid_id("--current"));
        assert!(!valid_id("p\nother"));
    }
}
