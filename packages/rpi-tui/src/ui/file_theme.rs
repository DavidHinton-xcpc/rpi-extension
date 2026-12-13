//! The terminal event loop owns the active palette and polls only its file.
//! Switching to a preset or closing the screen leaves no background watcher.
use super::Screen;
use crate::appearance::ThemeChoice;
use rpi_tui::{theme, theme_json::ThemeJson, TUI};
use std::{
    path::{Path, PathBuf},
    time::SystemTime,
};

struct Watch {
    path: PathBuf,
    modified: Option<SystemTime>,
}

#[derive(Default)]
pub(super) struct Active {
    spec: Option<String>,
    watch: Option<Watch>,
}

fn modified(path: &Path) -> Option<SystemTime> {
    path.metadata().ok()?.modified().ok()
}

fn apply_file(path: &Path) -> Result<(), String> {
    if path
        .metadata()
        .is_ok_and(|m| !m.is_file() || m.len() > 1024 * 1024)
    {
        return Err(format!(
            "cannot load theme {}: expected a regular file up to 1 MiB",
            path.display()
        ));
    }
    let parsed = ThemeJson::from_file(path)
        .and_then(|json| json.to_theme())
        .map_err(|error| format!("cannot load theme {}: {error}", path.display()))?;
    theme::set_theme(parsed);
    Ok(())
}

impl Screen {
    pub(crate) fn active_theme_spec(&self) -> String {
        self.active_theme
            .lock()
            .unwrap()
            .spec
            .clone()
            .unwrap_or_else(|| "dark".into())
    }

    pub(crate) fn apply_theme(&self, choice: &ThemeChoice, spec: &str) -> Result<(), String> {
        let watch = match choice {
            ThemeChoice::Preset(_, preset) => {
                theme::apply_theme_preset(*preset);
                None
            }
            ThemeChoice::File(_, path) => {
                let modified = modified(path);
                apply_file(path)?;
                Some(Watch {
                    path: path.clone(),
                    modified,
                })
            }
        };
        *self.active_theme.lock().unwrap() = Active {
            spec: Some(spec.into()),
            watch,
        };
        self.terminal.request_render(true);
        Ok(())
    }

    pub(crate) fn save_theme(&self, label: &str) {
        let spec = self.active_theme_spec();
        match super::Preferences::update(|prefs| prefs.theme = spec) {
            Ok(()) => self.notice(&format!("Theme set to {label} (saved)")),
            Err(error) => self.error(&format!("Theme set to {label}. Could not save: {error}")),
        }
    }

    pub(crate) fn poll_theme_file(&self) {
        let path = {
            let mut active = self.active_theme.lock().unwrap();
            let Some(watch) = &mut active.watch else {
                return;
            };
            let stamp = modified(&watch.path);
            if stamp == watch.modified {
                return;
            }
            // Keep the last good palette on a parse error. A subsequent save
            // will have another stamp, including an editor's atomic rename.
            watch.modified = stamp;
            watch.path.clone()
        };
        match apply_file(&path) {
            Ok(()) => {
                let label = path.file_stem().and_then(|s| s.to_str()).unwrap_or("theme");
                self.save_theme(label);
            }
            Err(error) => self.error(&error),
        }
        self.terminal.request_render(true);
    }

    pub(crate) fn reconcile_theme(&mut self, project: Option<PathBuf>) {
        self.theme_choices = super::themes(true, project.as_deref());
        let mut active = self.active_theme.lock().unwrap();
        if active.watch.is_none() {
            return;
        }
        // Discovery can now resolve the same name in a different directory,
        // including after a project trust change. Retarget the watch while
        // keeping the last applied palette until the next file update.
        let spec = active.spec.as_deref().unwrap_or_default();
        if let Ok(ThemeChoice::File(_, path)) = super::resolve_theme(spec, &self.theme_choices) {
            active.watch = Some(Watch {
                modified: modified(&path),
                path,
            });
        } else {
            let spec = active.spec.take().unwrap_or_default();
            active.watch = None;
            theme::apply_theme_preset(theme::ThemePreset::Dark);
            self.notice(&format!(
                "Theme \"{spec}\" is no longer available; reverted to the default dark theme."
            ));
            self.terminal.request_render(true);
        }
    }
}
