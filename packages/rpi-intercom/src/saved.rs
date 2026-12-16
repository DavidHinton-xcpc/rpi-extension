//! Private, opt-in worker checkpoints. Native rpi owns every transcript entry.
use crate::{field, worker::Config};
use rpi_extcore::{history, registry::RegistryOwner};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
};
use uuid::Uuid;

const LIMIT: u64 = 96 * 1024;
const LIST_LIMIT: usize = 64;
const FILE: &str = "worker.json";

pub struct Scope {
    root: PathBuf,
    parent: String,
    project: PathBuf,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Record {
    version: u8,
    parent: String,
    project: PathBuf,
    worker_id: Uuid,
    role: String,
    provider: String,
    model: String,
    read: bool,
    #[serde(default)]
    write_paths: Vec<String>,
    #[serde(default)]
    base: Option<String>,
    turn: u64,
    // An unsettled turn might have reached the provider. Never resubmit it.
    interrupted: bool,
    report: Option<Value>,
    leaf_id: Option<String>,
}

pub struct Checkpoint {
    lease: RegistryOwner,
    home: PathBuf,
    record: Record,
    reopening: bool,
}

fn directory(path: &Path, create: bool) -> Result<(), String> {
    if create {
        #[cfg(unix)]
        let result = {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new().mode(0o700).create(path)
        };
        #[cfg(not(unix))]
        let result = fs::create_dir(path);
        if let Err(e) = result {
            if e.kind() != std::io::ErrorKind::AlreadyExists {
                return Err(format!("cannot create private worker directory: {e}"));
            }
        }
    }
    let meta = fs::symlink_metadata(path).map_err(|_| "worker directory unavailable")?;
    if !meta.is_dir() {
        return Err("expected a real worker directory".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o077 != 0 {
            return Err("worker directory must be private (0700)".into());
        }
    }
    Ok(())
}

fn agent_dir() -> Result<PathBuf, String> {
    let agent = std::env::var_os("RPI_CODING_AGENT_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .or_else(|| std::env::var_os("USERPROFILE"))
                .map(|p| PathBuf::from(p).join(".rpi/agent"))
        })
        .ok_or("missing native agent directory")?;
    Ok(agent)
}

pub fn checkout_path(id: Uuid) -> Result<PathBuf, String> {
    let root = agent_dir()?.join("intercom-worktrees");
    directory(&root, true)?;
    Ok(root
        .canonicalize()
        .map_err(|_| "missing worktree storage")?
        .join(id.to_string()))
}

impl Scope {
    pub fn current(context: &Value) -> Result<Self, String> {
        let agent = agent_dir()?;
        Self::open(
            &agent,
            field(context, "sessionId", 512)?,
            Path::new(field(context, "cwd", 32768)?),
        )
    }

    fn open(agent: &Path, parent: &str, project: &Path) -> Result<Self, String> {
        let project = project
            .canonicalize()
            .map_err(|_| "worker project unavailable")?;
        let scope =
            serde_json::to_vec(&(parent, &project)).map_err(|_| "invalid worker project")?;
        let base = agent.join("intercom");
        directory(&base, true)?;
        let root = base.join(format!("{:x}", Sha256::digest(scope)));
        directory(&root, true)?;
        Ok(Self {
            root,
            parent: parent.into(),
            project,
        })
    }

    pub fn create(&self, id: Uuid, config: &Config) -> Result<Checkpoint, String> {
        let home = self.root.join(id.to_string());
        if home.try_exists().map_err(|e| e.to_string())? {
            return Err("worker already exists".into());
        }
        directory(&home, true)?;
        let lease = RegistryOwner::acquire(&home.join(FILE))?;
        let record = Record {
            version: 1,
            parent: self.parent.clone(),
            project: self.project.clone(),
            worker_id: id,
            role: config.role.clone(),
            provider: config.provider.clone(),
            model: config.model.clone(),
            read: config.read,
            write_paths: config
                .checkout
                .as_ref()
                .map(|c| c.paths.iter().cloned().collect())
                .unwrap_or_default(),
            base: None,
            turn: 0,
            interrupted: false,
            report: None,
            leaf_id: None,
        };
        Ok(Checkpoint {
            lease,
            home,
            record,
            reopening: false,
        })
    }

