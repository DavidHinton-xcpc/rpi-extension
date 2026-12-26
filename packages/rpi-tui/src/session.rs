use std::{sync::Arc, time::Duration};

use rpi_extcore::{
    host::HostSession,
    service::{self, MessagePageQuery, Service},
};
use serde_json::{json, Value};

use crate::remote::RemoteSession;

// Match the native BranchEntryPageQuery default. Display cursors are native
// entry sequences, not array indexes (some entries have no visible row).
pub(crate) const HISTORY_PAGE_SIZE: usize = 50;

pub(crate) const RELOAD_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Clone)]
pub enum Session {
    Local {
        service: Arc<Service>,
        host: Arc<HostSession>,
        id: String,
    },
    Remote(Arc<RemoteSession>),
}

impl Session {
    pub(crate) fn is_local_terminal(&self) -> bool {
        matches!(self, Self::Local {host, ..} if host.ready()["sharedHostArea"].is_null())
    }

    pub(crate) async fn local_resources(&self) -> Option<std::path::PathBuf> {
        match self {
            Self::Local { service, id, .. } if self.is_local_terminal() => {
                service::local_session_resource_dir(service, id).await
            }
            _ => None,
        }
    }

    pub fn supports(&self, kind: &str) -> bool {
        match self {
            Self::Local { host, .. } => {
                let ready = host.ready();
                ready["supportedCommands"].is_null() || host.supports_command(kind)
            }
            Self::Remote(_) => true,
        }
    }

    pub async fn available_tools(&self) -> Result<Value, String> {
        let mut data = self.command(json!({"type":"get_available_tools"})).await?;
        if let Self::Local { host, .. } = self {
            let ready = host.ready();
            apply_legacy_tool_policy(&mut data, &ready["resourceState"]["setActiveTools"]);
        }
        Ok(data)
    }

    /// A local /new or /fork swaps storage in the native UI. Here the new
    /// session has a separate RPC child, so reapply only live lane choices.
    /// Never copy credentials, defaults, trust, or fixed resource policies.
    pub async fn carry_lane_choices(&self, next: &str) -> Result<(), String> {
        let Self::Local { service, .. } = self else {
            return Ok(());
        };
        let target = Self::Local {
            host: service
                .live_session(next)
                .await
                .ok_or("New session is unavailable")?,
            service: service.clone(),
            id: next.to_owned(),
        };
        let from = self.command(json!({"type":"get_state"})).await?;
        let mut to = target.command(json!({"type":"get_state"})).await?;
        let model = |data: &Value| {
            data["model"]
                .as_str()
                .or_else(|| data["modelId"].as_str())
                .map(str::to_owned)
        };
        if let (Some(provider), Some(id)) = (from["provider"].as_str(), model(&from)) {
            if to["provider"] != provider || model(&to).as_ref() != Some(&id) {
                if target.supports("get_available_models") {
                    let catalog = target
                        .command(json!({"type":"get_available_models"}))
                        .await?;
                    check_model_route(&catalog, provider, &id)?;
                }
                target
                    .command(json!({"type":"set_model","provider":provider,"modelId":id}))
                    .await?;
                // Model changes may also change the supported thinking levels.
                to = target.command(json!({"type":"get_state"})).await?;
            }
        }
        if let Some(level) = from["thinkingLevel"].as_str() {
            if to["thinkingLevel"] != level {
                target
                    .command(json!({"type":"set_thinking_level","level":level}))
                    .await?;
            }
        }
        if self.supports("get_available_tools")
            && target.supports("get_available_tools")
            && target.supports("set_active_tools")
        {
            let source = self.available_tools().await?;
            let destination = target.available_tools().await?;
            if let Some(tools) = tool_override(&source, &destination) {
                target
                    .command(tool_selection_request(&destination, tools))
                    .await?;
            }
        }
        Ok(())
    }

