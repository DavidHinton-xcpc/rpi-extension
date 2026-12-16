//! Private, opt-in worker checkpoints. Native rpi owns every transcript entry.
use crate::{
    field,
    lifecycle::{CloseStatus, Handoff, Profile},
    worker::Config,
};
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    template: Option<String>,
    provider: String,
    model: String,
    read: bool,
    #[serde(default)]
    collaborate: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    live_tools: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    project_rules: bool,
    #[serde(default)]
    profile: Option<Profile>,
    #[serde(default)]
    handoff: Option<Handoff>,
    #[serde(default)]
    work_report: Option<crate::collaboration::WorkReport>,
    #[serde(default)]
    write_paths: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    shared_paths: Vec<String>,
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

#[cfg(unix)]
pub fn shared_lease(project: &Path) -> Result<RegistryOwner, String> {
    let root = agent_dir()?.join("intercom-shared-writers");
    directory(&root, true)?;
    let key = serde_json::to_vec(project).map_err(|_| "cannot identify shared project")?;
    RegistryOwner::acquire(&root.join(format!("{:x}.json", Sha256::digest(key))))
        .map_err(|_| "another shared writer owns this project or its lease is unavailable".into())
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
            role: config.profile.role.clone(),
            template: config.template.clone(),
            provider: config.provider.clone(),
            model: config.model.clone(),
            read: config.read,
            collaborate: config.collaborate,
            live_tools: config.worker_library.is_some(),
            project_rules: config.project_rules.is_some(),
            profile: config.template.as_ref().map(|_| config.profile.clone()),
            handoff: None,
            work_report: None,
            write_paths: config
                .checkout
                .as_ref()
                .map(|c| c.paths.iter().cloned().collect())
                .unwrap_or_default(),
            shared_paths: config.shared_paths.iter().flatten().cloned().collect(),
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
        let mut record: Record =
            serde_json::from_slice(&bytes).map_err(|_| "invalid worker checkpoint")?;
        if record.version != 1
            || record.parent != self.parent
            || record.project != self.project
            || record.worker_id != id
            || record
                .work_report
                .as_ref()
                .is_some_and(|r| !record.collaborate || !r.valid(record.turn))
            || (record.live_tools && !record.collaborate)
            || record.turn >= u64::MAX - 1
            || record.profile.as_ref().is_some_and(|p| !p.valid())
            || record.handoff.as_ref().is_some_and(|h| {
                !h.valid(record.turn)
                    || (matches!(h.status, CloseStatus::Requested | CloseStatus::Settled)
                        && !record.interrupted)
            })
            || record
                .template
                .as_deref()
                .is_some_and(|name| !crate::templates::valid_name(name))
            || record.role.len() > 80
            || record.model.len() > 256
            || record.provider.len() > 128
            || record.shared_paths.len() > 16
            || (!record.shared_paths.is_empty() && (!record.write_paths.is_empty() || !record.read))
            || record
                .shared_paths
                .iter()
                .any(|path| crate::worktree::validate(path).is_err())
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
        if let Some(h) = record.handoff.as_mut() {
            h.recover();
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
                    json!({"workerId":id,"role":r.profile.as_ref().map_or(&r.role,|p|&p.role),"handoff":r.handoff,"turn":r.turn,"template":r.template,"interrupted":r.interrupted,
                    "provider":r.provider,"model":r.model,"read":r.read,"writePaths":r.write_paths,"base":r.base,"sharedPaths":r.shared_paths}),
                ),
                Err(_) => invalid += 1,
            }
        }
        Ok(json!({"workers":items,"unavailable":invalid,"truncated":truncated}))
    }

    fn locked(&self, id: Uuid) -> Result<Checkpoint, String> {
        let home = self.root.join(id.to_string());
        directory(&home, false)?;
        let path = home.join(FILE);
        if !fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
            return Err("missing worker checkpoint".into());
        }
        let lease =
            RegistryOwner::acquire(&path).map_err(|_| "worker in use or cleanup pending")?;
        let record = self.read(id)?;
        Ok(Checkpoint {
            lease,
            home,
            record,
            reopening: true,
        })
    }

    pub fn prune(&self, id: Uuid, args: &Value) -> Result<Value, String> {
        if args["confirm"] != true {
            return Err("saved conversation removal requires confirm:true".into());
        }
        let checkpoint = self.locked(id)?;
        if args["expectedTurn"].as_u64() != Some(checkpoint.record.turn) {
            return Err("saved turn changed, inspect saved workers first".into());
        }
        if checkpoint.record.interrupted && args["acknowledgeInterrupted"] != true {
            return Err(
                "review the interrupted Worker before removing its saved conversation".into(),
            );
        }
        // Remove the resume entry while holding its lease. Windows can refuse
        // to rename the whole directory while its lock file is open.
        let home = checkpoint.home.clone();
        let tombstone = home.join(format!(".retired-{}", Uuid::new_v4()));
        fs::rename(checkpoint.lease.path(), &tombstone)
            .map_err(|e| format!("cannot retire saved worker checkpoint: {e}"))?;
        drop(checkpoint);
        if fs::remove_dir_all(&home).is_err() {
            return Ok(json!({"workerId":id,"status":"cleanup_incomplete","retiredPath":home}));
        }
        Ok(json!({"workerId":id,"status":"pruned"}))
    }

    pub fn resume(&self, args: &Value) -> Result<Checkpoint, String> {
        let id =
            Uuid::parse_str(field(args, "workerId", 64)?).map_err(|_| "invalid worker UUID")?;
        let checkpoint = self.locked(id)?;
        let record = &checkpoint.record;
        if args["expectedTurn"].as_u64() != Some(record.turn) {
            return Err("saved turn changed, inspect saved workers first".into());
        }
        if record.interrupted && args["acknowledgeInterrupted"] != true {
            return Err(
                "previous turn outcome unknown, review before acknowledging interruption".into(),
            );
        }
        Ok(checkpoint)
    }
}

