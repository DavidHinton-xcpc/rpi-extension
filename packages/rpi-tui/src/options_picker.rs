use serde_json::Value;

use crossterm::event::KeyEvent;
use rpi_tui::{
    Component, Focusable, SearchableSelectList, SelectItem, SelectList, SettingItem, SettingsList,
};
use std::sync::Arc;

#[derive(Clone, Copy)]
pub(crate) enum SettingsPage {
    Model,
    Thinking,
    DefaultModel,
    DefaultThinking,
    Scope,
    Theme,
    Images,
}

#[derive(Clone)]
pub(crate) enum Pick {
    Set(Value),
    HttpTimeout {
        label: &'static str,
        millis: u64,
    },
    Model {
        request: Value,
        display: String,
        ambiguous: bool,
    },
    Provider {
        id: String,
        description: String,
        keywords: String,
    },
    RemoveProvider,
    DeleteProvider {
        id: String,
        count: usize,
    },
    AddProvider,
    ToggleTool(String, Option<String>),
    Theme(crate::appearance::ThemeChoice),
    InlineImages(bool),
    HideThinking(bool),
    CopyOnSelect(bool),
    EditorPadding(usize),
    DoubleEscape(crate::appearance::DoubleEscape),
    TerminalProgress(bool),
    QuietStartup(bool),
    CollapseChangelog(bool),
    CacheMissNotices(bool),
    TidyMode(bool),
    AutocompleteItems(usize),
    ToggleScopedModel {
        name: String,
        enabled: bool,
    },
    Settings(SettingsPage),
    Login {
        provider: String,
        oauth: bool,
        description: String,
    },
    Logout {
        provider: String,
        oauth: bool,
    },
}

pub(crate) struct OptionRow {
    pub label: String,
    // A provider may supply a literal " (current)" in a model ID or title.
    pub current: bool,
    pub pick: Pick,
}

pub(crate) struct OptionsPicker {
    pub view: Arc<PickerView>,
    rows: Vec<OptionRow>,
    pub scope: Option<Vec<String>>,
}

pub(crate) enum PickerView {
    List(Arc<SelectList>),
    Search(Arc<SearchableSelectList>),
    Page(Arc<SearchableSelectList>),
    Settings(Arc<SettingsList>),
}

// get_available_tools returns registry names only. Match the built-in snippets
// from rpi-cli/builtin_tools.rs, leaving external tools a neutral fallback.
fn tool_description(name: &str) -> &'static str {
    match name {
        "read" => "Read file contents",
        "bash" => "Execute Bash commands (Bash/POSIX syntax, also on Windows)",
        "powershell" => "Execute PowerShell commands on Windows",
        "edit" => "Find/replace edits to existing files",
        "write" => "Create or overwrite files",
        "docs" => "Look up rpi commands, extensions, Pi package compatibility and .rpi configuration instead of guessing",
        "durable" => "Prototype native session/lane durable workflow and manual queue",
        _ => "Toggle tool on/off",
    }
}

impl PickerView {
    pub fn component(&self) -> Arc<dyn Component> {
        match self {
            Self::List(list) => list.clone(),
            Self::Page(list) | Self::Search(list) => list.clone(),
            Self::Settings(list) => list.clone(),
        }
    }

    pub fn focus(&self, focused: bool) {
        if let Self::Page(list) | Self::Search(list) = self {
            list.set_focused(focused)
        }
    }

    pub fn key(&self, key: KeyEvent) {
        match self {
            Self::List(list) => list.handle_key(key),
            Self::Page(list) | Self::Search(list) => list.handle_key(key),
            Self::Settings(list) => list.handle_key(key),
        }
    }

    pub fn paste(&self, text: &str) {
        if let Self::Page(list) | Self::Search(list) = self {
            list.input().handle_paste(text)
        }
    }

    pub fn query(&self) -> String {
        if let Self::Page(view) | Self::Search(view) = self {
            view.input().get_value()
        } else {
            String::new()
        }
    }

    pub fn index(&self) -> Option<usize> {
        match self {
            Self::List(list) => list.get_selected_item()?.value,
            Self::Page(list) | Self::Search(list) => list.list().get_selected_item()?.value,
            Self::Settings(list) => list.get_selected()?.key,
        }
        .parse()
        .ok()
    }

