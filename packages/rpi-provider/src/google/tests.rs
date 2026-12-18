use super::*;
use rpi_ai::{
    types::{
        ConstrainedSamplingConfig, ConstrainedStrictness, Content, Message, Schema, TextContent,
        ThinkingContent, ThinkingLevel, Tool, ToolCall, ToolResultMessage, ToolResultRole,
        UserContent, UserMessage,
    },
    AssistantMessage, ThinkingBudgets,
};
use serde_json::json;

fn model(id: &str) -> Model {
    let mut model = Model::new(id, id, Api::GoogleGenerativeAi, PROVIDER_ID, BASE_URL);
    model.reasoning = true;
    model.input = vec![InputModality::Text, InputModality::Image];
    model.context_window = 1_048_576;
    model.max_tokens = 65_536;
    model
}

fn text(text: &str, signature: Option<&str>) -> Content {
    Content::Text(TextContent {
        kind: Default::default(),
        text: text.into(),
        text_signature: signature.map(str::to_owned),
    })
}

fn thinking(text: &str, signature: Option<&str>) -> Content {
    Content::Thinking(ThinkingContent {
        kind: Default::default(),
        thinking: text.into(),
        thinking_signature: signature.map(str::to_owned),
        redacted: false,
    })
}

fn tool_call(id: &str, name: &str, arguments: serde_json::Value) -> Content {
    Content::ToolCall(ToolCall {
        kind: Default::default(),
        id: id.into(),
        name: name.into(),
        arguments,
        thought_signature: Some("c2ln".into()),
        namespace: None,
        recorded: None,
    })
}

fn image(data: &str) -> Content {
    Content::Image(rpi_ai::ImageContent {
        kind: Default::default(),
        data: data.into(),
        mime_type: "image/png".into(),
    })
}

fn assistant(content: Vec<Content>) -> Message {
    let mut message =
        AssistantMessage::empty(Api::GoogleGenerativeAi, PROVIDER_ID, "gemini-3.5-flash", 0);
    message.content = content;
    Message::Assistant(Box::new(message))
}

fn tool_result(id: &str, name: &str, content: Vec<Content>, is_error: bool) -> Message {
    Message::ToolResult(Box::new(ToolResultMessage {
        role: ToolResultRole,
        tool_call_id: id.into(),
        tool_name: name.into(),
        content,
        details: None,
        usage: None,
        added_tool_names: Vec::new(),
        is_error,
        timestamp: 0,
    }))
}

#[test]
fn request_converts_messages_tools_and_multimodal_results() {
    let model = model("gemini-3.5-flash");
    let context = Context {
        system_prompt: Some("Be brief.".into()),
        messages: vec![
            Message::User(UserMessage::new("hello", 0)),
            Message::User(UserMessage::new(
                UserContent::Blocks(vec![text("look", None), image("aGk=")]),
                0,
            )),
            assistant(vec![
                thinking("plan", Some("c2ln")),
                text("answer", Some("c2ln")),
                tool_call("call:1", "read", json!({"path": "a.txt"})),
            ]),
            tool_result(
                "call:1",
                "read",
                vec![text("ok", None), image("aGk=")],
                false,
            ),
            tool_result("call:2", "grep", vec![text("bad", None)], true),
        ],
        tools: Vec::new(),
    };
    let options = SimpleStreamOptions::default();
    let body = build_request(&model, &context, &options, false).unwrap();
    assert_eq!(body["systemInstruction"]["parts"][0]["text"], "Be brief.");
    let contents = body["contents"].as_array().unwrap();
    assert_eq!(contents[0]["role"], "user");
    assert_eq!(
        contents[1]["parts"][1]["inlineData"]["mimeType"],
        "image/png"
    );
    let assistant_parts = contents[2]["parts"].as_array().unwrap();
    assert_eq!(assistant_parts[0]["thought"], true);
    assert_eq!(assistant_parts[0]["thoughtSignature"], "c2ln");
    assert_eq!(assistant_parts[1]["text"], "answer");
    assert_eq!(assistant_parts[1]["thoughtSignature"], "c2ln");
    assert_eq!(assistant_parts[2]["functionCall"]["id"], "call_1");
    assert_eq!(assistant_parts[2]["thoughtSignature"], "c2ln");
    // Both tool results land in one user turn; Gemini 3 keeps images nested
    // inside functionResponse.parts.
    let results = contents[3]["parts"].as_array().unwrap();
    assert_eq!(contents[3]["role"], "user");
    assert_eq!(results.len(), 2);
    assert_eq!(results[0]["functionResponse"]["id"], "call_1");
    assert_eq!(results[0]["functionResponse"]["response"]["output"], "ok");
    assert_eq!(
        results[0]["functionResponse"]["parts"][0]["inlineData"]["data"],
        "aGk="
    );
    assert_eq!(results[1]["functionResponse"]["response"]["error"], "bad");
}

