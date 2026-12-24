//! Only publish tools from an explicitly configured live server. Each registration
//! owns its observer, dispatch map and cancellation, including in shared images.
mod monitor;
use super::{
    config_path, discovery, elicitation, jsonrpc, Control, CoreRequestContext, Registration, Tool,
};
use rpi_mcp_core::{CatalogLease, Exposure};
use rpi_plugin_sdk::{replace_live_tools, ToolExecuteFn, HOST_CONTEXT_KEY};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    thread::JoinHandle,
    time::Duration,
};

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Target {
    scope: String,
    cwd: std::path::PathBuf,
    config: String,
    server: String,
}

impl Target {
    fn resolve(context: CoreRequestContext, params: &Value, server: &str) -> Option<Self> {
        // Model-selected files and URLs cannot grant publication privileges.
        let implicit = json!({HOST_CONTEXT_KEY:params[HOST_CONTEXT_KEY]});
        let resolved = config_path::with_config_path(&implicit, &context.cwd).ok()?;
        let path = std::fs::canonicalize(resolved["configPath"].as_str()?).ok()?;
        if let Some(explicit) = params.get("configPath") {
            if std::fs::canonicalize(context.cwd.join(explicit.as_str()?)).ok()? != path {
                return None;
            }
        }
        Some(Self {
            scope: context.scope,
            cwd: context.cwd,
            config: path.to_str()?.to_owned(),
            server: server.to_owned(),
        })
    }
    fn context(&self) -> CoreRequestContext {
        CoreRequestContext {
            scope: self.scope.clone(),
            cwd: self.cwd.clone(),
        }
    }
    fn params(&self) -> Value {
        json!({"configPath":self.config, "server":self.server})
    }
}

struct Published {
    token: i32,
    tool: Tool,
}
struct Server {
    // The host identity stays rooted at the workspace. An automatic stdio
    // connection can use a different, trusted launch directory.
    context: CoreRequestContext,
    lease: CatalogLease,
    tools: BTreeMap<String, Published>,
}
pub(crate) struct Live {
    execute: ToolExecuteFn,
    namespaces_supported: std::sync::atomic::AtomicBool,
    servers: Mutex<BTreeMap<Target, Server>>,
    refresh: Mutex<()>,
    paused: Mutex<std::collections::BTreeSet<Target>>,
    stop: Control,
    observer: Mutex<Option<JoinHandle<()>>>,
}

impl Live {
    pub(crate) fn new(execute: ToolExecuteFn) -> Self {
        Self {
            execute,
            namespaces_supported: Default::default(),
            servers: Mutex::default(),
            refresh: Mutex::default(),
            paused: Mutex::default(),
            stop: Control::default(),
            observer: Mutex::default(),
        }
    }
    pub(crate) fn cancel(&self) {
        self.stop.cancel()
    }
    pub(crate) fn stop(&self) {
        self.cancel();
        if let Some(worker) = self.observer.lock().unwrap().take() {
            worker.thread().unpark();
            let _ = worker.join();
        }
    }
}

pub(super) fn observe(reg: &Arc<Registration>, params: &Value, control: &Control, succeeded: bool) {
    if reg.api.replace_live_tools.is_none() || params.get("url").is_some() {
        return;
    }
    let Some(server) = params["server"].as_str() else {
        return;
    };
    let Some(target) = Target::resolve(reg.context(params), params, server) else {
        return;
    };
    if succeeded {
        let mut paused = reg.live.paused.lock().unwrap();
        if params["action"] == "close" {
            paused.insert(target.clone());
        } else {
            paused.remove(&target);
        }
    }
    let mut attempt = Attempt::new(reg, server);
    attempt.ready = sync(reg, target.context(), target, control);
    ensure_observer(reg);
}

pub(super) extern "C" fn start(
    _: rpi_plugin_sdk::StablePluginEvent,
    cookie: *mut std::ffi::c_void,
) -> i32 {
    rpi_plugin_sdk::guard_or(1, || {
        if let Some(reg) = crate::registration::for_event(cookie) {
            ensure_observer(&reg);
        }
        0
    })
}

fn ensure_observer(reg: &Arc<Registration>) {
    let mut observer = reg.live.observer.lock().unwrap();
    if observer.is_some() || reg.live.stop.check().is_err() {
        return;
    }
    let weak = Arc::downgrade(reg);
    *observer = std::thread::Builder::new()
        .name("mcp-catalog".into())
        .spawn(move || {
            let mut monitor = monitor::Monitor::default();
            loop {
                let Some(reg) = weak.upgrade() else { break };
                if reg.live.stop.check().is_err() {
                    break;
                }
                monitor.tick(&reg);
                drop(reg);
                std::thread::park_timeout(Duration::from_millis(250));
            }
        })
        .ok();
}

