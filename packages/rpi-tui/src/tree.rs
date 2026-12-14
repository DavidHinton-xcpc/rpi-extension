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
const MAX_PAGES: usize = 16;
const WINDOW: usize = MAX_PAGES * PAGE_SIZE;

#[derive(Default)]
struct Search {
    query: String,
    before: Option<u64>,
    hits: Vec<SelectItem>,
}

impl Search {
    fn include(&mut self, older: &Page) {
        // The native sort is stable. Prepend older rows so equal scores
        // break chronologically, even when a later page displaces a hit.
        let mut rows = older.items();
        rows.append(&mut self.hits);
        self.hits = rpi_tui::fuzzy_filter(&rows, &self.query, SelectItem::search_key);
        self.hits.truncate(WINDOW);
        self.before = older.next_before_seq;
    }
}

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
    search: Search,
    pending_selection: Option<String>,
}

impl Tree {
    pub async fn open(session: &Session) -> Result<Self, String> {
        let page = Self::load(session, None, MAX_PAGES).await?;
        if page.entries.is_empty() {
            return Err("The current session has no entries to navigate.".into());
        }
        Ok(Self {
            view: selector(&page, "", None),
            page,
            cursors: vec![None],
            search: Search::default(),
            pending_selection: None,
        })
    }

    async fn load(
        session: &Session,
        mut cursor: Option<u64>,
        pages: usize,
    ) -> Result<Page, String> {
        let mut entries = Vec::new();
        let mut leaf_id = None;
        let mut ids = HashSet::new();
        for batch in 0..pages {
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

    pub fn select(&mut self) -> Option<String> {
        // The list may still contain hits from the previous search. Preserve
        // Enter for this query only, never the index of a provisional row.
        if self.searching() {
            self.pending_selection = Some(self.view.query());
            return None;
        }
        match self.view.as_ref() {
            PickerView::Page(view) | PickerView::Search(view) => {
                Some(view.list().get_selected_item()?.value)
            }
            _ => None,
        }
    }

    pub fn take_pending_selection(&mut self) -> Option<String> {
        let query = self.pending_selection.take()?;
        if query != self.view.query() {
            return None;
        }
        self.select()
    }

    fn searching(&self) -> bool {
        matches!(self.view.as_ref(), PickerView::Page(_))
            && (self.search.before.is_some() || self.search.query != self.view.query())
    }

    // The host exposes only a newest-first metadata cursor. Advance at most
    // one RPC page per idle tick. A changed query cancels the previous scan.
    pub async fn search_step(&mut self, session: &Session) -> Result<bool, String> {
        let PickerView::Page(view) = self.view.as_ref() else {
            return Ok(false);
        };
        let query = self.view.query();
        if self.pending_selection.as_ref().is_some_and(|q| q != &query) {
            self.pending_selection = None;
        }
        if self.search.query != query {
            self.search = Search {
                query,
                ..Search::default()
            };
            if self.search.query.trim().is_empty() {
                view.list().set_items(self.page.items());
                return Ok(true);
            }
            if self.cursors.len() == 1 {
                self.search.include(&self.page);
            }
        } else if self.search.before.is_none() {
            return Ok(false);
        }
        let page = Self::load(session, self.search.before, 1).await?;
        if page.leaf_id != self.page.leaf_id {
            return Err("Session tree changed while reading. Reopen /tree.".into());
        }
        self.search.include(&page);
        if self.search.before.is_some() {
            return Ok(false);
        }
        // Only publish the final ranking. Use journal IDs as list values
        // because these hits can be outside the current navigation window.
        view.list().set_items(std::mem::take(&mut self.search.hits));
        Ok(true)
    }

    pub async fn turn(&mut self, session: &Session, older: bool) -> Result<(), String> {
        self.pending_selection = None;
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
        let page = Self::load(session, cursor, MAX_PAGES).await?;
        if page.leaf_id != self.page.leaf_id {
            return Err("Session tree changed while reading. Reopen /tree.".into());
        }
        // Explicit paging keeps the filter on the chosen window, so even
        // results beyond the best WINDOW matches remain reachable.
        self.search = Search {
            query: self.view.query(),
            ..Search::default()
        };
        self.view = selector(&page, &self.search.query, Some(older));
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
    fn items(&self) -> Vec<SelectItem> {
        self.entries
            .iter()
            .map(|e| {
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
                    if Some(&e.id) == self.leaf_id.as_ref() {
                        " (current)"
                    } else {
                        ""
                    }
                );
                let mut search = format!("{} {} {}", e.kind, e.seq, e.id);
                let description = if preview.is_empty() {
                    id
                } else {
                    search.push(' ');
                    search.push_str(&preview);
                    format!("{id} — {preview}")
                };
                SelectItem::new(&e.id, &clean(&label))
                    .with_description(&clean(&description))
                    .with_search_text(&clean(&search))
            })
            .collect()
    }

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
    let paginated = page.next_before_seq.is_some() || older.is_some();
    let hint = if paginated {
        "Type to search all entries · PgUp: older · PgDn: newer"
    } else {
        "Type to filter by entry type, sequence, or id"
    };
    let list = Arc::new(SelectList::new(page.items(), 12));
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
        let chosen = |query, older| {
            let view = selector(&page, query, older);
            let (PickerView::Page(list) | PickerView::Search(list)) = view.as_ref() else {
                panic!()
            };
            list.list().get_selected_item().unwrap().value
        };
        assert_eq!(chosen("", None), "second");
        assert_eq!(chosen("older prompt", None), "first");
        assert_eq!(chosen("same text", None), "second");
        assert_eq!(chosen("second", Some(true)), "second");
        assert_eq!(chosen("", Some(true)), "second");
        assert_eq!(chosen("", Some(false)), "first");
    }

    #[test]
    fn enter_waits_for_the_same_search_and_drops_stale_selection() {
        let page = page();
        let mut tree = Tree {
            view: selector(&page, "older", None),
            page,
            cursors: vec![None],
            search: Search::default(),
            pending_selection: None,
        };
        assert!(tree.select().is_none());
        tree.search.query = "older".into();
        assert_eq!(tree.take_pending_selection().as_deref(), Some("first"));
        assert!(tree.take_pending_selection().is_none());
        tree.view = selector(&tree.page, "same", None);
        assert!(tree.select().is_none());
        tree.view = selector(&tree.page, "older", None);
        assert!(tree.take_pending_selection().is_none());
    }

    #[test]
    fn older_hits_displace_weaker_matches_and_preserve_native_tie_order() {
        let mut search = Search {
            query: "turn000".into(),
            ..Search::default()
        };
        let mut recent = page();
        recent.entries = (0..WINDOW)
            .map(|n| Entry {
                id: format!("newer-{n}"),
                seq: n as u64 + 10,
                kind: "message".into(),
                preview: Some("t u r n 0 0 0".into()),
            })
            .collect();
        search.include(&recent);
        assert_eq!(search.hits.len(), WINDOW);
        let mut older = page();
        older.entries.reverse();
        older.entries[0].id = "aaaaaa".into();
        older.entries[1].id = "bbbbbb".into();
        older.next_before_seq = None;
        for entry in &mut older.entries {
            entry.preview = Some("turn000".into());
        }
        search.include(&older);
        assert_eq!(search.hits.len(), WINDOW);
        assert_eq!(search.hits[0].value, "aaaaaa");
        assert_eq!(search.hits[1].value, "bbbbbb");
        assert!(search.before.is_none());
    }
}
