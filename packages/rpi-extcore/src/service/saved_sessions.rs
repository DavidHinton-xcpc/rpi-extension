//! Project-scoped discovery and admission for existing native transcripts.
use super::{open_session_admitted, project_by_id, session_start_unavailable, Project, Service};
use crate::{
    history,
    reply::{failure, ReplyKind, ServiceResult},
    session_catalog::SessionSummary,
};
use serde_json::{json, Value};
use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
};
use tokio::sync::OwnedSemaphorePermit;

/// Find saved native transcripts for the selected project that the service has
/// not already registered. The default project is used if no ID is supplied.
/// Returns newest results up to the caller limit and the native discovery budget.
pub async fn list_saved_sessions(
    state: &Service,
    project_id: Option<&str>,
    limit: usize,
) -> ServiceResult<Vec<SessionSummary>> {
    if !(1..=history::saved::MAX_DISCOVERY_ENTRIES).contains(&limit) {
        return Err(failure(
            ReplyKind::InvalidInput,
            "saved session limit is outside the native discovery budget",
        ));
    }
    let project = history_project(state, project_id.unwrap_or(&state.default_project_id)).await?;
    let permit = reader_permit(state)?;
    let configured = state.config.session_dir.clone();
    let workspace = project.root;
    let mut sessions = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let root = crate::run_timing::session_root(&workspace, configured)?;
        history::workspace_saved_sessions(&root, &workspace)
    })
    .await
    .map_err(|_| failure(ReplyKind::Unavailable, "saved session discovery failed"))??;
    history_project(state, &project.id).await?;
    let registry = state.registry.read().await;
    sessions.retain(|session| {
        registry.get(&session.summary.id).is_none()
            && registry.deletion(&session.summary.id).is_none()
    });
    sessions.truncate(limit);
    Ok(sessions.into_iter().map(|s| s.summary).collect())
}

/// Local terminal discovery in the configured native journal root. A recorded
/// cwd is display metadata until the user selects that session explicitly.
pub async fn list_local_catalog(
    state: &Service,
    current_project: &str,
) -> ServiceResult<Vec<SessionSummary>> {
    let project = history_project(state, current_project).await?;
    let configured = state.config.session_dir.clone();
    let permit = reader_permit(state)?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let root = crate::run_timing::session_root(&project.root, configured)?;
        history::saved_sessions_in_root(&root)
            .map(|files| files.into_iter().map(|s| s.summary).collect())
    })
    .await
    .map_err(|_| failure(ReplyKind::Unavailable, "catalog worker stopped"))?
}

mod local_index;
pub use local_index::{local_session_index, LocalSessionIndex, LocalSessionSummary};

/// Admit only a directory explicitly selected by a local terminal user. The
/// file and recorded cwd are checked again under normal saved-session admission.
pub async fn open_local_catalog_entry(
    state: &Service,
    id: String,
    cwd: &Path,
    expected_path: Option<&Path>,
) -> ServiceResult<String> {
    let project =
        Project::new(cwd).map_err(|e| failure(ReplyKind::InvalidInput, &e.to_string()))?;
    if project.id != state.default_project_id && state.local_host_socket.is_some() {
        return Err(failure(
            ReplyKind::AccessDenied,
            "shared Host controls workspace admission",
        ));
    }
    state
        .check_startup_project(&project)
        .map_err(|e| failure(ReplyKind::AccessDenied, &e))?;
    let (actual, _) = resolve(state, &project, &id).await?;
    if let Some(path) = expected_path {
        if path
            .canonicalize()
            .map_err(|e| failure(ReplyKind::InvalidInput, &e.to_string()))?
            != actual
        {
            return Err(failure(
                ReplyKind::Conflict,
                "requested file and resolved native transcript differ",
            ));
        }
    }
    {
        let mut projects = state.projects.write().await;
        if !projects.entries.iter().any(|p| p.id == project.id) {
            projects.entries.push(project.clone());
        }
    }
    let (kind, reply) = open_saved_session(state, id.clone(), Some(&project.id)).await;
    if kind == ReplyKind::Success || kind == ReplyKind::Created {
        Ok(id)
    } else {
        Err((kind, reply))
    }
}

