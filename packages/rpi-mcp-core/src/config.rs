//! Pi-compatible MCP server configuration owned by the extension.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::borrow::Cow;
use std::collections::BTreeMap;

/// Only managed mcp.json connections may read the process environment.
/// In-memory configurations can originate with an external client (e.g. ACP).
#[derive(Clone, Copy)]
pub(crate) enum ValueSource {
    Literal,
    ConfigFile,
}

impl ValueSource {
    pub(crate) fn resolve<'a>(
        self,
        field: &str,
        key: &str,
        value: &'a str,
    ) -> Result<Cow<'a, str>, String> {
        if matches!(self, Self::Literal) || !value.contains('$') {
            return Ok(Cow::Borrowed(value));
        }
        let mut result = String::with_capacity(value.len());
        let mut rest = value;
        let mut expanded = false;
        while let Some((prefix, tail)) = rest.split_once('$') {
            result.push_str(prefix);
            let braced = tail.starts_with('{');
            let candidate = tail.strip_prefix('{').unwrap_or(tail);
            let len = candidate
                .bytes()
                .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
                .count();
            let (name, suffix) = candidate.split_at(len);
            if name.is_empty()
                || name.as_bytes()[0].is_ascii_digit()
                || (braced && !suffix.starts_with('}'))
            {
                result.push('$');
                rest = tail;
                continue;
            }
            let replacement = std::env::var(name).map_err(|_| {
                format!(
                    "MCP {field} {key:?} requires environment variable {name} (unset or not UTF-8)"
                )
            })?;
            result.push_str(&replacement);
            expanded = true;
            rest = if braced { &suffix[1..] } else { suffix };
        }
        if !expanded {
            return Ok(Cow::Borrowed(value));
        }
        result.push_str(rest);
        Ok(Cow::Owned(result))
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, Default, PartialEq)]
pub struct McpConfig {
    #[serde(default, rename = "mcpServers")]
    pub servers: BTreeMap<String, McpServerConfig>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(untagged)]
pub enum McpServerConfig {
    Stdio(StdioServer),
    Http(HttpServer),
}

