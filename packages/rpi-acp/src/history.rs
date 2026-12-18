//! Durable native rpi sessions and ACP replay of the backend's active branch.
use crate::session::translate_event;
use serde_json::{json, Value};
#[cfg(test)]
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub(crate) fn session_directory(id: &str) -> Result<PathBuf, String> {
    if uuid::Uuid::parse_str(id)
        .map(|uuid| uuid.to_string())
        .as_deref()
        != Ok(id)
    {
        return Err("unknown sessionId: older ACP versions used temporary sessions that cannot be restored after exit; start a new conversation".into());
    }
    Ok(session_root()?.join(id))
}

/// Resolve configuration only; listing captures this once per connection.
/// Keep UUID validation in session_directory before resolving the root.
pub(crate) fn session_root() -> Result<PathBuf, String> {
    let root = if let Some(path) = std::env::var_os("RPI_ACP_SESSION_DIR") {
        PathBuf::from(path)
    } else {
        let home = std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .ok_or("cannot locate the home directory for ACP session storage")?;
        PathBuf::from(home).join(".rpi/agent/acp/sessions")
    };
    if !root.is_absolute() {
        return Err("RPI_ACP_SESSION_DIR must be an absolute path".into());
    }
    Ok(root)
}

// rpi stores JSONL files in a cwd-named subdirectory of --session-dir.
pub(crate) fn saved_session(id: &str) -> Result<PathBuf, String> {
    find_saved_session(&session_directory(id)?, id)
}

/// Only freshly created, header-only native transcripts are safe to discard.
pub(crate) fn is_header_only(directory: &Path, id: &str) -> bool {
    use std::io::{BufRead, BufReader, Read};

    const HEADER_LIMIT: u64 = 256 * 1024;
    let Ok(path) = find_saved_session(directory, id) else {
        return false;
    };
    let Ok(file) = std::fs::File::open(path) else {
        return false;
    };
    let Ok(size) = file.metadata().map(|metadata| metadata.len()) else {
        return false;
    };
    if size == 0 || size > HEADER_LIMIT {
        return false;
    }
    let mut header = Vec::new();
    BufReader::new(file.take(HEADER_LIMIT))
        .read_until(b'\n', &mut header)
        .is_ok_and(|bytes| bytes as u64 == size)
}

fn find_saved_session(directory: &Path, id: &str) -> Result<PathBuf, String> {
    rpi_extcore::history::find_saved_session(directory, id)
        .map_err(|error| error.replace("no saved native session", "no saved ACP session"))
}
/// For fresh restores with MCP, the native header decides whether launch cwd
/// will be adopted. Reject conflicts rather than silently rebase client config.
/// Empty/missing/non-directory recorded cwd retains native launch-cwd fallback.
pub(crate) fn validate_restored_workspace(
    saved: &Path,
    id: &str,
    requested: &Path,
) -> Result<(), String> {
    let metadata = rpi_extcore::history::saved_session_metadata(saved, id)
        .map_err(|_| "cannot validate saved session workspace for MCP configuration")?;
    if metadata.cwd.as_os_str().is_empty() {
        return Ok(());
    }
    // Native evaluates relative recorded paths in the launched child's cwd.
    let recorded = if metadata.cwd.is_absolute() {
        metadata.cwd
    } else {
        requested.join(metadata.cwd)
    };
    if !recorded.is_dir() {
        return Ok(());
    }
    let recorded = recorded
        .canonicalize()
        .map_err(|_| "cannot resolve saved session workspace for MCP configuration")?;
    let requested = requested
        .canonicalize()
        .map_err(|_| "cannot resolve requested workspace for MCP configuration")?;
    // Canonical paths resolve directory spelling, symlinks/junctions and `..`.
    // Do not lowercase paths: Windows can also host case-sensitive directories.
    if recorded != requested {
        return Err("saved session workspace differs from requested cwd; reopen with its recorded cwd to configure MCP servers".into());
    }
    Ok(())
}