fn namespace(server: &str) -> Value {
    json!({"name":format!("mcp__{server}"),"aliases":[server],"description":format!("MCP tools from {server}")})
}

// The handle belongs to this attempt, including early returns and cancellation.
// Use optional action numbers so the companion also builds with pre-pending live SDKs.
struct Attempt<'a> {
    reg: &'a Registration,
    name: String,
    generation: Option<u64>,
    ready: bool,
}
impl<'a> Attempt<'a> {
    fn new(reg: &'a Registration, server: &str) -> Self {
        let generation = reg
            .call_host(36, json!({"namespace":namespace(server)}))
            .ok()
            .and_then(|v| v["generation"].as_u64());
        if generation.is_some() {
            reg.live
                .namespaces_supported
                .store(true, std::sync::atomic::Ordering::Release);
        }
        Self {
            reg,
            name: format!("mcp__{server}"),
            generation,
            ready: false,
        }
    }
}
impl Drop for Attempt<'_> {
    fn drop(&mut self) {
        if let Some(generation) = self.generation {
            let status = if self.ready { "ready" } else { "failed" };
            let _ = self.reg.call_host(
                37,
                json!({"name":self.name,"generation":generation,"status":status}),
            );
        }
    }
}

fn public_name(server: &str, tool: &Tool) -> Option<String> {
    let name = format!("mcp__{server}__{}", tool.name);
    let schema = &tool.input_schema;
    if name.len() > 64
        || server.contains("__")
        || server.ends_with('_')
        || tool.name.is_empty()
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        || schema["type"] != "object"
        || schema["properties"].get(HOST_CONTEXT_KEY).is_some()
        || schema.as_object()?.keys().any(|k| k.starts_with("x-rpi-"))
    {
        return None;
    }
    Some(name)
}

fn sync(
    reg: &Registration,
    context: CoreRequestContext,
    target: Target,
    control: &Control,
) -> bool {
    let live = &reg.live;
    // Never wait out another server's network timeout after cancellation.
    let _serial = loop {
        match live.refresh.try_lock() {
            Ok(guard) => break guard,
            Err(std::sync::TryLockError::Poisoned(_)) => return false,
            Err(_) if live.stop.check().is_err() || control.check().is_err() => return false,
            Err(_) => std::thread::sleep(Duration::from_millis(10)),
        }
    };
    if live.stop.check().is_err() || control.check().is_err() {
        return false;
    }
    let catalog = reg
        .runtime
        .direct_catalog(&context, &target.params(), control)
        .ok()
        .flatten();
    reconcile(reg, target, context, catalog, control)
}