/// Ask the local native executable to validate and publish a user-selected
/// file. It returns the ID for `open_saved_session` to admit and restore.
/// The caller must have local filesystem authority over the specified path.
pub async fn import_saved_session(state: &Service, path: &Path) -> ServiceResult<String> {
    import_into_project(state, path, None).await
}

pub async fn import_into_project(
    state: &Service,
    path: &Path,
    project: Option<&str>,
) -> ServiceResult<String> {
    let mut args = vec![
        OsStr::new("session"),
        OsStr::new("import"),
        path.as_os_str(),
    ];
    if let Some(dir) = &state.config.session_dir {
        args.extend([OsStr::new("--session-dir"), dir.as_os_str()]);
    }
    let response = native_workspace_command(state, &args, project).await?;
    let id = response["sessionId"]
        .as_str()
        .filter(|id| uuid::Uuid::parse_str(id).is_ok_and(|uuid| uuid.to_string() == *id))
        .ok_or_else(|| {
            failure(
                ReplyKind::Unavailable,
                "native session import omitted its session ID",
            )
        })?;
    Ok(id.to_owned())
}

/// Update the local agent's native trust store for this workspace. Network
/// adapters must only use this with the authority of the local workspace owner.
pub async fn set_workspace_trust(state: &Service, value: Option<bool>) -> ServiceResult<()> {
    set_project_trust(state, value, None).await
}

pub async fn set_project_trust(
    state: &Service,
    value: Option<bool>,
    project: Option<&str>,
) -> ServiceResult<()> {
    let decision = match value {
        Some(true) => "yes",
        Some(false) => "no",
        None => "clear",
    };
    let result =
        native_workspace_command(state, &[OsStr::new("trust"), OsStr::new(decision)], project)
            .await?;
    if result.get("trusted") != Some(&json!(value)) {
        return Err(failure(
            ReplyKind::Unavailable,
            "invalid native trust receipt",
        ));
    }
    Ok(())
}

async fn native_workspace_command(
    state: &Service,
    args: &[&OsStr],
    project: Option<&str>,
) -> ServiceResult<Value> {
    let project = history_project(state, project.unwrap_or(&state.default_project_id)).await?;
    let permit = reader_permit(state)?;
    let mut command = tokio::process::Command::new(&state.config.rpi_bin);
    command
        .current_dir(&project.root)
        .args(args)
        .stdin(std::process::Stdio::null());
    // Once spawned, let the native repository finish publishing or roll back,
    // even if its caller leaves the screen before the child returns.
    let output = tokio::spawn(async move {
        let _permit = permit;
        command.output().await
    })
    .await
    .map_err(|_| {
        failure(
            ReplyKind::Unavailable,
            "native workspace command worker stopped",
        )
    })?
    .map_err(|error| failure(ReplyKind::HostUnavailable, &error.to_string()))?;
    if !output.status.success() {
        let error = String::from_utf8_lossy(&output.stderr);
        return Err(failure(ReplyKind::InvalidInput, error.trim()));
    }
    serde_json::from_slice(&output.stdout).map_err(|_| {
        failure(
            ReplyKind::Unavailable,
            "invalid native workspace command response",
        )
    })
}

/// Open a remembered or native saved session in the selected project. For a
/// newly discovered transcript, publication follows a successful exact-file
/// native restore under the ordinary session lifecycle lock.
pub async fn open_saved_session(
    state: &Service,
    id: String,
    project_id: Option<&str>,
) -> (ReplyKind, Value) {
    let project_id = project_id.unwrap_or(&state.default_project_id).to_owned();
    open_session_admitted(state, id, Some(project_id), None).await
}

