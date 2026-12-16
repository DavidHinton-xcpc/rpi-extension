//! Detached checkouts are retained for inspection. Only the native FileIO
//! handler can change files on behalf of a writer. No shell is exposed.
use rpi_extcore::{
    process::background_command,
    workspace::{self, Project},
};
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::io::AsyncReadExt;
use uuid::Uuid;

#[cfg(unix)]
pub(crate) mod files;

#[derive(Clone)]
pub struct Checkout {
    pub root: PathBuf,
    pub paths: BTreeSet<String>,
}

pub fn validate(path: &str) -> Result<(), String> {
    if path.len() > 512
        || path.contains(['\\', ':'])
        || path.chars().any(char::is_control)
        || path.split('/').any(|part| {
            let name = part.to_ascii_lowercase();
            matches!(
                name.as_str(),
                "" | "."
                    | ".."
                    | ".git"
                    | ".rpi"
                    | ".deploy"
                    | "node_modules"
                    | "target"
                    | ".gitmodules"
                    | ".gitattributes"
                    | ".gitignore"
            ) || name.starts_with(".env")
        })
    {
        return Err("expected a safe, repository-relative text file path".into());
    }
    Ok(())
}

pub fn write_paths(list: &Value) -> Result<BTreeSet<String>, String> {
    if !cfg!(unix) {
        return Err("scoped writes require a Unix host".into());
    }
    let list = list
        .as_array()
        .filter(|v| (1..=16).contains(&v.len()))
        .ok_or("write scope must name 1 to 16 files")?;
    let mut paths = BTreeSet::new();
    for value in list {
        let path = value.as_str().ok_or("write scope must contain strings")?;
        validate(path)?;
        if !paths.insert(path.to_owned()) {
            return Err("duplicate write path".into());
        }
    }
    Ok(paths)
}

impl Checkout {
    pub fn plan(id: Uuid, args: &Value) -> Result<Option<Self>, String> {
        let Some(list) = args.get("writePaths") else {
            return Ok(None);
        };
        let paths = write_paths(list)?;
        Ok(Some(Self {
            root: crate::saved::checkout_path(id)?,
            paths,
        }))
    }

    pub async fn prepare(&self, parent: &Path, saved_base: Option<&str>) -> Result<String, String> {
        // Do not let ambient Git routing redirect the checkout or its index.
        if [
            "GIT_DIR",
            "GIT_WORK_TREE",
            "GIT_INDEX_FILE",
            "GIT_COMMON_DIR",
            "GIT_OBJECT_DIRECTORY",
            "GIT_NAMESPACE",
        ]
        .iter()
        .any(|key| std::env::var_os(key).is_some())
        {
            return Err("remove repository overrides before starting worktree workers".into());
        }
        let project = Project::new(parent).map_err(|_| "invalid project")?;
        let top = git(parent, &["rev-parse", "--show-toplevel"]).await?;
        if Path::new(&top).canonicalize().ok().as_ref() != Some(&project.root)
            || self.root.starts_with(&project.root)
        {
            return Err("use the repository root with a separate agent directory".into());
        }
        let base = if let Some(base) = saved_base {
            base.to_string()
        } else {
            let base = git(parent, &["rev-parse", "--verify", "HEAD^{commit}"]).await?;
            self.create_at(&project, &base).await?;
            return Ok(base);
        };
        self.check(&project, &base).await?;
        Ok(base)
    }

    pub async fn create_at(&self, parent: &Project, base: &str) -> Result<(), String> {
        if self.root.try_exists().map_err(|e| e.to_string())? {
            return Err("worktree destination exists, inspect it before proceeding".into());
        }
        let dest = self.root.to_str().ok_or("worktree path must be UTF-8")?;
        git(
            &parent.root,
            &["worktree", "add", "--quiet", "--detach", "--", dest, base],
        )
        .await?;
        self.check(parent, base).await
    }

    pub async fn check(&self, parent: &Project, base: &str) -> Result<(), String> {
        if self.root.canonicalize().ok().as_ref() != Some(&self.root)
            || !workspace::worktrees(parent).await.contains(&self.root)
        {
            return Err("worker checkout is missing or belongs to a different repository".into());
        }
        // A stale worktree registration can survive replacement of its .git file.
        let common = |path: &Path, dir: String| {
            path.join(dir)
                .canonicalize()
                .map_err(|_| "invalid common Git directory")
        };
        let parent_dir = git(&parent.root, &["rev-parse", "--git-common-dir"]).await?;
        let worker_dir = git(&self.root, &["rev-parse", "--git-common-dir"]).await?;
        let top = git(&self.root, &["rev-parse", "--show-toplevel"]).await?;
        if common(&parent.root, parent_dir)? != common(&self.root, worker_dir)?
            || Path::new(&top).canonicalize().ok().as_ref() != Some(&self.root)
        {
            return Err("worker checkout does not match the parent repository".into());
        }
        if git(&self.root, &["rev-parse", "--verify", "HEAD"]).await? != base
            || git(&self.root, &["rev-parse", "--abbrev-ref", "HEAD"]).await? != "HEAD"
        {
            return Err("worker checkout changed branch or base commit".into());
        }
        Ok(())
    }

