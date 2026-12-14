//! Provider discovery and selection. The full list is informational. Only
//! the current native session can grant a model or change a setting.
use crate::{
    appearance,
    options_picker::{OptionRow, Pick},
    session::Session,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;

pub(crate) fn display_name(id: &str) -> &str {
    match id.to_ascii_lowercase().as_str() {
        "anthropic" => "Anthropic",
        "openai" => "OpenAI",
        "openai-completions" => "OpenAI Completions",
        "openai-responses" => "OpenAI Responses",
        _ => id,
    }
}

pub(crate) fn login_description(row: &Value) -> String {
    let provider = row["provider"].as_str().unwrap_or_default();
    let env = match provider {
        "anthropic" => Some("ANTHROPIC_API_KEY"),
        "openai" => Some("OPENAI_API_KEY"),
        _ => None,
    };
    let source = row["source"].as_str().unwrap_or("none");
    let missing = source == "none";
    let configured = if missing {
        "未配置".to_owned()
    } else if Some(source) == env {
        format!("环境变量 {source} · 可重新登录")
    } else {
        "已配置".to_owned()
    };
    if row["oauthAvailable"] == true {
        return match source {
            "none" => "未配置 · OAuth 登录".into(),
            "oauth" => "已配置 · OAuth".into(),
            _ if Some(source) == env => configured,
            _ => "已配置 · API key / OAuth".into(),
        };
    }
    match env {
        Some(env) => format!("{configured} · API key / {env}"),
        None => format!("{configured} · API key"),
    }
}

fn prepare_provider_rows(rows: &mut [OptionRow], current: Option<&str>) {
    // Match the native selector. Keep the BTreeMap's literal ID order for
    // ties, independent of the model names configured under each provider.
    rows.sort_by_cached_key(|row| row.label.to_ascii_lowercase());
    let Some(current) = current else { return };
    let selected = rows
        .iter()
        .position(|row| row.label == current)
        .or_else(|| {
            let mut matches = rows
                .iter()
                .enumerate()
                .filter(|(_, row)| row.label.eq_ignore_ascii_case(current));
            let (index, _) = matches.next()?;
            matches.next().is_none().then_some(index)
        });
    if let Some(index) = selected {
        rows[index].current = true;
    }
}

pub(crate) async fn provider_rows(
    session: &Session,
    editable: bool,
) -> Result<Vec<OptionRow>, String> {
    let state = session.command(json!({"type":"get_state"})).await?;
    let current = state["provider"].as_str();
    let data = session
        .command(json!({"type":"get_available_models"}))
        .await?;
    let auth = if editable && session.supports("get_auth_status") {
        session
            .command(json!({"type":"get_auth_status"}))
            .await
            .unwrap_or_default()
    } else {
        Value::Null
    };
    let mut counts = BTreeMap::new();
    let mut apis = BTreeMap::new();
    for model in data["models"].as_array().into_iter().flatten() {
        let Some(id) = model["provider"].as_str() else {
            continue;
        };
        *counts.entry(id.to_owned()).or_insert(0usize) += 1;
        apis.entry(id).or_insert(model["api"].as_str());
    }
    let local = editable && session.supports("set_provider_config");
    let mut declarations = BTreeMap::new();
    // RPC has no model rows for a provider that is awaiting a credential or a restart.
    let configured;
    if local {
        configured = appearance::configured_providers().unwrap_or_default();
        for provider in &configured {
            apis.insert(&provider.id, provider.api.as_deref());
        }
        if let Session::Local { service, id, .. } = session {
            declarations = service.local_provider_counts(id).await.unwrap_or_default();
            for (provider, count) in &declarations {
                let existing = counts.entry(provider.clone()).or_default();
                *existing = (*existing).max(*count);
            }
        }
    }
    let mut rows = Vec::new();
    for (id, count) in counts {
        let source = auth["providers"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|p| p["provider"] == id)
            .and_then(|p| p["source"].as_str());
        let (origin, protocol) = match id.as_str() {
            "anthropic" => ("内置", "Anthropic"),
            "openai" => ("内置", "OpenAI"),
            _ => {
                let origin = if declarations.contains_key(&id) || source == Some("models.json") {
                    "自定义"
                } else {
                    "package"
                };
                let protocol = match apis.get(id.as_str()).copied().flatten() {
                    Some("anthropic-messages") => "Anthropic 兼容",
                    Some("openai-completions" | "openai-responses") => "OpenAI 兼容",
                    _ => "自定义协议",
                };
                (origin, protocol)
            }
        };
        let mut details = vec![origin, protocol];
        if let Some(source) = source {
            details.push(match source {
                "anonymous" => "无需 key",
                "headers" => "已配置认证头",
                "none" => "未配置 key",
                _ => "已配置 key",
            });
        }
        rows.push(OptionRow {
            current: false,
            label: id.clone(),
            pick: Pick::Provider {
                id,
                description: format!("{count} model(s) · {}", details.join(" · ")),
                keywords: details.join(" "),
            },
        });
    }
    prepare_provider_rows(&mut rows, current);
    if local {
        rows.push(OptionRow {
            label: "Add provider".into(),
            current: false,
            pick: Pick::AddProvider,
        });
    }
    if editable && session.supports("delete_provider_config") {
        rows.push(OptionRow {
            label: "Remove provider".into(),
            current: false,
            pick: Pick::RemoveProvider,
        });
    }
    Ok(rows)
}

pub(crate) async fn switch(
    session: &Session,
    input: &str,
    current: &str,
) -> Result<String, String> {
    let data = session
        .command(json!({"type":"get_available_models"}))
        .await?;
    let models = data["models"].as_array().ok_or("No model catalog")?;
    let mut ids: Vec<_> = models
        .iter()
        .filter_map(|m| m["provider"].as_str())
        .filter(|p| p.eq_ignore_ascii_case(input))
        .collect();
    ids.sort_unstable();
    ids.dedup();
    let provider = if ids.contains(&input) {
        input
    } else {
        match ids.as_slice() {
            [only] => *only,
            [] => {
                let auth = session
                    .command(json!({"type":"get_auth_status"}))
                    .await
                    .unwrap_or_default();
                let known = auth["providers"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|p| p["provider"].as_str())
                    .find(|id| id.eq_ignore_ascii_case(input));
                return Err(if let Some(id) = known {
                    format!("Provider \"{id}\" has no authenticated model loaded in this session. Check rpi auth check --provider {id}, then /reload and retry. The current provider is unchanged.")
                } else {
                    format!("Unknown provider \"{input}\". Run /provider to browse available providers.")
                });
            }
            _ => {
                return Err(format!(
                    "Ambiguous provider \"{input}\": {}.",
                    ids.join(", ")
                ))
            }
        }
    };
    let preferred = appearance::provider_default(provider);
    let selected = models
        .iter()
        .filter(|m| m["provider"] == provider)
        .filter_map(|m| m["id"].as_str())
        .min_by_key(|id| {
            if format!("{provider}/{id}") == current {
                0
            } else if preferred
                .as_deref()
                .is_some_and(|v| v.eq_ignore_ascii_case(id))
            {
                1
            } else {
                2
            }
        })
        .ok_or("Provider has no available models")?;
    crate::session::check_model_route(&data, provider, selected)?;
    let reply = session
        .command(json!({"type":"set_model_defaults","provider":provider,"modelId":selected}))
        .await?;
    let result = if reply["saved"] == true {
        "Default saved.".to_owned()
    } else {
        format!(
            "Changed for this session, but could not save the default: {}",
            reply["saveError"].as_str().unwrap_or("unknown error")
        )
    };
    Ok(format!("Provider switched to {provider} (model {selected}) — applies to the next message. {result}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_order_and_focus_keep_distinct_case_variants() {
        for (current, expected) in [
            ("myprovider", Some("myprovider")),
            ("MYPROVIDER", None),
            ("Fixture", Some("fixture")),
        ] {
            let mut rows = ["MyProvider", "fixture", "myprovider"].map(|id| OptionRow {
                label: id.into(),
                current: false,
                pick: Pick::Provider {
                    id: id.into(),
                    description: String::new(),
                    keywords: String::new(),
                },
            });
            prepare_provider_rows(&mut rows, Some(current));
            assert_eq!(
                rows.each_ref().map(|r| r.label.as_str()),
                ["fixture", "MyProvider", "myprovider"]
            );
            let mut marked = rows.iter().filter(|r| r.current);
            assert_eq!(marked.next().map(|r| r.label.as_str()), expected);
            assert!(marked.next().is_none());
        }
    }
}
