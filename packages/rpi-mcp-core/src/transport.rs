//! Bounded, cancellable stdio transport. All pipe operations run on owned workers.
use crate::config::ValueSource;
use crate::control::{Control, Deadline, MAX_MESSAGE};
use crate::jsonrpc::{Notification, Request, Response};
use crate::process::ProcessTree;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Command, Stdio};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    mpsc::{self, Receiver, SyncSender},
    Arc, Mutex,
};
use std::thread::JoinHandle;
use std::time::Instant;

pub use crate::http::http_request;

type WriteJob = (String, SyncSender<Result<(), String>>);
#[derive(Debug)]
pub struct StdioTransport {
    modern: Arc<std::sync::atomic::AtomicBool>,
    child: ProcessTree,
    writer: Option<SyncSender<WriteJob>>,
    stdout: Option<Receiver<Result<String, String>>>,
    workers: Vec<JoinHandle<()>>,
    stderr: Arc<Mutex<Vec<u8>>>,
    catalog_revision: Arc<AtomicU64>,
    timeout: u64,
    startup_deadline: Option<Instant>,
    operation_deadline: Option<Instant>,
}

fn receive<T>(receiver: &Receiver<T>, deadline: &Deadline) -> Result<T, String> {
    loop {
        match receiver.recv_timeout(deadline.slice()?) {
            Ok(value) => return Ok(value),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err("MCP server closed pipe".into())
            }
        }
    }
}

/// Read without allocating an unbounded line, even if the server omits a newline.
fn bounded_line(reader: &mut impl BufRead) -> Result<Option<String>, String> {
    let mut bytes = Vec::new();
    loop {
        let part = reader
            .fill_buf()
            .map_err(|e| format!("read MCP stdout: {e}"))?;
        if part.is_empty() {
            if bytes.is_empty() {
                return Ok(None);
            }
            break;
        }
        let end = part.iter().position(|b| *b == b'\n').map(|n| n + 1);
        let count = end.unwrap_or(part.len());
        if bytes.len() + count > MAX_MESSAGE {
            return Err("MCP response exceeded the 16 MiB limit".into());
        }
        bytes.extend_from_slice(&part[..count]);
        reader.consume(count);
        if end.is_some() {
            break;
        }
    }
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|e| format!("MCP response is not UTF-8: {e}"))
}

impl StdioTransport {
    pub fn start(
        command: &str,
        args: &[String],
        env: &BTreeMap<String, String>,
        cwd: Option<&str>,
        notifications: Option<SyncSender<Value>>,
    ) -> Result<Self, String> {
        Self::start_with_source(command, args, env, cwd, notifications, ValueSource::Literal)
    }

