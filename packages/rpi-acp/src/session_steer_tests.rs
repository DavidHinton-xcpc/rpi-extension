fn steer_session(ready: Value) -> (Arc<Session>, tokio::io::Lines<BufReader<tokio::io::DuplexStream>>) {
    let (stdin, commands) = tokio::io::duplex(8192);
    let (rpc, events) = HostSession::test_connection_with_ready(stdin, 64, ready);
    let session = Arc::new(Session {
        rpc,
        file_io: tokio::sync::OnceCell::new(),
        commands: Default::default(),
        context_presentation: tokio::sync::Mutex::default(),
        configuration: tokio::sync::OnceCell::new(),
        pump: Default::default(),
        first_prompt_title: Mutex::default(),
        session_directory: None,
        preserve_transcript: std::sync::atomic::AtomicBool::new(true),
        events: Some(events),
    });
    (session, BufReader::new(commands).lines())
}

fn streaming_ready() -> Value {
    json!({"semantics":{"executionLifecycle":"correlated-v1","promptStreamingBehavior":"v1","promptRequireActive":"v1"}})
}

fn text(text: &str) -> Vec<ContentBlock> {
    vec![ContentBlock::Text { text: text.into() }]
}

async fn nothing_sent(commands: &mut tokio::io::Lines<BufReader<tokio::io::DuplexStream>>) {
    assert!(tokio::time::timeout(std::time::Duration::from_millis(150), commands.next_line())
        .await
        .is_err());
}

#[tokio::test]
async fn steer_during_a_running_turn_reaches_the_steer_lane_once() {
    let (session, mut commands) = steer_session(streaming_ready());
    let _run = session.rpc.begin_prompt("work".into()).await.unwrap();
    assert_eq!(read_json(&mut commands).await["type"], "prompt");
    let blocks = text("add BANANA");
    let mut steer = Box::pin(session.steer(&blocks));
    let command = tokio::select! {
        command = read_json(&mut commands) => command,
        result = &mut steer => panic!("steer replied before host acknowledgement: {result:?}"),
    };
    assert_eq!(command["type"], "prompt");
    assert_eq!(command["message"], "add BANANA");
    assert_eq!(command["streamingBehavior"], "steer");
    assert_eq!(command["requireActive"], true);
    session.events.as_ref().unwrap().send(json!({
        "type":"response","id":command["id"],"success":true,
        "data":{"accepted":true,"disposition":"queued","queue":"steer"}
    })).unwrap();
    steer.await.unwrap();
    nothing_sent(&mut commands).await;
}

#[tokio::test]
async fn steer_without_a_running_turn_is_refused_and_sends_nothing() {
    let (session, mut commands) = steer_session(streaming_ready());
    assert!(session.steer(&text("hi")).await.unwrap_err().contains("no running execution"));
    nothing_sent(&mut commands).await;
    // The refused steer left no execution behind: the real prompt is admitted.
    session.rpc.begin_prompt("work".into()).await.unwrap();
    assert_eq!(read_json(&mut commands).await["message"], "work");
}

#[tokio::test]
async fn steer_after_the_run_settled_is_refused() {
    let (session, mut commands) = steer_session(streaming_ready());
    let _run = session.rpc.begin_prompt("work".into()).await.unwrap();
    let prompt = read_json(&mut commands).await;
    let events = session.events.as_ref().unwrap();
    events.send(json!({"type":"response","id":prompt["id"],"command":"prompt","success":true,"data":{"accepted":true,"disposition":"started"}})).unwrap();
    events.send(json!({"type":"execution_started","requestId":prompt["id"],"executionId":"e","lane":"main"})).unwrap();
    events.send(json!({"type":"agent_settled","requestId":prompt["id"],"executionId":"e","lane":"main","outcome":"completed"})).unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert!(session.steer(&text("late")).await.unwrap_err().contains("no running execution"));
    nothing_sent(&mut commands).await;
}

#[tokio::test]
async fn steer_that_cannot_be_plain_text_is_refused() {
    let (session, mut commands) = steer_session(streaming_ready());
    let _run = session.rpc.begin_prompt("work".into()).await.unwrap();
    assert_eq!(read_json(&mut commands).await["type"], "prompt");
    assert!(session.steer(&text("/compact")).await.is_err());
    assert!(session.steer(&text("")).await.is_err());
    assert!(session.steer(&text(" ")).await.is_err());
    let link = vec![ContentBlock::ResourceLink { name: None, uri: "file:///note".into() }];
    assert!(session.steer(&link).await.is_err());
    let image = vec![ContentBlock::Image { data: "AA==".into(), mime_type: "image/png".into(), uri: None }];
    assert!(session.steer(&image).await.is_err());
    nothing_sent(&mut commands).await;
}

#[tokio::test]
async fn steer_is_refused_when_native_cannot_enforce_active_only() {
    let (session, mut commands) = steer_session(json!({"semantics":{"executionLifecycle":"correlated-v1","promptStreamingBehavior":"v1"}}));
    let _run = session.rpc.begin_prompt("work".into()).await.unwrap();
    assert_eq!(read_json(&mut commands).await["type"], "prompt");
    assert!(session.steer(&text("hi")).await.unwrap_err().contains("active-only steering"));
    nothing_sent(&mut commands).await;
}

#[tokio::test]
async fn steer_returns_a_late_rejection_from_the_native_host() {
    let (session, mut commands) = steer_session(streaming_ready());
    let _run = session.rpc.begin_prompt("work".into()).await.unwrap();
    read_json(&mut commands).await;
    let blocks = text("late");
    let mut steer = Box::pin(session.steer(&blocks));
    let command = tokio::select! {
        command = read_json(&mut commands) => command,
        result = &mut steer => panic!("steer replied before host acknowledgement: {result:?}"),
    };
    session.events.as_ref().unwrap().send(json!({
        "type":"response","id":command["id"],"success":false,"error":"no active run to steer"
    })).unwrap();
    assert!(steer.await.unwrap_err().contains("no active run to steer"));
}
