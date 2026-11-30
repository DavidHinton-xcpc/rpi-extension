use crate::definition::{
    validate_id, Definition, Result, Revision, TemplateOrigin, SCHEMA_VERSION,
};
use fs2::FileExt;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

const MAX_REVISION_BYTES: usize = 68 * 1024;
const MAX_REVISIONS: u32 = 10_000;
const DIRECTORY_PREFIX: &str = "workflow-";
const LIST_CACHE_PROJECTS: usize = 4;
const LIST_CACHE_IDS: usize = 16_384;
const LIST_CACHE_TTL: Duration = Duration::from_secs(5);

struct Listing {
    root: PathBuf,
    modified: SystemTime,
    scanned_at: Instant,
    ids: Arc<Vec<String>>,
}

static LISTINGS: Mutex<VecDeque<Listing>> = Mutex::new(VecDeque::new());

fn directory_modified(path: &Path) -> Option<SystemTime> {
    let metadata = fs::symlink_metadata(path).ok()?;
    metadata
        .is_dir()
        .then(|| metadata.modified().ok())
        .flatten()
}

pub struct Project {
    root: PathBuf,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListedWorkflow {
    id: String,
    revision: u32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    workflows: Vec<ListedWorkflow>,
    next_after: Option<String>,
}

impl Project {
    pub fn new(cwd: &Path) -> Result<Self> {
        if !cwd.is_absolute() {
            return Err("host workspace path must be absolute".into());
        }
        let cwd = cwd
            .canonicalize()
            .map_err(|error| io_error("resolve workspace", error))?;
        if !cwd.is_dir() {
            return Err("host workspace is unavailable".into());
        }
        Ok(Self {
            root: cwd.join(".rpi").join("workflows"),
        })
    }

    fn directory(&self, create: bool) -> Result<bool> {
        let parent = self.root.parent().expect("workflow root has a parent");
        Ok(directory(parent, create)? && directory(&self.root, create)?)
    }

    fn path(&self, id: &str) -> Result<PathBuf> {
        validate_id(id)?;
        Ok(self.root.join(format!("{DIRECTORY_PREFIX}{id}")))
    }

    pub fn get(&self, id: &str, revision: Option<u32>) -> Result<Revision> {
        let path = self.path(id)?;
        if !self.directory(false)? || !directory(&path, false)? {
            return Err(format!("unknown workflow {id}"));
        }
        let revision = match revision {
            Some(revision) => revision,
            None => head(&path)?.ok_or_else(|| format!("unknown workflow {id}"))?,
        };
        read_revision(&path, id, revision)
    }

    pub fn write(
        &self,
        id: String,
        expected: Option<u32>,
        definition: Definition,
        template: Option<TemplateOrigin>,
    ) -> Result<Revision> {
        let path = self.path(&id)?;
        definition.validate()?;
        if let Some(origin) = &template {
            origin.validate()?;
        }
        if expected.is_some_and(|revision| !(1..=MAX_REVISIONS).contains(&revision)) {
            return Err("expectedRevision is out of bounds".into());
        }
        let existing = self.directory(false)? && directory(&path, false)?;
        let current = if existing { head(&path)? } else { None };
        if expected != current {
            return Err(conflict(expected, current));
        }
        let template = match current {
            Some(revision) => read_revision(&path, &id, revision)?.template,
            None => template,
        };
        let revision = current.unwrap_or(0) + 1;
        if revision > MAX_REVISIONS {
            return Err("workflow revision limit reached".into());
        }
        let saved = Revision {
            schema_version: SCHEMA_VERSION,
            id,
            revision,
            template,
            definition,
        };
        let encoded = serde_json::to_vec_pretty(&saved).map_err(|e| e.to_string())?;
        // Use compact serialization when formatting alone would overflow the read bound.
        let encoded = if encoded.len() > MAX_REVISION_BYTES {
            serde_json::to_vec(&saved).map_err(|e| e.to_string())?
        } else {
            encoded
        };
        if encoded.len() > MAX_REVISION_BYTES {
            return Err("workflow revision exceeds the stored byte limit".into());
        }
        self.directory(true)?;
        directory(&path, true)?;
        let mut file = tempfile::NamedTempFile::new_in(&path)
            .map_err(|e| io_error("prepare workflow revision", e))?;
        file.write_all(&encoded)
            .and_then(|()| file.as_file().sync_all())
            .map_err(|e| io_error("write workflow revision", e))?;
        // Only one update can publish the next immutable revision, even across processes.
        file.persist_noclobber(path.join(revision_name(revision)))
            .map_err(|e| {
                if e.error.kind() == io::ErrorKind::AlreadyExists {
                    "workflow revision conflict: another writer published the next revision".into()
                } else {
                    io_error("publish workflow revision", e.error)
                }
            })?;
        if revision == 1 {
            LISTINGS
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .retain(|listing| listing.root != self.root);
        }
        Ok(saved)
    }

