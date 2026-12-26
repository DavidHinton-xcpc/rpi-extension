//! Keep the SDK login alive across the host's synchronous begin/exchange callbacks.
use super::{credential, envelope, interaction, required_string};
use crate::workbuddy::{save_catalog, Worker};
use serde_json::{json, Value};
use std::{
    sync::{mpsc, Mutex},
    thread,
    time::Duration,
};
use tokio_util::sync::CancellationToken;
use url::Url;

pub(super) struct Login {
    cancel: CancellationToken,
    thread: Option<thread::JoinHandle<()>>,
    frames: mpsc::Receiver<Result<Value, String>>,
    prompt: Option<Value>,
    code: String,
}
impl Drop for Login {
    fn drop(&mut self) {
        self.cancel.cancel();
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

async fn login_frames(
    signal: CancellationToken,
    tx: &mpsc::Sender<Result<Value, String>>,
) -> Result<Value, String> {
    let mut worker = Worker::start()?;
    let result = tokio::select! {
        _ = signal.cancelled() => Err("Login cancelled".into()),
        _ = tokio::time::sleep(Duration::from_secs(330)) => Err("WorkBuddy login timed out".into()),
        result = async {
            worker.send(&json!({"type":"login"})).await?;
            let frame = worker.read().await?;
            if frame["type"] == "url" {
                tx.send(Ok(frame)).map_err(|_| "Login cancelled")?;
                worker.read().await
            } else { Ok(frame) }
        } => result,
    };
    worker.shutdown().await;
    result
}

impl Login {
    fn start() -> Result<Self, String> {
        let cancel = CancellationToken::new();
        let signal = cancel.clone();
        let (tx, frames) = mpsc::channel();
        let thread = thread::Builder::new()
            .spawn(move || {
                let result = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|_| "Cannot start WorkBuddy login".to_string())
                    .and_then(|rt| rt.block_on(login_frames(signal, &tx)));
                let _ = tx.send(result);
            })
            .map_err(|_| "Cannot start WorkBuddy login thread")?;
        Ok(Self {
            cancel,
            thread: Some(thread),
            frames,
            prompt: None,
            code: uuid::Uuid::new_v4().simple().to_string()[..8].to_owned(),
        })
    }

    fn next(&mut self) -> Result<Value, String> {
        let frame = if let Some(prompt) = &self.prompt {
            match self.frames.recv_timeout(Duration::from_millis(500)) {
                Ok(frame) => frame?,
                Err(mpsc::RecvTimeoutError::Timeout) => return Ok(prompt.clone()),
                Err(_) => return Err("WorkBuddy login stopped".into()),
            }
        } else {
            self.frames
                .recv_timeout(Duration::from_secs(45))
                .map_err(|_| "WorkBuddy login timed out")??
        };
        if frame["type"] == "url" {
            let url = Url::parse(required_string(&frame, "url")?)
                .map_err(|_| "Invalid WorkBuddy login URL")?;
            if url.scheme() != "https"
                || !url.username().is_empty()
                || !matches!(
                    url.host_str(),
                    Some("copilot.tencent.com" | "www.codebuddy.cn" | "www.workbuddy.cn")
                )
            {
                return Err("Invalid WorkBuddy login URL".into());
            }
            let mut response = interaction(
                "Sign in to WorkBuddy Code (China)",
                &url,
                &format!(
                    "Complete browser login, then enter {} here to check the result.",
                    self.code
                ),
            );
            response["payload"]["display"]["user_code"] = json!(self.code);
            response["payload"]["display"]["verification_uri"] = json!(url.as_str());
            self.prompt = Some(response.clone());
            return Ok(response);
        }
        if frame["type"] != "login" {
            return Err("Invalid WorkBuddy login response".into());
        }
        let binding = required_string(&frame, "binding")?;
        if !binding.starts_with("workbuddy-cn-") {
            return Err("Invalid WorkBuddy account binding".into());
        }
        save_catalog(&frame["models"])?;
        Ok(credential(binding, "", 0))
    }
}

pub(super) fn action(
    pending: &Mutex<Option<Login>>,
    action: &str,
    input: &Value,
) -> Result<Value, String> {
    let mut pending = pending.lock().map_err(|_| "WorkBuddy login unavailable")?;
    match action {
        "begin" => {
            pending.take();
            *pending = Some(Login::start()?);
        }
        "exchange" => {
            let login = pending.as_ref().ok_or("Start a new WorkBuddy login")?;
            if input["value"] != login.code {
                return Err("Enter the code shown by rpi".into());
            }
            if input["cancel"] == true {
                pending.take();
                return Ok(envelope("success", json!({})));
            }
        }
        "revoke" => {
            pending.take();
            return Ok(envelope("success", json!({})));
        }
        _ => return Err("Sign in again with rpi auth login --provider workbuddy".into()),
    }
    let response = pending
        .as_mut()
        .ok_or("WorkBuddy login unavailable")?
        .next();
    if !matches!(&response, Ok(value) if value["kind"] == "interaction") {
        pending.take();
    }
    response
}
