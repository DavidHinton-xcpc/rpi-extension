//! Only list callable children that would otherwise have no model declaration.
use super::*;
use std::collections::BTreeMap;

fn prepare(event: &Value) -> Option<Value> {
    let declared = event["declared"].as_array()?;
    let original = declared.iter().find(|t| t["name"] == "codemode")?["description"].as_str()?;
    let mut groups = BTreeMap::<&str, Vec<&str>>::new();
    for tool in event["callable"].as_array()? {
        if tool["exposure"] != "codemode" {
            continue;
        }
        let name = tool["name"].as_str()?;
        let group = tool["namespace"]["name"].as_str().unwrap_or("Other tools");
        groups.entry(group).or_default().push(name);
    }
    let mut description = original.to_owned();
    for (name, tools) in groups {
        let line = format!("\n{name} — {}", tools.join(", "));
        if description.len() + line.len() > 6000 {
            description.push_str("\nUse tools.list() for the full catalog.");
            break;
        }
        description.push_str(&line);
    }
    for entry in event["pendingNamespaces"].as_array().into_iter().flatten() {
        let name = entry["namespace"]["name"].as_str()?;
        if description.len() > 6000 {
            break;
        }
        description.push_str(&format!(
            "\n{name} is connecting. Calling a matching tool waits for discovery."
        ));
    }
    if description == original {
        return None;
    }
    description.push_str("\nUse tools.describeNamespace(name) for the group's instructions.");
    Some(json!({"descriptions":{"codemode":description}}))
}

#[cfg(rpi_loadout)]
rpi_plugin_sdk::string_handler! {pub(super) fn callback(input,out,_data){
    let Ok(event)=serde_json::from_str::<Value>(input) else{return 1;};
    let decision=prepare(&event).map_or_else(||json!({}),|value|json!({"action":"replace","value":value}));
    i32::from(!out.write(decision.to_string()))
}}

#[cfg(test)]
#[test]
fn groups_only_effective_children_and_omits_private_metadata() {
    let mut event = json!({"declared":[{"name":"codemode","description":"base"}],"callable":[],"registered":[{"name":"hidden"}]});
    assert!(prepare(&event).is_none());
    event["callable"] = json!([{"name":"direct","exposure":"direct"},{"name":"mcp__demo__echo","exposure":"codemode","namespace":{"name":"mcp__demo","instructions":"private"}}]);
    event["pendingNamespaces"] = json!([{"namespace":{"name":"waiting"}}]);
    let patch = prepare(&event).unwrap();
    let text = patch["descriptions"]["codemode"].as_str().unwrap();
    assert!(text.starts_with("base\nmcp__demo — mcp__demo__echo"));
    assert!(text.contains("waiting is connecting"));
    assert!(!["hidden", "private", "direct"]
        .iter()
        .any(|w| text.contains(w)));
}