    pub fn settings_index(&self) -> Option<usize> {
        matches!(self, Self::Settings(_))
            .then(|| self.index())
            .flatten()
    }
}

pub(crate) fn clean(text: &str) -> String {
    rpi_tui::strip_ansi(text)
        .chars()
        .filter(|c| !c.is_control())
        .collect()
}

// The native fuzzy matcher scores all tokens. Include a supplied display
// name once and leave the fallback title out of the search key.
fn model_search_text(mut identity: String, display: &str) -> String {
    if !display.is_empty() {
        identity.push(' ');
        identity.push_str(display);
    }
    clean(&identity)
}

pub(crate) fn model_title(request: &Value, display: &str) -> String {
    let id = request["modelId"].as_str().unwrap_or_default();
    let title = if display.is_empty() {
        id.rsplit([':', '/'])
            .next()
            .filter(|part| !part.is_empty())
            .unwrap_or(id)
    } else {
        display
    };
    clean(title)
}

fn item(index: usize, row: &OptionRow) -> SelectItem {
    let key = index.to_string();
    let label = clean(&row.label);
    let name = label.as_str();
    let selected = if row.current { " (current)" } else { "" };
    let (title, description) = match &row.pick {
        Pick::AddProvider => {
            return SelectItem::new(&key, "+ Add new provider")
                .with_description("Interactive form → writes ~/.rpi/agent/models.json")
                .with_search_text("add new provider")
        }
        Pick::RemoveProvider => {
            return SelectItem::new(&key, "- Remove provider")
                .with_description("Delete a models.json provider")
                .with_search_text("remove delete provider")
        }
        Pick::DeleteProvider { id, count } => {
            let display = clean(crate::provider_menu::display_name(id));
            return SelectItem::new(&key, &display)
                .with_description(&format!(
                    "{count} model(s) · will be removed from models.json"
                ))
                .with_search_text(&clean(&format!("{display} {id} remove delete")));
        }
        Pick::Provider {
            id,
            description,
            keywords,
        } => {
            let display = clean(crate::provider_menu::display_name(id));
            return SelectItem::new(&key, &display)
                .with_description(&clean(&format!("{description}{selected}")))
                .with_search_text(&clean(&format!("{display} {id} {keywords}")));
        }
        Pick::Login {
            provider,
            description,
            ..
        } => {
            let display = clean(crate::provider_menu::display_name(provider));
            return SelectItem::new(&key, &display)
                .with_description(&clean(description))
                .with_search_text(&clean(&format!(
                    "{display} {provider} {description} login oauth"
                )));
        }
        Pick::Logout { provider, oauth } => {
            let display = clean(crate::provider_menu::display_name(provider));
            let kind = if *oauth { "OAuth" } else { "API key" };
            return SelectItem::new(&key, &display)
                .with_description(&format!("{kind} · remove saved credentials"))
                .with_search_text(&clean(&format!("{display} {provider} {kind} logout")));
        }
        Pick::ToggleTool(name, _) => {
            return SelectItem::new(&key, &label)
                .with_search_text(&clean(name))
                .with_description(tool_description(name))
        }
        Pick::ToggleScopedModel { name, enabled } => {
            let (provider, id) = name.split_once('/').unwrap_or(("", name));
            let on = *enabled;
            let mark = if on { "[x]" } else { "[ ]" };
            let status = if on { "in scope" } else { "off" };
            return SelectItem::new(&key, &clean(&format!("{mark} {id}")))
                .with_description(&clean(&format!("{provider} · {status}")))
                .with_search_text(&model_search_text(format!("{provider} {id}"), &label));
        }
        Pick::Model {
            request: data,
            display,
            ..
        } => {
            let id = data["modelId"].as_str().unwrap_or_default();
            let provider = data["provider"].as_str().unwrap_or_default();
            return SelectItem::new(&key, &model_title(data, display))
                .with_description(&format!("{name}{selected}"))
                .with_search_text(&model_search_text(
                    format!("{provider} {name} {provider} {id}"),
                    display,
                ));
        }
        Pick::Set(data) if data["thinkingLevel"].is_string() || data["level"].is_string() => (
            name,
            match name {
                "off" => "Off — No reasoning",
                "minimal" => "Minimal — Brief reasoning (~1k tokens)",
                "low" => "Low — Light reasoning (~2k tokens)",
                "medium" => "Medium — Moderate reasoning (~80% of max)",
                "high" => "High — Extensive reasoning (~95% of max)",
                "xhigh" => "Xhigh — Near-maximal reasoning",
                "max" => "Max — Maximum reasoning",
                _ => "Provider-defined reasoning effort",
            },
        ),
        Pick::InlineImages(true)
            if rpi_tui::get_capabilities().protocol == rpi_tui::ImageProtocol::None =>
        {
            return SelectItem::new(&key, "Yes")
                .with_description("Inline images (this terminal shows placeholders)")
        }
        Pick::InlineImages(true) => ("Yes", "Inline images"),
        Pick::InlineImages(false) => ("No", "Placeholder only"),
        Pick::Theme(_) => match name {
            "dark" => ("Dark", "Default dark theme"),
            "light" => ("Light", "Light background"),
            "monochrome" => ("Monochrome", "No color accents"),
            _ if selected.is_empty() => return SelectItem::new(&key, name),
            _ => (name, "Custom theme"),
        },
        _ => return SelectItem::new(&key, &label).with_search_text(name),
    };
    SelectItem::new(&key, title)
        .with_description(&format!("{description}{selected}"))
        .with_search_text(name)
}

