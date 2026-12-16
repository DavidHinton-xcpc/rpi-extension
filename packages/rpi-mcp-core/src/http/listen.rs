use super::*;
use crate::runtime::listen::{acknowledged, Listener, SUB_ID};
use std::sync::mpsc::{self, SyncSender};

impl HttpTransport {
    pub(crate) fn listen(
        &self,
        request: Request,
        uri: String,
        updates: SyncSender<Value>,
        control: &Control,
    ) -> Result<Listener, String> {
        let id = request.id;
        let body = serde_json::to_value(request).map_err(|e| e.to_string())?;
        if body.to_string().len() > MAX_MESSAGE {
            return Err("MCP listen request too large".into());
        }
        let post = self.post(&body).headers(metadata::headers(&body, None)?);
        let deadline = Deadline::new(self.timeout, "subscriptions/listen", control);
        let (stop, cancel) = tokio::sync::oneshot::channel();
        let (tx, rx) = mpsc::sync_channel(1);
        let worker = std::thread::Builder::new()
            .name("mcp-sse-listen".into())
            .spawn(move || {
                let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                else {
                    return;
                };
                runtime.block_on(async move {
                    tokio::select! {
                        biased;
                        _ = cancel => (),
                        _ = read_stream(post,id,&uri,updates,tx) => (),
                    }
                });
            })
            .map_err(|_| "could not start MCP stream reader")?;
        let listener = Listener::http(id, stop, worker);
        loop {
            match rx.recv_timeout(deadline.slice()?) {
                Ok(()) => return Ok(listener),
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(_) => {
                    return Err(
                        "MCP subscription closed before acknowledging the requested URI".into(),
                    )
                }
            }
        }
    }
}

async fn read_stream(
    post: reqwest::RequestBuilder,
    id: u64,
    uri: &str,
    updates: SyncSender<Value>,
    ready: SyncSender<()>,
) -> Option<()> {
    let mut response = post.send().await.ok()?;
    if response.status() != StatusCode::OK
        || !response
            .headers()
            .get("content-type")?
            .to_str()
            .ok()?
            .split(';')
            .next()?
            .trim()
            .eq_ignore_ascii_case("text/event-stream")
    {
        return None;
    }
    let mut decoder = SseDecoder::default();
    let mut first = true;
    while let Some(chunk) = response.chunk().await.ok()? {
        for data in decoder.feed(&chunk).ok()? {
            let frame: Value = serde_json::from_str(&data).ok()?;
            validate_message(&frame).ok()?;
            if first {
                if !acknowledged(&frame, id, uri) {
                    return None;
                }
                ready.send(()).ok()?;
                first = false;
                continue;
            }
            if frame.get("id").is_some() || frame["method"] == "notifications/cancelled" {
                return None;
            }
            if frame["params"]["_meta"][SUB_ID] == id
                && frame["method"] == "notifications/resources/updated"
                && frame["params"]["uri"] == uri
            {
                let _ = updates.try_send(frame);
            }
        }
    }
    None
}
