//! The terminal event loop owns the active palette and polls only its file.
//! Switching to a preset or closing the screen leaves no background watcher.
use super::layout::{self, ThemeLayout};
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
    let text = std::fs::read_to_string(path).map_err(|error| {
        // Match the original two-layer wording: native ThemeJson::from_file
        // emits "cannot read theme file ...", then apply_file wraps it.
        format!(
            "cannot load theme {}: cannot read theme file {}: {error}",
            path.display(),
            path.display()
        )
    })?;
    // The extension owns the `layout` contract: validate and resolve it here
    // before handing the palette over to the pinned native renderer.
    let mut root: serde_json::Value = serde_json::from_str(&text).map_err(|error| {
        format!(
            "cannot load theme {}: invalid theme JSON: {error}",
            path.display()
        )
    })?;
    let layout = ThemeLayout::parse(root.get("layout"))
        .map_err(|error| format!("cannot load theme {}: {error}", path.display()))?;
    if let Some(obj) = root.as_object_mut() {
        // The pinned native ThemeJson predates the `layout` key; strip it so
        // colors still go through the native parser while the extension owns
        // layout application below.
        obj.remove("layout");
    }
    let native_text = serde_json::to_string(&root)
        .map_err(|error| format!("cannot load theme {}: {error}", path.display()))?;
    let mut parsed = ThemeJson::parse(&native_text)
        .and_then(|json| json.to_theme())
        .map_err(|error| format!("cannot load theme {}: {error}", path.display()))?;
    layout.apply(&mut parsed);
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
                layout::set_preset(*preset);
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
            Ok(_) => {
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
            layout::set_preset(theme::ThemePreset::Dark);
            self.notice(&format!(
                "Theme \"{spec}\" is no longer available; reverted to the default dark theme."
            ));
            self.terminal.request_render(true);
        }
    }
}

#[cfg(test)]
mod layout_entry_tests {
    use super::*;

    fn write_theme(dir: &std::path::Path, json: &str) -> std::path::PathBuf {
        let path = dir.join("theme.json");
        std::fs::write(&path, json).unwrap();
        path
    }

    #[test]
    fn layout_block_from_theme_file_reaches_native_theme() {
        let _display = layout::test_display();
        let dir = tempfile::tempdir().unwrap();
        let path = write_theme(
            dir.path(),
            r#"{"name":"layout-test","colors":{},"layout":{"toolPanelPaddingX":5,"toolPanelPaddingY":3,"borderStyle":"double","cornerStyle":"rounded"}}"#,
        );
        apply_file(&path).unwrap();
        let applied = theme::theme();
        assert_eq!(applied.spacing.tool_panel_padding_x, 5);
        assert_eq!(applied.spacing.tool_panel_padding_y, 3);
        assert!(matches!(applied.border_style, theme::BorderStyle::Double));
        assert!(matches!(applied.corner_style, theme::CornerStyle::Rounded));
    }

    #[test]
    fn theme_without_layout_keeps_native_defaults() {
        let _display = layout::test_display();
        let dir = tempfile::tempdir().unwrap();
        let path = write_theme(dir.path(), r#"{"name":"plain","colors":{}}"#);
        apply_file(&path).unwrap();
        let applied = theme::theme();
        assert_eq!(applied.spacing.tool_panel_padding_x, 2);
        assert_eq!(applied.spacing.tool_panel_padding_y, 1);
    }

    #[test]
    fn layout_entry_reaches_rendered_tables_and_rules() {
        let _display = layout::test_display();
        use crate::ui::layout;
        use crate::ui::markdown;
        use rpi_tui::Component;
        let dir = tempfile::tempdir().unwrap();
        let path = write_theme(
            dir.path(),
            r#"{"name":"render-test","colors":{},"layout":{"borderStyle":"double","cornerStyle":"rounded"}}"#,
        );
        // Entry: the theme file resolves into the active layout.
        apply_file(&path).unwrap();
        // Render: a table and a dialog rule both follow the resolved characters.
        let out = markdown::ThemedMarkdown::new("| a |\n|---|\n| 1 |".to_string()).render(20);
        let text = out.join("\n");
        assert!(text.contains("╭"), "{:?}", out);
        assert!(text.contains("═"), "{:?}", out);
        assert!(text.contains("╮"), "{:?}", out);
        let rule = layout::ThemedRule::new().render(20);
        assert_eq!(rule.len(), 1);
        assert!(rule[0].contains('═'), "{:?}", rule);
    }

    #[test]
    fn oversized_padding_keeps_the_previous_theme() {
        let _display = layout::test_display();
        use crate::ui::layout;
        let dir = tempfile::tempdir().unwrap();
        let good = write_theme(
            dir.path(),
            r#"{"name":"good","colors":{},"layout":{"toolPanelPaddingX":4}}"#,
        );
        apply_file(&good).unwrap();
        assert_eq!(theme::theme().spacing.tool_panel_padding_x, 4);
        let bad = write_theme(
            dir.path(),
            r#"{"name":"bad","colors":{},"layout":{"toolPanelPaddingY":100000000}}"#,
        );
        let err = apply_file(&bad).unwrap_err();
        assert!(err.contains("toolPanelPaddingY"), "{err}");
        // The previous valid theme stays applied.
        assert_eq!(theme::theme().spacing.tool_panel_padding_x, 4);
    }

    #[test]
    fn invalid_layout_key_keeps_previous_theme() {
        let _display = layout::test_display();
        let dir = tempfile::tempdir().unwrap();
        let path = write_theme(
            dir.path(),
            r#"{"name":"bad","colors":{},"layout":{"bogus":1}}"#,
        );
        let err = apply_file(&path).unwrap_err();
        assert!(err.contains("bogus"), "{err}");
    }
}
