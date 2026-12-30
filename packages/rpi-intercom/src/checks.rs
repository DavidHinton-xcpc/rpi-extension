//! Operator-defined checks. Never read executable definitions from the checkout,
//! a checkpoint, model arguments or room messages.
use rpi_plugin_sdk::process::ProcessTree;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};
use tokio::io::AsyncReadExt;

const MAX_LOG: usize = 8192;
const CONFIG: &str = "RPI_INTERCOM_CHECKS";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    project: PathBuf,
    checks: Vec<Check>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Check {
    pub name: String,
    program: PathBuf,
    #[serde(default)]
    args: Vec<String>,
    timeout_seconds: u64,
}

pub struct Catalog(Result<Option<Config>, &'static str>);

impl Catalog {
    pub fn load() -> Self {
        Self(match std::env::var(CONFIG) {
            Ok(input) => Self::parse(&input).map(Some),
            Err(std::env::VarError::NotPresent) => Ok(None),
            Err(_) => Err("RPI_INTERCOM_CHECKS must be UTF-8"),
        })
    }

    fn parse(input: &str) -> Result<Config, &'static str> {
        if input.len() > 32768 {
            return Err("RPI_INTERCOM_CHECKS exceeds 32 KiB");
        }
        let mut config: Config =
            serde_json::from_str(input).map_err(|_| "invalid RPI_INTERCOM_CHECKS JSON")?;
        if !config.project.is_absolute()
            || !config.project.is_dir()
            || !(1..=16).contains(&config.checks.len())
        {
            return Err("checks require one absolute project directory and 1 to 16 definitions");
        }
        config.project = config
            .project
            .canonicalize()
            .map_err(|_| "cannot resolve checks project")?;
        for (index, check) in config.checks.iter().enumerate() {
            if !(1..=48).contains(&check.name.len())
                || !check
                    .name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
                || config.checks[..index].iter().any(|c| c.name == check.name)
                || !check.program.is_absolute()
                || !check.program.is_file()
                || check.args.len() > 64
                || check.args.iter().any(|s| s.contains('\0'))
                || !(1..=1800).contains(&check.timeout_seconds)
            {
                return Err("invalid or duplicate check definition in RPI_INTERCOM_CHECKS");
            }
        }
        Ok(config)
    }

    // This catalog is frozen at registration. Project and permission checks
    // still belong to the individual invocation, including in shared hosts.
    pub fn configured(&self) -> bool {
        matches!(self.0, Ok(Some(_)))
    }

    fn for_project(&self, project: &Path) -> Result<&[Check], &'static str> {
        let config = self
            .0
            .as_ref()
            .map_err(|e| *e)?
            .as_ref()
            .ok_or("checks disabled, set RPI_INTERCOM_CHECKS before launch")?;
        if project.canonicalize().ok().as_ref() != Some(&config.project) {
            return Err("checks are not configured for this project");
        }
        Ok(&config.checks)
    }

    pub fn list(&self, project: &Path) -> Value {
        match self.for_project(project) {
            Ok(checks) => {
                json!({"available":checks.iter().map(|c|json!({"name":c.name,"timeoutSeconds":c.timeout_seconds})).collect::<Vec<_>>()})
            }
            Err(reason) => json!({"available":[],"reason":reason}),
        }
    }

    pub fn select(&self, project: &Path, name: &str) -> Result<Check, String> {
        self.for_project(project)?
            .iter()
            .find(|c| c.name == name)
            .cloned()
            .ok_or_else(|| "unknown project check".into())
    }
}