    pub async fn command(&self, mut request: Value) -> Result<Value, String> {
        let kind = request["type"]
            .as_str()
            .ok_or("missing command name")?
            .to_owned();
        if !self.supports(&kind) {
            return Err(format!("This RPC host does not support {kind}"));
        }
        match self {
            Self::Local { service, host, id }
                if rpi_extcore::protocol::SUPPORTED_COMMANDS.contains(&kind.as_str()) =>
            {
                let command = serde_json::from_value(request).map_err(|error| error.to_string())?;
                let (kind, mut reply) = service::command(service, id.clone(), command).await;
                if kind != rpi_extcore::reply::ReplyKind::Success || reply["success"] != true {
                    return Err(reply["error"]
                        .as_str()
                        .unwrap_or("native RPC command failed")
                        .to_owned());
                }
                Ok(reply.get_mut("data").map(Value::take).unwrap_or_default())
            }
            Self::Local { host, .. } => {
                let params = request.as_object_mut().expect("command is an object");
                params.remove("type");
                let timeout = if kind == "reload_resources" {
                    RELOAD_TIMEOUT
                } else {
                    Duration::from_secs(30)
                };
                host.command(&kind, request, timeout).await
            }
            Self::Remote(session) => session.command(request).await,
        }
    }

    pub(crate) fn prompt_images(&self) -> rpi_extcore::prompt::PromptImages {
        match self {
            Self::Local { host, .. } => {
                rpi_extcore::prompt::PromptImages::from_ready(&host.ready())
            }
            Self::Remote(_) => Default::default(),
        }
    }

    pub async fn submit_prompt(
        &self,
        mut request: Value,
        delivery: Option<&str>,
    ) -> Result<Value, String> {
        if request.get("contentBlocks").is_some() {
            crate::attachment::adapt_prompt(&mut request, self.prompt_images())?;
        }
        if let Some(delivery) = delivery {
            if let Self::Local { host, .. } = self {
                if host.ready()["semantics"]["promptStreamingBehavior"] != "v1" {
                    let text = request["message"]
                        .as_str()
                        .ok_or("This RPC host cannot queue images during a run")?;
                    let mut reply = self
                        .command(json!({"type":"queue_message",
                        "message":text,"deliverAs":delivery}))
                        .await?;
                    if reply["accepted"] == true {
                        reply["disposition"] = json!("queued");
                    }
                    return Ok(reply);
                }
            }
            request["streamingBehavior"] = json!(delivery);
        }
        self.command(request).await
    }

    pub async fn history_page(
        &self,
        before: &str,
        leaf: Option<&str>,
    ) -> Result<(Vec<Value>, Option<String>), String> {
        let check_leaf = |actual: Option<&str>| {
            if leaf.is_some() && actual != leaf {
                return Err("Session history changed. Use /history latest to refresh.".to_owned());
            }
            Ok(())
        };
        if matches!(self, Self::Local { host, .. } if host.supports_command("get_display_history"))
        {
            let mut page = self
                .command(json!({"type":"get_display_history","limit":HISTORY_PAGE_SIZE,"beforeId":before}))
                .await?;
            check_leaf(page["leafId"].as_str())?;
            let next = if page["hasMore"] == true {
                let next = page["firstId"].as_str().ok_or("missing history sequence")?;
                let seq =
                    |value: &str| value.parse::<u64>().map_err(|_| "invalid history sequence");
                if seq(next)? >= seq(before)? {
                    return Err("non-advancing display history page".into());
                }
                Some(next.to_owned())
            } else {
                None
            };
            let rows = page["messages"]
                .as_array_mut()
                .filter(|rows| rows.len() <= HISTORY_PAGE_SIZE)
                .map(std::mem::take)
                .ok_or("invalid display history page")?;
            return Ok((rows, next));
        }
        if let Self::Local { service, id, .. } = self {
            let result = service::message_page(
                service,
                id,
                MessagePageQuery {
                    before_id: Some(before.to_owned()),
                    limit: HISTORY_PAGE_SIZE,
                    ..Default::default()
                },
            )
            .await
            .map_err(|(_, error)| {
                error["error"]
                    .as_str()
                    .unwrap_or("history request failed")
                    .to_owned()
            })?;
            let page = result.page;
            check_leaf(page.anchor.leaf_id.as_deref())?;
            return Ok((
                page.messages,
                page.has_more.then_some(page.first_id).flatten(),
            ));
        }
        let data = self
            .command(json!({"type":"get_messages","beforeId":before,"limit":HISTORY_PAGE_SIZE}))
            .await?;
        let page =
            rpi_extcore::history::page::validate_page(data, Some(before), HISTORY_PAGE_SIZE, None)?;
        check_leaf(page.anchor.leaf_id.as_deref())?;
        Ok((
            page.messages,
            page.has_more.then_some(page.first_id).flatten(),
        ))
    }

