use std::{
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
};

use rpi_tui::theme::ThemePreset;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

const MAX_PREFERENCES_BYTES: u64 = 1024 * 1024;
const PRESETS: [(&str, ThemePreset); 3] = [
    ("dark", ThemePreset::Dark),
    ("light", ThemePreset::Light),
    ("monochrome", ThemePreset::Monochrome),
];

#[derive(Clone)]
pub(crate) enum ThemeChoice {
    Preset(&'static str, ThemePreset),
    File(String, PathBuf),
}

impl ThemeChoice {
    pub(crate) fn label(&self) -> &str {
        match self {
            Self::Preset(label, _) => label,
            Self::File(label, _) => label,
        }
    }

    pub(crate) fn setting(&self) -> String {
        match self {
            Self::Preset(label, _) => (*label).to_owned(),
            Self::File(_, path) => path.to_string_lossy().into_owned(),
        }
    }
}

pub(crate) use rpi_extcore::service::native_agent_dir as agent_dir;

pub(crate) fn themes(discover: bool, project: Option<&Path>) -> Vec<ThemeChoice> {
    let mut choices: Vec<_> = PRESETS
        .into_iter()
        .map(|(name, preset)| ThemeChoice::Preset(name, preset))
        .collect();
    if !discover {
        return choices;
    }
    let mut files = std::collections::BTreeMap::new();
    let agent = agent_dir();
    for dir in agent.as_deref().into_iter().chain(project) {
        let Ok(entries) = fs::read_dir(dir.join("themes")) else {
            continue;
        };
        let mut paths = entries.flatten().map(|e| e.path()).collect::<Vec<_>>();
        paths.sort();
        for path in paths {
            if path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
                && path.is_file()
            {
                if let Some(name) = path.file_stem().and_then(|name| name.to_str()) {
                    if Some(dir) == project {
                        files.insert(name.to_owned(), path);
                    } else {
                        files.entry(name.to_owned()).or_insert(path);
                    }
                }
            }
        }
    }
    choices.extend(
        files
            .into_iter()
            .map(|(name, path)| ThemeChoice::File(name, path)),
    );
    choices
}

/// The slash command accepts only presets and names in the live catalog.
/// A saved setting or explicit launch flag may instead name a JSON file.
pub(crate) fn command_theme(name: &str, choices: &[ThemeChoice]) -> Result<ThemeChoice, String> {
    choices
        .iter()
        .find(|choice| match choice {
            ThemeChoice::Preset(label, _) => label.eq_ignore_ascii_case(name),
            ThemeChoice::File(label, _) => label == name,
        })
        .cloned()
        .ok_or_else(|| {
            format!(
                "Unknown theme \"{name}\". Valid: dark, light, monochrome, or a discovered theme."
            )
        })
}

pub(crate) fn resolve_theme(name: &str, choices: &[ThemeChoice]) -> Result<ThemeChoice, String> {
    if let Some(choice) = choices.iter().find(|choice| choice.label() == name) {
        return Ok(choice.clone());
    }
    let expanded = name
        .strip_prefix("~/")
        .and_then(|rest| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(rest)));
    let path = expanded.as_deref().unwrap_or_else(|| Path::new(name));
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
        && path.is_file()
    {
        let path = path.canonicalize().map_err(|error| error.to_string())?;
        let label = path
            .file_stem()
            .and_then(|name| name.to_str())
            .unwrap_or("custom")
            .to_owned();
        return Ok(ThemeChoice::File(label, path));
    }
    Err(format!(
        "Unknown theme \"{name}\". Valid: dark, light, monochrome, or a discovered theme."
    ))
}

#[derive(Clone, Copy, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum DoubleEscape {
    #[default]
    Tree,
    Fork,
    None,
}

