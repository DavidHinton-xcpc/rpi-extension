//! Per-session ACP slash commands. Discovery uses the live host's inventory,
//! including its completion settings. Never read skill files in the adapter.
use super::{prompt_text, text_update, ContentBlock, HostSession, Session, Writer};
use serde_json::{json, Value};
use std::{collections::BTreeMap, time::Duration};
use tokio::sync::watch;

const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_COMMANDS: usize = 1024;
const MAX_PAGES: usize = 32;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    Compact,
    Skill,
    Extension,
    Reload,
}

#[derive(Default, PartialEq, Eq)]
pub(super) struct Catalog(BTreeMap<String, (Target, String)>);

impl Catalog {
    fn add(&mut self, target: Target, name: &str, description: &str) {
        if name.is_empty()
            || name.len() > 200
            || name
                .chars()
                .any(|c| c.is_whitespace() || c.is_control() || c == '/')
        {
            return;
        }
        let description = description.trim();
        let description = if description.is_empty() {
            name
        } else {
            description
        };
        self.0
            .entry(name.to_owned())
            .or_insert_with(|| (target, description.chars().take(240).collect()));
    }

    fn wire(&self) -> Vec<Value> {
        self.0
            .iter()
            .map(|(name, (target, description))| {
                let mut command = json!({"name": name, "description": description});
                let hint = match target {
                    Target::Compact | Target::Skill => Some("Optional instructions"),
                    Target::Extension => Some("Optional arguments"),
                    Target::Reload => None,
                };
                if let Some(hint) = hint {
                    command["input"] = json!({"hint": hint});
                }
                command
            })
            .collect()
    }

    async fn discover(host: &HostSession) -> Self {
        let mut result = Self::default();
        if host.supports_command("compact") {
            result.add(
                Target::Compact,
                "compact",
                "Compact the conversation context",
            );
        }
        if host.supports_command("reload_resources") {
            result.add(Target::Reload, "reload", "Reload native session resources");
        }
        // Independent budgets keep one optional RPC failure from hiding the other source.
        let (extensions, skills) = tokio::join!(
            tokio::time::timeout(DISCOVERY_TIMEOUT, extensions(host)),
            tokio::time::timeout(DISCOVERY_TIMEOUT, skills(host))
        );
        for group in [extensions, skills].into_iter().flatten().flatten() {
            result.0.extend(group.0);
        }
        result
    }
}

async fn extensions(host: &HostSession) -> Option<Catalog> {
    if !host.supports_command("get_commands") || !host.supports_command("execute_command") {
        return None;
    }
    let data = host
        .command("get_commands", json!({}), DISCOVERY_TIMEOUT)
        .await
        .ok()?;
    let mut cmds = Catalog::default();
    for row in data["commands"].as_array()?.iter().take(MAX_COMMANDS) {
        let Some(raw) = row["name"].as_str() else {
            continue;
        };
        let name = raw.strip_prefix('/').unwrap_or(raw);
        if matches!(name, "compact" | "reload")
            || name.starts_with("skill:")
            || name.starts_with("template:")
        {
            continue;
        }
        cmds.add(
            Target::Extension,
            name,
            row["description"].as_str().unwrap_or_default(),
        );
    }
    Some(cmds)
}

async fn skills(host: &HostSession) -> Option<Catalog> {
    if !host.supports_command("get_context_inventory") {
        return None;
    }
    let mut cmds = Catalog::default();
    let mut query = json!({"group":"skills","forCompletion":true,"limit":40,"offset":0});
    for _ in 0..MAX_PAGES {
        let page = host
            .command("get_context_inventory", query.clone(), DISCOVERY_TIMEOUT)
            .await
            .ok()?;
        let rows = page["items"].as_array()?;
        if rows.len() > 40 || query["offset"].as_u64()? + rows.len() as u64 > MAX_COMMANDS as u64 {
            return None;
        }
        if let Some(rev) = query.get("revision") {
            if page["revision"] != *rev {
                return None;
            }
        }
        for row in rows {
            let Some(name) = row["name"]
                .as_str()
                .filter(|s| !s.is_empty() && s.len() <= 194)
            else {
                continue;
            };
            cmds.add(
                Target::Skill,
                &format!("skill:{name}"),
                row["description"].as_str().unwrap_or_default(),
            );
        }
        if page["nextOffset"].is_null() {
            return Some(cmds);
        }
        let next = page["nextOffset"].as_u64()?;
        if rows.is_empty() || next != query["offset"].as_u64()? + rows.len() as u64 {
            return None;
        }
        if next >= MAX_COMMANDS as u64 {
            break;
        }
        query["revision"] = json!(page["revision"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 256)?);
        query["offset"] = json!(next);
        query["limit"] = json!(40.min(MAX_COMMANDS as u64 - next));
    }
    Some(cmds)
}

