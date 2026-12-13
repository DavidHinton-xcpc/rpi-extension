//! Offline OAuth provider for terminal interaction, cancellation and revocation tests.
use rpi_plugin_sdk::{PluginApi, StbStringRef};
use serde_json::{json, Value};

rpi_plugin_sdk::string_handler! {
    fn oauth(request, out, _owner) {
        let Ok(request) = serde_json::from_str::<Value>(request) else {return 1;};
        let input = &request["input"];
        if request["action"] == "begin" {
            // Give the PTY time to exercise Escape while the provider is busy.
            std::thread::sleep(std::time::Duration::from_millis(900));
        }
        let response = match request["action"].as_str() {
            Some("begin") => json!({"kind":"interaction","payload":{"display":{
                "title":"Authorize the local fixture",
                "url":"https://example.invalid/approve",
                "instructions":["Use the test value.","This flow is offline."],
                "access":"do-not-display-token"
            }}}),
            Some("exchange") if input["value"] == "next" => json!({
                "kind":"interaction", "payload":{"display":{"title":"Second fixture step"}}
            }),
            Some("exchange") if input["value"] == "approved" => json!({
                "kind":"credential",
                "payload":{"access":"test-access-opaque","refresh":"test-refresh-opaque","expires_at":4102444800000_i64}
            }),
            Some("revoke") if input["credential"]["access"]=="test-access-opaque"
                          && input["credential"]["refresh"]=="test-refresh-opaque" => json!({"kind":"success"}),
            _ => json!({"kind":"error","payload":{"message":"Rejected fixture value"}}),
        };
        out.write(response.to_string());
        0
    }
}

fn register(api: &PluginApi) -> i32 {
    let Some(register_oauth) = api.register_oauth_provider else {
        return 1;
    };
    let manifest =
        json!({"id":"zz-fixture","displayName":"Offline test provider","loginLabel":"Test login"});
    register_oauth(
        StbStringRef::from_str(&manifest.to_string()),
        oauth,
        rpi_plugin_sdk::callbacks::free_string,
        api.user_data,
    )
}
rpi_plugin_sdk::export_plugin!(register);
