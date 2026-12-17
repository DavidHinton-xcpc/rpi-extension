//! The startup and in-session choosers share the same native file index.
use crate::options_picker::{clean, PickerView};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use rpi_extcore::service::{self, LocalSessionIndex, LocalSessionSummary, Service};
use rpi_tui::{SearchableSelectList, SelectItem, SelectList, SelectListLayoutOptions};
use std::{path::PathBuf, sync::Arc};

pub(crate) struct SessionMenu {
    pub view: Arc<PickerView>,
    index: LocalSessionIndex,
    project: String,
    exclude: Option<String>,
    pub startup: bool,
    all: bool,
    rows: Vec<LocalSessionSummary>,
    visible: usize,
    // Owned by this menu so closing it or a failed scan drops the key.
    pub pending_key: Option<KeyEvent>,
}

impl SessionMenu {
    pub async fn open(
        service: &Arc<Service>,
        project: String,
        launcher: Option<&str>,
        startup: bool,
    ) -> Result<Self, String> {
        let index = service::local_session_index(service, &project, false)
            .await
            .map_err(discovery_error)?;
        let mut menu = Self {
            view: selector(startup, false),
            project,
            index,
            exclude: launcher.map(str::to_owned),
            startup,
            all: false,
            rows: vec![],
            visible: 0,
            pending_key: None,
        };
        menu.load_more().await?;
        Ok(menu)
    }

    pub async fn toggle(&mut self, service: &Arc<Service>) -> Result<(), String> {
        let index = service::local_session_index(service, &self.project, !self.all)
            .await
            .map_err(discovery_error)?;
        self.index = index;
        self.all = !self.all;
        self.rows.clear();
        self.visible = 0;
        self.load_more().await?;
        Ok(())
    }

    /// A later page can outrank an earlier fuzzy hit. Keep navigation and
    /// confirmation in input order until the whole list can be ranked.
    pub fn defer_key(&mut self, key: KeyEvent) -> bool {
        if !self.has_more() || key.kind == KeyEventKind::Release {
            return false;
        }
        let list_key = matches!(
            key.code,
            KeyCode::Enter | KeyCode::Up | KeyCode::Down | KeyCode::PageUp | KeyCode::PageDown
        ) || (key.modifiers.contains(KeyModifiers::CONTROL)
            && matches!(key.code, KeyCode::Char('j' | 'k' | 'n' | 'p')));
        if list_key {
            self.pending_key = Some(key);
        }
        list_key
    }

    /// Yield to the input loop between bounded batches and rebuild
    /// geometrically. Preserve the text editor, including its caret, but
    /// recompute the default selection whenever better matches arrive.
    pub async fn load_more(&mut self) -> Result<bool, String> {
        self.rows.extend(
            self.index
                .next_page()
                .await
                .map_err(discovery_error)?
                .into_iter()
                .filter(|row| !row.header_only && Some(&row.session.id) != self.exclude.as_ref()),
        );
        if self.visible > 0 && self.rows.len() < self.visible * 2 && self.index.has_more() {
            return Ok(false);
        }
        if !self.all && self.rows.is_empty() && !self.has_more() {
            let query = self.view.query();
            self.view = selector(self.startup, true);
            if let PickerView::Search(search) = self.view.as_ref() {
                search.set_search_text(&query);
            }
        } else if let PickerView::Search(search) = self.view.as_ref() {
            search
                .list()
                .set_items(items(&self.rows, self.all, self.startup));
            search.list().set_filter(&self.view.query());
        }
        self.visible = self.rows.len();
        Ok(true)
    }
    pub fn contains_id(&self, id: &str) -> bool {
        self.index.matching(id).is_ok_and(|entry| entry.id == id)
    }

    pub fn has_more(&self) -> bool {
        self.index.has_more()
    }

