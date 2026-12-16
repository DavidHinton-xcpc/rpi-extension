//! Opt-in coordinator ownership for sessions in one local project directory.
use crate::{field, lock, Owner, Team};
use rpi_extcore::registry::RegistryOwner;
use serde_json::{json, Value};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

const FILE: &str = "intercom-coordination.json";

pub struct Coordinator {
    path: PathBuf,
    _lease: RegistryOwner,
}

fn settings(context: &Value) -> Result<PathBuf, String> {
    Path::new(field(context, "cwd", 32768)?)
        .canonicalize()
        .map(|root| root.join(".rpi"))
        .map_err(|e| format!("cannot resolve project directory: {e}"))
}

fn enabled(settings: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(settings) {
        Ok(metadata) if metadata.is_dir() => {}
        Ok(_) => return Ok(false),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(format!("cannot inspect project settings directory: {e}")),
    }
    let path = settings.join(FILE);
    match fs::symlink_metadata(&path) {
        Ok(metadata) if metadata.is_file() && metadata.len() <= 1024 => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Ok(_) => return Err("invalid project Intercom coordination file".into()),
        Err(e) => return Err(format!("cannot inspect project Intercom coordination: {e}")),
    }
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| file.take(1025).read_to_end(&mut bytes))
        .map_err(|e| format!("cannot read project Intercom coordination: {e}"))?;
    if bytes.len() > 1024
        || serde_json::from_slice::<Value>(&bytes).ok() != Some(json!({"version":1}))
    {
        return Err("invalid project Intercom coordination file".into());
    }
    Ok(true)
}

impl Team {
    pub fn require_coordinator(&self, context: &Value) -> Result<(), String> {
        let settings = settings(context)?;
        if let Some(lease) = &self.coordinator {
            return if lease.path == settings.join(FILE) {
                Ok(())
            } else {
                Err("session already coordinates a different directory".into())
            };
        }
        if !enabled(&settings)? {
            return Ok(());
        }
        Err(
            "project Intercom requires the coordinator lease; use /intercom project activate"
                .into(),
        )
    }
}

impl Owner {
    pub fn project(&self, context: &Value, operation: &str) -> Result<Value, String> {
        if context["childAgent"] == true || std::env::var_os("RPI_ORCHESTRATOR_SUBAGENT").is_some()
        {
            return Err("project Intercom requires a root session".into());
        }
        let mut team = lock(&self.team);
        team.bind(field(context, "sessionId", 512)?)?;
        // Resolve before writing so a session with an existing lease can only
        // operate on that same project, even if its context changes.
        let settings = settings(context)?;
        let path = settings.join(FILE);
        let owned = match team.coordinator.as_ref() {
            Some(lease) if lease.path != path => {
                return Err("session already coordinates a different directory".into())
            }
            Some(_) => true,
            None => false,
        };
        match operation {
            "activate" if !owned => {
                if !team.threads.is_empty() {
                    return Err("stop the workers and wait for cleanup before activating project coordination".into());
                }
                match fs::create_dir(&settings) {
                    Ok(()) => {}
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(e) => return Err(format!("cannot create project settings directory: {e}")),
                }
                if !fs::symlink_metadata(&settings).is_ok_and(|m| m.is_dir()) {
                    return Err("project .rpi must be a local directory".into());
                }
                // Validate an existing marker before the registry helper resolves its path.
                enabled(&settings)?;
                let lease = RegistryOwner::acquire(&path)?;
                if !enabled(&settings)? {
                    let mut file = tempfile::NamedTempFile::new_in(&settings)
                        .map_err(|e| format!("cannot stage project Intercom coordination: {e}"))?;
                    file.write_all(b"{\"version\":1}\n")
                        .and_then(|()| file.as_file().sync_all())
                        .map_err(|e| format!("cannot save project Intercom coordination: {e}"))?;
                    match file.persist_noclobber(&path) {
                        Ok(_) => {}
                        Err(e)
                            if e.error.kind() == io::ErrorKind::AlreadyExists
                                && enabled(&settings)? => {}
                        Err(e) => {
                            return Err(format!(
                                "cannot publish project Intercom coordination: {e}"
                            ))
                        }
                    }
                }
                team.coordinator = Some(Arc::new(Coordinator {
                    path: path.clone(),
                    _lease: lease,
                }));
            }
            "release" if owned => {
                if !team.threads.is_empty() {
                    return Err("stop the workers and wait for cleanup before releasing the coordinator lease".into());
                }
                team.coordinator = None;
            }
            "status" | "activate" | "release" => {}
            _ => return Err("/intercom project [activate | status | release]".into()),
        }
        Ok(
            json!({"enabled":enabled(&settings)?,"coordinator":team.coordinator.is_some(),"path":path}),
        )
    }
}