/// Supplemental display title for `session/list`, stored as `name.json`
/// next to the transcript in the session directory. The native transcript
/// stays the only conversation record; this is metadata like tool-timings.
/// Returns whether the title was written so callers can retry without publishing
/// a title that is absent from disk.
pub(crate) fn store_title(directory: &Path, title: &str) -> bool {
    let Ok(body) = serde_json::to_vec(&json!({"title": title.trim()})) else {
        return false;
    };
    if body.len() as u64 > rpi_extcore::session_catalog::TITLE_SIDECAR_BYTES {
        return false;
    }
    let temp = directory.join(".name.json.tmp");
    let written = std::fs::write(&temp, &body)
        .and_then(|()| std::fs::rename(&temp, directory.join("name.json")))
        .is_ok();
    if !written {
        let _ = std::fs::remove_file(&temp);
    }
    written
}

#[cfg(test)]
pub(crate) static FAIL_REPLAY_EMIT_FOR: std::sync::Mutex<Option<String>> =
    std::sync::Mutex::new(None);

pub(crate) struct Replay {
    // Keep the native run lease until replay and the load response complete.
    _read: rpi_extcore::history::page::HistoryRead,
    spool: rpi_extcore::history::page::HistorySpool,
}
impl Replay {
    pub(crate) async fn prepare(
        session: &crate::session::Session,
        id: &str,
        saved: Option<&Path>,
    ) -> Result<Self, String> {
        let read = session.history_read().await?;
        let discovered;
        let saved = match (read.supports_pages(), saved) {
            (true, _) => None,
            (false, Some(path)) => Some(path),
            (false, None) => {
                discovered = saved_session(id)?;
                Some(discovered.as_path())
            }
        };
        let mut spool = read.prepare(saved).await?;
        // Validate the complete disk spool before any client-visible chunk.
        // The neutral walk is page bounded and leaves the replay cursor intact.
        spool.validate(|message| {
            read.ensure_active()?;
            validate_message_images(message)
        })?;
        Ok(Self { _read: read, spool })
    }
    pub(crate) async fn emit(
        &mut self,
        writer: &crate::protocol::Writer,
        id: &str,
    ) -> Result<(), String> {
        // Deterministically exercise a spool-read failure after preparation,
        // without closing the still-live native session or ACP connection.
        #[cfg(test)]
        {
            let mut fault = FAIL_REPLAY_EMIT_FOR.lock().unwrap();
            if fault.as_deref() == Some(id) {
                *fault = None;
                return Err("fixture replay spool read failed".into());
            }
        }
        while let Some(messages) = self.spool.pop()? {
            self._read.ensure_active()?;
            for message in messages {
                for update in message_updates(&message) {
                    writer
                        .notify_checked("session/update", json!({"sessionId":id,"update":update}))
                        .await
                        .map_err(|error| format!("cannot send history update: {error}"))?;
                }
            }
        }
        Ok(())
    }
}
#[cfg(test)]
fn branch_updates(
    entries: &HashMap<String, Value>,
    leaf: Option<&str>,
) -> Result<Vec<Value>, String> {
    Ok(
        rpi_extcore::history::branch_messages_from_entries(entries, leaf)?
            .iter()
            .flat_map(message_updates)
            .collect(),
    )
}

fn validate_message_images(message: &Value) -> Result<(), String> {
    use rpi_extcore::prompt::{PromptBlock, PromptContent};
    if message["role"] == "user" {
        if let Some(blocks) = message["content"].as_array() {
            for block in blocks {
                if block["type"] == "image" {
                    let data = block["data"].as_str().ok_or("invalid history image data")?;
                    let mime_type = block["mimeType"]
                        .as_str()
                        .ok_or("invalid history image MIME")?;
                    PromptContent::new(vec![PromptBlock::Image {
                        data: data.to_owned(),
                        mime_type: mime_type.to_owned(),
                    }])?;
                }
            }
        }
    }
    Ok(())
}