// All return paths, including dropped tool receipts and worker shutdown, own
// the same process group. Reap the leader even if a descendant holds a pipe.
struct Running {
    child: Child,
    tree: Option<ProcessTree>,
}
impl Drop for Running {
    fn drop(&mut self) {
        if let Some(tree) = self.tree.take() {
            tree.kill();
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[derive(Default)]
struct Tail {
    bytes: VecDeque<u8>,
    total: u64,
}
impl Tail {
    fn append(&mut self, bytes: &[u8]) {
        self.total = self.total.saturating_add(bytes.len() as u64);
        let keep = &bytes[bytes.len().saturating_sub(MAX_LOG)..];
        self.bytes
            .drain(..(self.bytes.len() + keep.len()).saturating_sub(MAX_LOG));
        self.bytes.extend(keep);
    }
    fn output(mut self) -> Value {
        let text: String = String::from_utf8_lossy(self.bytes.make_contiguous())
            .chars()
            .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
            .collect();
        let mut start = text.len().saturating_sub(MAX_LOG);
        while !text.is_char_boundary(start) {
            start += 1;
        }
        json!({"text":&text[start..],"bytes":self.total,"truncated":self.total>MAX_LOG as u64 || start>0})
    }
}

impl Check {
    pub async fn run(&self, root: &Path) -> Result<Value, String> {
        let started = Instant::now();
        let mut cmd = Command::new(&self.program);
        cmd.args(&self.args)
            .current_dir(root)
            .env_clear()
            .env("CI", "1")
            .env("NO_COLOR", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        // Preserve developer toolchains and the machine's selected scratch/cache roots.
        for key in [
            "HOME",
            "PATH",
            "LANG",
            "LC_ALL",
            "TMPDIR",
            "TEMP",
            "TMP",
            "CARGO_HOME",
            "RUSTUP_HOME",
            "GRADLE_USER_HOME",
        ] {
            if let Some(value) = std::env::var_os(key) {
                cmd.env(key, value);
            }
        }
        ProcessTree::prepare(&mut cmd);
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("could not start check: {e}"))?;
        let tree = match ProcessTree::attach(&child) {
            Ok(tree) => tree,
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(e);
            }
        };
        let mut running = Running {
            child,
            tree: Some(tree),
        };
        let mut stdout = tokio::process::ChildStdout::from_std(
            running.child.stdout.take().ok_or("check stdout missing")?,
        )
        .map_err(|_| "cannot capture check stdout")?;
        let mut stderr = tokio::process::ChildStderr::from_std(
            running.child.stderr.take().ok_or("check stderr missing")?,
        )
        .map_err(|_| "cannot capture check stderr")?;
        let (mut out, mut err) = (Tail::default(), Tail::default());
        let (mut a, mut b) = ([0; 4096], [0; 4096]);
        let (mut out_open, mut err_open) = (true, true);
        let deadline = tokio::time::sleep(Duration::from_secs(self.timeout_seconds));
        tokio::pin!(deadline);
        let mut poll = tokio::time::interval(Duration::from_millis(25));
        let mut exit = None;
        let mut draining = None;
        let timed_out = loop {
            if exit.is_some() && !out_open && !err_open {
                break false;
            }
            tokio::select! {
                _ = &mut deadline, if exit.is_none() => break true,
                _ = poll.tick() => {
                    if let Some(end) = draining {
                        if Instant::now() >= end { break false; }
                    } else if let Some(status) = running.child.try_wait().map_err(|_| "failed to wait for check")? {
                        exit = Some(status);
                        if let Some(tree) = running.tree.take() { tree.kill(); }
                        draining = Some(Instant::now() + Duration::from_millis(250));
                    }
                }
                n = stdout.read(&mut a), if out_open => {
                    let n = n.map_err(|_| "check stdout read failed")?;
                    out_open = n != 0;
                    out.append(&a[..n]);
                }
                n = stderr.read(&mut b), if err_open => {
                    let n = n.map_err(|_| "check stderr read failed")?;
                    err_open = n != 0;
                    err.append(&b[..n]);
                }
            }
        };
        drop(running);
        let passed = exit.is_some_and(|s| s.success());
        Ok(
            json!({"name":self.name,"status":if timed_out {"timeout"}else if passed {"passed"}else{"failed"},
            "passed":passed,"exitCode":exit.and_then(|s|s.code()),"durationMs":started.elapsed().as_millis(),
            "stdout":out.output(),"stderr":err.output(),"incompleteOutput":out_open || err_open}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_is_opt_in_project_scoped_and_does_not_expose_argv() {
        let project = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let config = json!({"project":project.path(),"checks":[{
            "name":"unit", "program":std::env::current_exe().unwrap(),"args":["fixture-arg"],"timeoutSeconds":4
        }]});
        let catalog = Catalog(Catalog::parse(&config.to_string()).map(Some));
        assert!(catalog.configured());
        assert!(!Catalog(Ok(None)).configured());
        assert!(!Catalog(Err("invalid")).configured());
        assert!(catalog.select(project.path(), "unit").is_ok());
        assert!(catalog.select(other.path(), "unit").is_err());
        assert!(catalog.select(project.path(), "arbitrary").is_err());
        assert!(Catalog(Ok(None)).select(project.path(), "unit").is_err());
        assert_eq!(
            catalog.list(project.path()),
            json!({"available":[{"name":"unit","timeoutSeconds":4}]})
        );
    }

    #[test]
    fn invalid_definitions_disable_the_entire_catalog() {
        let root = tempfile::tempdir().unwrap();
        let valid =
            json!({"name":"unit","program":std::env::current_exe().unwrap(),"timeoutSeconds":4});
        let invalid = |item: Value| {
            Catalog::parse(&json!({"project":root.path(),"checks":[valid,item]}).to_string())
                .is_err()
        };
        assert!(invalid(valid.clone()));
        for (key, value) in [
            ("program", json!("relative")),
            ("timeoutSeconds", json!(0)),
            ("timeoutSeconds", json!(1801)),
            ("cwd", json!("..")),
            ("args", json!(["bad\0arg"])),
        ] {
            let mut item = valid.clone();
            item["name"] = json!("build");
            item[key] = value;
            assert!(invalid(item));
        }
    }

    #[test]
    fn tail_is_bounded_even_for_invalid_utf8_and_split_codepoints() {
        let mut log = Tail::default();
        log.append(&[0xff; MAX_LOG + 1]);
        log.append("中文\n".as_bytes());
        let output = log.output();
        let text = output["text"].as_str().unwrap();
        assert!(text.ends_with("中文\n") && text.len() <= MAX_LOG);
        assert_eq!(output["truncated"], true);
        assert_eq!(output["bytes"], MAX_LOG + 8);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn drains_both_pipes_without_blocking_or_unbounded_capture() {
        let root = tempfile::tempdir().unwrap();
        let check=Check{name:"large".into(),program:"/bin/sh".into(),args:vec!["-c".into(),
            "i=0; while [ $i -lt 5000 ]; do echo 'abcdefghijklmnopqrstuvwxyz'; echo 'ABCDEFGHIJKLMNOPQRSTUVWXYZ' >&2; i=$((i+1)); done; echo 'last out'; echo 'last err' >&2".into()],timeout_seconds:10};
        let result = check.run(root.path()).await.unwrap();
        assert_eq!(result["passed"], true);
        for (key, end) in [("stdout", "last out\n"), ("stderr", "last err\n")] {
            assert_eq!(result[key]["truncated"], true);
            assert!(result[key]["text"].as_str().unwrap().ends_with(end));
            assert_eq!(result[key]["text"].as_str().unwrap().len(), MAX_LOG);
        }
    }
}
