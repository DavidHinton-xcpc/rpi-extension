//! Related files for one session: every path passed to an explicit file tool
//! (`read`, `write`, `edit`), aggregated from the host's bounded history pages.
//!
//! Only explicit file-tool arguments count. Bash commands, greps and finds
//! are deliberately ignored: their text is not a reliable file record, and
//! listing them would flood the panel with build noise instead of the files
//! the user actually asked to see. This is a presentation layer over the
//! transcript's own tool records, so it stays stable no matter how the model
//! formats its replies.
//!
//! Each recorded path is classified against the project's browsable roots
//! (the project root, its linked worktrees, and the configured or default read
//! roots) so the client never has to guess whether a row can be previewed. A
//! path that cannot be previewed is still reported with its scope: hiding it
//! would make an empty panel indistinguishable from a session that touched no
//! files.
use super::Service;
use crate::reply::{failure, IntoReply, ReplyKind, ServiceReply};
use crate::workspace;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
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
/// Bytes of a saved transcript read for an offline session, from the tail.
const MAX_TRANSCRIPT_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RelatedFilesQuery {
    pub session_id: String,
}

/// Where a recorded path sits, so the client can decide between previewing a
/// row and only offering its path.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum FileScope {
    /// Inside the project root: previewable with an empty `root`.
    Project,
    /// Inside a linked Git worktree: previewable with `root`.
    Worktree,
    /// Inside an extra read-only root: previewable with `root`.
    ReadRoot,
    /// A browser upload under `.rpi/uploads`: previewable with an empty `root`.
    Upload,
    /// Under a hidden directory the server refuses to read.
    Hidden,
    /// Outside every browsable root.
    Outside,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RelatedFile {
    /// The path exactly as the tool recorded it, for copying and for display.
    pub path: String,
    /// Distinct operations on this path, in first-seen order.
    pub ops: Vec<String>,
    /// Total file-tool calls on this path (read + write + edit).
    pub count: u64,
    /// Where the path sits, resolved against the project's browsable roots.
    pub scope: FileScope,
    /// Browsable root that owns the path (`worktree`/`readRoot` only).
    pub root: Option<String>,
    /// `/`-separated path relative to the owning root, when previewable;
    /// otherwise the normalized path as recorded.
    pub relative: String,
}

/// Why the list is not the complete record of the session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum TruncatedReason {
    /// More than [`MAX_FILES`] distinct paths were touched.
    Files,
    /// The scan stopped at [`MAX_RECORDS`] records before reaching the start.
    Records,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RelatedFilesPage {
    pub files: Vec<RelatedFile>,
    /// True when the scan budget or the file cap cut the list short.
    pub truncated: bool,
    /// Which limit cut the list short; `None` when nothing was dropped.
    pub truncated_reason: Option<TruncatedReason>,
}

/// Extract a validated path and tool name, if this is a file tool.
fn file_call(name: Option<&str>, arguments: Option<&Value>) -> Option<(String, &'static str)> {
    let name = name?;
    let arguments = arguments?;
    let index = FILE_TOOLS.iter().position(|tool| *tool == name)?;
    let raw = arguments
        .get("path")
        .or_else(|| arguments.get("filePath"))?;
    let path = raw.as_str()?.trim();
    if path.is_empty()
        || path.len() > MAX_PATH
        || path.chars().any(char::is_control)
        || path.contains('\0')
    {
        return None;
    }
    Some((path.to_owned(), FILE_TOOLS[index]))
}

/// `get_history` returns durable `LaneRecord`s. A file tool call is recorded
/// as `tool_started` with `toolName` and `effectiveArgs`.
fn record_tool_start(record: &Value) -> Vec<(String, &'static str)> {
    if record.get("type").and_then(Value::as_str) != Some("tool_started") {
        return Vec::new();
    }
    file_call(
        record.get("toolName").and_then(Value::as_str),
        record.get("effectiveArgs"),
    )
    .into_iter()
    .collect()
}

/// Legacy/UI message shape: one message can carry several tool-call blocks.
fn record_message_blocks(record: &Value) -> Vec<(String, &'static str)> {
    let Some(content) = record.get("content").and_then(Value::as_array) else {
        return Vec::new();
    };
    content
        .iter()
        .filter(|block| block.get("type").and_then(Value::as_str) == Some("toolCall"))
        .filter_map(path_of_message_block)
        .collect()
}