    pub fn list(&self, after: Option<&str>, limit: usize) -> Result<Page> {
        if let Some(id) = after {
            validate_id(id)?;
        }
        if !(1..=50).contains(&limit) {
            return Err("list limit must be 1–50".into());
        }
        let ids = self.listing(after.is_some())?;
        let start = after.map_or(0, |after| ids.partition_point(|id| id.as_str() <= after));
        let mut workflows = Vec::new();
        for id in &ids[start..] {
            let path = self.path(id)?;
            if directory(&path, false)? {
                if let Some(revision) = head(&path)? {
                    workflows.push(ListedWorkflow {
                        id: id.clone(),
                        revision,
                    });
                    if workflows.len() > limit {
                        break;
                    }
                }
            }
        }
        let next_after = (workflows.len() > limit).then(|| workflows[limit - 1].id.clone());
        workflows.truncate(limit);
        Ok(Page {
            workflows,
            next_after,
        })
    }

    fn listing(&self, reuse: bool) -> Result<Arc<Vec<String>>> {
        if !self.directory(false)? {
            return Ok(Arc::default());
        }
        let modified = directory_modified(&self.root);
        if reuse {
            let cache = LISTINGS.lock().unwrap_or_else(|error| error.into_inner());
            if let Some(listing) = cache.iter().find(|listing| {
                listing.root == self.root
                    && Some(listing.modified) == modified
                    && listing.scanned_at.elapsed() < LIST_CACHE_TTL
            }) {
                return Ok(Arc::clone(&listing.ids));
            }
        }

        let mut ids = Vec::new();
        for entry in fs::read_dir(&self.root).map_err(|e| io_error("list workflows", e))? {
            let name = entry.map_err(|e| io_error("list workflow", e))?.file_name();
            let Some(id) = name
                .to_str()
                .and_then(|name| name.strip_prefix(DIRECTORY_PREFIX))
            else {
                continue;
            };
            validate_id(id)?;
            ids.push(id.to_owned());
        }
        ids.sort_unstable();
        let ids = Arc::new(ids);
        if let Some(modified) = modified.filter(|&before| {
            ids.len() <= LIST_CACHE_IDS && directory_modified(&self.root) == Some(before)
        }) {
            let mut cache = LISTINGS.lock().unwrap_or_else(|error| error.into_inner());
            cache.retain(|listing| listing.root != self.root);
            if cache.len() == LIST_CACHE_PROJECTS {
                cache.pop_front();
            }
            cache.push_back(Listing {
                root: self.root.clone(),
                modified,
                scanned_at: Instant::now(),
                ids: Arc::clone(&ids),
            });
        }
        Ok(ids)
    }