fn slash(blocks: &[ContentBlock]) -> Option<(String, String)> {
    if !blocks
        .iter()
        .all(|b| matches!(b, ContentBlock::Text { .. }))
    {
        return None;
    }
    let first = blocks.iter().find_map(|b| match b {
        ContentBlock::Text { text } if !text.trim().is_empty() => Some(text),
        _ => None,
    })?;
    if !first.trim_start().starts_with('/') {
        return None;
    }
    let text = prompt_text(blocks);
    let line = text.trim().strip_prefix('/')?;
    let (name, args) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
    if name.is_empty()
        || name == "compact"
        || name.starts_with("skill:")
        || name.starts_with("template:")
    {
        return None;
    }
    Some((name.to_owned(), args.trim_start().to_owned()))
}

impl Session {
    pub(crate) async fn announce_commands(&self, writer: &Writer, id: &str, force: bool) {
        let mut current = self.commands.lock().await;
        let next = tokio::select! {
            _ = writer.terminal() => return,
            result = Catalog::discover(&self.rpc) => result,
        };
        if (!force && next == *current) || (current.0.is_empty() && next.0.is_empty()) {
            return;
        }
        let commands = next.wire();
        *current = next;
        writer
            .notify(
                "session/update",
                json!({"sessionId":id,"update":{
                    "sessionUpdate":"available_commands_update","availableCommands":commands
                }}),
            )
            .await;
    }

    /// Only advertised extension commands take this route. A mixed prompt or
    /// an unknown slash line stays on the original native prompt path.
    pub(super) async fn slash_command(
        &self,
        writer: &Writer,
        id: &str,
        blocks: &[ContentBlock],
        cancel: Option<&watch::Receiver<bool>>,
    ) -> Result<Option<&'static str>, String> {
        let Some((name, args)) = slash(blocks) else {
            return Ok(None);
        };
        let Some(target) = self
            .commands
            .lock()
            .await
            .0
            .get(&name)
            .map(|(target, _)| *target)
        else {
            return Ok(None);
        };
        let _lease = self.rpc.try_run_lease()?;
        if cancel.is_some_and(|rx| *rx.borrow()) {
            return Ok(Some("cancelled"));
        }
        let (kind, params) = match target {
            Target::Extension => ("execute_command", json!({"command":name,"args":args})),
            Target::Reload if args.is_empty() => ("reload_resources", json!({})),
            Target::Reload => return Err("/reload does not take arguments".into()),
            _ => return Ok(None),
        };
        // Native extension callbacks cannot be aborted. Keep the lease until
        // the response or timeout, and never retry a potentially mutating call.
        let result = self
            .rpc
            .command(kind, params, Duration::from_secs(30))
            .await;
        if cancel.is_some_and(|rx| *rx.borrow()) {
            return Ok(Some("cancelled"));
        }
        let result = result?;
        let text = if target == Target::Reload {
            let summary = result["summary"]
                .as_str()
                .unwrap_or("Native resource reload finished");
            if result["hadErrors"] == true {
                self.announce_commands(writer, id, true).await;
                return Err(summary.to_owned());
            }
            summary.to_owned()
        } else {
            match result["kind"].as_str() {
                Some("selector" | "editor" | "input") => {
                    return Err(format!("/{name} requires an interactive terminal"))
                }
                _ => result
                    .as_str()
                    .or_else(|| result["text"].as_str())
                    .map(str::to_owned)
                    .unwrap_or_else(|| {
                        if result.is_null() {
                            String::new()
                        } else {
                            result.to_string()
                        }
                    }),
            }
        };
        if !text.is_empty() {
            writer
                .notify(
                    "session/update",
                    json!({"sessionId":id,"update":text_update(json!({"text":text}))}),
                )
                .await;
        }
        self.announce_commands(writer, id, target == Target::Reload)
            .await;
        Ok(Some("end_turn"))
    }
}

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;