    #[cfg(unix)]
    pub async fn configure(&self, host: &rpi_extcore::host::HostSession) -> Result<(), String> {
        use rpi_extcore::file_io::FileIOCapabilities;
        let handler = files::Files::open(self)?;
        host.configure_file_io(
            FileIOCapabilities {
                read_text: true,
                write_text: true,
            },
            std::sync::Arc::new(handler),
        )
        .await
    }
    #[cfg(not(unix))]
    pub async fn configure(&self, _: &rpi_extcore::host::HostSession) -> Result<(), String> {
        Err("worktree writes require a Unix host".into())
    }

    pub async fn review(&self, path: Option<&str>, base: &str) -> Result<Value, String> {
        let project = Project::new(&self.root).map_err(|_| "checkout unavailable")?;
        let mut result = json!({"worktree":self.root,"base":base});
        // Ignored, untracked outputs would otherwise disappear from Git status.
        let mut args = vec![
            "ls-files",
            "--others",
            "--ignored",
            "--exclude-standard",
            "-z",
            "--",
        ];
        args.extend(self.paths.iter().map(String::as_str));
        let ignored = git(&self.root, &args).await?;
        let ignored: Vec<_> = ignored
            .split_terminator('\0')
            .filter(|p| self.paths.contains(*p))
            .collect();
        result["ignored"] = json!(ignored);
        if let Some(path) = path {
            if !self.paths.contains(path) {
                return Err("select a file from writePaths".into());
            }
            if ignored.contains(&path) {
                return Err(
                    "Git ignores this output, inspect the retained worktree directly".into(),
                );
            }
            let diff = workspace::diff(&project, path, false)
                .await
                .map_err(|_| "cannot read worktree diff")?;
            let patch = diff["patch"].as_str().ok_or("missing patch")?;
            let mut end = patch.len().min(32768);
            while !patch.is_char_boundary(end) {
                end -= 1;
            }
            result["path"] = json!(path);
            result["patch"] = json!(&patch[..end]);
            result["truncated"] = json!(end < patch.len());
        } else {
            let status = workspace::status(&project)
                .await
                .map_err(|_| "cannot read worktree status")?;
            let files = status["files"]
                .as_array()
                .ok_or("missing worktree status")?;
            result["files"] = json!(files
                .iter()
                .filter(|entry| entry["path"]
                    .as_str()
                    .is_some_and(|p| self.paths.contains(p)))
                .collect::<Vec<_>>());
            result["otherChanges"] =
                json!(files.len() - result["files"].as_array().map_or(0, Vec::len));
        }
        Ok(result)
    }
}

async fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    let mut child = background_command("git")
        .current_dir(root)
        .args([
            "--no-pager",
            "--literal-pathspecs",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|_| "cannot start Git")?;
    let mut stdout = child.stdout.take().ok_or("missing Git output")?.take(16385);
    let mut output = Vec::new();
    let result = tokio::time::timeout(Duration::from_secs(30), async {
        stdout.read_to_end(&mut output).await?;
        if output.len() > 16384 {
            return Err(std::io::Error::other("oversized Git output"));
        }
        child.wait().await
    })
    .await;
    match result {
        Ok(Ok(status)) if status.success() => {
            if output.last() == Some(&b'\n') {
                output.pop();
            }
            String::from_utf8(output).map_err(|_| "Git output must be UTF-8".into())
        }
        Ok(Ok(_)) => Err("Git worktree operation failed, check the repository and HEAD".into()),
        _ => {
            let _ = child.kill().await;
            Err("Git worktree operation timed out or exceeded output limits".into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn file_names_must_be_portable_and_project_relative() {
        for path in [
            "",
            "/tmp/file",
            "a/../b",
            "a//b",
            "a/./b",
            "a/",
            "C:\\x",
            ".GIT/config",
            ".rpi/settings",
            "lib/.env.test",
            "x\ny",
        ] {
            assert!(validate(path).is_err(), "{path:?}");
        }
        assert!(validate("src/项目 name.rs").is_ok());
    }
}
