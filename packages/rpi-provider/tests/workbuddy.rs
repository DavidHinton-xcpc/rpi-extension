//! Run with RPI_TEST_WORKBUDDY_SDK pointing at an npm prefix with the official SDK.
//! Only the CLI is replaced. No real login, model request or user configuration.
use rpi_ai::{
    types::{Schema, Tool, ToolResultMessage, ToolResultRole, UserMessage},
    AssistantMessageEvent, Content, Context, Message, SimpleStreamOptions, StopReason,
};
use serde_json::json;
use std::{fs, path::Path, sync::Arc, time::Duration};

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

fn install_fixture(root: &Path) {
    let prefix = std::env::var_os("RPI_TEST_WORKBUDDY_SDK").expect("set the npm prefix");
    let real = Path::new(&prefix).join("node_modules/@tencent-ai/agent-sdk");
    assert!(real.is_absolute() && real.join("package.json").is_file());
    let modules = root.join("workbuddy/node_modules");
    let sdk = modules.join("@tencent-ai/agent-sdk");
    let mcp = modules.join("@modelcontextprotocol/sdk");
    fs::create_dir_all(&sdk).unwrap();
    fs::create_dir_all(&mcp).unwrap();
    fs::write(sdk.join("package.json"), "{}").unwrap();
    fs::write(
        sdk.join("cli.cjs"),
        include_str!("fixtures/workbuddy/cli.cjs"),
    )
    .unwrap();
    fs::write(
        sdk.join("index.js"),
        format!(
            r#"
        process.env.CODEBUDDY_CODE_PATH = __dirname + '/cli.cjs';
        module.exports = require({});"#,
            json!(real)
        ),
    )
    .unwrap();
    fs::write(mcp.join("types.js"), format!(r#"
        module.exports = require('node:module').createRequire(require.resolve({}))('@modelcontextprotocol/sdk/types.js');"#, json!(real))).unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires Node and @tencent-ai/agent-sdk in RPI_TEST_WORKBUDDY_SDK"]
async fn sdk_login_catalog_mcp_results_and_cancellation() {
    let root = tempfile::tempdir().unwrap();
    install_fixture(root.path());
    std::env::set_var("RPI_CODING_AGENT_DIR", root.path());
    let session = load();
    let snapshot = session.snapshot_arc().unwrap();
    let action =
        |name, input| rpi_extensions::request_oauth(&snapshot, "workbuddy", name, input).unwrap();
    let begin = action("begin", json!({}));
    assert_eq!(begin["kind"], "interaction");
    let code = &begin["payload"]["display"]["user_code"];
    let mut login = action("exchange", json!({"value":code}));
    for _ in 0..10 {
        if login["kind"] == "credential" {
            break;
        }
        login = action("exchange", json!({"value":code}));
    }
    assert_eq!(login["kind"], "credential");
    assert!(!login.to_string().contains("fixture-private-token"));
    let binding = login["payload"]["access"].as_str().unwrap();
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
    let mut ctx = Context::new(vec![Message::User(UserMessage::new("Weather?", 1))]);
    ctx.tools.push(Tool {
        name: "weather".into(),
        description: "Weather".into(),
        parameters: Schema::new(
            json!({"type":"object","properties":{"city":{"type":"string"}},"required":["city"]}),
        ),
        constrained_sampling: None,
    });
    let mut opts = SimpleStreamOptions {
        api_key: Some(binding.into()),
        session_id: Some("session".into()),
        timeout: Some(Duration::from_secs(12)),
        ..Default::default()
    };
    let mut stream = provider.stream_simple(model, &ctx, &opts).await;
    let mut first_events = Vec::new();
    while let Some(event) = stream.next().await {
        first_events.push(match event {
            AssistantMessageEvent::Start { .. } => "start",
            AssistantMessageEvent::TextStart { .. } => "text_start",
            AssistantMessageEvent::TextDelta { .. } => "text_delta",
            AssistantMessageEvent::TextEnd { .. } => "text_end",
            AssistantMessageEvent::ThinkingStart { .. } => "thinking_start",
            AssistantMessageEvent::ThinkingDelta { .. } => "thinking_delta",
            AssistantMessageEvent::ThinkingEnd { .. } => "thinking_end",
            AssistantMessageEvent::ToolCallStart { .. } => "tool_start",
            AssistantMessageEvent::ToolCallDelta { .. } => "tool_delta",
            AssistantMessageEvent::ToolCallEnd { .. } => "tool_end",
            AssistantMessageEvent::Done { .. } => "done",
            AssistantMessageEvent::Error { .. } => "error",
        });
    }
    let first = stream.result().await.unwrap();
    assert_eq!(
        first.stop_reason,
        StopReason::ToolUse,
        "{:?}",
        first.error_message
    );
    assert_eq!(
        first_events,
        [
            "start",
            "thinking_start",
            "thinking_delta",
            "thinking_end",
            "tool_start",
            "tool_delta",
            "tool_end",
            "done",
        ]
    );
    let Some(Content::ToolCall(call)) = first.content.last() else {
        panic!("missing tool call")
    };
    assert_eq!(call.arguments, json!({"city":"Hangzhou"}));
    let id = call.id.clone();
    ctx.messages.push(Message::Assistant(Box::new(first)));
    ctx.messages
        .push(Message::ToolResult(Box::new(ToolResultMessage {
            role: ToolResultRole,
            tool_call_id: id,
            tool_name: "weather".into(),
            content: vec![Content::text("sunny")],
            details: None,
            usage: None,
            added_tool_names: vec![],
            is_error: false,
            timestamp: 2,
        })));
    let mut stream = provider.stream_simple(model, &ctx, &opts).await;
    let mut second_events = Vec::new();
    while let Some(event) = stream.next().await {
        second_events.push(match event {
            AssistantMessageEvent::Start { .. } => "start",
            AssistantMessageEvent::TextStart { .. } => "text_start",
            AssistantMessageEvent::TextDelta { .. } => "text_delta",
            AssistantMessageEvent::TextEnd { .. } => "text_end",
            AssistantMessageEvent::Done { .. } => "done",
            other => panic!("unexpected event {other:?}"),
        });
    }
    let last = stream.result().await.unwrap();
    assert_eq!(
        last.stop_reason,
        StopReason::Stop,
        "{:?}",
        last.error_message
    );
    assert_eq!(
        second_events,
        ["start", "text_start", "text_delta", "text_end", "done"]
    );
    assert_eq!(Content::text_only(&last.content, ""), "Sunny.");
    assert_eq!(last.usage.total_tokens, 18);
    ctx.messages.push(Message::Assistant(Box::new(last)));
    ctx.messages
        .push(Message::User(UserMessage::new("Follow up?", 3)));
    let followup = provider
        .stream_simple(model, &ctx, &opts)
        .await
        .result()
        .await
        .unwrap();
    assert_eq!(
        followup.stop_reason,
        StopReason::Stop,
        "{:?}",
        followup.error_message
    );
    assert_eq!(
        Content::text_only(&followup.content, ""),
        "History received."
    );
    assert_eq!(followup.usage.total_tokens, 9);
    opts.api_key = Some("workbuddy-cn-another-account".into());
    let rejected = provider
        .stream_simple(model, &ctx, &opts)
        .await
        .result()
        .await
        .unwrap();
    assert_eq!(rejected.stop_reason, StopReason::Error);
    assert!(rejected.error_message.unwrap().contains("account"));
    opts.api_key = Some(binding.into());
    ctx.messages = vec![Message::User(UserMessage::new("stall", 3))];
    let mut stream = provider.stream_simple(model, &ctx, &opts).await;
    while let Some(event) = stream.next().await {
        if matches!(event, AssistantMessageEvent::ThinkingDelta { .. }) {
            opts.signal.cancel();
            break;
        }
    }
    let aborted = stream.result().await.unwrap();
    assert_eq!(aborted.stop_reason, StopReason::Aborted);
    opts.signal = Default::default();
    opts.stream_idle_timeout = Some(Duration::from_millis(100));
    let timeout = provider
        .stream_simple(model, &ctx, &opts)
        .await
        .result()
        .await
        .unwrap();
    assert_eq!(timeout.stop_reason, StopReason::Error);
    assert!(timeout.error_message.unwrap().contains("idle"));
    #[cfg(unix)]
    {
        let pids = root
            .path()
            .join("workbuddy/node_modules/@tencent-ai/agent-sdk/cli.cjs.pids");
        let pids = fs::read_to_string(pids).unwrap();
        assert!(!pids.trim().is_empty());
        for pid in pids.lines() {
            let mut alive = true;
            for _ in 0..40 {
                alive = std::process::Command::new("kill")
                    .args(["-0", pid])
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status()
                    .is_ok_and(|status| status.success());
                if !alive {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            assert!(!alive, "fixture CLI {pid} was not reaped");
        }
    }
}
