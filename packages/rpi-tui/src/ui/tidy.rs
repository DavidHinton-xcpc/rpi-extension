//! Optional projection of the current transcript page. The underlying rows
//! remain the source for both normal rendering and expanded tool details.
use super::AssistantRow;
use rpi_tui::{
    bash_execution::BashExecutionComponent, component::RenderedDocument, theme,
    thinking_region::marker, utils::truncate_to_width, Component, Container,
    ToolExecutionComponent,
};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    Arc, Mutex,
};

#[derive(Default)]
pub(super) struct Transcript {
    pub rows: Arc<Container>,
    enabled: Arc<AtomicBool>,
    expanded: AtomicBool,
    query: Mutex<String>,
}

/// Count top-level starts only. Keep the live total even if a tool reports
/// a missing name, and bound the number of separate labels for long runs.
#[derive(Default)]
pub(crate) struct Counts {
    pub total: usize,
    kinds: BTreeMap<String, usize>,
}

impl Counts {
    pub fn record(&mut self, name: &str) {
        self.total += 1;
        let name = clean(name, 48);
        if !name.is_empty() && (self.kinds.len() < 32 || self.kinds.contains_key(&name)) {
            *self.kinds.entry(name).or_default() += 1;
        }
    }

    fn breakdown(&self) -> String {
        let mut kinds = self.kinds.iter().collect::<Vec<_>>();
        kinds.sort_by_key(|(_, n)| std::cmp::Reverse(**n));
        let mut text = String::new();
        for (name, n) in kinds {
            text.push_str(&format!(" · {name} ×{n}"));
        }
        text
    }
}

struct RunSummary {
    original: rpi_tui::Text,
    compact: String,
    enabled: Arc<AtomicBool>,
}

