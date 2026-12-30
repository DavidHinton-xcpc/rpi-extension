//! Automatic shared-Host transport pooling for ordinary RPC sessions.
//!
//! Instead of spawning one `rpi --mode rpc` OS process per Web/TUI session,
//! sessions without custom process-level startup flags attach to a
//! per-workspace local Host daemon. Each workspace keeps its own daemon (and
//! process `cwd`), so plugins observing `std::env::current_dir()` still see
//! their exact project root, while 100 sessions in a project share one binary
//! mapping, extension image, and allocator heap.
//!
//! Any unsupported startup option, explicit opt-out, or daemon error falls
//! back to the original stdio child without changing behavior.

#![cfg(unix)]

use super::{HostSession, NativeLaunch, NativeStartupOptions, SessionOptions};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};
use tokio::net::UnixStream;

fn failure_backoff() -> &'static Mutex<HashMap<String, Instant>> {
    static BACKOFF: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    BACKOFF.get_or_init(|| Mutex::new(HashMap::new()))
}

fn in_backoff(area: &str) -> bool {
    let mut map = failure_backoff().lock().unwrap_or_else(|e| e.into_inner());
    if map.len() > 256 {
        map.clear();
    }
    map.get(area).is_some_and(|until| *until > Instant::now())
}

fn record_failure_for(area: &str, secs: u64) {
    let mut map = failure_backoff().lock().unwrap_or_else(|e| e.into_inner());
    if map.len() > 256 {
        map.clear();
    }
    map.insert(area.to_owned(), Instant::now() + Duration::from_secs(secs));
}

fn record_failure(area: &str) {
    let mut map = failure_backoff().lock().unwrap_or_else(|e| e.into_inner());
    if map.len() > 256 {
        map.clear();
    }
    map.insert(area.to_owned(), Instant::now() + Duration::from_secs(60));
}

fn clear_failure(area: &str) {
    let mut map = failure_backoff().lock().unwrap_or_else(|e| e.into_inner());
    map.remove(area);
}

/// Return `Some(Ok(session))` on success, `Some(Err(error))` for an authoritative
/// session-specific startup rejection, or `None` to use the stdio child path.
fn debug_log(msg: impl FnOnce() -> String) {
    if std::env::var_os("RPI_DEBUG_SHARED_POOL").is_some() {
        eprintln!("[shared_pool] {}", msg());
    }
}

pub(crate) async fn try_open(
    options: &SessionOptions,
    fork_cut: Option<(&str, super::ForkPosition)>,
    startup: &NativeStartupOptions,
    launch: &NativeLaunch,
) -> Option<Result<std::sync::Arc<HostSession>, String>> {
    if !eligible(options, startup, launch) {
        debug_log(|| "ineligible startup".to_owned());
        return None;
    }
    let workspace = match std::fs::canonicalize(&options.project) {
        Ok(path) if path.is_absolute() && path.is_dir() => path,
        _ => return None,
    };
    let area = workspace_area(&workspace);
    if in_backoff(&area) {
        debug_log(|| format!("in backoff for area {area}"));
        return None;
    }
    let socket = match daemon_socket(&area, &options.executable, &workspace).await {
        Some(socket) => socket,
        None => {
            debug_log(|| format!("daemon_socket failed for area {area}"));
            record_failure_for(&area, 5);
            return None;
        }
    };
    let session_root = resolve_session_root(&workspace, options.session_dir.as_ref());
    let mut socket_options = options.clone();
    socket_options.session_dir = Some(session_root.clone());
    let fork_entry = fork_cut.map(|(entry, _)| entry);
    let fork_at = match fork_cut.map(|(_, position)| position) {
        Some(super::ForkPosition::At) => Some(true),
        Some(super::ForkPosition::Before) => Some(false),
        None => None,
    };
    match HostSession::connect_local_socket_params(
        socket_options,
        fork_entry,
        fork_at,
        startup.local_user_shell,
        startup.no_session,
        &socket,
    )
    .await
    {
        Ok(session) => {
            clear_failure(&area);
            Some(Ok(session))
        }
        Err(error) => {
            debug_log(|| format!("connect_local_socket_params failed: {error}"));
            if is_transport_incompatibility(&error) {
                // Capacity cap or daemon-side startup rejection: cool down for
                // 60s before retrying the pool (ordinary stdio still works).
                let short = error.to_lowercase().contains("already owned")
                    || error.to_lowercase().contains("opening request");
                if short {
                    record_failure_for(&area, 2);
                } else {
                    record_failure(&area);
                }
                None
            } else if is_session_specific_error(&error) {
                Some(Err(error))
            } else {
                // Handshake/transport/format mismatch: fall back to stdio now
                // and apply a short cooldown so repeated handshakes don't stall.
                record_failure_for(&area, 3);
                None
            }
        }
    }
}

