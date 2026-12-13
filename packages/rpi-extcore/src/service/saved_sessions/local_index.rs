//! Bounded, read-only summaries of the local native journal. The discovery
//! result is private so consumers cannot substitute arbitrary paths for reads.
use super::{history_project, reader_permit};
use crate::{
    history::{self, SavedFile},
    reply::{failure, ReplyKind, ServiceResult},
    service::Service,
    session_catalog::SessionSummary,
};
use serde_json::Value;
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
    sync::Arc,
};

const PAGE: usize = 32;
const HEAD: u64 = 256 * 1024;
const TAIL: u64 = 8 * 1024;

/// Native journal metadata with an optional first prompt. The path is not an
/// admission token. Restore by validated id and workspace through the service.
pub struct LocalSessionSummary {
    pub session: SessionSummary,
    /// Observed journal path for local display only.
    pub path: std::path::PathBuf,
    pub file_stem: String,
    pub directory: String,
    pub bytes: u64,
    pub first_prompt: Option<String>,
    pub header_only: bool,
}

/// Snapshot of discovered identities, ordered by native file modification time.
pub struct LocalSessionIndex {
    owner: Arc<Service>,
    files: Vec<SavedFile>,
    offset: usize,
    project: String,
}

/// Intended for local callers authorized to enumerate the native session root.
/// Even across projects, a recorded cwd remains display-only until selected.
pub async fn local_session_index(
    state: &Arc<Service>,
    current_project: &str,
    all: bool,
) -> ServiceResult<LocalSessionIndex> {
    let project = history_project(state, current_project).await?;
    let configured = state.config.session_dir.clone();
    let permit = reader_permit(state)?;
    let files = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let root = crate::run_timing::session_root(&project.root, configured)?;
        let mut files = if all {
            history::saved_sessions_in_root(&root)?
        } else {
            history::workspace_saved_sessions(&root, &project.root)?
        };
        files.sort_by_key(|file| {
            std::cmp::Reverse(
                file.summary
                    .modified_at_ms
                    .unwrap_or(file.summary.created_at_ms),
            )
        });
        Ok::<_, crate::reply::ServiceError>(files)
    })
    .await
    .map_err(|_| failure(ReplyKind::Unavailable, "local session index worker stopped"))??;
    Ok(LocalSessionIndex {
        owner: state.clone(),
        files,
        offset: 0,
        project: current_project.to_owned(),
    })
}

impl LocalSessionIndex {
    pub fn has_more(&self) -> bool {
        self.offset < self.files.len()
    }

    /// Resolve only within this admitted catalog. For a path, the caller must
    /// also pass it to open_local_catalog_entry for canonical file comparison.
    pub fn matching(&self, selector: &str) -> ServiceResult<SessionSummary> {
        let path = Path::new(selector);
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(super::not_found)?;
        let by_path = selector != name;
        let stem = |file: &SavedFile| file.path.file_stem().is_some_and(|v| v == name);
        let mut best = None;
        let mut rank = 0;
        let mut ambiguous = false;
        for file in &self.files {
            let candidate = if !by_path && file.summary.id == name {
                3
            } else if file.path.file_name().is_some_and(|v| v == name) || (!by_path && stem(file)) {
                2
            } else if !by_path
                && !name.ends_with(".jsonl")
                && (file.summary.id.starts_with(name)
                    || file
                        .path
                        .file_stem()
                        .and_then(|v| v.to_str())
                        .is_some_and(|v| v.contains(name)))
            {
                1
            } else {
                continue;
            };
            if candidate > rank {
                rank = candidate;
                best = Some(&file.summary);
                ambiguous = false;
            } else if candidate == rank {
                ambiguous = true;
            }
        }
        if ambiguous {
            return Err(failure(ReplyKind::Conflict, "Ambiguous session selector"));
        }
        best.cloned().ok_or_else(super::not_found)
    }

    /// Prefer a real transcript over newer empty launcher files. When every
    /// session is empty the native continuation falls back to the newest.
    pub async fn latest(mut self, exclude: Option<&str>) -> ServiceResult<Option<SessionSummary>> {
        let mut fallback = None;
        while self.has_more() {
            for row in self.next_page().await? {
                if Some(row.session.id.as_str()) == exclude {
                    continue;
                }
                if !row.header_only {
                    return Ok(Some(row.session));
                }
                fallback.get_or_insert(row.session);
            }
        }
        Ok(fallback)
    }

