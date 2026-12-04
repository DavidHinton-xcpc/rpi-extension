//! Related files for one live session: every path passed to an explicit
//! file tool (`read`, `write`, `edit`), aggregated from the host's bounded
//! history pages.
//!
//! Only explicit file-tool arguments count. Bash commands, greps and finds
//! are deliberately ignored: their text is not a reliable file record, and
//! listing them would flood the panel with build noise instead of the files
//! the user actually asked to see. This is a presentation layer over the
//! transcript's own tool records, so it stays stable no matter how the model
//! formats its replies.
use super::Service;
use crate::reply::{failure, IntoReply, ReplyKind, ServiceReply};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
#[cfg(test)]
mod tests;

/// Explicit file tools whose arguments carry a path. Anything else (bash,
/// grep, find, image, …) is not a file record.
const FILE_TOOLS: [&str; 3] = ["read", "write", "edit"];

/// Reported cap: a long session must degrade to a note, not an unbounded list.
const MAX_FILES: usize = 200;
/// Scan budget in records before the list is cut short.
const MAX_RECORDS: usize = 2_000;
/// Records per history page; the host pages history, so read it page by page.
const PAGE_LIMIT: usize = 200;
const MAX_PATH: usize = 4_096;

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RelatedFilesQuery {
    pub session_id: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RelatedFile {
    pub path: String,
    /// Distinct operations on this path, in first-seen order.
    pub ops: Vec<String>,
    /// Total file-tool calls on this path (read + write + edit).
    pub count: u64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RelatedFilesPage {
    pub files: Vec<RelatedFile>,
    /// True when the scan budget or the file cap cut the list short.
    pub truncated: bool,
}

/// Extract a validated path from one tool block, if this is a file tool.
fn path_of(block: &Value) -> Option<(String, &'static str)> {
    let name = block["name"].as_str()?;
    let index = FILE_TOOLS.iter().position(|tool| *tool == name)?;
    let raw = block["arguments"]
        .get("path")
        .or_else(|| block["arguments"].get("filePath"))?;
    let path = raw.as_str()?;
    let path = path.trim();
    if path.is_empty()
        || path.len() > MAX_PATH
        || path.chars().any(char::is_control)
        || path.contains('\0')
    {
        return None;
    }
    Some((path.to_owned(), FILE_TOOLS[index]))
}

/// One record can carry several blocks (a write followed by nothing, or an
/// assistant turn batching calls), so collect every file path in it.
fn record_files(record: &Value) -> Vec<(String, &'static str)> {
    let content = match record.get("content").and_then(Value::as_array) {
        Some(content) => content,
        None => return Vec::new(),
    };
    let mut found = Vec::new();
    for block in content {
        if block.get("type").and_then(Value::as_str) != Some("toolCall") {
            continue;
        }
        if let Some(found_path) = path_of(block) {
            found.push(found_path);
        }
    }
    found
}

/// Aggregate chronological scan results, newest touch first.
fn aggregate(scanned: usize, found: Vec<(String, &'static str)>) -> RelatedFilesPage {
    // First-seen order alone is not touch order: a path read early and edited
    // late would sort by its first appearance. Track the last touch index.
    let mut order: Vec<String> = Vec::new();
    let mut ops: HashMap<String, Vec<String>> = HashMap::new();
    let mut counts: HashMap<String, u64> = HashMap::new();
    let mut last_touch: HashMap<String, u64> = HashMap::new();
    for (index, (path, operation)) in found.iter().enumerate() {
        let path = path.clone();
        let operation = *operation;
        if !counts.contains_key(&path) {
            order.push(path.clone());
            ops.insert(path.clone(), Vec::new());
            counts.insert(path.clone(), 0);
        }
        let entry = ops.get_mut(&path).unwrap();
        if !entry.contains(&operation.to_string()) {
            entry.push(operation.to_string());
        }
        *counts.get_mut(&path).unwrap() += 1;
        last_touch.insert(path.clone(), index as u64);
    }
    let capped = order.len() > MAX_FILES;
    let mut kept = order;
    kept.sort_by_key(|path| std::cmp::Reverse(last_touch[path]));
    if capped {
        kept.truncate(MAX_FILES);
    }
    let files = kept
        .into_iter()
        .map(|path| RelatedFile {
            ops: ops.remove(&path).unwrap_or_default(),
            count: counts.remove(&path).unwrap_or(0),
            path,
        })
        .collect();
    RelatedFilesPage {
        files,
        truncated: capped || scanned >= MAX_RECORDS,
    }
}

pub async fn related_files(
    state: &Service,
    project_id: String,
    query: RelatedFilesQuery,
) -> ServiceReply {
    async {
        let session_id = query.session_id.trim();
        if session_id.is_empty() || session_id.len() > 512 {
            return Err(failure(
                ReplyKind::InvalidInput,
                "sessionId must be a nonempty session id",
            ));
        }
        // A related-files list belongs to one session on one project; a
        // mismatched pair must never read another project's activity.
        let registry = state.registry.read().await;
        let owner = registry
            .get(session_id)
            .and_then(|entry| entry.project_id.clone())
            .unwrap_or_else(|| state.default_project_id.clone());
        drop(registry);
        if owner != project_id {
            return Err(failure(
                ReplyKind::InvalidInput,
                "session does not belong to this project",
            ));
        }
        let session = state
            .sessions
            .read()
            .await
            .get(session_id)
            .cloned()
            .ok_or_else(|| failure(ReplyKind::NotFound, "session not found"))?;
        let mut found: Vec<(String, &'static str)> = Vec::new();
        let mut scanned = 0usize;
        let mut after_seq: Option<u64> = None;
        loop {
            let mut request = json!({ "type": "get_history", "limit": PAGE_LIMIT });
            if let Some(seq) = after_seq {
                request["afterSeq"] = json!(seq);
            }
            request["id"] = json!(uuid::Uuid::new_v4().to_string());
            let response = session
                .send(request)
                .await
                .map_err(|error| failure(ReplyKind::HostUnavailable, &error))?;
            if response["success"] != true {
                let error = response["error"]
                    .as_str()
                    .unwrap_or("native history read failed");
                return Err(failure(ReplyKind::InvalidInput, error));
            }
            let data = response["data"].clone();
            let records = data
                .get("records")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            scanned += records.len();
            for record in &records {
                found.extend(record_files(record));
            }
            let has_more = data["hasMore"].as_bool().unwrap_or(false);
            let last_seq = data.get("lastSeq").and_then(Value::as_u64);
            if scanned >= MAX_RECORDS {
                break;
            }
            if !has_more || last_seq.is_none() {
                break;
            }
            after_seq = last_seq;
        }
        serde_json::to_value(aggregate(scanned, found))
            .map_err(|_| failure(ReplyKind::Internal, "cannot encode related files"))
    }
    .await
    .into_reply()
}