fn path_of_message_block(block: &Value) -> Option<(String, &'static str)> {
    file_call(
        block.get("name").and_then(Value::as_str),
        block.get("arguments"),
    )
}

/// One file-tool call found in a history or transcript record: the record
/// sequence it appeared at, the path, and the operation name.
type FileCall = (u64, String, &'static str);

/// One history record can carry one `tool_started` record or several message
/// tool-call blocks, so collect every file path it contains.
fn record_files(record: &Value) -> Vec<(String, &'static str)> {
    let mut found = record_tool_start(record);
    found.extend(record_message_blocks(record));
    found
}

/// A browsable root a recorded path can be attributed to.
struct Root {
    /// Canonical display spelling, as `/projects` reports it.
    display: String,
    scope: FileScope,
}

/// The roots a related-files path may belong to. The longest prefix wins
/// during classification, so a worktree nested in the project keeps its own
/// identity.
async fn project_roots(project: &workspace::Project) -> Vec<Root> {
    workspace::browsable_roots(project)
        .await
        .into_iter()
        .map(|(canonical, kind)| Root {
            display: workspace::display_root(&canonical),
            scope: match kind {
                "worktree" => FileScope::Worktree,
                "readRoot" => FileScope::ReadRoot,
                _ => FileScope::Project,
            },
        })
        .collect()
}

/// A classified path: the dedupe identity plus how to present it.
struct Classified {
    key: String,
    scope: FileScope,
    root: Option<String>,
    relative: String,
}

fn normalize_relative(path: &str) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// Expand a leading `~` the way the file tools do: only the service user's
/// home is known, so `~name` stays a literal path.
fn expand_home(path: &str) -> Option<String> {
    let rest = path.strip_prefix('~')?;
    if !(rest.is_empty() || rest.starts_with('/')) {
        return None;
    }
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))?;
    let home = PathBuf::from(home);
    let home = home.to_str()?.replace('\\', "/");
    let home = home.trim_end_matches('/');
    Some(format!("{home}{rest}"))
}

/// Classify one recorded path against the browsable roots.
///
/// Relative paths belong to the project root; absolute paths (including a
/// `~/…` spelling the tools accept) are matched against every root by longest
/// prefix, so a worktree nested in the project keeps its own identity. A path
/// under a hidden component stays listed but is never advertised as
/// previewable — that is the same rule the file endpoints enforce.
fn classify(roots: &[Root], raw: &str) -> Classified {
    let normalized = raw.replace('\\', "/");
    let expanded = expand_home(&normalized);
    let absolute = expanded.as_deref().unwrap_or(&normalized);
    let windows = absolute.len() > 1 && absolute.as_bytes()[1] == b':';
    if absolute.starts_with('/') || windows {
        let mut best: Option<(&Root, String)> = None;
        for root in roots {
            // The recorded path is `/`-separated, so normalize the root for
            // comparison only; `root.display` stays the platform spelling the
            // client hands back to the API.
            let normalized_root = root.display.replace('\\', "/");
            let trimmed = normalized_root.trim_end_matches('/');
            // Keep the separator of a drive root (`C:/`): trimming it would
            // match a sibling drive-qualified path such as `C:/other`.
            let prefix = if trimmed.len() == 2 && trimmed.ends_with(':') {
                normalized_root.as_str()
            } else {
                trimmed
            };
            let matches = if windows {
                absolute
                    .get(..prefix.len())
                    .is_some_and(|found| found.eq_ignore_ascii_case(prefix))
            } else {
                absolute.starts_with(prefix)
            };
            if !matches {
                continue;
            }
            let Some(suffix) = absolute.get(prefix.len()..) else {
                continue;
            };
            let Some(suffix) = suffix.strip_prefix('/') else {
                // The root directory itself is not a file record.
                continue;
            };
            let Some(relative) = normalize_relative(suffix) else {
                continue;
            };
            if best
                .as_ref()
                .is_none_or(|(_, known)| relative.len() < known.len())
            {
                best = Some((root, relative));
            }
        }
        if let Some((root, relative)) = best {
            let scope = if workspace::is_upload_relative(&relative) {
                FileScope::Upload
            } else if workspace::hidden_relative(&relative) {
                FileScope::Hidden
            } else {
                root.scope
            };
            let root_display = match scope {
                FileScope::Worktree | FileScope::ReadRoot => Some(root.display.clone()),
                _ => None,
            };
            let key = format!("{}\0{relative}", root_display.as_deref().unwrap_or(""));
            return Classified {
                key,
                scope,
                root: root_display,
                relative,
            };
        }
        // Outside every browsable root: keep the raw path so the user can copy
        // it, and never advertise a preview the server would refuse.
        return Classified {
            key: format!("\0{absolute}"),
            scope: FileScope::Outside,
            root: None,
            relative: absolute.to_owned(),
        };
    }
    match normalize_relative(&normalized) {
        Some(relative) if workspace::is_upload_relative(&relative) => Classified {
            key: format!("\0{relative}"),
            scope: FileScope::Upload,
            root: None,
            relative,
        },
        Some(relative) if workspace::hidden_relative(&relative) => Classified {
            key: format!("\0{relative}"),
            scope: FileScope::Hidden,
            root: None,
            relative,
        },
        Some(relative) => Classified {
            key: format!("\0{relative}"),
            scope: FileScope::Project,
            root: None,
            relative,
        },
        None => Classified {
            key: format!("\0{normalized}"),
            scope: FileScope::Outside,
            root: None,
            relative: normalized,
        },
    }
}