pub(crate) fn live_user_updates(message: Value) -> Vec<Value> {
    if message["role"] != "user"
        || message["isMeta"] == true
        || validate_message_images(&message).is_err()
    {
        return Vec::new();
    }
    message_updates(&message)
}

fn message_updates(message: &Value) -> Vec<Value> {
    let role = message["role"].as_str().unwrap_or("");
    if role == "toolResult" {
        let mut updates: Vec<Value> = translate_event(
            &json!({"type":"tool_execution_end", "toolCallId":message["toolCallId"],
            "isError":message["isError"], "result":message}),
        )
        // Preserve the existing replay result presentation (including todo rawOutput).
        // The message's name is metadata, not an input to end-event formatting.
        .map(|update| {
            crate::session::with_native_tool_name(
                update,
                message.get("toolName").and_then(Value::as_str),
            )
        })
        .into_iter()
        .collect();
        // Live todo tool results emit a complete ACP plan. Replay the same
        // snapshots, in active-branch order, including history before compaction.
        updates.extend(crate::session::translate_todo_event(&json!({
            "type": "tool_execution_end", "toolName": message["toolName"], "result": message,
        })));
        return updates;
    }
    let kind = match role {
        "user" => "user_message_chunk",
        "assistant" => "agent_message_chunk",
        _ => return Vec::new(),
    };
    let mut updates = Vec::new();
    if let Some(text) = message["content"].as_str() {
        updates.push(json!({"sessionUpdate":kind,"content":{"type":"text","text":text}}));
    } else if let Some(blocks) = message["content"].as_array() {
        for block in blocks {
            match block["type"].as_str() {
                Some("text") => updates.push(json!({"sessionUpdate":kind,"content":{"type":"text","text":block["text"]}})),
                Some("thinking") if role == "assistant" => updates.push(json!({"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":block["thinking"]}})),
                Some("image") if role == "user" => {
                    let mut content = json!({"type":"image", "data":block["data"], "mimeType":block["mimeType"]});
                    if let Some(uri) = block.get("uri") { content["uri"] = uri.clone(); }
                    updates.push(json!({"sessionUpdate":kind,"content":content}));
                }
                Some("toolCall") if role == "assistant" => {
                    if let Some(update) = translate_event(&json!({"type":"tool_execution_start", "toolCallId":block["id"],
                        "toolName":block["name"],"args":block["arguments"]})) { updates.push(update); }
                }
                _ => {}
            }
        }
    }
    // Durable native entry identity, never provider response IDs or generated IDs.
    if let Some(id) = message.get("entryId").and_then(Value::as_str) {
        for update in &mut updates {
            if matches!(
                update["sessionUpdate"].as_str(),
                Some("user_message_chunk" | "agent_message_chunk" | "agent_thought_chunk")
            ) {
                update["messageId"] = json!(id);
            }
        }
    }
    updates
}

#[cfg(test)]
mod tests {
    use super::*;

    include!("history_tool_name_tests.rs");

    #[test]
    fn replay_images_and_thoughts_use_durable_entry_identity_in_order() {
        let updates = message_updates(
            &json!({"entryId":"durable-user", "id":"provider-wrong", "role":"user", "content":[
                {"type":"text","text":"before"},
                {"type":"image","data":"/9j/AA==","mimeType":"image/jpeg"},
                {"type":"text","text":"after"}
            ]}),
        );
        assert_eq!(updates.len(), 3);
        assert_eq!(updates[0]["content"]["text"], "before");
        assert_eq!(
            updates[1]["content"],
            json!({"type":"image","data":"/9j/AA==","mimeType":"image/jpeg"})
        );
        assert_eq!(updates[2]["content"]["text"], "after");
        assert!(updates.iter().all(|u| u["messageId"] == "durable-user"));
        let updates = message_updates(
            &json!({"entryId":"durable-assistant","role":"assistant","content":[{"type":"thinking","thinking":"think"},{"type":"text","text":"say"}]}),
        );
        assert!(updates
            .iter()
            .all(|u| u["messageId"] == "durable-assistant"));
        assert!(validate_message_images(
            &json!({"role":"user","content":[{"type":"image","data":"bad","mimeType":"image/png"}]})
        )
        .is_err());
    }