impl McpServerConfig {
    pub(crate) fn is_enabled(&self) -> bool {
        match self {
            Self::Stdio(server) => server.enabled,
            Self::Http(server) => server.enabled,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct StdioServer {
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_timeout")]
    pub timeout: u64,
    #[serde(default)]
    pub exposure: Exposure,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct HttpServer {
    pub url: String,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_timeout")]
    pub timeout: u64,
    #[serde(default)]
    pub exposure: Exposure,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Exposure {
    /// Omitted exposure retains the historical fixed MCP dispatcher.
    #[default]
    Fixed,
    Codemode,
    Deferred,
    Direct,
    Hidden,
}

impl Exposure {
    pub fn publishes_tools(self) -> bool {
        matches!(self, Self::Direct | Self::Deferred | Self::Codemode)
    }
}

fn default_true() -> bool {
    true
}
fn default_timeout() -> u64 {
    60
}

impl McpConfig {
    pub fn parse(text: &str) -> Result<Self, String> {
        let config: Self =
            serde_json::from_str(text).map_err(|error| format!("invalid mcp config: {error}"))?;
        for (name, server) in &config.servers {
            validate_name(name)?;
            match server {
                McpServerConfig::Stdio(server) if server.command.trim().is_empty() => {
                    return Err(format!("MCP server {name:?} has an empty command"));
                }
                McpServerConfig::Http(server) if server.url.trim().is_empty() => {
                    return Err(format!("MCP server {name:?} has an empty URL"));
                }
                _ => {}
            }
        }
        Ok(config)
    }
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ToolPolicy {
    #[serde(default)]
    deny: Vec<String>,
    #[serde(alias = "readonly")]
    read_only: Option<Vec<String>>,
    preset: Option<PolicyPreset>,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum PolicyPreset {
    Database,
    Off,
}

impl ToolPolicy {
    fn check(&self, server: &str, tool: &str, database: bool) -> Result<(), String> {
        let matches = |patterns: &[String]| -> Result<bool, String> {
            let mut matched = false;
            for pattern in patterns {
                let pattern = glob::Pattern::new(pattern)
                    .map_err(|e| format!("invalid MCP toolPolicy glob for {server:?}: {e}"))?;
                matched |= pattern.matches(tool);
            }
            Ok(matched)
        };
        let denied = matches(&self.deny)?;
        let allowed = match &self.read_only {
            Some(patterns) => matches(patterns)?,
            None => true,
        };
        let database_preset = match self.preset {
            Some(PolicyPreset::Database) => true,
            Some(PolicyPreset::Off) => false,
            None => database,
        };
        let database_write = database_preset
            && ["*_execute_*", "*_open_table", "*_rollback_*"]
                .iter()
                .any(|pattern| {
                    glob::Pattern::new(pattern)
                        .expect("valid preset glob")
                        .matches(tool)
                });
        if denied || !allowed || database_write {
            return Err(format!(
                "MCP tool {tool:?} on server {server:?} is denied by toolPolicy; execute it manually if intended"
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Default)]
pub(crate) struct ServerControls {
    pub startup: Option<u64>,
    pub modern: bool,
}

fn tool_policy(config: &Value, server: &str) -> Result<(ToolPolicy, bool), String> {
    let policy: ToolPolicy = match config.get("toolPolicy") {
        Some(policy) => serde_json::from_value(policy.clone())
            .map_err(|e| format!("invalid MCP toolPolicy for {server:?}: {e}"))?,
        None => ToolPolicy::default(),
    };
    // Recognize the configured dbx binary without starting the server or
    // guessing from model-controlled names. Other databases can be declared.
    let database = config["kind"] == "database"
        || config["command"]
            .as_str()
            .and_then(|command| command.rsplit(['/', '\\']).next())
            .is_some_and(|name| {
                name.eq_ignore_ascii_case("dbx-mcp") || name.eq_ignore_ascii_case("dbx-mcp.exe")
            });
    Ok((policy, database))
}

pub(crate) fn catalog_filter<'a>(
    text: &str,
    server: &'a str,
) -> Result<impl Fn(&str) -> bool + 'a, String> {
    let document: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let (policy, database) = tool_policy(&document["mcpServers"][server], server)?;
    Ok(move |name: &str| policy.check(server, name, database).is_ok())
}

pub(crate) fn server_controls(
    text: &str,
    server: &str,
    tool: Option<&str>,
) -> Result<ServerControls, String> {
    let document: Value =
        serde_json::from_str(text).map_err(|e| format!("invalid mcp config: {e}"))?;
    let config = &document["mcpServers"][server];
    if let Some(tool) = tool {
        let (policy, database) = tool_policy(config, server)?;
        policy.check(server, tool, database)?;
    }
    let startup = config
        .get("startupTimeout")
        .map(|value| {
            value
                .as_u64()
                .filter(|n| (1..=300).contains(n))
                .ok_or_else(|| {
                    format!("MCP startupTimeout for {server:?} must be an integer from 1 to 300")
                })
        })
        .transpose()?;
    Ok(ServerControls {
        startup,
        modern: crate::modern::selected(config.get("protocolVersion"))?,
    })
}

fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty()
        || !name
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_'))
    {
        return Err(format!("invalid MCP server name {name:?}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codemode_is_explicit_and_does_not_change_legacy_defaults() {
        let config=McpConfig::parse(r#"{"mcpServers":{"old":{"command":"old"},"code":{"command":"code","exposure":"codemode"}}}"#).unwrap();
        let McpServerConfig::Stdio(old) = &config.servers["old"] else {
            panic!()
        };
        let McpServerConfig::Stdio(code) = &config.servers["code"] else {
            panic!()
        };
        assert!(!old.exposure.publishes_tools());
        assert_eq!(code.exposure, Exposure::Codemode);
        assert!(code.exposure.publishes_tools());
        assert!(!Exposure::Hidden.publishes_tools());
    }

    #[test]
    fn parses_pi_mcp_servers_shape() {
        let config = McpConfig::parse(
            r#"{
          "mcpServers": {
            "docs": {"type":"stdio", "command":"node", "args":["server.js"]},
            "remote": {"url":"https://example.com/mcp", "exposure":"direct"}
          }
        }"#,
        )
        .unwrap();
        assert_eq!(config.servers.len(), 2);
        assert!(matches!(config.servers["docs"], McpServerConfig::Stdio(_)));
        assert!(matches!(config.servers["remote"], McpServerConfig::Http(_)));
    }

    #[test]
    fn database_defaults_cover_dbx_executables_and_declared_database_servers() {
        let config = r#"{"mcpServers":{
            "windows":{"command":"C:\\tools\\dbx-mcp.exe"},
            "unix":{"command":"/usr/local/bin/dbx-mcp"},
            "declared":{"url":"https://example.com/mcp","kind":"database"},
            "override":{"command":"dbx-mcp","toolPolicy":{"preset":"off"}}
        }}"#;
        for server in ["windows", "unix", "declared"] {
            let error = server_controls(config, server, Some("dbx_execute_query")).unwrap_err();
            assert!(error.contains("denied by toolPolicy"));
            assert!(server_controls(config, server, Some("dbx_list_connections")).is_ok());
        }
        assert!(server_controls(config, "override", Some("dbx_execute_query")).is_ok());
    }

    #[test]
    fn rejects_invalid_server_name() {
        let error = McpConfig::parse(r#"{"mcpServers":{"bad.name":{"command":"x"}}}"#).unwrap_err();
        assert!(error.contains("invalid MCP server name"));
    }
}