fn resolve_session_root(workspace: &Path, configured: Option<&PathBuf>) -> PathBuf {
    let selected = configured
        .cloned()
        .or_else(|| {
            // Read native settings.json sessionDir if present (same default
            // order as native `configured_session_dir`).
            agent_root().and_then(|root| {
                let bytes = std::fs::read(root.join("settings.json")).ok()?;
                let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
                value.get("sessionDir")?.as_str().map(PathBuf::from)
            })
        })
        .or_else(|| std::env::var_os("RPI_CODING_AGENT_SESSION_DIR").map(PathBuf::from))
        .unwrap_or_else(|| workspace.join(".rpi/sessions"));
    if selected.is_absolute() {
        selected
    } else {
        workspace.join(selected)
    }
}

fn is_transport_incompatibility(error: &str) -> bool {
    let lower = error.to_lowercase();
    [
        "is full",
        "maxagents",
        "unsupported",
        "unknown field",
        "denied permission",
        "not advertise protocol",
        "socket peer",
        "private directory",
        "opening reply did not identify",
        "unavailable",
        "timed out",
        "did not open",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

fn is_session_specific_error(error: &str) -> bool {
    let lower = error.to_lowercase();
    lower.contains("session")
        && (lower.contains("not found") || lower.contains("not found") || lower.contains("invalid"))
        || lower.contains("writer lease")
        || lower.contains("fork")
}

/// Cheap structural check that `executable` is the native `rpi` binary rather
/// than a test fixture shell script or wrapper. Shell scripts and custom
/// launchers do not understand the internal `__rpi_local_host` daemon command
/// and must stay on the stdio launch path.
fn looks_like_native_rpi(executable: &Path) -> bool {
    let resolved = if executable.components().count() == 1 && !executable.as_os_str().is_empty() {
        // Bare executable name: resolve via PATH.
        std::env::var_os("PATH").and_then(|paths| {
            std::env::split_paths(&paths)
                .map(|dir| dir.join(executable))
                .find(|p| p.is_file())
        })
    } else {
        Some(executable.to_path_buf())
    };
    let Some(path) = resolved else { return false };
    let Ok(meta) = std::fs::metadata(&path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    let mut magic = [0u8; 4];
    use std::io::Read;
    if std::fs::File::open(&path)
        .and_then(|mut f| f.read_exact(&mut magic))
        .is_err()
    {
        return false;
    }
    magic == [0x7f, b'E', b'L', b'F']
}

fn eligible(
    options: &SessionOptions,
    startup: &NativeStartupOptions,
    launch: &NativeLaunch,
) -> bool {
    if !looks_like_native_rpi(&options.executable) {
        return false;
    }
    // Fork candidates manage their own destination identity and lifecycle;
    // keep their launch on the ordinary stdio child so cut validation,
    // readback and cleanup stay exactly as before.
    if options.fork_source.is_some() {
        debug_log(|| "fork candidate opted out to preserve lifecycle semantics".to_owned());
        return false;
    }
    if std::env::var_os("RPI_SHARED_HOST").as_deref() == Some(std::ffi::OsStr::new("0"))
        || std::env::var_os("RPI_DISABLE_SHARED_HOST").is_some()
    {
        return false;
    }
    let mut probe = startup.clone();
    probe.local_user_shell = false;
    probe.permission_gate = false;
    probe.bypass = false;
    // Ephemeral `--no-session` sessions must stay non-persistent; keep them on
    // the ordinary private stdio child so zero transcript files are created.
    if startup.no_session {
        debug_log(|| "no_session opted out to preserve non-persistence".to_owned());
        return false;
    }
    probe.no_session = false;
    probe.native_durable = if probe.native_durable == Some(true) {
        None
    } else {
        probe.native_durable
    };
    // stderr on a shared daemon is service-owned, not child-pipe-owned.
    probe.suppress_child_stderr = false;
    let default = NativeStartupOptions {
        local_user_shell: false,
        permission_gate: false,
        bypass: false,
        ..Default::default()
    };
    if probe != default {
        debug_log(|| format!("startup mismatch: {probe:?}"));
        return false;
    }
    if *launch != NativeLaunch::default() {
        debug_log(|| format!("launch mismatch: {launch:?}"));
        return false;
    }
    if matches!(
        options.resources,
        Some(crate::resources::ResourceStartup::Transition(_))
    ) {
        return false;
    }
    true
}

fn workspace_area(workspace: &Path) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(workspace.as_os_str().as_encoded_bytes());
    hasher.update(b"\0");
    if let Some(agent) = agent_root().and_then(|p| p.canonicalize().ok()) {
        hasher.update(agent.as_os_str().as_encoded_bytes());
    }
    let digest = hasher.finalize();
    let mut name = String::from("w-");
    for byte in &digest[..15] {
        name.push_str(&format!("{byte:02x}"));
    }
    name
}

fn agent_root() -> Option<PathBuf> {
    std::env::var_os("RPI_CODING_AGENT_DIR")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("USERPROFILE")
                .or_else(|| std::env::var_os("HOME"))
                .map(|h| PathBuf::from(h).join(".rpi/agent"))
        })
}

