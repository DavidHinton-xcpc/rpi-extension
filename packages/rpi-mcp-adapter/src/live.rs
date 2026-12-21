//! Only publish tools from a managed, explicitly direct server. Each registration
//! owns its observer, dispatch map and cancellation, including in shared images.
use super::{
    config_path, discovery, elicitation, jsonrpc, Control, CoreRequestContext, Registration, Tool,
};
use rpi_mcp_core::CatalogLease;
use rpi_plugin_sdk::{
    register_tool_live, unregister_tool_live, update_tool_live, LiveToolSchema, ToolExecuteFn,
    HOST_CONTEXT_KEY,
};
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
    fn params(&self) -> Value {
        json!({"configPath":self.config, "server":self.server})
    }
}

struct Published {
    token: i32,
    tool: Tool,
}
struct Server {
    lease: CatalogLease,
    tools: BTreeMap<String, Published>,
}
pub(crate) struct Live {
    execute: ToolExecuteFn,
    servers: Mutex<BTreeMap<Target, Server>>,
    refresh: Mutex<()>,
    stop: Control,
    observer: Mutex<Option<JoinHandle<()>>>,
}

impl Live {
    pub(crate) fn new(execute: ToolExecuteFn) -> Self {
        Self {
            execute,
            servers: Mutex::default(),
            refresh: Mutex::default(),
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

pub(super) fn observe(reg: &Arc<Registration>, params: &Value, control: &Control) {
    if reg.api.update_tool_live.is_none()
        || reg.api.register_tool_live.is_none()
        || reg.api.unregister_tool_live.is_none()
        || params.get("url").is_some()
    {
        return;
    }
    let Some(server) = params["server"].as_str() else {
        return;
    };
    let Some(target) = Target::resolve(reg.context(params), params, server) else {
        return;
    };
    sync(reg, target, control);
    if reg.live.servers.lock().unwrap().is_empty() {
        return;
    }
    let mut observer = reg.live.observer.lock().unwrap();
    if observer.is_some() || reg.live.stop.check().is_err() {
        return;
    }
    let weak = Arc::downgrade(reg);
    *observer = std::thread::Builder::new()
        .name("mcp-catalog".into())
        .spawn(move || loop {
            std::thread::park_timeout(Duration::from_millis(250));
            let Some(reg) = weak.upgrade() else { break };
            if reg.live.stop.check().is_err() {
                break;
            }
            let dirty: Vec<_> = reg
                .live
                .servers
                .lock()
                .unwrap()
                .iter()
                .filter(|(_, s)| s.lease.changed())
                .map(|(t, _)| t.clone())
                .collect();
            for target in dirty {
                sync(&reg, target, &reg.live.stop);
            }
        })
        .ok();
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

fn sync(reg: &Registration, target: Target, control: &Control) {
    let live = &reg.live;
    // Never wait out another server's network timeout after cancellation.
    let _serial = loop {
        match live.refresh.try_lock() {
            Ok(guard) => break guard,
            Err(std::sync::TryLockError::Poisoned(_)) => return,
            Err(_) if live.stop.check().is_err() || control.check().is_err() => return,
            Err(_) => std::thread::sleep(Duration::from_millis(10)),
        }
    };
    if live.stop.check().is_err() || control.check().is_err() {
        return;
    }
    let context = CoreRequestContext {
        scope: target.scope.clone(),
        cwd: target.cwd.clone(),
    };
    let catalog = reg
        .runtime
        .direct_catalog(&context, &target.params(), control);
    if live.stop.check().is_err() || control.check().is_err() {
        return;
    }
    let mut servers = live.servers.lock().unwrap();
    let old = servers.remove(&target);
    let same = matches!((&old, &catalog), (Some(old), Ok(Some((lease,_)))) if old.lease.same_connection(lease));
    let mut entries = old.map(|s| s.tools).unwrap_or_default();
    let (lease, tools) = match catalog {
        Ok(Some((lease, tools))) => (lease, tools),
        _ => {
            for entry in entries.values() {
                unregister_tool_live(&reg.api, entry.token);
            }
            return;
        }
    };
    let mut wanted = BTreeMap::new();
    for tool in tools {
        if let Some(name) = public_name(&target.server, &tool) {
            // Ambiguous remote names cannot be dispatched reliably.
            wanted
                .entry(name)
                .and_modify(|old| *old = None)
                .or_insert(Some(tool));
        }
    }
    entries.retain(|name, entry| {
        let keep = same && matches!(wanted.get(name), Some(Some(_)));
        if !keep {
            unregister_tool_live(&reg.api, entry.token);
        }
        keep
    });
    let mut full = false;
    for (name, tool) in wanted {
        let Some(tool) = tool else { continue };
        let old = entries.get(&name);
        if (full && old.is_none()) || old.is_some_and(|entry| entry.tool == tool) {
            continue;
        }
        let parameters = tool.input_schema.to_string();
        let schema = LiveToolSchema {
            name: &name,
            description: &tool.description,
            parameters: &parameters,
        };
        let token = if let Some(old) = old {
            update_tool_live(&reg.api, old.token, schema)
        } else {
            register_tool_live(
                &reg.api,
                schema,
                live.execute,
                super::tool_poll,
                super::tool_cancel,
                super::tool_destroy,
            )
        };
        if token == rpi_plugin_sdk::REGISTER_TOOL_LIVE_UNAVAILABLE {
            // Exact sessions and retired registrations cannot publish tools.
            return;
        }
        if token == rpi_plugin_sdk::REGISTER_TOOL_LIVE_CAPACITY && old.is_none() {
            // Existing tools can still change even when there are no free slots.
            full = true;
        }
        if token > 0 {
            entries.insert(name, Published { token, tool });
        }
    }
    servers.insert(
        target,
        Server {
            lease,
            tools: entries,
        },
    );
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
    let (target, lease, tool) = reg
        .live
        .servers
        .lock()
        .unwrap()
        .iter()
        .find_map(|(target, s)| {
            let item = s.tools.get(name)?;
            (i64::from(item.token) == token)
                .then(|| (target.clone(), s.lease.clone(), item.tool.clone()))
        })
        .ok_or("retired MCP tool")?;
    let context = reg.context(params);
    let identity = json!({HOST_CONTEXT_KEY:host});
    if Target::resolve(context.clone(), &identity, &target.server).as_ref() != Some(&target) {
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
    sync(reg, target, control);
    jsonrpc::agent_tool_result(&result?)
}