#[derive(Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct Preferences {
    pub theme: String,
    pub show_images: bool,
    pub hide_thinking: bool,
    pub copy_on_select: bool,
    pub terminal_progress: bool,
    pub quiet_startup: bool,
    pub collapse_changelog: bool,
    pub cache_miss_notices: bool,
    pub tui_tidy_mode: bool,
    pub last_host_version: Option<String>,
    pub double_escape: DoubleEscape,
    pub editor_padding: usize,
    pub autocomplete_items: usize,
    pub scoped_models: Vec<String>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            theme: "dark".into(),
            show_images: true,
            hide_thinking: false,
            copy_on_select: true,
            terminal_progress: true,
            quiet_startup: false,
            collapse_changelog: false,
            cache_miss_notices: false,
            tui_tidy_mode: false,
            last_host_version: None,
            double_escape: DoubleEscape::Tree,
            editor_padding: 1,
            autocomplete_items: 5,
            scoped_models: Vec::new(),
        }
    }
}

// Only these terminal-owned keys can cross from the legacy document into native settings.
const FIELDS: &[(&str, &str)] = &[
    ("theme", "theme"),
    ("showImages", "showImages"),
    ("hideThinking", "hideThinkingBlock"),
    ("copyOnSelect", "fullscreenCopyOnSelect"),
    ("terminalProgress", "showTerminalProgress"),
    ("quietStartup", "quietStartup"),
    ("collapseChangelog", "collapseChangelog"),
    ("cacheMissNotices", "showCacheMissNotices"),
    ("tuiTidyMode", "tuiTidyMode"),
    ("lastHostVersion", "lastRpiChangelogVersion"),
    ("doubleEscape", "doubleEscapeAction"),
    ("editorPadding", "editorPaddingX"),
    ("autocompleteItems", "autocompleteMaxVisible"),
    ("scopedModels", "scopedModels"),
];

/// Keep only the fields needed by the local provider selectors, never API keys.
pub(crate) struct ConfiguredProvider {
    pub id: String,
    pub count: usize,
    pub api: Option<String>,
}

pub(crate) fn configured_providers() -> Result<Vec<ConfiguredProvider>, String> {
    let dir = agent_dir().ok_or("Missing native agent directory")?;
    let config = document(&dir.join("models.json"))?;
    Ok(config
        .get("providers")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .map(|(id, provider)| ConfiguredProvider {
            id: id.clone(),
            count: provider["models"].as_array().map_or(0, Vec::len),
            api: provider["api"].as_str().map(str::to_owned),
        })
        .collect())
}

fn document(path: &Path) -> Result<Map<String, Value>, String> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Map::new()),
        Err(error) => return Err(error.to_string()),
    };
    let mut bytes = Vec::new();
    file.take(MAX_PREFERENCES_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_PREFERENCES_BYTES {
        return Err("Settings file exceeds 1 MiB".into());
    }
    // Native settings accept // comments outside JSON strings. Blank them in place to
    // preserve line/column diagnostics without putting any setting values in errors.
    let (mut quoted, mut escaped, mut comment) = (false, false, false);
    for i in 0..bytes.len() {
        let b = bytes[i];
        if comment && b == b'\n' {
            comment = false;
        }
        if !quoted && b == b'/' && bytes.get(i + 1) == Some(&b'/') {
            comment = true;
        }
        if comment {
            bytes[i] = b' ';
        } else if escaped {
            escaped = false;
        } else if quoted && b == b'\\' {
            escaped = true;
        } else if b == b'"' {
            quoted = !quoted;
        }
    }
    serde_json::from_slice(&bytes).map_err(|e| {
        format!(
            "Invalid settings object at line {}, column {}",
            e.line(),
            e.column()
        )
    })
}

fn native_value<'a>(native: &'a Map<String, Value>, key: &str) -> Option<&'a Value> {
    native.get(key).filter(|v| !v.is_null()).or_else(|| {
        if matches!(key, "showImages" | "showTerminalProgress") {
            native.get("terminal")?.get(key).filter(|v| !v.is_null())
        } else {
            None
        }
    })
}