// Withdrawals never need the refresh lock or another catalog request.
fn reconcile(
    reg: &Registration,
    target: Target,
    context: CoreRequestContext,
    catalog: Option<(CatalogLease, Vec<Tool>)>,
    control: &Control,
) -> bool {
    let live = &reg.live;
    if live.stop.check().is_err() || control.check().is_err() {
        return false;
    }
    let mut wanted = BTreeMap::new();
    if let Some((_, tools)) = &catalog {
        for tool in tools {
            if let Some(name) = public_name(&target.server, tool) {
                wanted
                    .entry(name)
                    .and_modify(|old| *old = None)
                    .or_insert(Some(tool));
            }
        }
    }
    // Ask only about this registration's own receipts. A partial grant can
    // publish its permitted subset without granting the rest of the batch.
    let proposed: Vec<_> = wanted
        .iter()
        .filter_map(|(name, t)| t.is_some().then_some(name))
        .collect();
    let scope = reg
        .call_host(
            rpi_plugin_sdk::RuntimeActionId::GetActiveTools.into(),
            json!({"livePublication":proposed}),
        )
        .ok();
    let mut servers = live.servers.lock().unwrap();
    if live.stop.check().is_err() || control.check().is_err() {
        return false;
    }
    if let Some(scope) = scope.filter(|scope| scope["reviewed"] == true) {
        let (Some(allowed), Some(current)) =
            (scope["allowed"].as_array(), scope["current"].as_array())
        else {
            return false;
        };
        wanted.retain(|name, _| allowed.iter().any(|n| n == name.as_str()));
        if let Some(server) = servers.get_mut(&target) {
            server
                .tools
                .retain(|_, item| current.iter().any(|t| t == item.token));
        }
    }
    let old = servers.get(&target);
    let publish = |remove: &[i32], definitions: &[Value]| {
        replace_live_tools(
            &reg.api,
            remove,
            definitions,
            live.execute,
            super::tool_poll,
            super::tool_cancel,
            super::tool_destroy,
        )
    };
    let lease = match &catalog {
        Some((lease, _)) => lease.clone(),
        _ => {
            if let Some(old) = old {
                let remove = old.tools.values().map(|e| e.token).collect::<Vec<_>>();
                if remove.is_empty() || publish(&remove, &[]).is_ok() {
                    servers.remove(&target);
                }
            }
            return false;
        }
    };
    let same = old.is_some_and(|old| old.lease.same_connection(&lease));
    // Move only changed definitions. Stable tokens keep unrelated in-flight
    // calls valid. Retire the old connection's entire generation on reconnect.
    let mut remove = Vec::new();
    if let Some(old) = old {
        for (name, entry) in &old.tools {
            if same && wanted.get(name).copied().flatten() == Some(&entry.tool) {
                wanted.remove(name);
            } else {
                remove.push(entry.token);
            }
        }
    }
    let exposure = match lease.exposure() {
        Exposure::Codemode => "codemode",
        Exposure::Direct => "direct",
        Exposure::Deferred => "deferred",
        _ => return false,
    };
    let pending: Vec<_> = wanted
        .into_iter()
        .filter_map(|(name, tool)| tool.map(|t| (name, t.clone())))
        .collect();
    // Older batch decoders reject unknown fields. A successful optional
    // declaration negotiates the namespace field for this registration.
    let namespaces = live
        .namespaces_supported
        .load(std::sync::atomic::Ordering::Acquire);
    let definitions: Vec<_> = pending
        .iter()
        .map(|(name, tool)| {
            let mut def = json!({
                "name":name, "description":tool.description, "parameters":tool.input_schema,
                "exposure":exposure
            });
            if namespaces {
                def["namespace"] = namespace(&target.server);
            }
            def
        })
        .collect();
    let tokens = if remove.is_empty() && pending.is_empty() {
        vec![]
    } else {
        match publish(&remove, &definitions) {
            Ok(tokens) => tokens,
            Err(code) => {
                // A rejected delta cannot change the dispatch map. Stop watching
                // a rejected revision until a fresh notification or discovery.
                if let Some(old) = servers.get_mut(&target) {
                    if same {
                        old.lease = lease;
                    } else {
                        // Never bind a previous token to the replacement connection.
                        let retired = old.tools.values().map(|e| e.token).collect::<Vec<_>>();
                        if publish(&retired, &[]).is_ok() {
                            servers.remove(&target);
                        }
                    }
                }
                if code != rpi_plugin_sdk::REGISTER_TOOL_LIVE_UNAVAILABLE {
                    eprintln!(
                        "MCP tool publication rejected for {} ({code})",
                        target.server
                    );
                }
                return false;
            }
        }
    };
    let mut entries = servers.remove(&target).map(|s| s.tools).unwrap_or_default();
    entries.retain(|_, entry| !remove.contains(&entry.token));
    for ((name, tool), token) in pending.into_iter().zip(tokens) {
        entries.insert(name, Published { token, tool });
    }
    servers.insert(
        target.clone(),
        Server {
            context,
            lease,
            tools: entries,
        },
    );
    true
}

pub(super) fn execute(
    reg: &Arc<Registration>,
    params: &Value,
    control: &Control,
    id: &str,
) -> Result<Value, String> {
    let host = &params[HOST_CONTEXT_KEY];
    let name = host["toolName"].as_str().ok_or("missing MCP tool name")?;
    let token = host["liveToolToken"]
        .as_i64()
        .ok_or("missing MCP tool token")?;
    let (target, context, lease, tool) = reg
        .live
        .servers
        .lock()
        .unwrap()
        .iter()
        .find_map(|(target, s)| {
            let item = s.tools.get(name)?;
            (i64::from(item.token) == token).then(|| {
                (
                    target.clone(),
                    s.context.clone(),
                    s.lease.clone(),
                    item.tool.clone(),
                )
            })
        })
        .ok_or("retired MCP tool")?;
    let identity = json!({HOST_CONTEXT_KEY:host});
    if Target::resolve(reg.context(params), &identity, &target.server).as_ref() != Some(&target) {
        return Err("MCP session or configuration changed".into());
    }
    let mut arguments = params.clone();
    arguments
        .as_object_mut()
        .ok_or("expected MCP arguments")?
        .remove(HOST_CONTEXT_KEY);
    discovery::validate_arguments(&tool, &arguments)?;
    let mut request = target.params();
    request["arguments"] = arguments;
    let mut handler = |question: &Value, control: &Control| {
        let mut ask = |ui| elicitation::dialog(reg, &context.scope, id, ui, control);
        elicitation::form(&target.server, question, &mut ask)
    };
    let result = reg
        .runtime
        .call_direct(&context, &request, control, &lease, &tool, &mut handler);
    sync(reg, context, target, control);
    jsonrpc::agent_tool_result(&result?)
}
