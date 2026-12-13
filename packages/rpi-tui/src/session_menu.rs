//! The startup and in-session choosers share the same native file index.
use crate::options_picker::{clean, PickerView};
use rpi_extcore::service::{self, LocalSessionIndex, LocalSessionSummary, Service};
use rpi_tui::{SearchableSelectList, SelectItem, SelectList, SelectListLayoutOptions};
use std::{path::PathBuf, sync::Arc};

pub(crate) struct SessionMenu {
    pub view: Arc<PickerView>,
    index: LocalSessionIndex,
    project: String,
    exclude: Option<String>,
    startup: bool,
    all: bool,
    rows: Vec<LocalSessionSummary>,
    visible: usize,
    initial_empty: bool,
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
            view: selector(&[], false, false, false, None),
            project,
            index,
            exclude: launcher.map(str::to_owned),
            startup,
            all: false,
            rows: vec![],
            visible: 0,
            initial_empty: true,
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

    /// Yield to the input loop between bounded batches. Rebuild geometrically
    /// for large directories, keeping the selected row and filter intact.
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
        if !self.all {
            self.initial_empty = self.rows.is_empty();
        }
        let previous = (self.visible > 0).then_some(self.view.index()).flatten();
        let query = self.view.query();
        self.view = selector(
            &self.rows,
            self.all,
            self.startup,
            self.initial_empty,
            Some((&query, previous)),
        );
        self.visible = self.rows.len();
        Ok(true)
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

fn selector(
    rows: &[LocalSessionSummary],
    all: bool,
    startup: bool,
    initial_empty: bool,
    previous: Option<(&str, Option<usize>)>,
) -> Arc<PickerView> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(i64::MAX as u128) as i64;
    let items = rows
        .iter()
        .enumerate()
        .map(|(index, row)| {
            let title = clean(
                row.session
                    .title
                    .as_deref()
                    .or(row.first_prompt.as_deref())
                    .unwrap_or("(no messages)"),
            );
            let id = &row.session.id;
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
        .collect::<Vec<_>>();
    let (query, old) = previous.unwrap_or_default();
    let selected = old.and_then(|index| {
        if query.is_empty() {
            return Some(index);
        }
        let id = index.to_string();
        rpi_tui::fuzzy_filter(&items, query, |item| item.search_key())
            .iter()
            .position(|item| item.value == id)
    });
    let mut list = SelectList::new(items, if startup { 12 } else { 10 });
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
    if !query.is_empty() {
        view.set_search_text(query);
    }
    if let Some(i) = selected {
        view.list().set_selected_index(i);
    }
    Arc::new(PickerView::Search(Arc::new(view)))
}