    pub async fn abort(&self, reclaim_drafts: bool) -> Result<Value, String> {
        match self {
            Self::Local { host, .. } => host.abort_run_with_receipt(reclaim_drafts).await,
            Self::Remote(_) => {
                let request = if reclaim_drafts {
                    json!({"type":"abort","reclaimDrafts":true})
                } else {
                    json!({"type":"abort"})
                };
                self.command(request).await
            }
        }
    }

    pub async fn read_reclaimed_draft(
        &self,
        batch_id: &str,
        index: usize,
    ) -> Result<Value, String> {
        // A complete draft may be much larger than a frame over TCP. The
        // offset is always the byte length received from the same batch.
        const MAX_DRAFT_BYTES: usize = 4 * 1024 * 1024;
        let mut draft = String::new();
        loop {
            let page = self
                .command(json!({"type":"get_reclaimed_draft", "batchId":batch_id,
                "index":index,"offset":draft.len()}))
                .await?;
            let chunk = page["chunk"]
                .as_str()
                .filter(|chunk| !chunk.is_empty())
                .ok_or("missing recalled draft chunk")?;
            if draft.len().saturating_add(chunk.len()) > MAX_DRAFT_BYTES {
                return Err("Recalled draft exceeds the prompt byte limit".into());
            }
            draft.push_str(chunk);
            if page["nextOffset"].is_null() {
                return serde_json::from_str(&draft).map_err(|error| error.to_string());
            }
            if page["nextOffset"].as_u64() != Some(draft.len() as u64) {
                return Err("Invalid recalled draft cursor".into());
            }
        }
    }
}

pub(crate) fn tool_selection_request(catalog: &Value, tools: &[Value]) -> Value {
    let mut request = json!({"type":"set_active_tools","tools": tools});
    if let Some(revision) = catalog.get("toolRevision") {
        request["expectedToolRevision"] = revision.clone();
    }
    request
}

pub(crate) fn selectable_tools(catalog: &Value) -> Option<&Vec<Value>> {
    catalog
        .get("selectableTools")
        .unwrap_or(&catalog["tools"])
        .as_array()
}

// A raw empty override can enable every tool. Keep it out of this path.
fn tool_override<'a>(source: &'a Value, target: &Value) -> Option<&'a [Value]> {
    let tools = source["activeTools"].as_array()?;
    let available = selectable_tools(target)?;
    if source["followsRegistry"] == true {
        return None;
    }
    // The host returns effective names in registry order. A picker appends
    // newly checked rows, so the same selection can have a different order.
    if let Some(effective) = source.get("effectiveActiveTools") {
        let active = effective.as_array()?;
        if tools.len() != active.len() || !active.iter().all(|name| tools.contains(name)) {
            return None;
        }
    }
    (source["toolsEditable"] == true
        && target["toolsEditable"] == true
        && !tools.is_empty()
        && (target["followsRegistry"] == true || source["activeTools"] != target["activeTools"])
        && tools
            .iter()
            .all(|name| name.is_string() && available.contains(name)))
    .then_some(tools)
}

// Older RPC hosts silently pick the first case-insensitive match, even
// when the caller supplied an exact provider. Never send them a collision.
pub(crate) fn check_model_route(data: &Value, provider: &str, id: &str) -> Result<(), String> {
    if data["exactProviderMatch"] == true {
        return Ok(());
    }
    let mut matches = data["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|model| {
            model["provider"]
                .as_str()
                .is_some_and(|p| p.eq_ignore_ascii_case(provider))
                && model["id"]
                    .as_str()
                    .is_some_and(|m| m.eq_ignore_ascii_case(id))
        });
    if matches.nth(1).is_some() {
        return Err(format!(
            "This host cannot distinguish multiple matches for {provider}/{id}."
        ));
    }
    Ok(())
}