pub fn in_scope(scope: &[String], name: &str) -> bool {
    let id = name.split_once('/').map_or(name, |(_, id)| id);
    scope
        .iter()
        .any(|entry| entry.eq_ignore_ascii_case(name) || entry.eq_ignore_ascii_case(id))
}

impl OptionsPicker {
    pub fn new(title: &'static str, rows: Vec<OptionRow>) -> Result<Self, String> {
        if rows.is_empty() {
            return Err(format!("{title} are unavailable for this session"));
        }
        let items = rows
            .iter()
            .enumerate()
            .map(|(index, row)| item(index, row))
            .collect();
        let mut list = SelectList::new(items, 10);
        if title == "Providers" {
            list.set_layout(rpi_tui::SelectListLayoutOptions {
                min_primary_column_width: Some(20),
                max_primary_column_width: Some(36),
                truncate_primary: None,
            });
        }
        if title == "Cycle scope" {
            list.set_layout(rpi_tui::SelectListLayoutOptions {
                min_primary_column_width: Some(24),
                max_primary_column_width: Some(48),
                truncate_primary: None,
            });
        }
        let list = Arc::new(list);
        if let Some(i) = rows.iter().position(|r| r.current) {
            list.set_selected_index(i)
        }
        let search = match title {
            "Filter tools" => Some((title, "Type to filter · Enter toggles · Esc closes")),
            "Models" => Some(("Select model", "Type to filter by name, provider, or id")),
            "Default model" => Some(("Default model", "Type to filter by name, provider, or id")),
            "Providers" => Some((
                "Select provider",
                "Type to filter providers · Enter selects · Esc cancels",
            )),
            "Remove provider" => Some((title, "Type to filter · Enter deletes · Esc cancels")),
            "Saved providers" => Some((
                "Log out provider",
                "Type to filter providers · Enter removes · Esc cancels",
            )),
            "Sign in to provider" => Some((
                "Log in to provider",
                "Type to filter providers · Enter selects · Esc cancels",
            )),
            "Cycle scope" => Some((title, "Type to filter · Enter toggles · Esc saves")),
            _ => None,
        };
        let view = match search {
            Some((title, hint)) => PickerView::Search(Arc::new(SearchableSelectList::new(
                Some(title),
                Some(hint),
                list,
            ))),
            None => PickerView::List(list),
        };
        Ok(Self {
            view: Arc::new(view),
            rows,
            scope: None,
        })
    }

    pub fn with_filter(self, filter: &str) -> Self {
        if let PickerView::Search(list) = self.view.as_ref() {
            if !filter.is_empty() {
                list.set_search_text(filter)
            }
        }
        self
    }

    pub fn selected(&self) -> Option<Pick> {
        Some(self.rows.get(self.view.index()?)?.pick.clone())
    }

