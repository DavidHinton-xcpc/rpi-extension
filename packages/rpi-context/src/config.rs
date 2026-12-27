use serde::Deserialize;
use std::{fs, io::Read, path::Path};

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(default)]
struct Switch {
    enabled: bool,
}
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct FileConfig {
    enabled: Option<bool>,
    context: Switch,
    history: History,
}
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct History {
    enabled: bool,
    retention_days: Option<u32>,
}

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Consent {
    history: bool,
    context: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Config {
    pub context: bool,
    pub history: bool,
    pub days: u32,
}

fn read<T: serde::de::DeserializeOwned>(path: &Path) -> Result<Option<T>, ()> {
    const MAX_CONFIG: u64 = 8192;
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() && m.len() <= MAX_CONFIG => (),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        _ => return Err(()),
    }
    serde_json::from_reader(fs::File::open(path).map_err(|_| ())?.take(MAX_CONFIG))
        .map(Some)
        .map_err(|_| ())
}
impl Config {
    pub fn load(root: &Path) -> Self {
        let dir = root.join(env!("CARGO_PKG_NAME"));
        let Ok(file) = read::<FileConfig>(&dir.join("config.json")) else {
            return Self::default();
        };
        let config = file.unwrap_or_default();
        let consent = match crate::context::snapshot::directory(root, false) {
            Ok(export) => match read::<Consent>(&export.join("collection.json")) {
                Ok(value) => value,
                Err(()) => return Self::default(),
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(_) => return Self::default(),
        };
        let flags = consent.unwrap_or(Consent {
            history: config.history.enabled,
            context: config.context.enabled,
        });
        let enabled = config.enabled.unwrap_or(true);
        Self {
            history: enabled && flags.history,
            context: enabled && flags.context,
            days: config.history.retention_days.unwrap_or(90).clamp(1, 3650),
        }
    }
}
