//! A live registration belongs to the connection that issued it. IDs span
//! connection generations so queued frames cannot reach replacement listeners.
use super::*;
use crate::jsonrpc::Notification;

pub(crate) const SUB_ID: &str = "io.modelcontextprotocol/subscriptionId";
pub(crate) const ACK: &str = "notifications/subscriptions/acknowledged";
pub(crate) const FIRST_ID: u64 = 1 << 48;
static NEXT: AtomicU64 = AtomicU64::new(FIRST_ID);

pub(crate) fn acknowledged(frame: &Value, id: u64, uri: &str) -> bool {
    frame["jsonrpc"] == "2.0"
        && frame.get("id").is_none()
        && frame["method"] == ACK
        && frame["params"]["_meta"][SUB_ID] == id
        && frame["params"]["notifications"]["resourceSubscriptions"] == json!([uri])
}

#[derive(Debug)]
pub(crate) struct Listener {
    pub(super) id: u64,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    worker: Option<JoinHandle<()>>,
}
impl Drop for Listener {
    fn drop(&mut self) {
        self.stop.take();
        if let Some(task) = self.worker.take() {
            let _ = task.join();
        }
    }
}
impl Listener {
    pub(crate) fn http(
        id: u64,
        stop: tokio::sync::oneshot::Sender<()>,
        worker: JoinHandle<()>,
    ) -> Self {
        Self {
            id,
            stop: Some(stop),
            worker: Some(worker),
        }
    }
    pub(crate) fn alive(&self) -> bool {
        self.worker.as_ref().is_none_or(|task| !task.is_finished())
    }
}

impl Session {
    pub(super) fn subscription_request(
        &mut self,
        method: &str,
        uri: &str,
        control: &Control,
    ) -> Result<Value, String> {
        let Some(meta) = &self.metadata else {
            return response_result(self.request(method, json!({"uri":uri}), control)?);
        };
        if let Some(previous) = self.listeners.remove(uri) {
            if let Transport::Stdio(t) = &mut self.transport {
                t.notify_control(
                    &Notification {
                        jsonrpc: "2.0".into(),
                        method: "notifications/cancelled".into(),
                        params: Some(json!({"requestId":previous.id})),
                    },
                    control,
                )?;
            }
        }
        if method == "resources/unsubscribe" {
            return Ok(json!({}));
        }
        if self.listeners.len() >= 64 {
            return Err("MCP listener limit reached".into());
        }
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let request = Request::new(
            id,
            "subscriptions/listen",
            Some(json!({"_meta":meta,"notifications":{"resourceSubscriptions":[uri]}})),
        );
        let listener = match &mut self.transport {
            Transport::Stdio(t) => {
                if let Err(e) = t.listen(&request, uri, control) {
                    self.failed = true;
                    return Err(e);
                }
                Listener {
                    id,
                    stop: None,
                    worker: None,
                }
            }
            Transport::Http(t) => t.listen(
                request,
                uri.to_owned(),
                self.notifications
                    .clone()
                    .ok_or("no MCP notification queue")?,
                control,
            )?,
        };
        self.listeners.insert(uri.into(), listener);
        Ok(json!({}))
    }
}

impl State {
    pub(super) fn end_listener(&self, key: &str, id: u64) {
        let entry = self
            .sessions()
            .lock()
            .ok()
            .and_then(|m| m.get(key).cloned());
        let Some(entry) = entry else {
            return;
        };
        let control = Control::default().linked(&entry.stop);
        let Ok(mut state) = lock_until(
            &entry.session,
            &Deadline::new(120, "subscription closed", &control),
        ) else {
            return;
        };
        let Some(session) = &mut state.session else {
            return;
        };
        session.listeners.retain(|_, listener| listener.id != id);
    }
}