fn preferences(
    native: &Map<String, Value>,
    legacy: &Map<String, Value>,
) -> Result<Preferences, String> {
    let mut fields = Map::new();
    for &(old, key) in FIELDS {
        if let Some(value) =
            native_value(native, key).or_else(|| legacy.get(old).filter(|v| !v.is_null()))
        {
            fields.insert(old.to_owned(), value.clone());
        }
    }
    serde_json::from_value(Value::Object(fields))
        .map_err(|_| "Invalid terminal appearance preference".into())
}

pub(crate) fn provider_default(provider: &str) -> Option<String> {
    let dir = agent_dir()?;
    let settings = document(&dir.join("settings.json")).ok()?;
    if settings.get("defaultProvider")?.as_str()? != provider {
        return None;
    }
    settings.get("defaultModel")?.as_str().map(str::to_owned)
}

pub(crate) fn legacy_changelog_version() -> Option<String> {
    let native = document(&agent_dir()?.join("settings.json")).ok()?;
    native
        .get("lastChangelogVersion")?
        .as_str()
        .map(str::to_owned)
}

pub(crate) fn model_defaults() -> Result<(Option<String>, Option<String>), String> {
    let Some(dir) = agent_dir() else {
        return Ok((None, None));
    };
    let native = document(&dir.join("settings.json"))?;
    let read = |key: &str| native.get(key).and_then(Value::as_str).map(str::to_owned);
    Ok((read("defaultModel"), read("defaultThinkingLevel")))
}

impl Preferences {
    pub(crate) fn load() -> Result<Self, String> {
        let Some(dir) = agent_dir() else {
            return Ok(Self::default());
        };
        preferences(
            &document(&dir.join("settings.json"))?,
            &document(&dir.join("tui-settings.json"))?,
        )
    }

    /// Only appearance fields used by the native startup path are allowed
    /// here. Writes and the settings menu continue to use global defaults.
    pub(crate) fn startup(project: Option<&Path>) -> Self {
        let global = Self::load().unwrap_or_default();
        let Some(path) = project
            .map(|dir| dir.join("settings.json"))
            .filter(|p| p.is_file())
        else {
            return global;
        };
        let Ok(project) = document(&path) else {
            return global;
        };
        let Ok(mut values) = serde_json::to_value(&global) else {
            return global;
        };
        for &(old, key) in FIELDS {
            if matches!(
                key,
                "theme"
                    | "hideThinkingBlock"
                    | "showImages"
                    | "quietStartup"
                    | "showTerminalProgress"
                    | "showCacheMissNotices"
                    | "collapseChangelog"
                    | "editorPaddingX"
                    | "autocompleteMaxVisible"
            ) {
                if let Some(value) = native_value(&project, key) {
                    values[old] = value.clone();
                }
            }
        }
        serde_json::from_value(values).unwrap_or(global)
    }

    pub(crate) fn update(update: impl FnOnce(&mut Self)) -> Result<(), String> {
        let dir = agent_dir().ok_or("Cannot locate the local agent settings directory")?;
        Self::update_at(&dir, update)
    }

    fn update_at(dir: &Path, update: impl FnOnce(&mut Self)) -> Result<(), String> {
        Self::edit_settings(dir, |native| {
            let legacy = document(&dir.join("tui-settings.json"))?;
            let mut prefs = preferences(native, &legacy)?;
            let before = serde_json::to_value(&prefs).map_err(|e| e.to_string())?;
            update(&mut prefs);
            let after = serde_json::to_value(&prefs).map_err(|e| e.to_string())?;
            let mut changed = false;
            for &(old, key) in FIELDS {
                if before[old] != after[old]
                    || (native_value(native, key).is_none()
                        && legacy.get(old).is_some_and(|v| !v.is_null()))
                {
                    native.insert(key.to_owned(), after[old].clone());
                    changed = true;
                }
            }
            Ok(changed)
        })
    }