    pub fn selected(&self) -> Option<(String, PathBuf, PathBuf)> {
        let row = self.rows.get(self.view.index()?)?;
        Some((
            row.session.id.clone(),
            row.session.cwd.clone(),
            row.path.clone(),
        ))
    }
}

pub(crate) fn discovery_error((_, body): rpi_extcore::reply::ServiceError) -> String {
    body["error"]
        .as_str()
        .unwrap_or("Session discovery unavailable")
        .to_owned()
}

fn format_bytes(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes}B"),
        1024..1_048_576 => format!("{}KB", bytes / 1024),
        _ => format!("{:.1}MB", bytes as f64 / 1_048_576.0),
    }
}

fn modified_age(now: i64, modified: i64) -> String {
    let seconds = now.saturating_sub(modified).max(0) / 1000;
    match seconds {
        0..60 => "just now".into(),
        60..3600 => format!("{}m ago", seconds / 60),
        3600..86400 => format!("{}h ago", seconds / 3600),
        _ => format!("{}d ago", seconds / 86400),
    }
}

fn items(rows: &[LocalSessionSummary], all: bool, startup: bool) -> Vec<SelectItem> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(i64::MAX as u128) as i64;
    rows.iter()
        .enumerate()
        .map(|(index, row)| {
            let title = clean(
                row.session
                    .title
                    .as_deref()
                    .or(row.first_prompt.as_deref())
                    .unwrap_or("(no messages)"),
            );
            let id = clean(&row.session.id);
            let short = id.chars().take(8).collect::<String>();
            let mut description = format!("{} · {short}", format_bytes(row.bytes));
            if startup {
                let time = row
                    .session
                    .modified_at_ms
                    .unwrap_or(row.session.created_at_ms);
                description = format!("{} · {description}", modified_age(now, time));
            }
            if all {
                let project = if startup {
                    row.session
                        .cwd
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or_else(|| row.session.cwd.to_str().unwrap_or(&row.directory))
                } else {
                    &row.directory
                };
                description = format!("{} · {description}", clean(project));
            }
            let extension = if startup { ".jsonl" } else { "" };
            SelectItem::new(&index.to_string(), &title)
                .with_description(&description)
                .with_search_text(&clean(&format!(
                    "{title} {short} {}{extension}",
                    row.file_stem
                )))
        })
        .collect()
}

fn selector(startup: bool, initial_empty: bool) -> Arc<PickerView> {
    let mut list = SelectList::new(Vec::new(), if startup { 12 } else { 10 });
    list.set_layout(SelectListLayoutOptions {
        min_primary_column_width: Some(28),
        max_primary_column_width: Some(72),
        truncate_primary: None,
    });
    let hint = if initial_empty {
        "No sessions for this project · Tab: all projects"
    } else {
        "Type to filter · Tab: all projects"
    };
    let view = SearchableSelectList::new(Some("Resume session"), Some(hint), Arc::new(list));
    Arc::new(PickerView::Search(Arc::new(view)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rpi_extcore::session_catalog::SessionSummary;

    fn summary(id: &str) -> LocalSessionSummary {
        LocalSessionSummary {
            session: SessionSummary {
                id: id.to_owned(),
                cwd: PathBuf::from("/work/project"),
                created_at_ms: 0,
                modified_at_ms: Some(0),
                title: Some("first".into()),
            },
            path: PathBuf::from("/work/sessions/first.jsonl"),
            file_stem: "first".into(),
            directory: "/work/project".into(),
            bytes: 2048,
            first_prompt: None,
            header_only: false,
        }
    }

    #[test]
    fn session_rows_strip_terminal_controls_from_host_strings() {
        let rows = items(&[summary("bad\x1b[2Jid\x1b]0;title\x07")], true, true);
        let description = rows[0].description.clone().unwrap_or_default();
        assert!(
            !description.contains('\x1b'),
            "raw control: {description:?}"
        );
        assert!(description.contains("badid"), "id lost: {description:?}");
    }
}