    /// Read at most 32 windows. An empty page can contain only archived or
    /// vanished sessions. Check has_more() before stopping.
    pub async fn next_page(&mut self) -> ServiceResult<Vec<LocalSessionSummary>> {
        let state = &self.owner;
        history_project(state, &self.project).await?;
        let end = (self.offset + PAGE).min(self.files.len());
        let permit = reader_permit(state)?;
        let mut batch = Vec::new();
        {
            let registry = state.registry.read().await;
            for file in &self.files[self.offset..end] {
                let id = &file.summary.id;
                if registry.deletion(id).is_none() && !registry.preferences(id).archived {
                    batch.push((file.summary.clone(), file.path.clone()));
                }
            }
        }
        let page = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            batch
                .into_iter()
                .filter_map(|(summary, path)| summarize(&path, summary))
                .collect()
        })
        .await
        .map_err(|_| failure(ReplyKind::Unavailable, "local summary worker stopped"))?;
        self.offset = end;
        Ok(page)
    }
}

fn summarize(path: &Path, mut session: SessionSummary) -> Option<LocalSessionSummary> {
    let mut options = File::options();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK);
    }
    let mut file = options.open(path).ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() {
        return None;
    }
    let bytes = metadata.len();
    // Recheck the exact identity on this descriptor before examining any text.
    let header =
        history::read_saved_header_from(&mut file, &session.id, history::MAX_METADATA_HEADER_BYTES)
            .ok()?;
    if Path::new(header["cwd"].as_str()?) != session.cwd {
        return None;
    }
    file.rewind().ok()?;
    let mut head = Vec::new();
    (&mut file)
        .take(HEAD.min(bytes))
        .read_to_end(&mut head)
        .ok()?;
    let header_end = head
        .iter()
        .position(|&b| b == b'\n')
        .map_or(head.len(), |n| n + 1);
    let mut first_prompt = None;
    let mut scan = |data: &[u8], complete: bool, head: bool| {
        for line in data.split_inclusive(|&b| b == b'\n') {
            if !complete && !line.ends_with(b"\n") {
                break;
            }
            let Ok(record) = serde_json::from_slice::<Value>(line) else {
                continue;
            };
            if record["kind"] == "fact" && record["fact"] == "name" {
                session.title = record["name"]
                    .as_str()
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .map(|v| v.chars().take(1024).collect());
            } else if head
                && first_prompt.is_none()
                && record["kind"] == "entry"
                && record["type"] == "message"
                && record["message"]["role"] == "user"
            {
                let content = &record["message"]["content"];
                let text = content.as_str().or_else(|| {
                    content.as_array()?.iter().find_map(|block| {
                        if block["type"] == "text" {
                            block["text"].as_str()
                        } else {
                            None
                        }
                    })
                });
                if let Some(text) = text {
                    let line = text
                        .lines()
                        .map(str::trim)
                        .filter(|line| !line.is_empty())
                        .collect::<Vec<_>>()
                        .join(" ");
                    if !line.is_empty() {
                        first_prompt = Some(line.chars().take(80).collect());
                    }
                }
            }
        }
    };
    scan(&head[header_end..], head.len() as u64 == bytes, true);
    if bytes > HEAD {
        file.seek(SeekFrom::Start(bytes - TAIL)).ok()?;
        let mut tail = Vec::new();
        file.take(TAIL).read_to_end(&mut tail).ok()?;
        if let Some(pos) = tail.iter().position(|&b| b == b'\n') {
            scan(&tail[pos + 1..], tail.len() as u64 == TAIL, false);
        }
    }
    Some(LocalSessionSummary {
        session,
        bytes,
        header_only: bytes <= header_end as u64,
        first_prompt,
        path: path.to_path_buf(),
        file_stem: path.file_stem()?.to_str()?.to_owned(),
        directory: path.parent()?.file_name()?.to_str()?.to_owned(),
    })
}
