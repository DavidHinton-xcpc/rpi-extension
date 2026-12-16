//! Collect only explicitly selected text edits. Preview is read-only. A matching
//! digest materializes a new detached worktree without changing any source.
use crate::{checks::Check, worker::Reservation, worktree::Checkout, Receipt, Team};
use rpi_extcore::workspace::Project;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};
use tokio::sync::watch;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Input {
    worker_id: String,
    expected_turn: u64,
    paths: Vec<String>,
}

struct Source {
    _reservation: Reservation,
    tree: Checkout,
    input: Input,
}

pub struct Plan {
    sources: Vec<Source>,
    project: Project,
    base: String,
    expected: Option<String>,
    check: Option<Check>,
    cancel: watch::Receiver<bool>,
}

pub fn submit(
    team: &Team,
    project: &Path,
    args: &Value,
    check: Option<Check>,
) -> Result<Receipt, String> {
    if args.as_object().is_none_or(|m| {
        m.keys().any(|key| {
            !matches!(
                key.as_str(),
                "__rpi" | "sources" | "expectedDigest" | "check"
            )
        })
    }) {
        return Err("unknown integration option".into());
    }
    let inputs = args["sources"]
        .as_array()
        .filter(|items| (2..=crate::MAX_WORKERS).contains(&items.len()))
        .ok_or("select two to six workers")?;
    let expected = args
        .get("expectedDigest")
        .map(|v| {
            v.as_str()
                .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                .map(str::to_owned)
                .ok_or("invalid preview digest")
        })
        .transpose()?;
    if expected.is_none() && check.is_some() {
        return Err("preview first, checks require expectedDigest".into());
    }
    let project = Project::new(project).map_err(|_| "missing parent project")?;
    let (stop, cancel) = watch::channel(false);
    let mut sources = Vec::new();
    let mut base = None;
    let mut count = 0;
    let mut ids = BTreeSet::new();
    for item in inputs {
        let input: Input = serde_json::from_value(item.clone())
            .map_err(|_| "invalid source, specify workerId, expectedTurn and paths")?;
        count += input.paths.len();
        if input.paths.is_empty()
            || count > 16
            || !ids.insert(input.worker_id.clone())
            || input.paths.iter().collect::<BTreeSet<_>>().len() != input.paths.len()
        {
            return Err("select distinct workers and 1 to 16 file entries in total".into());
        }
        let worker = team
            .workers
            .get(&input.worker_id)
            .ok_or("unknown source worker")?;
        let tree = worker
            .config
            .checkout
            .as_ref()
            .ok_or("source requires a worktree")?
            .clone();
        if worker.config.project.canonicalize().ok().as_ref() != Some(&project.root)
            || input.paths.iter().any(|path| !tree.paths.contains(path))
        {
            return Err("source project or file outside the worker's scope".into());
        }
        let (reservation, commit) = worker.reserve(input.expected_turn, stop.clone())?;
        if base.get_or_insert_with(|| commit.clone()) != &commit {
            return Err("workers must share one base commit".into());
        }
        sources.push(Source {
            _reservation: reservation,
            tree,
            input,
        });
    }
    let leader = &team.workers[&sources[0].input.worker_id];
    leader.integrate(Plan {
        sources,
        project,
        base: base.ok_or("missing base")?,
        expected,
        check,
        cancel,
    })
}

#[derive(Default)]
struct Snapshot {
    files: BTreeMap<String, String>,
    conflicts: BTreeSet<String>,
    entries: Vec<Value>,
}

impl Snapshot {
    fn add(&mut self, id: &str, turn: u64, path: &str, content: String) {
        let folded = path.to_lowercase();
        for (previous, text) in &self.files {
            let other = previous.to_lowercase();
            if (other == folded && (previous != path || &content != text))
                || other.starts_with(&format!("{folded}/"))
                || folded.starts_with(&format!("{other}/"))
            {
                self.conflicts.insert(previous.clone());
                self.conflicts.insert(path.to_string());
            }
        }
        let sha = format!("{:x}", Sha256::digest(content.as_bytes()));
        self.entries.push(
            json!({"workerId":id,"turn":turn,"path":path,"bytes":content.len(),"sha256":sha}),
        );
        self.files.insert(path.into(), content);
    }
}