    fn read(&self, id: Uuid) -> Result<Record, String> {
        let home = self.root.join(id.to_string());
        directory(&home, false)?;
        let file = home.join(FILE);
        if !fs::symlink_metadata(&file).is_ok_and(|m| m.is_file() && m.len() <= LIMIT) {
            return Err("missing or invalid worker checkpoint".into());
        }
        let mut bytes = Vec::new();
        File::open(file)
            .and_then(|f| f.take(LIMIT + 1).read_to_end(&mut bytes))
            .map_err(|e| e.to_string())?;
        if bytes.len() as u64 > LIMIT {
            return Err("oversized checkpoint".into());
        }
        let record: Record =
            serde_json::from_slice(&bytes).map_err(|_| "invalid worker checkpoint")?;
        if record.version != 1
            || record.parent != self.parent
            || record.project != self.project
            || record.worker_id != id
            || record.turn >= u64::MAX - 1
            || record.role.len() > 80
            || record.model.len() > 256
            || record.provider.len() > 128
            || record.write_paths.len() > 16
            || record.write_paths.is_empty() != record.base.is_none()
            || record
                .write_paths
                .iter()
                .any(|p| crate::worktree::validate(p).is_err())
            || record.base.as_ref().is_some_and(|b| {
                !record.read
                    || !matches!(b.len(), 40 | 64)
                    || !b.bytes().all(|ch| ch.is_ascii_hexdigit())
            })
            || record.leaf_id.is_some() != record.report.is_some()
        {
            return Err("worker scope or version mismatch".into());
        }
        if let Some(report) = &record.report {
            if report["workerId"] != id.to_string()
                || report["role"] != record.role
                || report["ok"] != true
                || report["turn"] != record.turn
                || record.interrupted
                || record.turn == 0
                || !report["text"]
                    .as_str()
                    .is_some_and(|t| t.len() <= crate::worker::REPORT_LIMIT)
                || !report["truncated"].is_boolean()
                || report.as_object().is_none_or(|o| o.len() != 6)
            {
                return Err("invalid saved worker report".into());
            }
        } else if (record.turn > 0) != record.interrupted {
            return Err("inconsistent checkpoint turn".into());
        }
        Ok(record)
    }

    pub fn list(&self) -> Result<Value, String> {
        let mut items = Vec::new();
        let mut invalid = 0;
        let mut truncated = false;
        for (n, entry) in fs::read_dir(&self.root)
            .map_err(|e| e.to_string())?
            .enumerate()
        {
            if n == LIST_LIMIT {
                truncated = true;
                break;
            }
            let entry = entry.map_err(|e| e.to_string())?;
            let Ok(id) = Uuid::parse_str(&entry.file_name().to_string_lossy()) else {
                continue;
            };
            match self.read(id) {
                Ok(r) => items.push(
                    json!({"workerId":id,"role":r.role,"turn":r.turn,"interrupted":r.interrupted,
                    "provider":r.provider,"model":r.model,"read":r.read,"writePaths":r.write_paths,"base":r.base}),
                ),
                Err(_) => invalid += 1,
            }
        }
        Ok(json!({"workers":items,"unavailable":invalid,"truncated":truncated}))
    }

    pub fn resume(&self, args: &Value) -> Result<Checkpoint, String> {
        let id =
            Uuid::parse_str(field(args, "workerId", 64)?).map_err(|_| "invalid worker UUID")?;
        let home = self.root.join(id.to_string());
        directory(&home, false)?;
        let path = home.join(FILE);
        if !fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
            return Err("missing worker checkpoint".into());
        }
        let lease =
            RegistryOwner::acquire(&path).map_err(|_| "worker in use or cleanup pending")?;
        let record = self.read(id)?;
        if args["expectedTurn"].as_u64() != Some(record.turn) {
            return Err("saved turn changed, inspect saved workers first".into());
        }
        if record.interrupted && args["acknowledgeInterrupted"] != true {
            return Err(
                "previous turn outcome unknown, review before acknowledging interruption".into(),
            );
        }
        Ok(Checkpoint {
            lease,
            home,
            record,
            reopening: true,
        })
    }
}