    // Replacing the input to restore its text also moves the caret to the
    // end. Only the checkbox rows change when a model or tool is toggled.
    fn refresh_toggles(&self) {
        let list = match self.view.as_ref() {
            PickerView::Search(view) => view.list(),
            PickerView::List(list) => list,
            _ => return,
        };
        let query = self.view.query();
        let items = self
            .rows
            .iter()
            .enumerate()
            .map(|(i, row)| item(i, row))
            .collect::<Vec<_>>();
        let selected = self.view.index().and_then(|index| {
            if query.is_empty() {
                return Some(index);
            }
            let key = index.to_string();
            rpi_tui::fuzzy_filter(&items, &query, |i| i.search_key())
                .iter()
                .position(|i| i.value == key)
        });
        list.set_items(items);
        if !query.is_empty() {
            list.set_filter(&query);
        }
        if let Some(position) = selected {
            list.set_selected_index(position);
        }
    }

    pub fn update_tools(&mut self, rows: Vec<OptionRow>) -> Result<(), String> {
        if rows.is_empty() {
            return Err("Tools are unavailable for this session".into());
        }
        self.rows = rows;
        self.refresh_toggles();
        Ok(())
    }

    pub fn toggle_scope(&mut self, key: &str) -> Result<(), String> {
        let mut scope = self.scope.clone().ok_or("No active model scope")?;
        let (_, id) = key.split_once('/').ok_or("Invalid model identity")?;
        let bare = scope.iter().any(|entry| entry.eq_ignore_ascii_case(id));
        let before = scope.len();
        scope.retain(|entry| !entry.eq_ignore_ascii_case(key) && !entry.eq_ignore_ascii_case(id));
        if scope.len() == before {
            scope.push(key.to_owned());
        } else if bare {
            // A legacy bare id selects every provider with that model id.
            for row in &self.rows {
                if let Pick::ToggleScopedModel { name, .. } = &row.pick {
                    if !name.eq_ignore_ascii_case(key)
                        && name
                            .split_once('/')
                            .is_some_and(|(_, other)| other.eq_ignore_ascii_case(id))
                        && !scope.iter().any(|entry| entry.eq_ignore_ascii_case(name))
                    {
                        scope.push(name.clone());
                    }
                }
            }
        }
        for row in &mut self.rows {
            if let Pick::ToggleScopedModel { name, enabled } = &mut row.pick {
                *enabled = in_scope(&scope, name);
            }
        }
        self.scope = Some(scope);
        self.refresh_toggles();
        Ok(())
    }

    pub fn settings(items: Vec<(SettingItem, Pick)>, selected: usize) -> Self {
        let mut rows = Vec::new();
        let items = items
            .into_iter()
            .enumerate()
            .map(|(i, (mut item, pick))| {
                item.key = i.to_string();
                item.value = clean(&item.value);
                rows.push(OptionRow {
                    label: item.label.clone(),
                    current: false,
                    pick,
                });
                item
            })
            .collect();
        let list = Arc::new(SettingsList::new(items));
        list.set_selected(selected);
        Self {
            view: Arc::new(PickerView::Settings(list)),
            rows,
            scope: None,
        }
    }
}