    pub fn lock_run(&self, id: &str, session_id: &str) -> Result<File> {
        validate_id(id)?;
        self.directory(true)?;
        let locks = self.root.join(".run-locks");
        directory(&locks, true)?;
        let session = Sha256::digest(session_id.as_bytes());
        let path = locks.join(format!("{id}-{session:x}.lock"));
        regular_file(&path)?;
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
            .map_err(|error| io_error("open workflow run lock", error))?;
        FileExt::try_lock_exclusive(&lock).map_err(|error| {
            if error.kind() == io::ErrorKind::WouldBlock {
                "this workflow already has an active run in the session".into()
            } else {
                io_error("lock workflow run", error)
            }
        })?;
        Ok(lock)
    }
}

fn revision_name(revision: u32) -> String {
    format!("v{revision}.json")
}

fn head(path: &Path) -> Result<Option<u32>> {
    let mut latest = None;
    let mut count = 0;
    for entry in fs::read_dir(path).map_err(|error| io_error("list workflow revisions", error))? {
        let entry = entry.map_err(|error| io_error("read workflow revision name", error))?;
        let name = entry.file_name();
        let Some((name, revision)) = name.to_str().and_then(|name| {
            let number = name
                .strip_prefix('v')?
                .strip_suffix(".json")?
                .parse::<u32>()
                .ok()?;
            Some((name, number))
        }) else {
            continue;
        };
        if name != revision_name(revision) || !(1..=MAX_REVISIONS).contains(&revision) {
            return Err("invalid revision filename in workflow directory".into());
        }
        count += 1;
        if count > MAX_REVISIONS {
            return Err("workflow revision limit exceeded".into());
        }
        latest = latest.max(Some(revision));
    }
    Ok(latest)
}

fn read_revision(path: &Path, id: &str, revision: u32) -> Result<Revision> {
    if !(1..=MAX_REVISIONS).contains(&revision) {
        return Err("workflow revision is out of bounds".into());
    }
    let path = path.join(revision_name(revision));
    if !regular_file(&path)? {
        return Err(format!("unknown workflow revision {id}@{revision}"));
    }
    let file = File::open(path).map_err(|error| io_error("open workflow revision", error))?;
    let mut bytes = Vec::new();
    file.take((MAX_REVISION_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|error| io_error("read workflow revision", error))?;
    if bytes.len() > MAX_REVISION_BYTES {
        return Err("stored workflow revision exceeds its byte limit".into());
    }
    let saved: Revision = serde_json::from_slice(&bytes)
        .map_err(|error| format!("invalid stored workflow revision: {error}"))?;
    saved.validate(id, revision)?;
    Ok(saved)
}

fn directory(path: &Path, create: bool) -> Result<bool> {
    if create {
        match fs::create_dir(path) {
            Ok(()) => return Ok(true),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(io_error("create workflow directory", error)),
        }
    }
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() => Ok(true),
        Ok(_) => Err("workflow storage path must be a real directory".into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound && !create => Ok(false),
        Err(error) => Err(io_error("open workflow directory", error)),
    }
}

fn regular_file(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() => Ok(true),
        Ok(_) => Err("workflow storage path must be a regular file".into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(io_error("open workflow file", error)),
    }
}

fn conflict(expected: Option<u32>, current: Option<u32>) -> String {
    let show = |value: Option<u32>| value.map_or_else(|| "none".into(), |value| value.to_string());
    format!(
        "workflow revision conflict: expected {}, current {}",
        show(expected),
        show(current)
    )
}

fn io_error(operation: &str, error: io::Error) -> String {
    format!("{operation}: {error}")
}

#[cfg(test)]
mod listing_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn continuation_reuses_ids_but_reads_current_revisions() {
        let dir = tempfile::tempdir().unwrap();
        let project = Project::new(dir.path()).unwrap();
        let definition =
            || serde_json::from_value(json!({"steps":[{"id":"first","tool":"record"}]})).unwrap();
        for id in ["first", "second"] {
            project.write(id.into(), None, definition(), None).unwrap();
        }

        let ids = project.listing(false).unwrap();
        assert!(Arc::ptr_eq(&ids, &project.listing(true).unwrap()));
        project
            .write("second".into(), Some(1), definition(), None)
            .unwrap();
        let page = project.list(Some("first"), 1).unwrap();
        assert_eq!(page.workflows[0].revision, 2);
        project
            .write("third".into(), None, definition(), None)
            .unwrap();
        let page = project.list(Some("second"), 1).unwrap();
        assert_eq!(page.workflows[0].id, "third");
    }
}