impl Checkpoint {
    pub fn id(&self) -> Uuid {
        self.record.worker_id
    }
    pub fn binding(&self) -> Value {
        let r = &self.record;
        let mut args = json!({"role":r.role,"provider":r.provider,"model":r.model,"read":r.read,"collaborate":r.collaborate,"liveTools":r.live_tools,"projectRules":r.project_rules});
        if !r.write_paths.is_empty() {
            args["writePaths"] = json!(r.write_paths);
        }
        if !r.shared_paths.is_empty() {
            args["sharedPaths"] = json!(r.shared_paths);
        }
        args
    }
    pub fn template(&self) -> Option<String> {
        self.record.template.clone()
    }
    pub fn profile(&self) -> Option<Profile> {
        self.record.profile.clone()
    }
    pub fn reload(&mut self, profile: Profile) -> Result<(), String> {
        let old = self.record.profile.replace(profile);
        if let Err(e) = self.flush() {
            self.record.profile = old;
            return Err(e);
        }
        Ok(())
    }
    pub fn handoff(&self) -> Option<Handoff> {
        self.record.handoff.clone()
    }
    pub fn finish_handoff(
        &mut self,
        job: Handoff,
        report: &Value,
        leaf: &str,
    ) -> Result<(), String> {
        self.record.handoff = Some(job.clone());
        self.save(job.turn, Some((report, leaf)))
    }
    pub fn save_handoff(&mut self, job: &Handoff) -> Result<(), String> {
        self.record.handoff = Some(job.clone());
        self.save(job.turn, None)
    }
    pub fn work_report(&self) -> Option<crate::collaboration::WorkReport> {
        self.record.work_report.clone()
    }
    pub fn save_work_report(
        &mut self,
        value: Option<crate::collaboration::WorkReport>,
    ) -> Result<(), String> {
        let previous = std::mem::replace(&mut self.record.work_report, value);
        if let Err(error) = self.flush() {
            self.record.work_report = previous;
            return Err(error);
        }
        Ok(())
    }
    pub fn set_work_report(&mut self, value: Option<crate::collaboration::WorkReport>) {
        self.record.work_report = value;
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
        if report.is_some() {
            if let Some(profile) = &self.record.profile {
                self.record.role = profile.role.clone();
            }
        }
        self.flush()
    }
    fn flush(&self) -> Result<(), String> {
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
            profile: Profile::new("reviewer"),
            template: None,
            model: "fixture".into(),
            provider: "test".into(),
            project: agent.path().into(),
            read: false,
            collaborate: false,
            worker_library: None,
            project_rules: None,
            checkout: None,
            shared_paths: None,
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
    fn legacy_checkpoint_defaults_and_persistent_public_report() {
        let (_agent, scope, mut checkpoint) = setup();
        let id = checkpoint.id();
        let path = checkpoint.home.join(FILE);
        let mut old: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        for key in ["profile", "handoff", "workReport", "collaborate"] {
            old.as_object_mut().unwrap().remove(key);
        }
        fs::write(&path, old.to_string()).unwrap();
        let legacy = scope.read(id).unwrap();
        assert!(!legacy.collaborate && legacy.profile.is_none() && legacy.handoff.is_none());
        checkpoint.record.collaborate = true;
        checkpoint.set_work_report(Some(crate::collaboration::WorkReport {
            turn: 1,
            status: crate::collaboration::Status::Blocked,
            subject: "tests".into(),
            summary: "waiting".into(),
        }));
        let report = json!({"workerId":id,"turn":1,"role":"reviewer","ok":true,"text":"waiting","truncated":false});
        checkpoint.save(1, Some((&report, "leaf"))).unwrap();
        let next = Profile::new("reviewer")
            .stage(&json!({"expectedRevision":0,"role":"new"}))
            .unwrap();
        checkpoint.reload(next).unwrap();
        let loaded = scope.read(id).unwrap();
        assert_eq!(loaded.profile.unwrap().role, "new");
        assert_eq!(loaded.report.unwrap()["role"], "reviewer");
        assert_eq!(loaded.work_report.unwrap().summary, "waiting");
        checkpoint.set_work_report(None);
        checkpoint.save(2, None).unwrap();
        assert!(scope.read(id).unwrap().work_report.is_none());
    }

    #[test]
    fn crash_after_summary_requires_review_and_cannot_claim_closed() {
        let (_agent, scope, mut checkpoint) = setup();
        let id = checkpoint.id();
        let mut request = Handoff::request(1);
        checkpoint.save_handoff(&request).unwrap();
        request
            .settle(&json!({"jobId":request.job_id,"summary":"preserved"}).to_string())
            .unwrap();
        checkpoint.save_handoff(&request).unwrap();
        drop(checkpoint);
        let mut args = json!({"workerId":id,"expectedTurn":1});
        assert!(scope.resume(&args).is_err());
        args["acknowledgeInterrupted"] = json!(true);
        let saved = scope.resume(&args).unwrap().handoff().unwrap();
        assert_eq!(saved.status, CloseStatus::Uncertain);
        assert_eq!(saved.summary.as_deref(), Some("preserved"));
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
