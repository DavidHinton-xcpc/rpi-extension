//! Project-owned templates are read only on explicit discovery or launch.
use crate::{lifecycle::Profile, MAX_WORKERS};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::BTreeSet, fs, io::Read, path::Path};

const MAX_CONFIG_BYTES: u64 = 32 * 1024;
const MAX_ENTRIES: usize = 16;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Catalog {
    version: u8,
    #[serde(default)]
    model: Option<Model>,
    workers: Vec<Template>,
    #[serde(default)]
    teams: Vec<Team>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Model {
    provider: String,
    id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Template {
    name: String,
    role: String,
    #[serde(default)]
    responsibility: String,
    timeout_seconds: Option<u64>,
    model: Option<Model>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Team {
    name: String,
    workers: Vec<String>,
}

pub fn valid_name(name: &str) -> bool {
    (1..=48).contains(&name.len())
        && name.as_bytes()[0].is_ascii_lowercase()
        && name
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

pub fn valid_model(value: &str, limit: usize) -> bool {
    !value.trim().is_empty()
        && value.len() <= limit
        && !value.starts_with('-')
        && !value.chars().any(char::is_control)
}

impl Model {
    fn valid(&self) -> bool {
        valid_model(&self.provider, 128) && valid_model(&self.id, 256)
    }
}

impl Template {
    fn profile(&self) -> Profile {
        Profile {
            revision: 0,
            role: self.role.clone(),
            responsibility: self.responsibility.clone(),
            timeout_seconds: self.timeout_seconds.unwrap_or(300),
        }
    }
}

/// Read one fixed project policy file, without looking up ancestor settings.
pub fn project_file(project: &Path, name: &str, limit: u64) -> Result<Option<Vec<u8>>, String> {
    let root = project
        .canonicalize()
        .map_err(|_| "project directory unavailable")?;
    let directory = root.join(".rpi");
    // Use the exact cwd's configuration. In particular, do not follow an
    // ancestor config or pick up a linked .rpi directory.
    let dir = match fs::symlink_metadata(&directory) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err("cannot inspect project .rpi directory".into()),
    };
    if !dir.is_dir() || directory.canonicalize().ok().as_ref() != Some(&directory) {
        return Err("expected a real project .rpi directory".into());
    }
    let path = directory.join(name);
    let meta = match fs::symlink_metadata(&path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err("cannot inspect project configuration file".into()),
    };
    if !meta.is_file() || meta.len() > limit {
        return Err("expected a bounded regular project configuration file".into());
    }
    #[cfg(unix)]
    let file = {
        use rustix::fs::{open, openat, Mode, OFlags};
        let dir = open(
            &directory,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(|_| "cannot open project .rpi directory")?;
        openat(
            &dir,
            name,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map(fs::File::from)
    };
    #[cfg(not(unix))]
    let file = fs::File::open(&path);
    let file = file.map_err(|_| "cannot open project configuration file")?;
    if !file.metadata().is_ok_and(|m| m.is_file()) {
        return Err("expected a regular project configuration file".into());
    }
    let mut data = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut data)
        .map_err(|_| "cannot read project configuration file")?;
    if data.len() as u64 > limit {
        return Err("project configuration file exceeds its byte limit".into());
    }
    Ok(Some(data))
}

pub fn rules(project: &Path) -> Result<String, String> {
    let bytes = project_file(project, "intercom-rules.md", 8 * 1024)?
        .ok_or("project .rpi/intercom-rules.md is missing")?;
    let text = String::from_utf8(bytes).map_err(|_| "project rules must be UTF-8")?;
    if text.trim().is_empty()
        || text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    {
        return Err("invalid project rules text".into());
    }
    Ok(text)
}

impl Catalog {
    pub fn load(project: &Path) -> Result<Option<Self>, String> {
        project_file(project, "intercom.json", MAX_CONFIG_BYTES)?
            .as_deref()
            .map(Self::parse)
            .transpose()
    }

    fn parse(data: &[u8]) -> Result<Self, String> {
        if data.len() as u64 > MAX_CONFIG_BYTES {
            return Err("project intercom.json exceeds 32 KiB".into());
        }
        let config: Self = serde_json::from_slice(data).map_err(|e| {
            format!(
                "invalid project intercom.json at line {}, column {}",
                e.line(),
                e.column()
            )
        })?;
        if config.version != 1
            || !(1..=MAX_ENTRIES).contains(&config.workers.len())
            || config.teams.len() > MAX_ENTRIES
        {
            return Err(
                "expected intercom.json version 1, 1 to 16 templates and up to 16 teams".into(),
            );
        }
        if config.model.as_ref().is_some_and(|m| !m.valid()) {
            return Err("invalid project default model binding".into());
        }
        let mut names = BTreeSet::new();
        for worker in &config.workers {
            if !valid_name(&worker.name)
                || !names.insert(&worker.name)
                || !worker.profile().valid()
                || worker.model.as_ref().is_some_and(|m| !m.valid())
            {
                return Err("invalid or duplicate worker template".into());
            }
        }
        let mut teams = BTreeSet::new();
        for team in &config.teams {
            if !valid_name(&team.name)
                || !teams.insert(&team.name)
                || !(1..=MAX_WORKERS).contains(&team.workers.len())
                || team.workers.iter().collect::<BTreeSet<_>>().len() != team.workers.len()
                || team.workers.iter().any(|name| !names.contains(name))
            {
                return Err("invalid team, duplicate member or unknown worker template".into());
            }
        }
        Ok(config)
    }

    pub fn team(&self, name: &str) -> Result<&[String], String> {
        self.teams
            .iter()
            .find(|t| t.name == name)
            .map(|t| t.workers.as_slice())
            .ok_or_else(|| "unknown project team".into())
    }

    pub fn resolve(&self, name: &str, args: &Value) -> Result<(Value, Profile), String> {
        let template = self
            .workers
            .iter()
            .find(|w| w.name == name)
            .ok_or("unknown worker template")?;
        let mut args = args.as_object().cloned().ok_or("expected worker options")?;
        if args.contains_key("role") {
            return Err("choose either role or template".into());
        }
        args.insert("role".into(), json!(template.role));
        if !args.contains_key("provider") && !args.contains_key("model") {
            if let Some(model) = template.model.as_ref().or(self.model.as_ref()) {
                args.insert("provider".into(), json!(model.provider));
                args.insert("model".into(), json!(model.id));
            }
        }
        Ok((Value::Object(args), template.profile()))
    }

    pub fn summary(&self) -> Value {
        let workers: Vec<_> = self
            .workers
            .iter()
            .map(|w| {
                json!({
                    "name":w.name,"role":w.role,"timeoutSeconds":w.timeout_seconds.unwrap_or(300),
                    "model":w.model.as_ref().or(self.model.as_ref())
                })
            })
            .collect();
        json!({"workers":workers,"teams":self.teams})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Value {
        json!({"version":1,"model":{"provider":"project","id":"default"},
            "workers":[{"name":"review","role":"Reviewer","timeoutSeconds":40},
                {"name":"build","role":"Builder","model":{"provider":"other","id":"code"}}],
            "teams":[{"name":"delivery","workers":["build","review"]}]})
    }
    fn parse(value: Value) -> Result<Catalog, String> {
        Catalog::parse(&serde_json::to_vec(&value).unwrap())
    }

    #[test]
    fn model_precedence_and_team_order() {
        let config = parse(fixture()).unwrap();
        let (args, profile) = config.resolve("review", &json!({})).unwrap();
        assert_eq!(args["provider"], "project");
        assert!(args.get("read").is_none());
        assert_eq!(profile.timeout_seconds, 40);
        assert_eq!(
            config.resolve("build", &json!({})).unwrap().0["model"],
            "code"
        );
        assert_eq!(
            config
                .resolve("build", &json!({"provider":"explicit","model":"selected"}))
                .unwrap()
                .0["model"],
            "selected"
        );
        assert_eq!(config.team("delivery").unwrap(), ["build", "review"]);
    }

    #[test]
    fn rejects_bad_references_duplicates_and_authority_fields() {
        let mut data = fixture();
        data["teams"][0]["workers"] = json!(["review", "review"]);
        assert!(parse(data).is_err());
        let mut data = fixture();
        data["teams"][0]["workers"] = json!(["unknown"]);
        assert!(parse(data).is_err());
        for key in ["writePaths", "read", "persist", "collaborate", "apiKey"] {
            let mut data = fixture();
            data["workers"][0][key] = json!(true);
            assert!(parse(data).is_err());
        }
        let mut data = fixture();
        data["workers"][0]["name"] = json!("build");
        assert!(parse(data).is_err());
        assert!(Catalog::parse(&vec![0; MAX_CONFIG_BYTES as usize + 1]).is_err());
    }

    #[test]
    fn uses_exact_project_root_without_ancestor_search() {
        let root = tempfile::tempdir().unwrap();
        let child = root.path().join("child");
        let directory = root.path().join(".rpi");
        fs::create_dir(&directory).unwrap();
        fs::create_dir(&child).unwrap();
        fs::write(directory.join("intercom.json"), fixture().to_string()).unwrap();
        assert!(Catalog::load(root.path()).unwrap().is_some());
        assert!(Catalog::load(&child).unwrap().is_none());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(directory, child.join(".rpi")).unwrap();
            assert!(Catalog::load(&child).is_err());
        }
    }
}