fn area_directory(area: &str) -> Option<PathBuf> {
    Some(
        agent_root()?
            .join("local-host-v1")
            .join(format!("area-{area}")),
    )
}

fn socket_path_for(directory: &Path) -> Option<PathBuf> {
    let local = directory.join("rpc.sock");
    // Must use the EXACT same length rule as native `local_host::socket_path`
    // (OS `sun_path` capacity check, ~107 bytes), not a looser bound, or the
    // client would probe `/tmp/rpi-host-<uid>` while the daemon binds `area/rpc.sock`.
    if std::os::unix::net::SocketAddr::from_pathname(&local).is_ok() {
        return Some(local);
    }
    let uid = nix::unistd::geteuid().as_raw();
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(directory.as_os_str().as_encoded_bytes());
    let mut hex = String::new();
    for byte in &digest[..16] {
        hex.push_str(&format!("{byte:02x}"));
    }
    Some(PathBuf::from(format!("/tmp/rpi-host-{uid}/{hex}.sock")))
}

async fn daemon_socket(area: &str, executable: &Path, workspace: &Path) -> Option<PathBuf> {
    let directory = area_directory(area)?;
    let socket = socket_path_for(&directory)?;
    match UnixStream::connect(&socket).await {
        Ok(stream) => {
            drop(stream);
            return Some(socket);
        }
        Err(_) if socket.exists() => {
            // Stale socket file from a crashed daemon. The native daemon itself
            // removes stale socket files at bind time, so no manual unlink needed.
        }
        Err(_) => {}
    }
    ensure_private_dir(&directory)?;
    if let Some(parent) = socket.parent() {
        if parent != directory {
            ensure_private_dir(parent)?;
        }
    }
    let cwd = workspace.to_path_buf();
    let area_owned = area.to_owned();
    let exe_owned = executable.to_path_buf();
    let spawned = tokio::task::spawn_blocking(move || {
        let mut cmd = std::process::Command::new(exe_owned);
        cmd.arg("__rpi_local_host")
            .arg(area_owned)
            .current_dir(&cwd)
            .env("RPI_RPC_EXECUTION_LIFECYCLE", "correlated-v1")
            // The owning Service already runs its own idle reaper; avoid an
            // earlier 900s daemon-side disconnect on a pooled session.
            .env("RPI_HOST_IDLE_TIMEOUT_SECONDS", "0")
            .env("MIMALLOC_PURGE_DELAY", "0")
            .env("MIMALLOC_PAGE_FULL_RETAIN", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        cmd.spawn()
    })
    .await;
    let mut child = match spawned {
        Ok(Ok(child)) => child,
        _ => return None,
    };
    let deadline = tokio::time::Instant::now() + Duration::from_secs(6);
    loop {
        if let Ok(stream) = UnixStream::connect(&socket).await {
            drop(stream);
            // The daemon keeps running after the connect probe; reap it in the
            // background so a losing contender never becomes a zombie.
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            return Some(socket);
        }
        // A binary that is not the native rpi host (test mocks, wrappers) exits
        // without binding a socket. Fall back immediately instead of stalling
        // the session on the full probe deadline.
        if child.try_wait().ok().flatten().is_some() {
            debug_log(|| "daemon process exited before binding its socket".to_owned());
            record_failure_for(&area, 5);
            return None;
        }
        if tokio::time::Instant::now() >= deadline {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            return None;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn ensure_private_dir(path: &Path) -> Option<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(path).ok()?;
    // The native daemon's `ensure_private_directory` checks every ancestor
    // directory it creates under the agent home (`local-host-v1` and the area
    // directory) for mode 0700. Apply 0700 to each component from the agent
    // root (exclusive) down to `path` so a default-umask 0755 parent cannot
    // cause daemon startup to fail closed.
    let agent_base = agent_root();
    let mut chain = Vec::new();
    let mut cur = Some(path);
    while let Some(p) = cur {
        chain.push(p.to_path_buf());
        if agent_base.as_deref() == Some(p) {
            break;
        }
        if agent_base.is_some() && !p.starts_with(agent_base.as_ref().unwrap()) {
            break;
        }
        cur = p.parent();
    }
    for dir in chain.iter().rev() {
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).ok()?;
    Some(())
}