#[test]
fn request_tools_rewrite_const_and_use_strict_mode_on_gemini_3() {
    let tool = Tool {
        name: "edit".into(),
        description: "Edit".into(),
        parameters: Schema::new(json!({
            "type": "object",
            "properties": {
                "mode": {"type": "string", "const": "replace"},
                "count": {"type": "integer"}
            },
            "required": ["mode"]
        })),
        constrained_sampling: Some(ConstrainedSamplingConfig::JsonSchema {
            strict: ConstrainedStrictness::Prefer,
        }),
    };
    let context = Context {
        system_prompt: None,
        messages: vec![Message::User(UserMessage::new("hi", 0))],
        tools: vec![tool],
    };
    let options = SimpleStreamOptions::default();
    let gemini3 = build_request(&model("gemini-3.5-flash"), &context, &options, true).unwrap();
    assert_eq!(
        gemini3["toolConfig"]["functionCallingConfig"]["mode"],
        "VALIDATED"
    );
    let declaration = &gemini3["tools"][0]["functionDeclarations"][0];
    let schema = &declaration["parametersJsonSchema"];
    assert_eq!(schema["properties"]["mode"]["enum"][0], "replace");
    assert!(schema["properties"]["mode"].get("const").is_none());
    assert_eq!(schema["additionalProperties"], false);
    let required: std::collections::BTreeSet<_> = schema["required"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_str().unwrap())
        .collect();
    assert_eq!(required, ["count", "mode"].into_iter().collect());
    assert_eq!(schema["properties"]["count"]["anyOf"][0]["type"], "integer");

    let gemini25 = build_request(&model("gemini-2.5-pro"), &context, &options, false).unwrap();
    assert!(gemini25.get("toolConfig").is_none());
    assert!(
        gemini25["tools"][0]["functionDeclarations"][0]["parametersJsonSchema"]
            .get("additionalProperties")
            .is_none()
    );
}

#[test]
fn request_thinking_uses_budget_or_level_per_model() {
    let context = Context {
        system_prompt: None,
        messages: vec![Message::User(UserMessage::new("hi", 0))],
        tools: Vec::new(),
    };
    let options = |reasoning| SimpleStreamOptions {
        reasoning: Some(reasoning),
        ..Default::default()
    };
    let pro = model("gemini-2.5-pro");
    let body = build_request(&pro, &context, &options(ThinkingLevel::Minimal), false).unwrap();
    assert_eq!(
        body["generationConfig"]["thinkingConfig"]["thinkingBudget"],
        128
    );
    assert_eq!(
        body["generationConfig"]["thinkingConfig"]["includeThoughts"],
        true
    );
    let mut custom = options(ThinkingLevel::Medium);
    custom.thinking_budgets = Some(ThinkingBudgets {
        medium: Some(50),
        ..Default::default()
    });
    let body = build_request(&pro, &context, &custom, false).unwrap();
    assert_eq!(
        body["generationConfig"]["thinkingConfig"]["thinkingBudget"],
        128
    );
    custom.thinking_budgets.as_mut().unwrap().medium = Some(50_000);
    let body = build_request(&pro, &context, &custom, false).unwrap();
    assert_eq!(
        body["generationConfig"]["thinkingConfig"]["thinkingBudget"],
        32_768
    );
    for off in [options(ThinkingLevel::Off), SimpleStreamOptions::default()] {
        let body = build_request(&pro, &context, &off, false).unwrap();
        assert_eq!(
            body["generationConfig"]["thinkingConfig"],
            json!({"thinkingBudget":128,"includeThoughts":false})
        );
    }
    let flash25 = model("gemini-2.5-flash");
    let body = build_request(&flash25, &context, &options(ThinkingLevel::Off), false).unwrap();
    assert_eq!(
        body["generationConfig"]["thinkingConfig"]["thinkingBudget"],
        0
    );

    let flash3 = model("gemini-3.5-flash");
    let body = build_request(&flash3, &context, &options(ThinkingLevel::Low), false).unwrap();
    assert_eq!(
        body["generationConfig"]["thinkingConfig"]["thinkingLevel"],
        "LOW"
    );
    let body = build_request(&flash3, &context, &options(ThinkingLevel::Off), false).unwrap();
    assert_eq!(
        body["generationConfig"]["thinkingConfig"]["thinkingBudget"],
        0
    );
}