    pub(crate) fn start_with_source(
        command: &str,
        args: &[String],
        env: &BTreeMap<String, String>,
        cwd: Option<&str>,
        notifications: Option<SyncSender<Value>>,
        source: ValueSource,
    ) -> Result<Self, String> {
        let mut builder = Command::new(command);
        builder.args(args);
        let mut expanded = false;
        for (key, value) in env {
            let value = source.resolve("env", key, value)?;
            expanded |= matches!(value, std::borrow::Cow::Owned(_));
            builder.env(key, value.as_ref());
        }
        if let Some(cwd) = cwd {
            builder.current_dir(cwd);
        }
        builder
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        // Spawn returns an RAII tree owner before any fallible pipe setup.
        let mut child = ProcessTree::spawn(&mut builder)
            .map_err(|e| format!("failed to start MCP stdio server: {e}"))?;
        let mut stdin = child
            .child_mut()
            .stdin
            .take()
            .ok_or("MCP stdin unavailable")?;
        let stdout = child
            .child_mut()
            .stdout
            .take()
            .ok_or("MCP stdout unavailable")?;
        let mut stderr_pipe = child
            .child_mut()
            .stderr
            .take()
            .ok_or("MCP stderr unavailable")?;
        let (writes, jobs) = mpsc::sync_channel::<WriteJob>(16);
        let writer = std::thread::spawn(move || {
            while let Ok((line, done)) = jobs.recv() {
                let result = writeln!(stdin, "{line}")
                    .and_then(|_| stdin.flush())
                    .map_err(|e| format!("write MCP stdin: {e}"));
                let failed = result.is_err();
                let _ = done.send(result);
                if failed {
                    break;
                }
            }
        });
        let (sender, receiver) = mpsc::sync_channel(16);
        let replies = writes.clone();
        let catalog_revision = Arc::new(AtomicU64::new(0));
        let reader_revision = catalog_revision.clone();
        let modern = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let reader_modern = modern.clone();
        let reader = std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                match bounded_line(&mut reader) {
                    Ok(Some(line)) => {
                        // Service server requests even while no host call is polling.
                        // Method messages are either a request (has an id → reply) or a
                        // notification (no id → hand to the dispatcher, which turns
                        // e.g. `resources/updated` into a fresh read).
                        if let Ok(value) = serde_json::from_str::<Value>(&line) {
                            if reader_modern.load(Ordering::Acquire)
                                && value.get("id").is_some()
                                && value["result"]["_meta"][crate::runtime::listen::SUB_ID]
                                    == value["id"]
                                && value["result"]["resultType"] == "complete"
                                && value["jsonrpc"] == "2.0"
                                && value["id"]
                                    .as_u64()
                                    .is_some_and(|id| id >= crate::runtime::listen::FIRST_ID)
                            {
                                if let Some(notifications) = &notifications {
                                    let _ = notifications.try_send(value);
                                }
                                continue;
                            }
                            if value.get("method").is_some() && validate_message(&value).is_ok() {
                                if value.get("id").is_none()
                                    && value["method"] == "notifications/tools/list_changed"
                                {
                                    reader_revision.fetch_add(1, Ordering::Release);
                                }
                                if reader_modern.load(Ordering::Acquire) {
                                    if value.get("id").is_some() {
                                        let _ = sender.send(Err(
                                            "unexpected server request on MCP 2026-07-28 stream"
                                                .into(),
                                        ));
                                        break;
                                    }
                                    if value["method"] == crate::runtime::listen::ACK {
                                        if sender.send(Ok(line)).is_err() {
                                            break;
                                        }
                                    } else if let Some(notifications) = &notifications {
                                        let _ = notifications.try_send(value);
                                    }
                                    continue;
                                }
                                match client_reply(&value) {
                                    Some(reply) => {
                                        let (done, ignored) = mpsc::sync_channel(1);
                                        drop(ignored);
                                        if replies.try_send((reply.to_string(), done)).is_err() {
                                            let _ = sender.send(Err(
                                                "MCP server request reply queue full or closed"
                                                    .into(),
                                            ));
                                            break;
                                        }
                                    }
                                    // Never block the reader on the notification queue: a
                                    // full queue drops the notification rather than stalling
                                    // every response behind it.
                                    None => {
                                        if let Some(notifications) = &notifications {
                                            let _ = notifications.try_send(value);
                                        }
                                    }
                                }
                                continue;
                            }
                        }
                        if sender.send(Ok(line)).is_err() {
                            break;
                        }
                    }
                    Ok(None) => break,
                    Err(error) => {
                        let _ = sender.send(Err(error));
                        break;
                    }
                }
            }
            // Wake catalog observers on EOF, even when no request is pending.
            reader_revision.fetch_add(1, Ordering::Release);
        });
        let stderr = Arc::new(Mutex::new(Vec::new()));
        let tail = stderr.clone();
        let logger = std::thread::spawn(move || {
            let mut buffer = [0; 2048];
            while let Ok(count) = stderr_pipe.read(&mut buffer) {
                if count == 0 {
                    break;
                }
                // A failed child may echo its credentials. Drain without retaining them.
                if expanded {
                    continue;
                }
                if let Ok(mut bytes) = tail.lock() {
                    bytes.extend_from_slice(&buffer[..count]);
                    let excess = bytes.len().saturating_sub(8192);
                    bytes.drain(..excess);
                }
            }
        });
        Ok(Self {
            modern,
            child,
            writer: Some(writes),
            stdout: Some(receiver),
            workers: vec![writer, reader, logger],
            stderr,
            catalog_revision,
            timeout: 60,
            startup_deadline: None,
            operation_deadline: None,
        })
    }

    pub(crate) fn catalog_revision(&self) -> u64 {
        self.catalog_revision.load(Ordering::Acquire)
    }

    fn write(&mut self, value: &Value, deadline: &Deadline) -> Result<(), String> {
        deadline.check()?;
        let line = serde_json::to_string(value).map_err(|e| format!("encode MCP message: {e}"))?;
        if line.len() > MAX_MESSAGE {
            return Err("MCP request exceeded the 16 MiB limit".into());
        }
        let (done, reply) = mpsc::sync_channel(1);
        self.writer
            .as_ref()
            .ok_or("MCP connection closed")?
            .try_send((line, done))
            .map_err(|e| format!("queue MCP write: {e}"))?;
        receive(&reply, deadline)?
    }

    pub fn notify(&mut self, notification: &Notification) -> Result<(), String> {
        self.notify_control(notification, &Control::default())
    }
    pub fn notify_control(
        &mut self,
        notification: &Notification,
        control: &Control,
    ) -> Result<(), String> {
        let deadline = Deadline::new(self.timeout, &notification.method, control)
            .bounded_by(self.startup_deadline)
            .bounded_by(self.operation_deadline);
        let result = self.write(
            &serde_json::to_value(notification).map_err(|e| e.to_string())?,
            &deadline,
        );
        self.finish(result)
    }
    pub(crate) fn enable_modern(&self) {
        self.modern.store(true, Ordering::Release);
    }
    pub(crate) fn listen(
        &mut self,
        request: &Request,
        uri: &str,
        control: &Control,
    ) -> Result<(), String> {
        use crate::runtime::listen::{acknowledged, SUB_ID};
        let deadline = Deadline::new(self.timeout, &request.method, control);
        self.write(
            &serde_json::to_value(request).map_err(|e| e.to_string())?,
            &deadline,
        )?;
        loop {
            let line = receive(
                self.stdout.as_ref().ok_or("closed MCP connection")?,
                &deadline,
            )??;
            let value: Value =
                serde_json::from_str(&line).map_err(|_| "malformed MCP acknowledgment")?;
            if acknowledged(&value, request.id, uri) {
                return Ok(());
            }
            if value["id"] == request.id || value["params"]["_meta"][SUB_ID] == request.id {
                return Err("server did not acknowledge requested resource subscription".into());
            }
        }
    }
    pub fn request(&mut self, request: &Request) -> Result<Response, String> {
        self.request_control(request, &Control::default())
    }
    pub fn request_control(
        &mut self,
        request: &Request,
        control: &Control,
    ) -> Result<Response, String> {
        let deadline = Deadline::new(self.timeout, &request.method, control)
            .bounded_by(self.startup_deadline)
            .bounded_by(self.operation_deadline);
        let result = (|| {
            self.write(
                &serde_json::to_value(request).map_err(|e| e.to_string())?,
                &deadline,
            )?;
            loop {
                let line = receive(
                    self.stdout.as_ref().ok_or("MCP connection closed")?,
                    &deadline,
                )??;
                let value: Value = serde_json::from_str(line.trim())
                    .map_err(|e| format!("decode MCP response: {e}"))?;
                validate_message(&value)?;
                if value.get("method").is_some() {
                    if value.get("id").is_some()
                        && request.params.as_ref().is_some_and(|p| {
                            p["_meta"]["io.modelcontextprotocol/protocolVersion"]
                                == crate::MODERN_PROTOCOL_VERSION
                        })
                    {
                        return Err("unexpected MCP 2026-07-28 server request".into());
                    }
                    if let Some(reply) = client_reply(&value) {
                        self.write(&reply, &deadline)?;
                    }
                    continue;
                }
                if value.get("id").and_then(Value::as_u64) != Some(request.id) {
                    continue;
                }
                return decode_response(value, request.id);
            }
        })();
        if self.modern.load(Ordering::Acquire) && result.is_err() && deadline.check().is_err() {
            let mut cleanup = Deadline::new(1, "notifications/cancelled", &Control::default());
            cleanup.end = Instant::now() + std::time::Duration::from_millis(150);
            let _=self.write(&json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":request.id}}),&cleanup);
        }
        self.finish(result)
    }
    fn finish<T>(&mut self, result: Result<T, String>) -> Result<T, String> {
        result.map_err(|error| {
            self.stop();
            let tail = self
                .stderr
                .lock()
                .ok()
                .map(|bytes| String::from_utf8_lossy(&bytes).trim().to_string())
                .unwrap_or_default();
            if tail.is_empty() {
                error
            } else {
                format!("{error}\nMCP server stderr:\n{tail}")
            }
        })
    }
    pub fn set_timeout(&mut self, seconds: u64) {
        self.timeout = seconds.clamp(1, 300);
        self.startup_deadline = None;
    }
    pub(crate) fn set_operation_deadline(&mut self, end: Option<Instant>) {
        self.operation_deadline = end;
    }

    pub(crate) fn set_startup_deadline(&mut self, seconds: u64, end: Instant) {
        self.set_timeout(seconds);
        self.startup_deadline = Some(end);
    }
    pub fn stop(&mut self) {
        self.writer.take();
        self.stdout.take(); // Release any reader blocked sending into the bounded queue.
                            // Always signal the entire tree, even after its leader has exited:
                            // descendants may still own stdin/stdout/stderr and block worker joins.
        self.child.stop();
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}
impl Drop for StdioTransport {
    fn drop(&mut self) {
        self.stop();
    }
}

pub(crate) fn validate_message(value: &Value) -> Result<(), String> {
    if value.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Err("MCP message must use JSON-RPC 2.0".into());
    }
    if value.get("method").is_some()
        && (value.get("result").is_some() || value.get("error").is_some())
    {
        return Err("MCP message cannot combine method with result or error".into());
    }
    Ok(())
}
pub(crate) fn decode_response(value: Value, id: u64) -> Result<Response, String> {
    validate_message(&value)?;
    if value.get("id").and_then(Value::as_u64) != Some(id) {
        return Err("MCP response ID does not match request".into());
    }
    if value.get("result").is_some() == value.get("error").is_some() {
        return Err("MCP response must contain exactly one of result or error".into());
    }
    serde_json::from_value(value).map_err(|e| format!("decode MCP response: {e}"))
}
pub(crate) fn client_reply(value: &Value) -> Option<Value> {
    let id = value.get("id")?;
    Some(
        if value.get("method").and_then(Value::as_str) == Some("ping") {
            json!({"jsonrpc":"2.0", "id":id, "result":{}})
        } else {
            json!({"jsonrpc":"2.0", "id":id, "error":{"code":-32601,"message":"Client method not supported"}})
        },
    )
}