impl Checkpoint {
    pub fn id(&self) -> Uuid {
        self.record.worker_id
    }
    pub fn binding(&self) -> Value {
        let r = &self.record;
        let mut args = json!({"role":r.role,"provider":r.provider,"model":r.model,"read":r.read});
        if !r.write_paths.is_empty() {
            args["writePaths"] = json!(r.write_paths);
        }
        args
    }
    pub fn base(&self) -> Option<&str> {
        self.record.base.as_deref()
    }
    pub fn set_base(&mut self, base: String) {
        self.record.base = Some(base);
    }
    pub fn home(&self) -> &Path {
        &self.home
    }
    pub fn initial(&self) -> (u64, Option<Value>, bool) {
        (self.record.turn, self.record.report.clone(), self.reopening)
    }
    pub fn transcript(&self) -> Result<Option<PathBuf>, String> {
        let sessions = self.home.join("sessions");
        directory(&sessions, !self.reopening)?;
        directory(&self.home.join("timings"), true)?;
        if !self.reopening {
            return Ok(None);
        }
        let id = self.record.worker_id.to_string();
        let path = history::find_saved_session(&sessions, &id)?;
        let metadata = history::saved_session_metadata(&path, &id)?;
        let expected = if self.record.write_paths.is_empty() {
            self.record.project.clone()
        } else {
            checkout_path(self.id())?
        };
        if metadata.cwd.canonicalize().ok().as_ref() != Some(&expected) {
            return Err("native worker project mismatch".into());
        }
        Ok(Some(path))
    }
    pub fn check_leaf(&self, state: &Value) -> Result<(), String> {
        if self
            .record
            .leaf_id
            .as_ref()
            .is_some_and(|id| state["leafId"] != *id)
        {
            return Err("native worker branch differs from the saved report".into());
        }
        Ok(())
    }
    pub fn save(&mut self, turn: u64, settled: Option<(&Value, &str)>) -> Result<(), String> {
        let (report, leaf) = settled.unzip();
        self.record.leaf_id = leaf.map(str::to_owned);
        self.record.turn = turn;
        self.record.interrupted = turn > 0 && report.is_none();
        self.record.report = report.cloned();
        let bytes = serde_json::to_vec(&self.record).map_err(|e| e.to_string())?;
        if bytes.len() as u64 > LIMIT {
            return Err("oversized checkpoint".into());
        }
        let mut tmp = tempfile::NamedTempFile::new_in(&self.home).map_err(|e| e.to_string())?;
        tmp.write_all(&bytes)
            .and_then(|()| tmp.as_file().sync_all())
            .map_err(|e| e.to_string())?;
        tmp.persist(self.lease.path()).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        File::open(&self.home)
            .and_then(|dir| dir.sync_all())
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::{tempdir, TempDir};

    fn setup() -> (TempDir, Scope, Checkpoint) {
        let agent = tempdir().unwrap();
        let scope = Scope::open(agent.path(), "parent", agent.path()).unwrap();
        let config = Config {
            role: "reviewer".into(),
            model: "fixture".into(),
            provider: "test".into(),
            project: agent.path().into(),
            read: false,
            checkout: None,
        };
        let mut checkpoint = scope.create(Uuid::new_v4(), &config).unwrap();
        checkpoint.save(0, None).unwrap();
        (agent, scope, checkpoint)
    }

    #[test]
    fn lease_blocks_duplicate_restore_and_interruption_needs_acknowledgement() {
        let (_agent, scope, mut checkpoint) = setup();
        let id = checkpoint.id();
        let mut request = json!({"workerId":id,"expectedTurn":0});
        assert!(scope.resume(&request).is_err());
        checkpoint.save(1, None).unwrap();
        drop(checkpoint);
        assert!(scope.resume(&request).is_err());
        request["expectedTurn"] = json!(1);
        assert!(scope.resume(&request).is_err());
        request["acknowledgeInterrupted"] = json!(true);
        let resumed = scope.resume(&request).unwrap();
        assert_eq!(resumed.initial(), (1, None, true));
        assert!(scope.resume(&request).is_err());
    }

    #[test]
    fn report_must_match_the_native_branch_and_worker_identity() {
        let (_agent, scope, mut checkpoint) = setup();
        let id = checkpoint.id();
        let mut report = json!({"workerId":id,"turn":1,"role":"reviewer","ok":true,"text":"done","truncated":false});
        checkpoint.save(1, Some((&report, "current"))).unwrap();
        assert!(scope.read(id).is_ok());
        assert!(checkpoint.check_leaf(&json!({"leafId":"current"})).is_ok());
        assert!(checkpoint.check_leaf(&json!({"leafId":"older"})).is_err());
        assert!(checkpoint.check_leaf(&Value::Null).is_err());
        report["workerId"] = json!(Uuid::new_v4());
        checkpoint.save(1, Some((&report, "current"))).unwrap();
        assert!(scope.read(id).is_err());
    }

    #[test]
    fn corrupt_oversized_and_misplaced_records_fail_closed() {
        let (agent, scope, checkpoint) = setup();
        let id = checkpoint.id();
        let path = checkpoint.home.join(FILE);
        let original = fs::read(&path).unwrap();
        drop(checkpoint);
        let other = Scope::open(agent.path(), "different-parent", agent.path()).unwrap();
        let misplaced = other.root.join(id.to_string());
        directory(&misplaced, true).unwrap();
        fs::write(misplaced.join(FILE), original).unwrap();
        assert!(other.read(id).is_err());
        for bytes in [b"{".to_vec(), vec![b' '; LIMIT as usize + 1]] {
            fs::write(&path, bytes).unwrap();
            assert!(scope
                .resume(&json!({"workerId":id,"expectedTurn":0}))
                .is_err());
            assert_eq!(scope.list().unwrap()["unavailable"], 1);
        }
        assert!(scope
            .resume(&json!({"workerId":"../escape","expectedTurn":0}))
            .is_err());
    }

    #[test]
    fn missing_ambiguous_or_wrong_project_transcripts_never_start_fresh() {
        let (agent, scope, checkpoint) = setup();
        let id = checkpoint.id();
        let dir = checkpoint.home.join("sessions");
        directory(&dir, true).unwrap();
        let sub = dir.join("--fixture--");
        fs::create_dir(&sub).unwrap();
        drop(checkpoint);
        let resumed = scope
            .resume(&json!({"workerId":id,"expectedTurn":0}))
            .unwrap();
        assert!(resumed.transcript().is_err());
        let file = sub.join(format!("first_{id}.jsonl"));
        let header =
            |cwd: &Path| json!({"kind":"header","version":4,"id":id,"cwd":cwd}).to_string();
        fs::write(&file, header(&dir)).unwrap();
        assert!(resumed.transcript().is_err());
        fs::write(&file, header(agent.path())).unwrap();
        assert_eq!(resumed.transcript().unwrap(), Some(file.clone()));
        fs::copy(file, sub.join(format!("second_{id}.jsonl"))).unwrap();
        assert!(resumed.transcript().is_err());
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_storage_is_refused() {
        let (agent, scope, checkpoint) = setup();
        let path = checkpoint.home.join(FILE);
        let id = checkpoint.id();
        drop(checkpoint);
        let target = agent.path().join("other.json");
        fs::rename(&path, &target).unwrap();
        std::os::unix::fs::symlink(target, path).unwrap();
        assert!(scope.read(id).is_err());
        assert!(scope
            .resume(&json!({"workerId":id,"expectedTurn":0}))
            .is_err());
    }
}