    #[test]
    fn replay_todo_snapshots_use_live_plan_format() {
        let message = json!({"role":"toolResult", "toolName":"todo", "toolCallId":"todo1",
        "details":{"todos":[
            {"id":0,"text":"Q1: Which layout?","status":"pending"},
            {"id":1,"text":"Build layout","status":"in_progress"},
            {"id":2,"text":"Verify layout","status":"completed"}
        ]}});
        let updates = message_updates(&message);
        let plan = updates.last().unwrap();
        assert_eq!(
            plan,
            &json!({"sessionUpdate":"plan", "entries":[
                {"content":"Q1: Which layout?","priority":"medium","status":"pending"},
                {"content":"Build layout","priority":"medium","status":"in_progress"},
                {"content":"Verify layout","priority":"medium","status":"completed"}
            ]})
        );
        assert_eq!(
            message_updates(&json!({"role":"toolResult", "toolName":"todo",
            "details":{"todos":[]}}))
            .last()
            .unwrap()["entries"],
            json!([])
        );
        let mut other = message;
        other["toolName"] = json!("other");
        assert!(!message_updates(&other)
            .iter()
            .any(|u| u["sessionUpdate"] == "plan"));
    }

    #[test]
    fn replay_preflight_rejects_invalid_later_image_before_output() {
        let mut spool = rpi_extcore::history::page::HistorySpool::create().unwrap();
        spool.push(&[json!({"role":"user","content":[{"type":"image","data":"bad","mimeType":"image/png"}]})]).unwrap();
        spool
            .push(&[json!({"role":"user","content":"valid first page"})])
            .unwrap();
        assert!(spool.validate(validate_message_images).is_err());
        // Failed preflight does not consume or mutate the first replay page.
        assert_eq!(
            spool.pop().unwrap().unwrap()[0]["content"],
            "valid first page"
        );
    }

    #[test]
    fn replay_follows_active_branch_and_preserves_tool_results() {
        let entries: HashMap<String,Value> = [
            ("u", json!({"type":"message","parentId":null,"message":{"role":"user","content":"hello"}})),
            ("discarded", json!({"type":"message","parentId":"u","message":{"role":"assistant","content":[{"type":"text","text":"wrong branch"}]}})),
            ("a", json!({"type":"message","parentId":"u","message":{"role":"assistant","content":[{"type":"thinking","thinking":"think"},{"type":"toolCall","id":"call1","name":"read","arguments":{"path":"file"}}]}})),
            ("t", json!({"type":"message","parentId":"a","message":{"role":"toolResult","toolCallId":"call1","isError":false,"content":[{"type":"text","text":"contents"}]}})),
            ("z", json!({"type":"message","parentId":"t","message":{"role":"assistant","content":[{"type":"text","text":"done"}]}})),
        ].into_iter().map(|(id,v)|(id.into(),v)).collect();
        let updates = branch_updates(&entries, Some("z")).unwrap();
        assert_eq!(updates.len(), 5);
        assert_eq!(updates[0]["sessionUpdate"], "user_message_chunk");
        assert_eq!(updates[1]["sessionUpdate"], "agent_thought_chunk");
        assert_eq!(updates[2]["toolCallId"], "call1");
        assert_eq!(updates[3]["status"], "completed");
        assert_eq!(updates[3]["content"][0]["content"]["text"], "contents");
        assert_eq!(updates[4]["content"]["text"], "done");
    }

    #[test]
    fn invalid_branches_and_session_paths_fail() {
        assert!(session_directory("../../outside").is_err());
        assert!(session_directory("rpi-123-1").is_err());
        let entries = HashMap::from([("a".into(), json!({"parentId":"a"}))]);
        assert!(branch_updates(&entries, Some("a")).is_err());
        assert!(branch_updates(&entries, Some("missing")).is_err());
    }
}