struct Entry {
    raw: String,
    ops: Vec<String>,
    count: u64,
    last_touch: u64,
    classified: Classified,
}

/// Aggregate scan results, newest touch first.
fn aggregate(roots: &[Root], records_cut: bool, found: Vec<FileCall>) -> RelatedFilesPage {
    let mut order: Vec<String> = Vec::new();
    let mut entries: HashMap<String, Entry> = HashMap::new();
    for (seq, path, operation) in found {
        let classified = classify(roots, &path);
        let key = classified.key.clone();
        if let Some(entry) = entries.get_mut(&key) {
            if !entry.ops.contains(&operation.to_string()) {
                entry.ops.push(operation.to_string());
            }
            entry.count += 1;
            entry.last_touch = entry.last_touch.max(seq);
            continue;
        }
        order.push(key.clone());
        entries.insert(
            key,
            Entry {
                raw: path,
                ops: vec![operation.to_string()],
                count: 1,
                last_touch: seq,
                classified,
            },
        );
    }
    let capped = order.len() > MAX_FILES;
    order.sort_by_key(|key| std::cmp::Reverse(entries[key].last_touch));
    if capped {
        order.truncate(MAX_FILES);
    }
    let files = order
        .into_iter()
        .map(|key| {
            let entry = entries.remove(&key).unwrap();
            RelatedFile {
                path: entry.raw,
                ops: entry.ops,
                count: entry.count,
                scope: entry.classified.scope,
                root: entry.classified.root,
                relative: entry.classified.relative,
            }
        })
        .collect();
    let truncated_reason = if capped {
        Some(TruncatedReason::Files)
    } else if records_cut {
        Some(TruncatedReason::Records)
    } else {
        None
    };
    RelatedFilesPage {
        files,
        truncated: truncated_reason.is_some(),
        truncated_reason,
    }
}

/// Collect file tool calls from the durable records of a live session.
async fn live_records(
    session: &crate::host::HostSession,
) -> Result<(Vec<FileCall>, bool), (ReplyKind, Value)> {
    let mut found: Vec<FileCall> = Vec::new();
    let mut scanned = 0usize;
    let mut before_seq: Option<u64> = None;
    let mut records_cut = false;
    loop {
        let mut request = json!({ "type": "get_history", "limit": PAGE_LIMIT });
        if let Some(seq) = before_seq {
            request["beforeSeq"] = json!(seq);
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
            let seq = record.get("seq").and_then(Value::as_u64).unwrap_or(0);
            for (path, operation) in record_files(record) {
                found.push((seq, path, operation));
            }
        }
        let has_more = data["hasMore"].as_bool().unwrap_or(false);
        let first_seq = data.get("firstSeq").and_then(Value::as_u64);
        if scanned >= MAX_RECORDS {
            records_cut = has_more;
            break;
        }
        if !has_more || first_seq.is_none() {
            break;
        }
        before_seq = first_seq;
    }
    Ok((found, records_cut))
}

