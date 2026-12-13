//! Resolve local resources against the admitted session's canonical project.
mod skills;
pub use skills::{local_hidden_skills, LoadedSkillSource};

use super::{session_project, Service};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
};

/// Match the process-scoped native agent home. Reject relative overrides.
pub fn native_agent_dir() -> Option<PathBuf> {
    let path = std::env::var_os("RPI_CODING_AGENT_DIR")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("USERPROFILE")
                .or_else(|| std::env::var_os("HOME"))
                .map(|home| PathBuf::from(home).join(".rpi/agent"))
        })?;
    path.is_absolute().then_some(path)
}

/// Only owned sessions using ordinary native discovery can adopt local
/// resources. Never use a transcript-supplied path or the launch cwd here.
pub async fn local_session_resource_dir(state: &Service, id: &str) -> Option<PathBuf> {
    let (root, allowed) = owned_project(state, id).await?;
    allowed.then(|| root.join(".rpi"))
}

async fn owned_project(state: &Service, id: &str) -> Option<(PathBuf, bool)> {
    if state.local_host_socket.is_some() || state.native_startup.required_resources.is_some() {
        return None;
    }
    let ready = state.live_session(id).await?.ready();
    if !ready["sharedHostArea"].is_null() || ready["resourceState"]["enabled"] == true {
        return None;
    }
    let project = session_project(state, id).await.ok()?;
    state.check_startup_project(&project).ok()?;
    let approved = state.native_startup.project_approved;
    tokio::task::spawn_blocking(move || {
        let allowed = approved.unwrap_or_else(|| {
            native_agent_dir().is_some_and(|dir| permits_resources(&dir, &project.root))
        });
        (project.root, allowed)
    })
    .await
    .ok()
}

fn permits_resources(dir: &Path, project: &Path) -> bool {
    const MAX_BYTES: u64 = 1024 * 1024;
    let path = dir.join("trust.json");
    match path.metadata() {
        Ok(meta) if meta.is_file() && meta.len() <= MAX_BYTES => {}
        // Native resolve_project_trust_for defaults to enabled on an absent
        // decision. An unreadable or malformed store cannot grant access.
        Err(err) if err.kind() == ErrorKind::NotFound => return true,
        _ => return false,
    }
    let mut bytes = Vec::new();
    if File::open(path)
        .and_then(|file| file.take(MAX_BYTES + 1).read_to_end(&mut bytes))
        .is_err()
        || bytes.len() as u64 > MAX_BYTES
    {
        return false;
    }
    let Ok(store) = serde_json::from_slice::<BTreeMap<String, Option<bool>>>(&bytes) else {
        return false;
    };
    store
        .get(project.to_string_lossy().as_ref())
        .copied()
        .flatten()
        .unwrap_or(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_project_decisions_are_per_root_and_invalid_stores_fail_closed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("trust.json");
        let first = dir.path().join("first");
        let second = dir.path().join("second");
        assert!(permits_resources(dir.path(), &first));
        let store = BTreeMap::from([(first.clone(), false), (second.clone(), true)]);
        std::fs::write(&path, serde_json::to_vec(&store).unwrap()).unwrap();
        assert!(!permits_resources(dir.path(), &first));
        assert!(permits_resources(dir.path(), &second));
        std::fs::write(&path, "{").unwrap();
        assert!(!permits_resources(dir.path(), &second));
        std::fs::write(&path, vec![b' '; 1024 * 1024 + 1]).unwrap();
        assert!(!permits_resources(dir.path(), &second));
    }
}