pub(crate) fn settings_menu(
    p: &crate::appearance::Preferences,
    hidden: bool,
    images: bool,
    defaults: Option<(String, String)>,
    timeout: Option<String>,
    index: usize,
) -> OptionsPicker {
    use crate::appearance::DoubleEscape;
    let mut items = Vec::new();
    let mut row = |name: &str, value: &str, description: &str, pick: Pick| {
        let value = clean(value);
        let description = clean(description);
        let mut item = SettingItem::new("", name, &value).with_description(description.as_str());
        if matches!(pick, Pick::Settings(_)) {
            item = item.with_submenu();
        }
        items.push((item, pick));
    };
    row(
        "Theme",
        &p.theme,
        "Color theme for the interface",
        Pick::Settings(SettingsPage::Theme),
    );
    if let Some((model, thinking)) = defaults {
        row(
            "Default model",
            &model,
            "Saved default model for new sessions",
            Pick::Settings(SettingsPage::DefaultModel),
        );
        row(
            "Default thinking",
            &thinking,
            "Saved default thinking level",
            Pick::Settings(SettingsPage::DefaultThinking),
        );
    }
    let scope = if p.scoped_models.is_empty() {
        "all models".to_owned()
    } else {
        format!("{} model(s)", p.scoped_models.len())
    };
    row(
        "Cycle scope",
        &scope,
        "Models enabled for Ctrl+P cycling",
        Pick::Settings(SettingsPage::Scope),
    );
    row(
        "Hide thinking",
        &hidden.to_string(),
        "Hide thinking blocks in assistant responses",
        Pick::HideThinking(!hidden),
    );
    row(
        "Show images",
        &images.to_string(),
        if rpi_tui::get_capabilities().protocol != rpi_tui::ImageProtocol::None {
            "Render images inline in the terminal"
        } else {
            "Terminal cannot display inline images; previews stay as placeholders"
        },
        Pick::InlineImages(!images),
    );
    row(
        "Cache miss notices",
        &p.cache_miss_notices.to_string(),
        "Transcript notices for prompt-cache costs",
        Pick::CacheMissNotices(!p.cache_miss_notices),
    );
    row(
        "Quiet startup",
        &p.quiet_startup.to_string(),
        "Disable the verbose startup listing (applies on restart)",
        Pick::QuietStartup(!p.quiet_startup),
    );
    row(
        "Collapse changelog",
        &p.collapse_changelog.to_string(),
        "Show a compact upgrade notice (applies on restart)",
        Pick::CollapseChangelog(!p.collapse_changelog),
    );
    row(
        "Terminal progress",
        &p.terminal_progress.to_string(),
        "OSC 9;4 progress in the terminal tab bar (applies on restart)",
        Pick::TerminalProgress(!p.terminal_progress),
    );
    row(
        "Fullscreen copy on select",
        &p.copy_on_select.to_string(),
        "Copy selected text automatically in fullscreen mode",
        Pick::CopyOnSelect(!p.copy_on_select),
    );
    let (current, next) = match p.double_escape {
        DoubleEscape::Tree => ("tree", DoubleEscape::Fork),
        DoubleEscape::Fork => ("fork", DoubleEscape::None),
        DoubleEscape::None => ("none", DoubleEscape::Tree),
    };
    row(
        "Double-escape action",
        current,
        "Esc Esc with an empty editor (applies on restart)",
        Pick::DoubleEscape(next),
    );
    row(
        "Editor padding",
        &p.editor_padding.to_string(),
        "Horizontal editor padding, 0-3 (applies on restart)",
        Pick::EditorPadding((p.editor_padding.min(3) + 1) % 4),
    );
    let choices = [3, 5, 7, 10, 15, 20];
    let next = choices
        .iter()
        .position(|&v| v == p.autocomplete_items)
        .map_or(0, |i| (i + 1) % choices.len());
    row(
        "Autocomplete max items",
        &p.autocomplete_items.to_string(),
        "Max autocomplete rows, 3-20 (applies on restart)",
        Pick::AutocompleteItems(choices[next]),
    );
    if let Some(current) = timeout {
        let (label, millis) = match current.as_str() {
            "30s" => ("1m", 60_000),
            "1m" => ("5m", 300_000),
            "5m" => ("disabled", 0),
            _ => ("30s", 30_000),
        };
        row(
            "HTTP idle timeout",
            &current,
            "Idle gap allowed while awaiting HTTP data (applies on restart)",
            Pick::HttpTimeout { label, millis },
        );
    }
    row(
        "Tidy mode",
        &p.tui_tidy_mode.to_string(),
        "Group finished tool calls (Ctrl+O expands all)",
        Pick::TidyMode(!p.tui_tidy_mode),
    );
    OptionsPicker::settings(items, index)
}

pub(crate) fn command(value: &Value) -> Option<Arc<PickerView>> {
    let items: Vec<_> = value["items"]
        .as_array()?
        .iter()
        .enumerate()
        .filter_map(|(i, item)| {
            let value = item.as_str().or_else(|| item["value"].as_str())?;
            let label = clean(item["label"].as_str().unwrap_or(value));
            let mut row = SelectItem::new(&i.to_string(), &label);
            if let Some(desc) = item["description"].as_str() {
                row = row.with_description(&clean(desc));
            }
            Some(row)
        })
        .collect();
    (!items.is_empty()).then(|| Arc::new(PickerView::List(Arc::new(SelectList::new(items, 10)))))
}

