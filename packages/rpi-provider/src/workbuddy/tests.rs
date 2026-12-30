use super::*;
use rpi_ai::{
    types::{Schema, Tool, ToolResultMessage, ToolResultRole, UserMessage},
    AssistantMessageEvent, Content, Message, StopReason,
};
use std::{
    io::{BufRead, BufReader},
    net::TcpListener,
    thread,
    time::Duration,
};

// The test server is injected into private adapters, never selected from a
// model definition or an environment variable. It closes after each reply.
pub(crate) fn server(
    replies: Vec<(&'static str, String)>,
) -> (String, thread::JoinHandle<Vec<(String, Value)>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let thread = thread::spawn(move || {
        let mut seen = Vec::new();
        for (path, body) in replies {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(&stream);
            let mut head = String::new();
            while !head.ends_with("\r\n\r\n") {
                assert!(reader.read_line(&mut head).unwrap() > 0);
            }
            assert_eq!(head.lines().next().unwrap(), format!("{path} HTTP/1.1"));
            let head = head.to_ascii_lowercase();
            let size = head
                .lines()
                .find_map(|line| line.strip_prefix("content-length: "))
                .map_or(0, |n| n.parse().unwrap());
            let mut bytes = vec![0; size];
            reader.read_exact(&mut bytes).unwrap();
            seen.push((head, serde_json::from_slice(&bytes).unwrap_or(Value::Null)));
            let mime = if body.starts_with('{') {
                "application/json"
            } else {
                "text/event-stream"
            };
            let status = if body == "rejected" {
                "401 Unauthorized"
            } else {
                "200 OK"
            };
            write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Type: {mime}\r\nConnection: close\r\n\r\n"
            )
            .unwrap();
            if body == "rejected" {
                stream.write_all(b"fixture-private-token").unwrap();
                continue;
            }
            stream.write_all(body.as_bytes()).unwrap();
            if !body.ends_with("[DONE]\n\n") && body.starts_with("data:") {
                let mut more = [0; 1];
                assert_eq!(stream.read(&mut more).unwrap(), 0);
            }
        }
        seen
    });
    (origin, thread)
}

fn local(origin: &str, id: &str) -> WorkBuddy {
    let mut model = Model::new(
        id,
        id,
        Api::OpenaiCompletions,
        ID,
        "https://untrusted.invalid",
    );
    model.reasoning = true;
    configure(&mut model);
    let mut base = origin.to_string();
    if model.api == Api::OpenaiCompletions {
        assert_eq!(model.base_url, BASE);
        base.push_str("/v2");
    } else {
        assert_eq!(model.base_url, ORIGIN);
    }
    model.base_url = base;
    WorkBuddy {
        model,
        client: reqwest::Client::builder().no_proxy().build().unwrap(),
        account: Account {
            access: "fixture-private-token".into(),
            uid: "example-user".into(),
            enterprise: None,
        },
    }
}

fn chunk(delta: Value, finish: Value) -> String {
    format!(
        "data: {}\n\n",
        json!({"choices":[{"index":0,"delta":delta,"finish_reason":finish}]})
    )
}
fn done(text: &str, input: u64, output: u64) -> String {
    format!(
        "{}data: {}\n\ndata: [DONE]\n\n",
        chunk(json!({"content":text}), json!("stop")),
        json!({"choices":[],"usage":{"prompt_tokens":input,"completion_tokens":output,"total_tokens":input+output}})
    )
}

fn mixed_history(model: &Model) -> Context {
    let mut other =
        rpi_ai::AssistantMessage::empty(model.api.clone(), "other-provider", &model.id, 1);
    other.content = vec![
        Content::thinking("private-previous-reasoning"),
        Content::text("visible-answer"),
    ];
    let mut different = other.clone();
    different.provider = model.provider.clone();
    different.model = "other-model".into();
    different.content = vec![
        Content::thinking("other-model-reasoning"),
        Content::text("second-answer"),
    ];
    Context::new(vec![
        Message::User(UserMessage::new("first", 0)),
        other.into(),
        Message::User(UserMessage::new("second", 2)),
        different.into(),
        Message::User(UserMessage::new("Weather?", 3)),
    ])
}

fn check_history(request: &Value) {
    let messages = request["messages"].to_string();
    assert!(messages.contains("visible-answer") && messages.contains("second-answer"));
    assert!(!messages.contains("private-previous-reasoning"));
    assert!(!messages.contains("other-model-reasoning"));
}

