//! Read a managed connection's catalog without starting or reconnecting a server.
use super::*;
use crate::Exposure;

/// A weak observation of one connection. It cannot keep a process alive.
#[derive(Clone)]
pub struct CatalogLease {
    entry: Weak<Entry>,
    generation: Arc<()>,
    saved: Instant,
    modern: bool,
    exposure: Exposure,
}

impl CatalogLease {
    /// Nonblocking. A busy connection can be checked again after its current operation.
    pub fn changed(&self) -> bool {
        let Some(entry) = self.entry.upgrade() else {
            return true;
        };
        let state = match entry.session.try_lock() {
            Ok(state) => state,
            Err(TryLockError::WouldBlock) => return false,
            Err(_) => return true,
        };
        !state.session.as_ref().is_some_and(|session| {
            Arc::ptr_eq(&session.generation, &self.generation)
                && session.catalog.as_ref().is_some_and(|catalog| {
                    catalog.saved == self.saved
                        && catalog.revision == session.transport.catalog_revision()
                })
        })
    }

    pub fn exposure(&self) -> Exposure {
        self.exposure
    }

    pub fn same_connection(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.generation, &other.generation)
    }
}

fn exposure(config: &McpServerConfig) -> Exposure {
    match config {
        McpServerConfig::Stdio(s) => s.exposure,
        McpServerConfig::Http(s) => s.exposure,
    }
}

impl McpRuntime {
    /// Return only permitted tools on an explicitly direct or deferred, already discovered
    /// configured connection. Refresh a dirty catalog on that same connection.
    pub fn direct_catalog(
        &self,
        context: &CoreRequestContext,
        params: &Value,
        control: &Control,
    ) -> Result<Option<(CatalogLease, Vec<Tool>)>, String> {
        let ((key, name, config, settings), source) =
            self.state.resolve_with_source(context, params, None)?;
        if !matches!(exposure(&config), Exposure::Direct | Exposure::Deferred)
            || !config.is_enabled()
        {
            return Ok(None);
        }
        let text = source.ok_or("direct exposure requires a configured server")?;
        let allowed = crate::config::catalog_filter(&text, &name)?;
        let entry = self
            .state
            .sessions()
            .lock()
            .map_err(|_| "MCP registry poisoned")?
            .get(&key)
            .cloned();
        let Some(entry) = entry else { return Ok(None) };
        let control = control.linked(&entry.stop);
        let mut state = lock_until(
            &entry.session,
            &Deadline::new(settings.request.min(5), "catalog", &control),
        )?;
        if state.config.as_ref() != Some(&config) || state.modern != settings.modern {
            return Ok(None);
        }
        let Some(session) = state
            .session
            .as_mut()
            .filter(|s| !s.failed && s.catalog.is_some())
        else {
            return Ok(None);
        };
        if session
            .catalog
            .as_ref()
            .is_some_and(|c| c.revision != session.transport.catalog_revision())
        {
            session.transport.timeout(settings.request.min(5));
            session.refresh_catalog(&control)?;
        }
        let catalog = session.catalog.as_ref().ok_or("MCP catalog unavailable")?;
        let lease = CatalogLease {
            entry: Arc::downgrade(&entry),
            generation: session.generation.clone(),
            saved: catalog.saved,
            modern: settings.modern,
            exposure: exposure(&config),
        };
        let tools = catalog
            .tools
            .iter()
            .filter(|t| allowed(&t.name))
            .cloned()
            .collect();
        Ok(Some((lease, tools)))
    }

    /// Recheck current config, policy, connection identity and signature before
    /// dispatch. Never reconnect or replay a stale direct call.
    pub fn call_direct(
        &self,
        context: &CoreRequestContext,
        params: &Value,
        control: &Control,
        lease: &CatalogLease,
        expected: &Tool,
        handler: &mut InputHandler<'_>,
    ) -> Result<Value, String> {
        let (key, _, config, settings) =
            self.state
                .resolve_target(context, params, Some(&expected.name))?;
        if !config.is_enabled()
            || exposure(&config) != lease.exposure
            || settings.modern != lease.modern
        {
            return Err("MCP direct exposure disabled".into());
        }
        let arguments = params["arguments"].clone();
        if !arguments.is_object() {
            return Err("MCP arguments must be an object".into());
        }
        self.state.with_session_access(
            key,
            config,
            settings.request,
            control,
            None,
            SessionAccess::Existing(&lease.generation),
            |session, control, _| {
                if session.checked_tool(&expected.name, control)? != expected
                    || session.catalog.as_ref().is_none_or(|catalog| {
                        catalog.revision != session.transport.catalog_revision()
                            || catalog
                                .tools
                                .iter()
                                .filter(|t| t.name == expected.name)
                                .count()
                                != 1
                    })
                {
                    return Err("MCP tool definition changed; rediscover before calling".into());
                }
                let request = tools_call_request(0, &expected.name, arguments);
                response_result(session.interactive(
                    "tools/call",
                    request.params.unwrap_or_else(|| json!({})),
                    control,
                    Some(handler),
                )?)
            },
        )
    }
}

impl McpRuntime {
    /// Open only the explicitly opted-in server from the configuration revision
    /// the observer inspected. Configuration and effective command/URL must be
    /// derived from the same read. Never send tools/call from this path.
    pub fn discover_automatic(
        &self,
        context: &CoreRequestContext,
        path: &Path,
        name: &str,
        expected: &Value,
        control: &Control,
    ) -> Result<(), String> {
        control.check()?;
        let params = json!({"server":name, "configPath":path});
        let ((key, _, config, mut settings), text) =
            self.state.resolve_with_source(context, &params, None)?;
        let document: Value = serde_json::from_str(&text.ok_or("missing discovery source")?)
            .map_err(|_| "invalid discovery source")?;
        if expected["autoDiscover"] != true
            || document["mcpServers"].get(name) != Some(expected)
            || key != catalog_key(context, path, name)?
            || !config.is_enabled()
            || !matches!(exposure(&config), Exposure::Direct | Exposure::Deferred)
        {
            return Err("MCP background discovery disabled or configuration changed".into());
        }
        // Do not hold up other servers for an entire foreground request timeout.
        settings.startup = settings.startup.min(5);
        settings.request = settings.request.min(5);
        self.state.with_session(
            key,
            config,
            settings,
            control,
            None,
            |session, control, _| {
                let end = Instant::now() + Duration::from_secs(settings.request);
                session.transport.operation_deadline(Some(end));
                let result = session.refresh_catalog(control);
                session.transport.operation_deadline(None);
                result
            },
        )
    }

    /// Retire the original managed key even after the configuration file was
    /// removed. Never resolve a replacement path or create a new entry here.
    pub fn close_catalog(
        &self,
        context: &CoreRequestContext,
        path: &Path,
        name: &str,
    ) -> Result<(), String> {
        self.state.close_key(&catalog_key(context, path, name)?)
    }
}

fn catalog_key(context: &CoreRequestContext, path: &Path, name: &str) -> Result<String, String> {
    if !path.is_absolute() {
        return Err("expected canonical MCP config path".into());
    }
    serde_json::to_string(&(
        &context.scope,
        path.to_str().ok_or("non-UTF8 config path")?,
        name,
    ))
    .map_err(|e| e.to_string())
}