/// Collect file tool calls from a saved transcript, newest record first, so an
/// archived or offline session keeps its list instead of answering NotFound.
///
/// Only durable `record` lines count; message `entry` lines carry the same
/// tool calls and would double every count. The scan reads at most
/// [`MAX_TRANSCRIPT_BYTES`] from the end of the file and stops at
/// [`MAX_RECORDS`] records, matching the live budget.
fn saved_records(path: &Path) -> Result<(Vec<FileCall>, bool), String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path).map_err(|error| error.to_string())?;
    let length = file.metadata().map_err(|error| error.to_string())?.len();
    let start = length.saturating_sub(MAX_TRANSCRIPT_BYTES);
    if start > 0 {
        file.seek(SeekFrom::Start(start))
            .map_err(|error| error.to_string())?;
    }
    let mut bytes = Vec::new();
    file.take(MAX_TRANSCRIPT_BYTES)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    let text = String::from_utf8_lossy(&bytes);
    let mut lines: Vec<&str> = text.lines().collect();
    // A tail window can start mid-record; drop that partial first line.
    if start > 0 && !lines.is_empty() {
        lines.remove(0);
    }
    let mut found: Vec<FileCall> = Vec::new();
    let mut scanned = 0usize;
    let mut records_cut = false;
    for line in lines.into_iter().rev() {
        if line.trim().is_empty() {
            continue;
        }
        let Ok(record) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if record.get("kind").and_then(Value::as_str) != Some("record") {
            continue;
        }
        scanned += 1;
        if scanned > MAX_RECORDS {
            records_cut = true;
            break;
        }
        let seq = record.get("seq").and_then(Value::as_u64).unwrap_or(0);
        for (path, operation) in record_tool_start(&record) {
            found.push((seq, path, operation));
        }
    }
    Ok((found, records_cut))
}

/// Locate the saved transcript of a session in this project, if it has one.
async fn saved_transcript(
    state: &Service,
    project: &workspace::Project,
    session_id: &str,
) -> Option<PathBuf> {
    if !uuid::Uuid::parse_str(session_id).is_ok_and(|uuid| uuid.to_string() == session_id) {
        return None;
    }
    let configured = state.config.session_dir.clone();
    let workspace = project.root.clone();
    let id = session_id.to_owned();
    tokio::task::spawn_blocking(move || {
        let root = crate::run_timing::session_root(&workspace, configured).ok()?;
        let root = std::fs::canonicalize(root).ok()?;
        let path = crate::history::find_saved_session(&root, &id).ok()?;
        let path = std::fs::canonicalize(path).ok()?;
        if !path.starts_with(&root) || !path.is_file() {
            return None;
        }
        // A transcript from another workspace must not be attributed to this
        // project just because its id was supplied.
        crate::history::saved_workspace_summary(&path, &id, &workspace)
            .ok()
            .flatten()?;
        Some(path)
    })
    .await
    .ok()
    .flatten()
}

struct SessionRecords {
    project: workspace::Project,
    roots: Vec<Root>,
    found: Vec<FileCall>,
    records_cut: bool,
}

async fn session_records(
    state: &Service,
    project_id: &str,
    raw_session_id: &str,
) -> Result<SessionRecords, (ReplyKind, Value)> {
    let session_id = raw_session_id.trim();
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
    let project = state
        .projects
        .read()
        .await
        .entries
        .iter()
        .find(|project| project.id == project_id)
        .cloned()
        .ok_or_else(|| failure(ReplyKind::NotFound, "project is not configured"))?;
    let roots = project_roots(&project).await;
    let session = state.sessions.read().await.get(session_id).cloned();
    let (found, records_cut) = match session {
        Some(session) => live_records(&session).await?,
        None => {
            let path = saved_transcript(state, &project, session_id)
                .await
                .ok_or_else(|| failure(ReplyKind::NotFound, "session not found"))?;
            let permit = state
                .saved_session_workers
                .clone()
                .try_acquire_owned()
                .map_err(|_| failure(ReplyKind::Conflict, "saved session reader is busy"))?;
            tokio::task::spawn_blocking(move || {
                let _permit = permit;
                saved_records(&path)
            })
            .await
            .map_err(|_| failure(ReplyKind::Unavailable, "saved session reader stopped"))?
            .map_err(|error| failure(ReplyKind::Unavailable, &error))?
        }
    };
    Ok(SessionRecords {
        project,
        roots,
        found,
        records_cut,
    })
}