fn event_types(events: &[rpi_ai::AssistantMessageEvent]) -> Vec<&'static str> {
    events.iter().map(|event| event.type_tag()).collect()
}

#[test]
fn stream_maps_thinking_text_tool_calls_usage_and_duplicate_ids() {
    let model = model("gemini-3.5-flash");
    let mut state = StreamState::new(&model);
    let mut events = vec![state.start_event()];
    for chunk in [
        json!({"responseId":"resp-1","candidates":[{"content":{"parts":[
            {"text":"plan","thought":true,"thoughtSignature":"c2ln"}
        ]}}]}),
        json!({"candidates":[{"content":{"parts":[
            {"text":"hello","thoughtSignature":"c2ln"}
        ]}}]}),
        json!({"candidates":[{"content":{"parts":[
            {"functionCall":{"name":"read","args":{"path":"a.txt"},"id":"call_1"},"thoughtSignature":"c2ln"},
            {"functionCall":{"name":"grep","args":{"pattern":"x"},"id":"call_1"}}
        ]}}]}),
        json!({"candidates":[{"finishReason":"STOP"}],"usageMetadata":{
            "promptTokenCount":10,"cachedContentTokenCount":2,"candidatesTokenCount":5,
            "thoughtsTokenCount":3,"totalTokenCount":18
        }}),
    ] {
        events.extend(state.chunk(&chunk).unwrap());
    }
    let (finish_events, result) = state.finish(false);
    events.extend(finish_events);
    result.unwrap();
    assert_eq!(
        event_types(&events),
        [
            "start",
            "thinking_start",
            "thinking_delta",
            "thinking_end",
            "text_start",
            "text_delta",
            "text_end",
            "toolcall_start",
            "toolcall_delta",
            "toolcall_end",
            "toolcall_start",
            "toolcall_delta",
            "toolcall_end",
            "done",
        ]
    );
    let done = match events.last().unwrap() {
        rpi_ai::AssistantMessageEvent::Done { reason, message } => {
            assert_eq!(*reason, rpi_ai::types::DoneReason::ToolUse);
            message
        }
        other => panic!("expected done, got {}", other.type_tag()),
    };
    assert_eq!(done.response_id.as_deref(), Some("resp-1"));
    assert_eq!(done.stop_reason, rpi_ai::types::StopReason::ToolUse);
    assert_eq!(done.usage.input, 8);
    assert_eq!(done.usage.output, 8);
    assert_eq!(done.usage.cache_read, 2);
    assert_eq!(done.usage.reasoning, Some(3));
    assert_eq!(done.usage.total_tokens, 18);
    assert!(
        matches!(&done.content[0], Content::Thinking(block) if block.thinking_signature.as_deref() == Some("c2ln"))
    );
    assert!(
        matches!(&done.content[1], Content::Text(block) if block.text_signature.as_deref() == Some("c2ln"))
    );
    let Content::ToolCall(first) = &done.content[2] else {
        panic!("expected first tool call");
    };
    assert_eq!(first.id, "call_1");
    assert_eq!(first.thought_signature.as_deref(), Some("c2ln"));
    let Content::ToolCall(second) = &done.content[3] else {
        panic!("expected second tool call");
    };
    assert_ne!(second.id, "call_1");
    assert!(second.id.starts_with("grep_"));
}

#[test]
fn stream_errors_for_missing_finish_blocked_prompt_and_safety() {
    let model = model("gemini-3.5-flash");
    let mut state = StreamState::new(&model);
    state
        .chunk(&json!({"candidates":[{"content":{"parts":[{"text":"partial"}]}}]}))
        .unwrap();
    let (_, result) = state.finish(false);
    assert!(result.unwrap_err().contains("without a finish reason"));

    let mut state = StreamState::new(&model);
    state
        .chunk(&json!({"candidates":[{"finishReason":"SAFETY"}]}))
        .unwrap();
    let (_, result) = state.finish(false);
    assert!(result
        .unwrap_err()
        .contains("Provider stopped with: SAFETY"));

    let mut state = StreamState::new(&model);
    state
        .chunk(
            &json!({"promptFeedback":{"blockReason":"SAFETY","safetyRatings":[
                {"category":"HARM_CATEGORY_DANGEROUS_CONTENT","probability":"HIGH"}
            ]}}),
        )
        .unwrap();
    let (_, result) = state.finish(false);
    let error = result.unwrap_err();
    assert!(error.contains("Google prompt blocked: SAFETY"));
    assert!(error.contains("HARM_CATEGORY_DANGEROUS_CONTENT (HIGH)"));

    let mut state = StreamState::new(&model);
    let (_, result) = state.finish(true);
    assert_eq!(result.unwrap_err(), "Request was aborted");
}