    /// The host's delete_provider_config removes the models.json entry only.
    /// Re-read under the settings lock so a different default survives.
    pub(crate) fn clear_provider_default(provider: &str) -> Result<(), String> {
        let dir = agent_dir().ok_or("Cannot locate the local agent settings directory")?;
        Self::clear_provider_default_at(&dir, provider)
    }

    fn clear_provider_default_at(dir: &Path, provider: &str) -> Result<(), String> {
        Self::edit_settings(dir, |native| {
            if native.get("defaultProvider").and_then(Value::as_str) != Some(provider) {
                return Ok(false);
            }
            native.remove("defaultProvider");
            native.remove("defaultModel");
            Ok(true)
        })
    }

    fn edit_settings(
        dir: &Path,
        edit: impl FnOnce(&mut Map<String, Value>) -> Result<bool, String>,
    ) -> Result<(), String> {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        // Same sidecar and locking API as rpi-cli's AgentHome::save_default_fields.
        let lock = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join(".settings.lock"))
            .map_err(|e| e.to_string())?;
        fs2::FileExt::try_lock_exclusive(&lock)
            .map_err(|e| format!("Settings file is unavailable: {e}"))?;
        let path = dir.join("settings.json");
        let mut native = document(&path)?;
        if !edit(&mut native)? {
            return Ok(());
        }
        let bytes = serde_json::to_vec_pretty(&native).map_err(|e| e.to_string())?;
        if bytes.len() as u64 > MAX_PREFERENCES_BYTES {
            return Err("Updated settings exceed 1 MiB".into());
        }
        let mut file = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
        std::io::Write::write_all(&mut file, &bytes).map_err(|e| e.to_string())?;
        file.as_file().sync_all().map_err(|e| e.to_string())?;
        file.persist(path).map_err(|e| e.error.to_string())?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn removing_a_provider_clears_only_a_matching_default_pair() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let settings =
            r#"{"defaultProvider":"one","defaultModel":"m","defaultThinkingLevel":"high"}"#;
        fs::write(&path, settings).unwrap();
        Preferences::clear_provider_default_at(dir.path(), "other").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), settings);
        Preferences::clear_provider_default_at(dir.path(), "one").unwrap();
        let saved = document(&path).unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved["defaultThinkingLevel"], "high");
    }

    #[test]
    fn tidy_is_opt_in_and_updates_only_its_own_key() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        fs::write(&path, r#"{"theme":"light","nested":{"keep":42}}"#).unwrap();
        for enabled in [true, false] {
            Preferences::update_at(dir.path(), |prefs| {
                assert_ne!(prefs.tui_tidy_mode, enabled);
                prefs.tui_tidy_mode = enabled;
            })
            .unwrap();
            assert_eq!(
                Value::Object(document(&path).unwrap()),
                serde_json::json!({
                    "theme":"light", "nested":{"keep":42}, "tuiTidyMode":enabled
                })
            );
        }
        fs::write(&path, r#"{"tuiTidyMode":"false"}"#).unwrap();
        assert!(Preferences::update_at(dir.path(), |_| {}).is_err());
    }

    #[test]
    fn migrate_known_fields_without_losing_native_settings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        fs::write(
            &path,
            "{ // comment\n \"theme\":\"light\", \"other\":{\"url\":\"https://example.org\"}}",
        )
        .unwrap();
        fs::write(
            dir.path().join("tui-settings.json"),
            r#"{"theme":"dark","editorPadding":3}"#,
        )
        .unwrap();
        Preferences::update_at(dir.path(), |p| {
            assert_eq!(p.theme, "light");
            assert_eq!(p.editor_padding, 3);
            p.quiet_startup = true;
        })
        .unwrap();
        let result = document(&path).unwrap();
        assert_eq!(result["editorPaddingX"], 3);
        assert_eq!(result["other"]["url"], "https://example.org");
        assert_eq!(result["quietStartup"], true);
    }
}
