use serde::Deserialize;
use serde_json::json;

use crate::options_picker::{clean, PickerView};
use crate::session::Session;
use rpi_tui::{SearchableSelectList, SelectItem, SelectList};
use std::collections::HashSet;
use std::sync::Arc;

// RPC returns newest first and caps a metadata request at 40 entries.
// Keep a bounded, searchable window even for a very long journal.
const PAGE_SIZE: usize = 40;
const MAX_PAGES: usize = 8;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Page {
    entries: Vec<Entry>,
    leaf_id: Option<String>,
    next_before_seq: Option<u64>,
}

#[derive(Deserialize)]
struct Entry {
    id: String,
    seq: u64,
    kind: String,
    preview: Option<String>,
}

pub(crate) struct Tree {
    pub view: Arc<PickerView>,
    page: Page,
    cursors: Vec<Option<u64>>,
}

impl Tree {
    pub async fn open(session: &Session) -> Result<Self, String> {
        let page = Self::load(session, None).await?;
        if page.entries.is_empty() {
            return Err("The current session has no entries to navigate.".into());
        }
        Ok(Self {
            view: selector(&page, "", None),
            page,
            cursors: vec![None],
        })
    }

    async fn load(session: &Session, mut cursor: Option<u64>) -> Result<Page, String> {
        let mut entries = Vec::new();
        let mut leaf_id = None;
        let mut ids = HashSet::new();
        for batch in 0..MAX_PAGES {
            let value = session
                .command(json!({"type":"get_session_tree","limit":PAGE_SIZE,"beforeSeq":cursor}))
                .await?;
            let page: Page = serde_json::from_value(value).map_err(|error| error.to_string())?;
            page.validate(cursor, &mut ids)?;
            if batch > 0 && page.leaf_id != leaf_id {
                return Err("Session tree changed while reading. Reopen /tree.".into());
            }
            leaf_id = page.leaf_id;
            entries.extend(page.entries);
            cursor = page.next_before_seq;
            if cursor.is_none() {
                break;
            }
        }
        entries.reverse();
        Ok(Page {
            entries,
            leaf_id,
            next_before_seq: cursor,
        })
    }

    pub fn selected(&self) -> Option<&str> {
        Some(&self.page.entries.get(self.view.index()?)?.id)
    }

    pub async fn turn(&mut self, session: &Session, older: bool) -> Result<(), String> {
        let cursor = if older {
            let Some(next) = self.page.next_before_seq else {
                return Ok(());
            };
            Some(next)
        } else if self.cursors.len() > 1 {
            self.cursors[self.cursors.len() - 2]
        } else {
            return Ok(());
        };
        let page = Self::load(session, cursor).await?;
        if page.leaf_id != self.page.leaf_id {
            return Err("Session tree changed while reading. Reopen /tree.".into());
        }
        self.view = selector(&page, &self.view.query(), Some(older));
        self.page = page;
        if older {
            self.cursors.push(cursor);
        } else {
            self.cursors.pop();
        }
        Ok(())
    }
}

impl Page {
    fn validate(&self, cursor: Option<u64>, ids: &mut HashSet<String>) -> Result<(), String> {
        let mut before = cursor;
        if self.entries.len() > PAGE_SIZE
            || self
                .next_before_seq
                .is_some_and(|next| self.entries.last().is_none_or(|e| e.seq != next))
            || self.entries.iter().any(|entry| {
                let invalid = entry.id.is_empty()
                    || !ids.insert(entry.id.clone())
                    || before.is_some_and(|n| entry.seq >= n);
                before = Some(entry.seq);
                invalid
            })
        {
            return Err("Invalid session tree page or cursor".into());
        }
        Ok(())
    }
}

fn selector(page: &Page, query: &str, older: Option<bool>) -> Arc<PickerView> {
    let current = page
        .entries
        .iter()
        .position(|e| Some(&e.id) == page.leaf_id.as_ref());
    let items = page
        .entries
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let id = e.id.chars().take(12).collect::<String>();
            let preview = e
                .preview
                .as_deref()
                .unwrap_or_default()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            let label = format!(
                "{} #{}{}",
                e.kind,
                e.seq,
                if Some(i) == current { " (current)" } else { "" }
            );
            let mut search = format!("{} {} {}", e.kind, e.seq, e.id);
            let description = if preview.is_empty() {
                id
            } else {
                search.push(' ');
                search.push_str(&preview);
                format!("{id} — {preview}")
            };
            SelectItem::new(&i.to_string(), &clean(&label))
                .with_description(&clean(&description))
                .with_search_text(&clean(&search))
        })
        .collect();
    let paginated = page.next_before_seq.is_some() || older.is_some();
    let hint = if paginated {
        "Type to filter · PgUp: older entries · PgDn: newer entries"
    } else {
        "Type to filter by entry type, sequence, or id"
    };
    let list = Arc::new(SelectList::new(items, 12));
    let view = Arc::new(SearchableSelectList::new(
        Some("Session tree"),
        Some(hint),
        list,
    ));
    if !query.is_empty() {
        view.set_search_text(query);
    } else if let Some(index) = older
        .map(|earlier| if earlier { usize::MAX } else { 0 })
        .or(current)
    {
        view.list().set_selected_index(index);
    }
    Arc::new(if paginated {
        PickerView::Page(view)
    } else {
        PickerView::Search(view)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page() -> Page {
        serde_json::from_value(json!({
            "entries":[
                {"id":"second","seq":9,"kind":"message","preview":"same  text"},
                {"id":"first","seq":4,"kind":"message","preview":"older  prompt"}
            ],
            "leafId":"second",
            "nextBeforeSeq":4
        }))
        .unwrap()
    }

    #[test]
    fn rejects_unstable_or_repeated_tree_pages() {
        let mut ids = HashSet::new();
        page().validate(Some(10), &mut ids).unwrap();
        assert!(page().validate(None, &mut ids).is_err());
        assert!(page().validate(Some(9), &mut HashSet::new()).is_err());
        let mut invalid = page();
        invalid.next_before_seq = Some(3);
        assert!(invalid.validate(None, &mut HashSet::new()).is_err());
        invalid.next_before_seq = None;
        invalid.entries.reverse();
        assert!(invalid.validate(None, &mut HashSet::new()).is_err());
    }

    #[test]
    fn centers_on_leaf_then_maps_filtered_selection_back_to_entry() {
        let mut page = page();
        page.entries.reverse();
        page.next_before_seq = None;
        let view = selector(&page, "", None);
        assert!(matches!(view.as_ref(), PickerView::Search(_)));
        assert_eq!(view.index(), Some(1));
        assert_eq!(selector(&page, "older prompt", None).index(), Some(0));
        assert_eq!(selector(&page, "same text", None).index(), Some(1));
        assert_eq!(selector(&page, "second", Some(true)).index(), Some(1));
        assert_eq!(selector(&page, "", Some(true)).index(), Some(1));
        assert_eq!(selector(&page, "", Some(false)).index(), Some(0));
    }
}