/// Download one path listed in the session's Related files, using the same
/// path and root the list resolved for that row.
///
/// The project-relative view already serves `project`/`worktree`/`readRoot`/
/// `upload` rows; this path serves the remaining recorded rows (and any row
/// whose browser URL names an absolute or out-of-root path) by checking that
/// the path was genuinely recorded by this session and then applying the
/// non-browsing attachment download boundary.
pub async fn download_related_file(
    state: &Service,
    project_id: &str,
    session_id: &str,
    requested_path: &str,
) -> Result<workspace::ProjectDownload, (ReplyKind, Value)> {
    let records = session_records(state, project_id, session_id).await?;
    let requested = requested_path.replace('\\', "/");
    // A browser upload is always addressable by its project-relative path
    // inside `.rpi/uploads/<uuid>-…`, even when it was only attached to a
    // user message and never passed to a file tool. Let the regular upload
    // boundary validate it instead of requiring a tool record; unrelated
    // paths still require a recorded file-tool call below.
    if workspace::is_upload_relative(&requested) {
        return workspace::download_at(&records.project, "", &requested).await;
    }
    // Resolve the client target to the exact spelling a tool call recorded.
    // The client may send an absolute path (outside/hidden rows) or a
    // root-relative `relative` path (project/worktree/readRoot/upload rows).
    let mut matched_raw: Option<String> = None;
    for (_, raw, _) in &records.found {
        let classified = classify(&records.roots, raw);
        let absolute_from_raw = canonicalize_recorded_path(&records.project, raw);
        let classified_root = classified
            .root
            .as_deref()
            .map(str::to_owned)
            .unwrap_or_else(|| workspace::display_root(&records.project.root));
        let absolute_from_relative = canonicalize_recorded_path(
            &records.project,
            &format!(
                "{}/{}",
                classified_root.trim_end_matches('/'),
                classified.relative,
            ),
        );
        let candidates = [
            raw.replace('\\', "/"),
            classified.relative.replace('\\', "/"),
            absolute_from_raw.clone(),
            absolute_from_relative.clone(),
        ];
        if candidates.iter().any(|candidate| candidate == &requested) {
            // Prefer the absolute spelling so workspace::download_recorded_at
            // reads the same path regardless of which root spelling matched.
            matched_raw = Some(if normalized_is_absolute(&requested) {
                requested.clone()
            } else {
                absolute_from_relative
            });
            break;
        }
    }
    let resolved = matched_raw.ok_or_else(|| {
        failure(
            ReplyKind::AccessDenied,
            "file is not in the session's related files",
        )
    })?;
    workspace::download_recorded_at(&resolved).await
}

fn normalized_is_absolute(path: &str) -> bool {
    path.starts_with('/') || path.as_bytes().get(1) == Some(&b':')
}

fn canonicalize_recorded_path(project: &workspace::Project, raw: &str) -> String {
    let normalized = raw.replace('\\', "/");
    if normalized_is_absolute(&normalized) {
        normalized
    } else {
        format!(
            "{}/{}",
            workspace::display_root(&project.root).trim_end_matches('/'),
            normalized.trim_start_matches("./")
        )
    }
}

pub async fn related_files(
    state: &Service,
    project_id: String,
    query: RelatedFilesQuery,
) -> ServiceReply {
    async {
        let records = session_records(state, &project_id, &query.session_id).await?;
        serde_json::to_value(aggregate(
            &records.roots,
            records.records_cut,
            records.found,
        ))
        .map_err(|_| failure(ReplyKind::Internal, "cannot encode related files"))
    }
    .await
    .into_reply()
}
