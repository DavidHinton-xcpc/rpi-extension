//! web-voice — Web voice dictation & prompt polish extension.
//!
//! The browser UI (`web-assets/web_voice/ui/`) is installed as a
//! sidecar asset and discovered by rpi-web from disk. The extension-owned STT /
//! polish/config API lives in `web-voice-backend` and is composed into rpi-web
//! through the generic `WebExtensionBackend` contract only while this
//! extension's manifest is installed, so no plugin code ever runs inside the
//! Web server or an RPC child process.
//!
//! This cdylib only contributes a `/voice-input` command that reports config
//! status. It registers through stable, published `rpi-plugin-sdk` slots only.

#![forbid(unsafe_code)]

use rpi_plugin_sdk::PluginApi;
use serde_json::json;

const EXTENSION_NAME: &str = "web-voice";
const EXTENSION_VERSION: &str = env!("CARGO_PKG_VERSION");

fn agent_dir() -> std::path::PathBuf {
    if let Ok(dir) = std::env::var("RPI_AGENT_DIR") {
        return std::path::PathBuf::from(dir);
    }
    let home = if cfg!(windows) {
        std::env::var_os("USERPROFILE")
    } else {
        std::env::var_os("HOME")
    };
    home.map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from("."))
        .join(".rpi")
        .join("agent")
}

rpi_plugin_sdk::string_handler! {
fn voice_input_command(_args_json, out, _user_data) {
    let config_path = agent_dir().join("voice-input.json");
    // Match the installer's asset root without moving existing voice credentials.
    let web_assets = std::env::var_os("RPI_CODING_AGENT_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(agent_dir);
    out.write(json!({
        "name": EXTENSION_NAME,
        "version": EXTENSION_VERSION,
        "configPath": config_path.to_string_lossy(),
        "configPresent": config_path.is_file(),
        "webAssetsInstalled": web_assets.is_absolute() && web_assets.join("extensions/web-assets/web_voice/manifest.json").is_file(),
        "webUi": format!("/extensions/{EXTENSION_NAME}/index.html"),
        "hint": "Tap the mic button to start and stop dictation (or hold Space >300ms on desktop); click the polish button to tidy the prompt."
    }).to_string());
    0
}
}

fn register_plugin(api: &PluginApi) -> i32 {
    if api.abi_version != rpi_plugin_sdk::RPI_PLUGIN_ABI_VERSION_UNIFIED {
        return -1;
    }
    if let Some(declare) = api.declare {
        let _ = declare(rpi_plugin_sdk::StbStringRef::from_str(
            r#"{"priority":60,"platforms":["linux","macos","windows"]}"#,
        ));
    }
    if let Some(register_command) = api.register_command {
        let _ = register_command(
            rpi_plugin_sdk::StbStringRef::from_str("web-voice"),
            rpi_plugin_sdk::StbStringRef::from_str(
                "Show web-voice configuration and Web UI status",
            ),
            voice_input_command,
        );
    }
    0
}

rpi_plugin_sdk::export_plugin!(register_plugin);