pub(crate) fn page(
    title: &str,
    hint: &str,
    items: Vec<SelectItem>,
    query: &str,
    selected: usize,
) -> Arc<PickerView> {
    let list = Arc::new(SelectList::new(items, 12));
    list.set_selected_index(selected);
    let view = SearchableSelectList::new(Some(title), Some(hint), list);
    if !query.is_empty() {
        view.set_search_text(query)
    }
    Arc::new(PickerView::Page(Arc::new(view)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyCode, KeyModifiers};

    #[test]
    fn scope_preserves_other_providers_and_the_filtered_selection() {
        let scope = vec!["shared".to_owned()];
        let rows = ["a/shared", "b/shared", "c/other"]
            .into_iter()
            .map(|name| OptionRow {
                label: name.to_owned(),
                current: false,
                pick: Pick::ToggleScopedModel {
                    name: name.to_owned(),
                    enabled: in_scope(&scope, name),
                },
            })
            .collect();
        let mut picker = OptionsPicker::new("Cycle scope", rows)
            .unwrap()
            .with_filter("shared");
        picker.scope = Some(scope);
        picker
            .view
            .key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        let Some(Pick::ToggleScopedModel {
            name,
            enabled: true,
        }) = picker.selected()
        else {
            panic!()
        };
        assert_eq!(name, "b/shared");
        picker
            .view
            .key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
        picker.toggle_scope(&name).unwrap();
        assert_eq!(picker.view.query(), "shared");
        assert_eq!(picker.view.index(), Some(1));
        assert!(matches!(
            picker.selected(),
            Some(Pick::ToggleScopedModel { enabled: false, .. })
        ));
        picker.view.paste("X");
        assert_eq!(picker.view.query(), "shareXd");
        assert_eq!(picker.scope.unwrap(), ["a/shared"]);
    }

    #[test]
    fn filtered_tool_refresh_preserves_the_insertion_point() {
        let rows = |mark| {
            vec![OptionRow {
                label: format!("[{mark}] read"),
                current: false,
                pick: Pick::ToggleTool("read".into(), None),
            }]
        };
        let mut picker = OptionsPicker::new("Filter tools", rows('x'))
            .unwrap()
            .with_filter("red");
        picker
            .view
            .key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
        picker.update_tools(rows(' ')).unwrap();
        picker
            .view
            .key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE));
        assert_eq!(picker.view.query(), "read");
        assert_eq!(picker.view.index(), Some(0));
    }

    #[test]
    fn model_title_fallback_does_not_add_query_tokens() {
        for (id, title) in [("odd:", "odd:"), ("dir/", "dir/"), ("dir/model", "model")] {
            let row = OptionRow {
                label: format!("p/{id}"),
                current: true,
                pick: Pick::Model {
                    request: serde_json::json!({"provider":"p","modelId":id}),
                    display: String::new(),
                    ambiguous: false,
                },
            };
            let result = item(1, &row);
            assert_eq!(result.label, title);
            assert_eq!(result.search_key(), format!("p p/{id} p {id}"));
            assert_eq!(result.description.unwrap(), format!("p/{id} (current)"));
        }
    }

    #[test]
    fn untrusted_labels_cannot_inject_terminal_commands_or_rows() {
        assert_eq!(clean("\x1b[31mread\x1b[0m\r\n\tme"), "readme");
    }

    #[test]
    fn settings_values_strip_terminal_controls() {
        let preferences = crate::appearance::Preferences::default();
        let picker = settings_menu(
            &preferences,
            false,
            false,
            Some(("bad\x1b[2Jmodel".into(), "hi\x1b]0;title\x07gh".into())),
            None,
            0,
        );
        let rows = picker.view.component().render(120).join("\n");
        assert!(!rows.contains("\x1b[2J"), "raw CSI: {rows:?}");
        assert!(!rows.contains("\x1b]0;"), "raw OSC: {rows:?}");
        let plain = rpi_tui::strip_ansi(&rows);
        assert!(plain.contains("badmodel"), "value lost: {plain:?}");
        assert!(plain.contains("high"), "value lost: {plain:?}");
    }
}