/// Restore the exact file selected by the local launcher in its current workspace.
/// Re-check its canonical root, header identity and recorded cwd under session admission.
/// Shared Hosts own their selection and cannot use this local-path entry point.
pub async fn open_local_session_file(
    state: &Service,
    id: String,
    path: PathBuf,
) -> ServiceResult<String> {
    if state.local_host_socket.is_some() || !path.is_absolute() {
        return Err(failure(
            ReplyKind::InvalidInput,
            "exact-file restore requires a local absolute path",
        ));
    }
    let (kind, reply) = open_session_admitted(
        state,
        id.clone(),
        Some(state.default_project_id.clone()),
        Some(path),
    )
    .await;
    if kind == ReplyKind::Success {
        Ok(id)
    } else {
        Err((kind, reply))
    }
}

pub(super) async fn history_project(state: &Service, project_id: &str) -> ServiceResult<Project> {
    if state.is_closing() {
        return Err(session_start_unavailable());
    }
    let project = project_by_id(state, project_id).await?;
    if project.archived {
        return Err(failure(ReplyKind::NotFound, "project is not available"));
    }
    Ok(project)
}

pub(super) fn not_found() -> crate::reply::ServiceError {
    failure(ReplyKind::NotFound, "no saved session in this project")
}

fn reader_permit(state: &Service) -> ServiceResult<OwnedSemaphorePermit> {
    state
        .saved_session_workers
        .clone()
        .try_acquire_owned()
        .map_err(|_| failure(ReplyKind::Conflict, "saved session reader is busy"))
}

/// Resolve a UUID within the configured native root, then authorize it from its
/// recorded native cwd before passing the exact canonical file to the host.
pub(super) async fn resolve(
    state: &Service,
    project: &Project,
    id: &str,
) -> ServiceResult<(PathBuf, u64)> {
    resolve_path(state, project, id, None).await
}

pub(super) async fn resolve_path(
    state: &Service,
    project: &Project,
    id: &str,
    exact: Option<PathBuf>,
) -> ServiceResult<(PathBuf, u64)> {
    if !uuid::Uuid::parse_str(id).is_ok_and(|uuid| uuid.to_string() == id) {
        return Err(failure(
            ReplyKind::InvalidInput,
            "saved session ID must be a canonical UUID",
        ));
    }
    let permit = reader_permit(state)?;
    let configured = state.config.session_dir.clone();
    let workspace = project.root.clone();
    let id = id.to_owned();
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let root = crate::run_timing::session_root(&workspace, configured)?;
        let root = match std::fs::canonicalize(root) {
            Ok(root) => root,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Err(not_found()),
            Err(error) => return Err(failure(ReplyKind::Unavailable, &error.to_string())),
        };
        let path = match exact {
            Some(path) => path,
            None => {
                history::find_saved_session(&root, &id).map_err(|error| match error.as_str() {
                    "unknown sessionId: no saved native session" => not_found(),
                    "multiple saved files for sessionId" => failure(ReplyKind::Conflict, &error),
                    _ => failure(ReplyKind::Unavailable, &error),
                })?
            }
        };
        let path = std::fs::canonicalize(path)
            .map_err(|error| failure(ReplyKind::Unavailable, &error.to_string()))?;
        if !path.starts_with(&root) {
            return Err(failure(
                ReplyKind::AccessDenied,
                "saved session escaped native session root",
            ));
        }
        if !path.is_file() {
            return Err(not_found());
        }
        let session =
            history::saved_workspace_summary(&path, &id, &workspace)?.ok_or_else(not_found)?;
        Ok((
            path,
            u64::try_from(session.created_at_ms).unwrap_or_default(),
        ))
    })
    .await
    .map_err(|_| failure(ReplyKind::Unavailable, "saved session lookup failed"))?
}

#[cfg(test)]
mod tests;