impl Plan {
    pub async fn run(&self) -> Result<Value, String> {
        let mut cancel = self.cancel.clone();
        tokio::select! {
            biased;
            _ = cancel.wait_for(|v| *v) => Err("source stopped during integration, inspect the preview destination".into()),
            result = self.collect() => result,
        }
    }

    async fn collect(&self) -> Result<Value, String> {
        use crate::worktree::files::Files;
        let mut snapshot = Snapshot::default();
        for source in &self.sources {
            source.tree.check(&self.project, &self.base).await?;
            let status = source.tree.review(None, &self.base).await?;
            let files = Files::open(&source.tree)?;
            for path in &source.input.paths {
                let eligible = status["files"].as_array().is_some_and(|items| {
                    items.iter().any(|item| {
                        item["path"] == *path
                            && matches!(item["status"].as_str(), Some(" M" | "??"))
                    })
                });
                if !eligible {
                    return Err(format!(
                        "{path} must be an unstaged modified or untracked file"
                    ));
                }
                let full = source.tree.root.join(path);
                let (content, _) = files
                    .read(full.to_str().ok_or("invalid source path")?)
                    .map_err(|_| format!("unable to read selected text file {path}"))?;
                snapshot.add(
                    &source.input.worker_id,
                    source.input.expected_turn,
                    path,
                    content,
                );
            }
        }
        let mut result =
            json!({"base":self.base,"entries":snapshot.entries,"conflicts":snapshot.conflicts});
        if !snapshot.conflicts.is_empty() {
            result["status"] = json!("conflict");
            return Ok(result);
        }
        let hash = Sha256::digest(result.to_string().as_bytes());
        let digest = format!("{hash:x}");
        let id = uuid::Uuid::from_slice(&hash[..16]).map_err(|_| "invalid integration digest")?;
        let tree = Checkout {
            root: crate::saved::checkout_path(id)?,
            paths: snapshot.files.keys().cloned().collect(),
        };
        result["digest"] = json!(digest);
        result["destination"] = json!(tree.root);
        let Some(expected) = &self.expected else {
            result["status"] = json!("preview");
            return Ok(result);
        };
        if expected != &digest {
            return Err("source content changed, review a new preview".into());
        }
        tree.create_at(&self.project, &self.base).await?;
        // Keep every materialized candidate, including partial output after a
        // cancellation. Never force-remove an existing directory on retry.
        let destination = Files::open(&tree)?;
        for (path, text) in &snapshot.files {
            let full = tree.root.join(path);
            destination
                .write(
                    full.to_str().ok_or("invalid destination")?,
                    text,
                    &Default::default(),
                )
                .map_err(|_| {
                    format!(
                        "could not apply {path}, inspect partial candidate at {}",
                        tree.root.display()
                    )
                })?;
        }
        tree.check(&self.project, &self.base).await?;
        let matches_preview = || {
            snapshot.files.iter().all(|(path, expected)| {
                tree.root.join(path).to_str().is_some_and(|full| {
                    destination
                        .read(full)
                        .is_ok_and(|(text, _)| text == *expected)
                })
            })
        };
        if !matches_preview() {
            return Err(
                "candidate content differs from preview, inspect the retained destination".into(),
            );
        }
        result["status"] = json!("created");
        if let Some(check) = &self.check {
            result["check"] = check.run(&tree.root).await?;
            tree.check(&self.project, &self.base).await?;
            if !matches_preview() {
                result["check"]["passed"] = json!(false);
                result["check"]["status"] = json!("inputs_changed");
            }
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn identical_edits_coalesce_but_keep_source_attribution() {
        let mut snapshot = Snapshot::default();
        snapshot.add("one", 1, "src/lib.rs", "same".into());
        snapshot.add("two", 2, "src/lib.rs", "same".into());
        assert_eq!(snapshot.files.len(), 1);
        assert_eq!(snapshot.entries.len(), 2);
        assert!(snapshot.conflicts.is_empty());
        snapshot.add("three", 1, "src/lib.rs", "different".into());
        assert!(snapshot.conflicts.contains("src/lib.rs"));
    }
    #[test]
    fn path_aliases_and_file_directory_conflicts_are_reported() {
        for (a, b) in [("src/A", "src/a"), ("src", "src/a"), ("src/a", "src")] {
            let mut snapshot = Snapshot::default();
            snapshot.add("one", 1, a, "same".into());
            snapshot.add("two", 1, b, "same".into());
            assert_eq!(snapshot.conflicts, BTreeSet::from([a.into(), b.into()]));
        }
    }
}
