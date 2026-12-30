//! Load the native library with an old SDK catalog and no SDK installation.
use rpi_ai::{types::UserMessage, Context, Message, SimpleStreamOptions, StopReason};
use std::{fs, sync::Arc};
fn load() -> rpi_extensions::ExtensionSession {
    let name = format!(
        "{}rpi_provider{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    );
    let library = std::env::current_exe()
        .unwrap()
        .ancestors()
        .flat_map(|d| [d.join(&name), d.join("deps").join(&name)])
        .find(|path| path.is_file())
        .expect("first cargo build -p rpi-provider");
    rpi_extensions::load_session_mixed(
        &[],
        &[library],
        Arc::new(rpi_extensions::NullDiagnostics),
        None,
    )
}

#[tokio::test]
async fn existing_catalog_is_readable_and_legacy_binding_requires_login() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("workbuddy");
    fs::create_dir(&dir).unwrap();
    fs::write(
        dir.join("models.json"),
        r#"[{"id":"fixture-model","input":65536,"output":8192}]"#,
    )
    .unwrap();
    std::env::set_var("RPI_CODING_AGENT_DIR", root.path());
    let session = load();
    let provider = rpi_extensions::PluggableProvider::from_session(
        &session,
        tokio::runtime::Handle::current(),
    )
    .into_iter()
    .find(|p| p.id() == "workbuddy")
    .unwrap();
    assert_eq!(provider.models().len(), 2);
    let model = provider
        .models()
        .iter()
        .find(|m| m.id == "fixture-model")
        .unwrap();
    assert_eq!(model.context_window, 65536);
    let ctx = Context::new(vec![Message::User(UserMessage::new("sample", 1))]);
    let opts = SimpleStreamOptions {
        api_key: Some("workbuddy-cn-another-account".into()),
        ..Default::default()
    };
    let rejected = provider
        .stream_simple(model, &ctx, &opts)
        .await
        .result()
        .await
        .unwrap();
    assert_eq!(rejected.stop_reason, StopReason::Error);
    assert!(rejected.error_message.unwrap().contains("account"));
    assert!(!dir.join("node_modules").exists());
}