// Older local hosts report only the raw override. Expand an empty override
// only when the host explicitly advertises legacy tool-selection semantics.
fn apply_legacy_tool_policy(data: &mut Value, policy: &Value) {
    if !data.is_object() || !data["effectiveActiveTools"].is_null() {
        return;
    }
    if policy == "unsupported" {
        data["toolsEditable"] = json!(false);
    } else if policy == "legacy" && data["activeTools"].as_array().is_some_and(Vec::is_empty) {
        data["effectiveActiveTools"] = data["tools"].clone();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn legacy_model_routes_reject_case_collisions() {
        let mut data = json!({"models":[
            {"provider":"First","id":"one"},
            {"provider":"first","id":"ONE"},
            {"provider":"other","id":"one"}
        ]});
        assert!(check_model_route(&data, "first", "ONE").is_err());
        assert!(check_model_route(&data, "other", "one").is_ok());
        data["exactProviderMatch"] = json!(true);
        assert!(check_model_route(&data, "first", "ONE").is_ok());
    }

    #[test]
    fn stale_or_default_selections_do_not_cross_sessions() {
        let mut source =
            json!({"toolsEditable":true,"activeTools":["query"],"effectiveActiveTools":[]});
        let mut dest =
            json!({"toolRevision":"next","toolsEditable":true,"activeTools":[],"tools":["query"]});
        assert!(tool_override(&source, &dest).is_none());
        source["effectiveActiveTools"] = json!(["query"]);
        source["followsRegistry"] = json!(true);
        assert!(tool_override(&source, &dest).is_none());
        source["followsRegistry"] = json!(false);
        let tools = tool_override(&source, &dest).unwrap();
        assert_eq!(
            tool_selection_request(&dest, tools)["expectedToolRevision"],
            "next"
        );
        assert!(tool_selection_request(&source, tools)
            .get("expectedToolRevision")
            .is_none());
        dest["selectableTools"] = json!([]);
        assert!(tool_override(&source, &dest).is_none());
    }

    #[test]
    fn explicit_tool_choices_survive_registry_order_and_matching_defaults() {
        let mut source = json!({"toolsEditable":true, "followsRegistry":false,
            "activeTools":["edit", "read"], "effectiveActiveTools":["read", "edit"]});
        let mut target = json!({"toolsEditable":true, "followsRegistry":true,
            "tools":["edit", "read"], "activeTools":["read"]});
        assert_eq!(
            tool_override(&source, &target).unwrap(),
            [json!("edit"), json!("read")]
        );
        // Explicitly selecting every current tool freezes the list on future refreshes.
        target["activeTools"] = source["activeTools"].clone();
        assert!(tool_override(&source, &target).is_some());
        source["effectiveActiveTools"] = json!(["read", "other"]);
        assert!(tool_override(&source, &target).is_none());
    }

    #[test]
    fn only_transfer_explicit_editable_tool_overrides() {
        let source = json!({"toolsEditable":true,"activeTools":["read"]});
        let mut dest = json!({"toolsEditable":true,"activeTools":[],"tools":["read","edit"]});
        assert_eq!(tool_override(&source, &dest).unwrap(), [json!("read")]);
        assert!(tool_override(&dest, &source).is_none());
        dest["toolsEditable"] = json!(false);
        assert!(tool_override(&source, &dest).is_none());
        dest["toolsEditable"] = json!(true);
        dest["tools"] = json!(["edit"]);
        assert!(tool_override(&source, &dest).is_none());
    }

    use super::*;

    #[test]
    fn empty_overrides_only_expand_for_explicit_legacy_hosts() {
        let original = json!({"tools":["read","edit"],"activeTools":[]});
        let mut data = original.clone();
        apply_legacy_tool_policy(&mut data, &Value::Null);
        assert_eq!(data, original);
        apply_legacy_tool_policy(&mut data, &json!("legacy"));
        assert_eq!(data["effectiveActiveTools"], original["tools"]);
        let mut fixed = original.clone();
        apply_legacy_tool_policy(&mut fixed, &json!("unsupported"));
        assert_eq!(fixed["toolsEditable"], false);
        assert_eq!(fixed["activeTools"], json!([]));
        let mut new_host = json!({"tools":["read"],"activeTools":[],"effectiveActiveTools":[]});
        apply_legacy_tool_policy(&mut new_host, &json!("legacy"));
        assert_eq!(new_host["effectiveActiveTools"], json!([]));
    }
}