#[test]
fn strict_mode_detection_matches_model_family() {
    assert!(convert::supports_strict_mode(&model("gemini-3.5-flash")));
    assert!(!convert::supports_strict_mode(&model("gemini-2.5-pro")));
    let mut compat = model("custom-gemini");
    compat.compat = Some(rpi_ai::model::StreamingProtocolCompat::Other(
        json!({"supportsStrictMode": true}),
    ));
    assert!(convert::supports_strict_mode(&compat));
}

#[tokio::test]
async fn provider_streams_over_loopback_with_google_headers_and_path() {
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = Vec::new();
        let mut body_start = None;
        let content_length = loop {
            let mut chunk = [0u8; 4096];
            let read = socket.read(&mut chunk).await.unwrap();
            assert_ne!(read, 0, "request ended before headers");
            request.extend_from_slice(&chunk[..read]);
            if body_start.is_none() {
                body_start = request.windows(4).position(|window| window == b"\r\n\r\n");
            }
            if let Some(start) = body_start {
                let headers = String::from_utf8_lossy(&request[..start]).to_ascii_lowercase();
                if let Some(length) = headers
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length:"))
                {
                    let length: usize = length.trim().parse().unwrap();
                    if request.len() >= start + 4 + length {
                        break (start, length);
                    }
                }
            }
        };
        let (start, length) = content_length;
        let headers = String::from_utf8_lossy(&request[..start]).to_ascii_lowercase();
        assert!(headers
            .starts_with("post /v1beta/models/gemini-3.5-flash:streamgeneratecontent?alt=sse "));
        assert!(headers.contains("x-goog-api-key: fixture-key"));
        assert!(headers.contains("content-type: application/json"));
        let body: serde_json::Value =
            serde_json::from_slice(&request[start + 4..start + 4 + length]).unwrap();
        assert_eq!(body["contents"][0]["parts"][0]["text"], "hi");
        assert_eq!(body["generationConfig"]["maxOutputTokens"], 128);
        let sse = format!(
            "data: {}\n\ndata: {}\n\n",
            json!({"candidates":[{"content":{"parts":[{"text":"hello"}]}}]}),
            json!({
                "candidates":[{"finishReason":"STOP"}],
                "usageMetadata":{"promptTokenCount":5,"candidatesTokenCount":2,"totalTokenCount":7}
            })
        );
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            sse.len(),
            sse
        );
        socket.write_all(response.as_bytes()).await.unwrap();
    });
    let mut request_model = model("gemini-3.5-flash");
    request_model.base_url = format!("http://{}/v1beta", address);
    let provider =
        GoogleGenerativeAiProvider::with_client(Some("fixture-key".into()), reqwest::Client::new());
    let context = Context::new(vec![Message::User(UserMessage::new("hi", 0))]);
    let options = SimpleStreamOptions {
        max_tokens: Some(128),
        ..Default::default()
    };
    let message = provider
        .stream_simple(&request_model, &context, &options)
        .await
        .result()
        .await
        .unwrap();
    server.await.unwrap();
    assert_eq!(message.stop_reason, rpi_ai::types::StopReason::Stop);
    assert_eq!(message.usage.input, 5);
    assert_eq!(message.usage.output, 2);
    assert_eq!(message.usage.total_tokens, 7);
    assert!(matches!(&message.content[0], Content::Text(block) if block.text == "hello"));
}

#[test]
fn error_detail_prefers_the_json_message_and_caps_without_splitting_utf8() {
    let json_body =
        r#"{"error":{"code":400,"message":"API key not valid.","status":"INVALID_ARGUMENT"}}"#;
    assert_eq!(super::error_detail(json_body), "API key not valid.");
    assert_eq!(super::error_detail("   "), "   ");
    let raw = "x".repeat(16 * 1024 + 5);
    assert_eq!(super::error_detail(&raw), "x".repeat(16 * 1024));
    // 16384 is not a character boundary for a 3-byte character, so the cap
    // backs off to 16383 bytes and the body stays valid UTF-8.
    let wide = "错".repeat(7_000);
    let capped = super::error_detail(&wide);
    assert_eq!(capped.len(), 16_383);
    assert!(capped.chars().all(|c| c == '错'));
}