impl Component for RunSummary {
    fn render(&self, width: usize) -> Vec<String> {
        if !self.enabled.load(Relaxed) {
            return self.original.render(width);
        }
        vec![theme()
            .colors
            .muted
            .fg(&truncate_to_width(&self.compact, width, "…"))]
    }
    fn invalidate(&self) {
        self.original.invalidate();
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

/// A slot retains its identity when a preview becomes a live tool and then
/// a journal card. Provider call IDs can repeat across replies or branches.
pub(super) struct Slot {
    pub body: Container,
    id: usize,
    call: Mutex<Option<Arc<Call>>>,
    diff: Mutex<Option<DiffPreview>>,
    mutation_note: Mutex<Option<String>>,
    group_open: AtomicBool,
    detail_open: AtomicBool,
}

struct DiffPreview {
    card: Arc<ToolExecutionComponent>,
    text: String,
    layout: Option<(usize, u64)>,
}

struct Call {
    name: String,
    label: String,
    search: Mutex<Option<SearchText>>,
}

/// Keep only the current layout of a completed call. Replacing the live
/// call with a journal card drops this index along with the old Call.
struct SearchText {
    layout: (usize, u64),
    text: String,
    last_query: String,
    found: Hit,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Hit {
    None,
    Label,
    Body,
    Both,
}

impl Call {
    fn locate(&self, text: &str, query: &str) -> Hit {
        match (
            self.label.to_lowercase().contains(query),
            text.contains(query),
        ) {
            (true, true) => Hit::Both,
            (true, false) => Hit::Label,
            (false, true) => Hit::Body,
            (false, false) => Hit::None,
        }
    }

    fn matches(&self, slot: &Slot, query: &str, width: usize) -> Hit {
        if query.is_empty() {
            return Hit::None;
        }
        let layout = (width, rpi_tui::theme::theme_revision());
        let mut cache = self.search.lock().unwrap();
        if let Some(index) = cache.as_mut().filter(|index| index.layout == layout) {
            // Spinner frames must not rescan long unchanged outputs.
            if index.last_query != query {
                index.found = self.locate(&index.text, query);
                query.clone_into(&mut index.last_query);
            }
            return index.found;
        }
        // Keep label and body separate: the same path or command can occur
        // in both, but only the native card should contribute those hits.
        let mut text = String::new();
        slot.expand(true);
        let doc = slot.render_document(width);
        for line in (0..doc.len()).filter_map(|i| doc.line(i)) {
            text.push('\n');
            text.push_str(&rpi_tui::strip_ansi(line).trim_end().to_lowercase());
        }
        let found = self.locate(&text, query);
        *cache = Some(SearchText {
            layout,
            text,
            last_query: query.to_owned(),
            found,
        });
        found
    }
}

impl Slot {
    pub fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(1);
        Self {
            body: Container::new(),
            id: NEXT.fetch_add(1, Relaxed),
            call: Mutex::default(),
            diff: Default::default(),
            mutation_note: Mutex::default(),
            group_open: AtomicBool::new(false),
            detail_open: AtomicBool::new(false),
        }
    }

    /// A settled card can replace the live one in this slot. Bind the
    /// preview to the new card even if the terminal width did not change.
    pub fn set_diff_preview(&self, card: &Arc<ToolExecutionComponent>, details: &Value) {
        *self.diff.lock().unwrap() =
            details["diff"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(|diff| DiffPreview {
                    card: card.clone(),
                    text: super::tools::safe_excerpt(diff, 64 * 1024),
                    layout: None,
                });
    }

    fn diff_width(&self, width: Option<usize>) {
        if let Some(diff) = self.diff.lock().unwrap().as_mut() {
            let layout = width.map(|w| (w, rpi_tui::theme::theme_revision()));
            if diff.layout != layout {
                diff.card.set_diff(
                    width
                        .map(|w| rpi_tui::diff::render_diff(&diff.text, w))
                        .unwrap_or_default(),
                );
                diff.layout = layout;
            }
        }
    }

    pub fn finish(&self, name: &str, args: &str, note: Option<&str>, details: &Value, error: bool) {
        let code = details["exitCode"]
            .as_i64()
            .or_else(|| details["exit_code"].as_i64());
        let pinned = error
            || code.is_some_and(|n| n != 0)
            || details["cancelled"] == true
            || matches!(name, "edit" | "write" | "apply_patch")
            || super::tools::is_ask_user_tool(name)
            || details["diff"].is_string();
        if matches!(name, "edit" | "write") {
            *self.mutation_note.lock().unwrap() = note.filter(|_| !error).map(|s| clean(s, 64));
        }
        let mut call = self.call.lock().unwrap();
        if pinned {
            *call = None;
            return;
        }
        let name = clean(name, 48);
        let args = serde_json::from_str::<Value>(args).unwrap_or_default();
        let mut label = name.clone();
        if let Some(value) = ["path", "command", "pattern", "query"]
            .iter()
            .find_map(|k| args[*k].as_str())
            .filter(|s| !s.is_empty())
        {
            label.push(' ');
            label.push_str(&clean(value, 120));
        }
        if let Some(note) = note {
            label.push(' ');
            label.push_str(&clean(note, 64));
        } else if let Some(code) = code {
            label.push_str(&format!(" → exit {code}"));
        }
        *call = Some(Arc::new(Call {
            name,
            label,
            search: Mutex::default(),
        }));
    }

    fn expand(&self, value: bool) {
        let Some(card) = self.body.get_children().into_iter().next() else {
            return;
        };
        if let Some(tool) = card.as_any().downcast_ref::<ToolExecutionComponent>() {
            if tool.is_expanded() != value {
                tool.set_expanded(value);
            }
        } else if let Some(bash) = card.as_any().downcast_ref::<BashExecutionComponent>() {
            if bash.is_expanded() != value {
                bash.set_expanded(value);
            }
        }
    }
}

fn clean(text: &str, limit: usize) -> String {
    let mut text = super::tools::safe_excerpt(text, limit * 4);
    text.retain(|ch| !matches!(ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'));
    truncate_to_width(
        &text.split_whitespace().collect::<Vec<_>>().join(" "),
        limit,
        "…",
    )
}

impl Component for Slot {
    fn render(&self, width: usize) -> Vec<String> {
        self.body.render(width)
    }
    fn render_document(&self, width: usize) -> RenderedDocument {
        self.body.render_document(width)
    }
    fn invalidate(&self) {
        self.body.invalidate();
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

impl Transcript {
    pub fn add_summary(&self, line: String, counts: &Counts) {
        self.rows.add_child(Arc::new(RunSummary {
            compact: format!(" {}{}", rpi_tui::strip_ansi(&line), counts.breakdown()),
            original: rpi_tui::Text::new(line, 1, 0),
            enabled: self.enabled.clone(),
        }));
    }

    pub fn enabled(&self) -> bool {
        self.enabled.load(Relaxed)
    }

    pub fn configure(&self, enabled: bool, expanded: bool) {
        self.enabled.store(enabled, Relaxed);
        self.expanded.store(expanded, Relaxed);
        self.query.lock().unwrap().clear();
        for row in self.rows.get_children() {
            if let Some(slot) = row.as_any().downcast_ref::<Slot>() {
                slot.group_open.store(false, Relaxed);
                slot.detail_open.store(false, Relaxed);
                slot.expand(expanded);
                if !enabled {
                    slot.diff_width(None);
                }
            }
        }
    }

    pub fn toggle(&self, id: &str) -> bool {
        let Some((kind, number)) = id.split_once('-') else {
            return false;
        };
        let Ok(number) = number.parse::<usize>() else {
            return false;
        };
        if !self.enabled() || self.expanded.load(Relaxed) {
            return false;
        }
        for row in self.rows.get_children() {
            let Some(slot) = row.as_any().downcast_ref::<Slot>() else {
                continue;
            };
            if slot.id != number {
                continue;
            }
            match kind {
                "group" => {
                    slot.group_open.fetch_xor(true, Relaxed);
                }
                "call" => {
                    slot.detail_open.fetch_xor(true, Relaxed);
                }
                _ => return false,
            }
            return true;
        }
        false
    }

    /// Match during layout so live completions, page replacements and
    /// viewport changes use the same width and content as the visible rows.
    pub fn search(&self, query: &str) -> bool {
        if !self.enabled() {
            return false;
        }
        *self.query.lock().unwrap() = query.to_lowercase();
        true
    }
}

type Group<'a> = Vec<(&'a Slot, Arc<Call>, Hit)>;

fn heading(kind: &str, id: usize, text: &str, width: usize) -> RenderedDocument {
    let text = truncate_to_width(text, width, "…");
    let region = marker(&format!("{kind}-{id}"), rpi_tui::visible_width(&text));
    RenderedDocument::from_lines(vec![format!("{region}{}", theme().colors.muted.fg(&text))])
}

fn flush(doc: &mut RenderedDocument, group: &mut Group<'_>, width: usize, expanded: bool) {
    let Some((first, _, _)) = group.first() else {
        return;
    };
    let open = expanded
        || first.group_open.load(Relaxed)
        || group.iter().any(|(_, _, hit)| *hit != Hit::None);
    let arrow = if open { '▾' } else { '▸' };
    let count = group.len();
    let mut title = format!(
        "  {arrow} {count} call{}",
        if count == 1 { "" } else { "s" }
    );
    let mut kinds = Counts::default();
    for (_, call, _) in group.iter() {
        kinds.record(&call.name);
    }
    title.push_str(&kinds.breakdown());
    doc.append(heading("group", first.id, &title, width));
    if open {
        for (slot, call, hit) in group.iter() {
            let detail = expanded || slot.detail_open.load(Relaxed) || *hit != Hit::None;
            // During search expose missing metadata even with Ctrl+O. Skip
            // the extra heading when it would repeat a native card match.
            if *hit == Hit::Label || (!expanded && *hit != Hit::Both) {
                let arrow = if detail { '▾' } else { '▸' };
                let label = format!("  │ {arrow} ✓ {}", call.label);
                if *hit == Hit::Label && rpi_tui::visible_width(&label) > width {
                    for line in rpi_tui::utils::wrap_text_with_ansi(&label, width.max(1)) {
                        doc.append(heading("call", slot.id, &line, width));
                    }
                } else {
                    doc.append(heading("call", slot.id, &label, width));
                }
            }
            if detail {
                slot.expand(true);
                doc.append(slot.render_document(width));
            }
        }
    }
    group.clear();
}

impl Component for Transcript {
    fn render(&self, width: usize) -> Vec<String> {
        self.render_document(width).lines(0, usize::MAX)
    }
    fn render_document(&self, width: usize) -> RenderedDocument {
        if !self.enabled() {
            return self.rows.render_document(width);
        }
        let query = self.query.lock().unwrap().clone();
        let expanded = self.expanded.load(Relaxed);
        let rows = self.rows.get_children();
        let mut doc = RenderedDocument::default();
        let mut group = Vec::new();
        for row in &rows {
            if let Some(slot) = row.as_any().downcast_ref::<Slot>() {
                slot.diff_width(Some(width));
                if !expanded || !query.is_empty() {
                    if let Some(call) = slot.call.lock().unwrap().clone() {
                        let matched = call.matches(slot, &query, width);
                        group.push((slot, call, matched));
                        continue;
                    }
                }
            }
            let body = row.render_document(width);
            // Assistant messages containing only tool calls are empty carriers.
            if body.is_empty() && row.as_any().is::<AssistantRow>() {
                continue;
            }
            flush(&mut doc, &mut group, width, expanded);
            // Edits stay outside groups. Ctrl+O hides their native change
            // counts, so restore a matching statistic while searching.
            if expanded && !query.is_empty() {
                if let Some(slot) = row.as_any().downcast_ref::<Slot>() {
                    if let Some(note) = slot
                        .mutation_note
                        .lock()
                        .unwrap()
                        .as_deref()
                        .filter(|s| s.contains(&query))
                    {
                        let text = truncate_to_width(&format!("  {note}"), width, "…");
                        doc.append(RenderedDocument::from_lines(vec![theme()
                            .colors
                            .muted
                            .fg(&text)]));
                    }
                }
            }
            doc.append(body);
        }
        flush(&mut doc, &mut group, width, expanded);
        doc
    }
    fn invalidate(&self) {
        self.rows.invalidate();
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rpi_tui::{AssistantBlock, Text};
    use serde_json::json;

    fn call(view: &Transcript, name: &str, result: &str) -> Arc<Slot> {
        let slot = Arc::new(Slot::new());
        let card = Arc::new(ToolExecutionComponent::new(name, "{}"));
        card.set_result(result, false);
        slot.body.add_child(card);
        slot.finish(name, "{}", None, &Value::Null, false);
        view.rows.add_child(slot.clone());
        slot
    }

    fn plain(view: &Transcript) -> String {
        rpi_tui::strip_ansi(&view.render(80).join("\n"))
    }

    #[test]
    fn groups_only_adjacent_successes_and_restores_the_original_document() {
        let view = Transcript::default();
        call(&view, "read", "first");
        let carrier = Arc::new(AssistantRow::new(0, true, false));
        carrier.update(&[], true);
        view.rows.add_child(carrier);
        call(&view, "read", "second");
        let answer = Arc::new(AssistantRow::new(1, true, false));
        answer.update(&[AssistantBlock::Text("reply".into())], true);
        view.rows.add_child(answer);
        call(&view, "bash", "third");
        view.rows.add_child(Arc::new(Text::new("user", 0, 0)));
        call(&view, "bash", "fourth");
        let original = view.render(80);
        view.configure(true, false);
        let text = plain(&view);
        assert!(text.contains("▸ 2 calls · read ×2"), "{text}");
        assert_eq!(text.matches("▸ 1 call · bash ×1").count(), 2);
        assert!(text.contains("user") && text.contains("reply"));
        assert!(!text.contains("first"));
        view.configure(false, false);
        assert_eq!(original, view.render(80));
    }

    #[test]
    fn keep_errors_changes_questions_and_incomplete_calls_visible() {
        let view = Transcript::default();
        view.configure(true, false);
        for (name, details, error) in [
            ("read", Value::Null, true),
            ("edit", Value::Null, false),
            ("write", Value::Null, false),
            ("ask_user", Value::Null, false),
            ("custom", json!({"diff":"+ line"}), false),
            ("bash", json!({"exitCode":7}), false),
            ("bash", json!({"cancelled":true}), false),
        ] {
            let slot = call(&view, name, "visible");
            slot.finish(name, "{}", None, &details, error);
        }
        let pending = Arc::new(Slot::new());
        pending.body.add_child(Arc::new(Text::new("running", 0, 0)));
        view.rows.add_child(pending);
        let text = plain(&view);
        assert_eq!(text.matches("visible").count(), 7);
        assert!(text.contains("running") && !text.contains("1 call"));
    }

    #[test]
    fn search_restores_manual_expansion_and_stale_clicks_are_ignored() {
        let view = Transcript::default();
        view.configure(true, false);
        let a = call(&view, "read", "opened");
        call(&view, "bash", "hidden result");
        let id = format!("group-{}", a.id);
        assert!(view.toggle(&id));
        assert!(view.toggle(&format!("call-{}", a.id)));
        let before = plain(&view);
        assert!(before.contains("opened") && !before.contains("hidden result"));
        assert!(view.search("HIDDEN"));
        assert!(plain(&view).contains("hidden result"));
        view.search("");
        assert_eq!(plain(&view), before);
        view.rows.clear();
        call(&view, "read", "another page");
        assert!(!view.toggle(&id));
        assert!(!plain(&view).contains("another page"));
    }

    #[test]
    fn repeated_searches_reuse_the_card_until_layout_or_content_changes() {
        struct Probe(AtomicUsize);
        impl Component for Probe {
            fn render(&self, _: usize) -> Vec<String> {
                self.0.fetch_add(1, Relaxed);
                vec!["probe output".to_owned()]
            }
            fn invalidate(&self) {}
            fn as_any(&self) -> &dyn std::any::Any {
                self
            }
        }

        let view = Transcript::default();
        view.configure(true, false);
        let slot = Arc::new(Slot::new());
        let probe = Arc::new(Probe(AtomicUsize::new(0)));
        slot.body.add_child(probe.clone());
        slot.finish("read", "{}", Some("→ 120 lines"), &Value::Null, false);
        view.rows.add_child(slot.clone());
        for query in ["missing", "missing1", "missing12", "missing12"] {
            view.search(query);
            assert!(plain(&view).contains("▸ 1 call"));
        }
        assert_eq!(probe.0.load(Relaxed), 1);
        view.render(42);
        assert_eq!(probe.0.load(Relaxed), 2);
        view.search("120 LINES");
        assert!(plain(&view).contains("→ 120 lines"));
        // A committed result replaces the live result in the same slot.
        slot.finish("read", "{}", Some("→ 3 lines"), &Value::Null, false);
        assert!(plain(&view).contains("▸ 1 call"));
        view.rows.clear();
        call(&view, "bash", "found 120 lines after reload");
        assert!(plain(&view).contains("found 120 lines after reload"));
    }

    #[test]
    fn tool_metadata_is_searchable_without_counting_the_same_heading_twice() {
        let view = Transcript::default();
        let slot = call(&view, "bash", "unique output");
        slot.finish(
            "bash",
            r#"{"command":"unique output"}"#,
            None,
            &json!({"exitCode":0}),
            false,
        );
        for expanded in [false, true] {
            view.configure(true, expanded);
            view.search("exit 0");
            assert_eq!(plain(&view).matches("exit 0").count(), 1);
            view.search("unique output");
            assert_eq!(plain(&view).matches("unique output").count(), 1);
            view.search("");
            assert_eq!(plain(&view).contains("unique output"), expanded);
        }
    }

    #[test]
    fn a_live_write_preview_follows_card_replacement_and_the_mode_toggle() {
        let view = Transcript::default();
        let details = json!({"diff":"-1 old\n+1 new"});
        let mut row = super::super::tools::ToolRow::new(&view.rows, "write", "{}", false);
        row.result(&json!("saved"), true, &details, 80, false, false);
        assert!(!plain(&view).contains("new"));
        view.configure(true, false);
        assert!(plain(&view).contains("new"));
        let message = json!({"toolName":"write", "content":"saved", "details":details});
        super::super::tools::ToolRow::history(&view.rows, Some(row), &message, "{}", false, false);
        assert_eq!(plain(&view).matches("new").count(), 1);
        view.configure(false, false);
        assert!(!plain(&view).contains("new"));
    }

    #[test]
    fn labels_are_bounded_single_line_and_cannot_inject_regions() {
        let view = Transcript::default();
        view.configure(true, false);
        let slot = call(&view, "read", "body");
        let args =
            json!({"path":format!("a\n{}\u{202e}{}", marker("group-123", 50), "界".repeat(120))});
        slot.finish("read", &args.to_string(), None, &Value::Null, false);
        assert!(view.toggle(&format!("group-{}", slot.id)));
        for width in [8, 42, 116] {
            let rows = view.render(width);
            assert_eq!(rows.len(), 2);
            assert_eq!(rpi_tui::collect_thinking_regions(&rows).len(), 2);
            assert!(rows
                .iter()
                .all(|line| rpi_tui::visible_width(line) <= width
                    && !line.contains(['\n', '\u{202e}'])));
        }
    }
}