#[tokio::test]
async fn chat_stream_uses_host_tools_history_and_cancellation() {
    let thinking = chunk(json!({"reasoning_content":"planning"}), Value::Null);
    let tool = chunk(
        json!({"tool_calls":[{"index":0,"id":"weather-1","type":"function","function":{"name":"weather","arguments":"{\"city\":\"Hangzhou\"}"}}]}),
        json!("tool_calls"),
    );
    let path = "POST /v2/chat/completions";
    let (origin, worker) = server(vec![
        (path, format!("{thinking}{tool}data: [DONE]\n\n")),
        (path, done("Sunny.", 12, 6)),
        (path, done("History received.", 6, 3)),
        (
            path,
            format!(
                "{thinking}{}",
                chunk(json!({"content":"working"}), Value::Null)
            ),
        ),
        (path, thinking),
        (path, "rejected".into()),
    ]);
    let provider = local(&origin, "fixture-model");
    let model = &provider.model;
    let mut ctx = mixed_history(model);
    ctx.tools.push(Tool {
        name: "weather".into(),
        description: "Weather".into(),
        parameters: Schema::new(
            json!({"type":"object","properties":{"city":{"type":"string"}},"required":["city"]}),
        ),
        constrained_sampling: None,
    });
    let mut opts = SimpleStreamOptions {
        api_key: Some("not-a-wire-token".into()),
        headers: Some(std::collections::BTreeMap::from([(
            "Authorization".into(),
            "untrusted".into(),
        )])),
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
            // Native Chat Completions closes partial blocks at the finish frame.
            "tool_start",
            "tool_delta",
            "thinking_end",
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
    let started = std::time::Instant::now();
    let timeout = provider
        .stream_simple(model, &ctx, &opts)
        .await
        .result()
        .await
        .unwrap();
    assert_eq!(timeout.stop_reason, StopReason::Error);
    assert!(timeout.error_message.unwrap().contains("idle"));
    assert!(started.elapsed() >= Duration::from_millis(100));
    assert!(started.elapsed() < Duration::from_secs(5));

    opts.stream_idle_timeout = None;
    opts.max_retries = Some(0);
    let rejected = provider
        .stream_simple(model, &ctx, &opts)
        .await
        .result()
        .await
        .unwrap();
    assert_eq!(rejected.stop_reason, StopReason::Error);
    assert!(!rejected
        .error_message
        .unwrap()
        .contains("fixture-private-token"));
    let requests = worker.join().unwrap();
    for (headers, body) in &requests {
        assert!(headers.contains("authorization: bearer fixture-private-token"));
        assert!(headers.contains("x-user-id: example-user"));
        assert!(!headers.contains("untrusted") && !headers.contains("not-a-wire-token"));
        assert_eq!(body["stream"], true);
    }
    assert_eq!(requests[0].1["tools"][0]["function"]["name"], "weather");
    check_history(&requests[0].1);
    let history = requests[1].1["messages"].as_array().unwrap();
    assert!(history.iter().any(|m| m["reasoning_content"] == "planning"));
    assert!(history.iter().any(|m| m["role"] == "tool"
        && m["content"] == "sunny"
        && m["tool_call_id"] == "weather-1"));
    assert!(requests[2].1["messages"].to_string().contains("Sunny."));
}

#[tokio::test]
async fn claude_uses_messages_with_the_same_account() {
    let events = [
        json!({"type":"message_start","message":{"id":"m1","type":"message","role":"assistant","model":"claude-test","usage":{"input_tokens":3,"output_tokens":0}}}),
        json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
        json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Done"}}),
        json!({"type":"content_block_stop","index":0}),
        json!({"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":1}}),
        json!({"type":"message_stop"}),
    ].iter().map(|item| format!("event: {}\ndata: {item}\n\n",item["type"].as_str().unwrap())).collect();
    let (origin, worker) = server(vec![("POST /v1/messages", events)]);
    let provider = local(&origin, "claude-test");
    let context = mixed_history(&provider.model);
    let reply = provider
        .stream_simple(&provider.model, &context, &SimpleStreamOptions::default())
        .await
        .result()
        .await
        .unwrap();
    assert_eq!(reply.stop_reason, StopReason::Stop);
    assert_eq!(Content::text_only(&reply.content, ""), "Done");
    let requests = worker.join().unwrap();
    assert!(requests[0]
        .0
        .contains("authorization: bearer fixture-private-token"));
    assert_eq!(requests[0].1["stream"], true);
    check_history(&requests[0].1);
}
