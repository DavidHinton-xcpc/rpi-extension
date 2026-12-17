use serde::Deserialize;
use serde_json::{json, Value};

use crate::options_picker::{self, clean, PickerView};
use crate::session::Session;
use rpi_extcore::service::{local_hidden_skills, LoadedSkillSource};
use rpi_tui::SelectItem;
use std::{collections::HashSet, path::PathBuf, sync::Arc};

const PAGE_SIZE: usize = 8;
const INVENTORY_PAGE_SIZE: usize = 40;
// Each native page is at most 32 KiB. A selector can still browse beyond
// the preview budget using the host cursor without loading every entry.
const INVENTORY_PAGES: usize = 16;

#[derive(Clone, Copy)]
pub(crate) enum Group {
    Files,
    Skills,
    Templates,
}

impl Group {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "files" => Some(Self::Files),
            "skills" => Some(Self::Skills),
            "templates" => Some(Self::Templates),
            _ => None,
        }
    }

    fn wire(self) -> &'static str {
        match self {
            Self::Files => "files",
            Self::Skills => "skills",
            Self::Templates => "templates",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Files => "Context files",
            Self::Skills => "Loaded skills",
            Self::Templates => "Prompt templates",
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Page {
    items: Vec<Item>,
    total: usize,
    revision: String,
    next_offset: Option<usize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Item {
    name: String,
    description: Option<String>,
    path: Option<PathBuf>,
    disable_model_invocation: Option<bool>,
}

impl Item {
    fn summary(&self, group: Group) -> String {
        let hidden = if self.disable_model_invocation == Some(true) {
            " [hidden]"
        } else {
            ""
        };
        let name = clean(&self.name);
        let description = clean(self.description.as_deref().unwrap_or("(no description)"))
            .chars()
            .take(72)
            .collect::<String>();
        match group {
            Group::Files => name,
            Group::Skills => format!("{name}{hidden} — {description}"),
            Group::Templates => format!("/{name} — {description}"),
        }
    }
}

impl Page {
    fn validate(&self, offset: usize, limit: usize, revision: Option<&str>) -> Result<(), String> {
        let end = offset
            .checked_add(self.items.len())
            .ok_or("Invalid native resource offset")?;
        if self.items.len() > limit
            || end > self.total
            || self.revision.is_empty()
            || revision.is_some_and(|expected| expected != self.revision)
            || (end < self.total && self.items.is_empty())
            || self.next_offset != (end < self.total).then_some(end)
        {
            return Err("Invalid native resource page".into());
        }
        Ok(())
    }

    // Exact profiles expose model visibility separately. When read is
    // unavailable, all skills are invisible, so it says nothing about the flag.
    fn apply_visibility(&mut self, state: &Value) {
        if !state["modelEffectiveTools"]
            .as_array()
            .is_some_and(|names| names.iter().any(|name| name == "read"))
        {
            return;
        }
        let hidden: std::collections::HashSet<_> = state["loadedSkills"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|item| item["modelVisible"] == false)
            .filter_map(|item| item["name"].as_str())
            .collect();
        for item in &mut self.items {
            item.disable_model_invocation
                .get_or_insert(hidden.contains(item.name.as_str()));
        }
    }
}

// Ordinary v1 revisions omit invocation flags. Capture them once when the
// host loads (or reloads) resources, even if the welcome screen is hidden.
#[derive(Default)]
pub(crate) struct SkillVisibility {
    revision: String,
    hidden: HashSet<String>,
}

impl SkillVisibility {
    pub async fn load(&mut self, session: &Session) -> Option<(usize, Vec<String>)> {
        *self = Self::default();
        let page = ResourceBrowser::inventory(session, Group::Skills)
            .await
            .ok()?;
        if let Session::Local { service, id, host } = session {
            if session.is_local_terminal() && host.ready()["resourceState"]["enabled"] != true {
                let rows = page
                    .items
                    .iter()
                    .filter(|item| item.disable_model_invocation.is_none())
                    .filter_map(|item| {
                        Some(LoadedSkillSource {
                            name: item.name.clone(),
                            description: item.description.clone()?,
                            path: item.path.clone()?,
                        })
                    })
                    .collect();
                self.hidden = local_hidden_skills(service, id, rows).await;
                self.revision = page.revision;
            }
        }
        Some((
            page.total,
            page.items.into_iter().map(|item| item.name).collect(),
        ))
    }

    fn apply(&self, page: &mut Page) {
        if self.revision == page.revision {
            for item in &mut page.items {
                if self.hidden.contains(&item.name) {
                    item.disable_model_invocation.get_or_insert(true);
                }
            }
        }
    }
}

pub(crate) struct ResourceBrowser {
    pub view: Arc<PickerView>,
    browse: Option<Browse>,
}

struct Browse {
    group: Group,
    query: String,
    cursors: Vec<usize>,
    page: Page,
}

impl ResourceBrowser {
    pub async fn open(session: &Session, group: Group) -> Result<Self, String> {
        let page = Self::read(session, group, "", 0, None, PAGE_SIZE).await?;
        Ok(Self {
            view: selector(group, &page, ""),
            browse: Some(Browse {
                group,
                query: String::new(),
                cursors: vec![0],
                page,
            }),
        })
    }

    async fn read(
        session: &Session,
        group: Group,
        query: &str,
        offset: usize,
        revision: Option<&str>,
        limit: usize,
    ) -> Result<Page, String> {
        let reply = session
            .command(json!({"type":"get_context_inventory","group":group.wire(),
            "query":query,"offset":offset,"revision":revision,"limit":limit}))
            .await?;
        let page: Page = serde_json::from_value(reply).map_err(|error| error.to_string())?;
        page.validate(offset, limit, revision)?;
        Ok(page)
    }

    async fn inventory(session: &Session, group: Group) -> Result<Page, String> {
        let mut page = Self::read(session, group, "", 0, None, INVENTORY_PAGE_SIZE).await?;
        let budget = if session.is_local_terminal() {
            INVENTORY_PAGES
        } else {
            4
        };
        for _ in 1..budget {
            let Some(offset) = page.next_offset else {
                break;
            };
            let next = Self::read(
                session,
                group,
                "",
                offset,
                Some(&page.revision),
                INVENTORY_PAGE_SIZE,
            )
            .await?;
            if next.total != page.total {
                return Err("The loaded resource inventory changed. Reopen it to continue.".into());
            }
            page.items.extend(next.items);
            page.next_offset = next.next_offset;
        }
        Ok(page)
    }

    pub(crate) async fn names(
        session: &Session,
        group: Group,
    ) -> Result<(usize, Vec<String>), String> {
        let page = Self::inventory(session, group).await?;
        Ok((
            page.total,
            page.items.into_iter().map(|item| item.name).collect(),
        ))
    }

    async fn summaries(
        session: &Session,
        group: Group,
        visibility: &SkillVisibility,
    ) -> Result<Page, String> {
        let mut page = Self::inventory(session, group).await?;
        if matches!(group, Group::Skills)
            && !page.items.is_empty()
            && matches!(session, Session::Local { host, .. } if host.ready()["resourceState"]["enabled"] == true)
        {
            if let Ok(state) = session.command(json!({"type":"get_resource_state"})).await {
                page.apply_visibility(&state);
            }
        } else if matches!(group, Group::Skills) {
            visibility.apply(&mut page);
        }
        Ok(page)
    }

    // Use the same loaded registry to validate an explicit command before
    // sending it as a prompt. Never guess an arbitrary filesystem path.
    pub async fn contains(session: &Session, group: Group, name: &str) -> Result<bool, String> {
        let reply = session
            .command(json!({"type":"get_context_inventory","group":group.wire(),
            "name":name,"limit":1}))
            .await?;
        if reply["promptSyntax"] != "resource-v1" {
            return Err("This RPC host cannot invoke loaded resources".into());
        }
        Ok(reply["items"][0]["name"].as_str() == Some(name))
    }

    pub async fn skills(
        session: &Session,
        visibility: &SkillVisibility,
    ) -> Result<Vec<String>, String> {
        let mut lines = vec!["🧩 Skills available in this session:".to_owned()];
        let page = Self::summaries(session, Group::Skills, visibility).await?;
        if page.total == 0 {
            lines.push("  (none discovered — create .rpi/skills/ or ~/.rpi/agent/skills/)".into());
            return Ok(lines);
        }
        for item in &page.items {
            lines.push(format!("  • {}", item.summary(Group::Skills)));
        }
        if page.next_offset.is_some() {
            lines.push("  … /context browse skills".into());
        }
        lines.push("  Invoke with: /skill:<name> [instructions]".into());
        lines.push("  Compatibility: /skills <name> [instructions]".into());
        Ok(lines)
    }

    pub async fn overview(session: &Session, visibility: &SkillVisibility) -> Result<Self, String> {
        let mut lines = vec!["📂 Discovered resources for this session:".to_owned()];
        for (group, label, empty) in [
            (Group::Files, "Context", "(no context files loaded)"),
            (
                Group::Skills,
                "Skills",
                "(none discovered — create .rpi/skills/ or ~/.rpi/agent/skills/)",
            ),
            (
                Group::Templates,
                "Prompt templates",
                "(none — create .rpi/prompts/ or ~/.rpi/agent/prompts/)",
            ),
        ] {
            let page = Self::summaries(session, group, visibility).await?;
            if page.total == 0 {
                lines.push(format!("  {label}: {empty}"));
                continue;
            }
            lines.push(format!("  {label} ({}):", page.total));
            for item in &page.items {
                lines.push(format!("    • {}", item.summary(group)));
            }
            if page.next_offset.is_some() {
                lines.push(format!("    … /context browse {}", group.wire()));
            }
        }
        lines.push(
            "  Use --no-skills/-ns, --no-prompt-templates/-np, --no-context-files/-nc to suppress."
                .into(),
        );
        let items = lines
            .into_iter()
            .enumerate()
            .map(|(i, line)| {
                let line = clean(&line);
                SelectItem::new(&i.to_string(), &line).with_search_text(&line)
            })
            .collect();
        let list = Arc::new(rpi_tui::SelectList::new(items, 10));
        let view = Arc::new(PickerView::Search(Arc::new(
            rpi_tui::SearchableSelectList::new(
                Some("Context — loaded resources"),
                Some("Esc/Enter close · Type to filter · ↑/↓ browse · /usage for token totals"),
                list,
            ),
        )));
        Ok(Self { view, browse: None })
    }

    pub async fn turn(&mut self, session: &Session, older: bool) -> Result<(), String> {
        let Some(browse) = &mut self.browse else {
            return Ok(());
        };
        let query = self.view.query();
        if browse.query != query {
            browse.page = Self::read(session, browse.group, &query, 0, None, PAGE_SIZE).await?;
            browse.query = query;
            browse.cursors.truncate(1);
        } else if older {
            let Some(next) = browse.page.next_offset else {
                return Ok(());
            };
            browse.page = Self::read(
                session,
                browse.group,
                &query,
                next,
                Some(&browse.page.revision),
                PAGE_SIZE,
            )
            .await?;
            browse.cursors.push(next);
        } else if browse.cursors.len() > 1 {
            let offset = browse.cursors[browse.cursors.len() - 2];
            browse.page = Self::read(
                session,
                browse.group,
                &query,
                offset,
                Some(&browse.page.revision),
                PAGE_SIZE,
            )
            .await?;
            browse.cursors.pop();
        }
        self.view = selector(browse.group, &browse.page, &browse.query);
        Ok(())
    }

    pub fn selected(&self) -> Option<Option<String>> {
        let Some(browse) = &self.browse else {
            return Some(None);
        };
        let item = browse.page.items.get(self.view.index()?)?;
        Some(match browse.group {
            Group::Files => None,
            Group::Skills => Some(format!("/skills {} ", item.name)),
            Group::Templates => Some(format!("/template:{} ", item.name)),
        })
    }
}

fn selector(group: Group, page: &Page, query: &str) -> Arc<PickerView> {
    let items = page
        .items
        .iter()
        .enumerate()
        .map(|(i, item)| {
            let name = clean(&item.name);
            let description = clean(item.description.as_deref().unwrap_or_default());
            SelectItem::new(&i.to_string(), &name)
                .with_description(&description)
                .with_search_text(&format!("{name} {description}"))
        })
        .collect();
    options_picker::page(
        group.title(),
        "Type to filter · PgUp/PgDn browse pages · Esc closes",
        items,
        query,
        0,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page() -> Page {
        serde_json::from_value(json!({
            "revision":"current", "total":2, "nextOffset":1,
            "items":[{"name":"sample","description":"Fixture"}]
        }))
        .unwrap()
    }

    #[test]
    fn cursor_must_match_consumed_rows_and_the_inventory_revision() {
        let mut page = page();
        assert!(page.validate(0, 40, None).is_ok());
        assert!(page.validate(0, 40, Some("stale")).is_err());
        assert!(page.validate(0, 0, None).is_err());
        assert!(page.validate(usize::MAX, 40, None).is_err());
        page.next_offset = Some(2);
        assert!(page.validate(0, 40, None).is_err());
        page.next_offset = None;
        assert!(page.validate(0, 40, None).is_err());
        assert!(page.validate(1, 40, Some("current")).is_ok());
        page.items.clear();
        page.next_offset = Some(1);
        assert!(page.validate(1, 40, None).is_err());
    }

    #[test]
    fn snapshot_supplements_only_missing_flags_from_the_same_inventory() {
        let visibility = SkillVisibility {
            revision: "current".into(),
            hidden: HashSet::from(["sample".into()]),
        };
        let mut items = page();
        items.revision = "stale".into();
        visibility.apply(&mut items);
        assert_eq!(items.items[0].disable_model_invocation, None);
        items.revision = "current".into();
        visibility.apply(&mut items);
        assert_eq!(items.items[0].disable_model_invocation, Some(true));
        items.items[0].disable_model_invocation = Some(false);
        visibility.apply(&mut items);
        assert_eq!(items.items[0].disable_model_invocation, Some(false));
    }

    #[test]
    fn summaries_strip_terminal_controls_from_names_and_descriptions() {
        let page: Page = serde_json::from_value(json!({
            "revision":"current", "total":1, "nextOffset":null,
            "items":[{
                "name":"sk\u{1b}]0;title\u{7}ill",
                "description":"Use\u{1b}[2J it"
            }]
        }))
        .unwrap();
        let summary = page.items[0].summary(Group::Skills);
        assert!(!summary.contains('\x1b'), "raw control: {summary:?}");
        assert!(
            summary.contains("skill") && summary.contains("Use it"),
            "readable text lost: {summary:?}"
        );
    }

    #[test]
    fn an_exact_profile_without_read_does_not_mark_every_skill_hidden() {
        let mut page = page();
        let mut state = json!({
            "modelEffectiveTools":["edit"],
            "loadedSkills":[{"name":"sample","modelVisible":false}]
        });
        page.apply_visibility(&state);
        assert_eq!(page.items[0].summary(Group::Skills), "sample — Fixture");
        state["modelEffectiveTools"] = json!(["read"]);
        page.apply_visibility(&state);
        assert_eq!(
            page.items[0].summary(Group::Skills),
            "sample [hidden] — Fixture"
        );
    }
}
