use super::*;
use rpi_extcore::host::TestEvents;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, BufReader, DuplexStream, Lines};

struct Peer {
    session: Arc<Session>,
    events: TestEvents,
    requests: Lines<BufReader<DuplexStream>>,
    writer: Arc<Writer>,
    updates: Lines<BufReader<DuplexStream>>,
}

async fn read(lines: &mut Lines<BufReader<DuplexStream>>) -> Value {
    let line = tokio::time::timeout(Duration::from_secs(2), lines.next_line())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    serde_json::from_str(&line).unwrap()
}

impl Peer {
    async fn new(commands: &[&str]) -> Self {
        let (input, requests) = tokio::io::duplex(8192);
        let (host, events) = HostSession::test_connection_with_ready(
            input,
            64,
            json!({"supportedCommands":commands}),
        );
        let (out, updates) = tokio::io::duplex(8192);
        Self {
            session: Session::attach_for_test(host).await.unwrap(),
            events,
            requests: BufReader::new(requests).lines(),
            writer: Arc::new(Writer::with_output(out)),
            updates: BufReader::new(updates).lines(),
        }
    }
    fn reply(&self, request: &Value, data: Value) {
        self.events.send(json!({"type":"response","id":request["id"],"command":request["type"],"success":true,"data":data})).unwrap();
    }
    fn announce(&self) -> tokio::task::JoinHandle<()> {
        let session = self.session.clone();
        let writer = self.writer.clone();
        tokio::spawn(async move { session.announce_commands(&writer, "s", true).await })
    }
    async fn commands(&mut self) -> Vec<Value> {
        let frame = read(&mut self.updates).await;
        assert_eq!(frame["params"]["sessionId"], "s");
        assert_eq!(
            frame["params"]["update"]["sessionUpdate"],
            "available_commands_update"
        );
        assert!(!frame.to_string().contains("private-path"));
        frame["params"]["update"]["availableCommands"]
            .as_array()
            .unwrap()
            .clone()
    }
    fn prompt(&self, line: &str) -> tokio::task::JoinHandle<Result<&'static str, String>> {
        let session = self.session.clone();
        let writer = self.writer.clone();
        let text = line.to_owned();
        tokio::spawn(async move {
            session
                .prompt(&writer, "s", &[ContentBlock::Text { text }])
                .await
        })
    }
}

#[tokio::test]
async fn skills_page_with_revision_without_compact_and_keep_the_native_prompt() {
    let mut peer = Peer::new(&["get_context_inventory", "get_commands"]).await;
    let task = peer.announce();
    let page = read(&mut peer.requests).await;
    assert_eq!(page["type"], "get_context_inventory");
    assert_eq!(page["group"], "skills");
    assert_eq!(page["forCompletion"], true);
    assert_eq!(page["offset"], 0);
    peer.reply(&page,json!({"items":[{"name":"build","description":"Build all","path":"private-path"}],"revision":"r1","nextOffset":1}));
    let page = read(&mut peer.requests).await;
    assert_eq!(page["revision"], "r1");
    assert_eq!(page["offset"], 1);
    peer.reply(&page,json!({"items":[{"name":"test"},{"name":"build"},{"name":"bad name"}],"revision":"r1","nextOffset":null}));
    task.await.unwrap();
    let commands = peer.commands().await;
    assert_eq!(commands.len(), 2);
    assert_eq!(
        commands[0],
        json!({"name":"skill:build","description":"Build all","input":{"hint":"Optional instructions"}})
    );
    assert_eq!(commands[1]["name"], "skill:test");
    let task = peer.prompt("/skill:build one\n two");
    let request = read(&mut peer.requests).await;
    assert_eq!(request["type"], "prompt");
    assert_eq!(request["message"], "/skill:build one\n two");
    peer.reply(&request, json!({"accepted":true}));
    peer.events
        .send(json!({"type":"agent_settled","outcome":"completed"}))
        .unwrap();
    assert_eq!(task.await.unwrap(), Ok("end_turn"));
}

#[tokio::test]
async fn commands_route_exact_text_only_and_reload_replaces_the_catalog() {
    let mut peer = Peer::new(&["get_commands", "execute_command", "reload_resources"]).await;
    let task = peer.announce();
    let catalog = json!({"commands":[{"name":"/goal","description":"Manage goals"},{"name":"goal"},{"name":"compact"},{"name":"skill:fake"},{"name":"bad/name"}]});
    let req = read(&mut peer.requests).await;
    assert_eq!(req["type"], "get_commands");
    peer.reply(&req, catalog.clone());
    task.await.unwrap();
    let commands = peer.commands().await;
    assert_eq!(commands.len(), 2);
    assert_eq!(commands[0]["name"], "goal");
    assert_eq!(commands[1]["name"], "reload");
    for text in ["/goalkeeper", "/unknown", "/template:goal"] {
        assert_eq!(
            peer.session
                .slash_command(
                    &peer.writer,
                    "s",
                    &[ContentBlock::Text { text: text.into() }],
                    None
                )
                .await
                .unwrap(),
            None
        );
    }
    assert!(slash(&[
        ContentBlock::Text {
            text: "/goal".into()
        },
        ContentBlock::ResourceLink {
            name: None,
            uri: "file:///test".into()
        }
    ])
    .is_none());
    let task = peer.prompt("/goal start \"one two\"\n  more");
    let req = read(&mut peer.requests).await;
    assert_eq!(req["type"], "execute_command");
    assert_eq!(req["command"], "goal");
    assert_eq!(req["args"], "start \"one two\"\n  more");
    assert!(peer.session.rpc.try_run_lease().is_err());
    peer.reply(
        &req,
        json!({"kind":"message","text":"Started","details":{"private":true}}),
    );
    let output = read(&mut peer.updates).await;
    assert_eq!(
        output["params"]["update"]["content"],
        json!({"type":"text","text":"Started"})
    );
    let req = read(&mut peer.requests).await;
    assert_eq!(req["type"], "get_commands");
    peer.reply(&req, catalog);
    assert_eq!(task.await.unwrap(), Ok("end_turn"));
    let task = peer.prompt("/reload");
    let req = read(&mut peer.requests).await;
    assert_eq!(req["type"], "reload_resources");
    peer.reply(&req, json!({"summary":"Reloaded"}));
    assert_eq!(
        read(&mut peer.updates).await["params"]["update"]["content"]["text"],
        "Reloaded"
    );
    let req = read(&mut peer.requests).await;
    peer.reply(&req, json!({"commands":[{"name":"todo"}]}));
    assert_eq!(task.await.unwrap(), Ok("end_turn"));
    let commands = peer.commands().await;
    assert_eq!(commands.len(), 2);
    assert_eq!(commands[1]["name"], "todo");
    assert!(!peer.session.commands.lock().await.0.contains_key("goal"));
}

#[tokio::test]
async fn changed_revision_drops_partial_skills_but_preserves_compact() {
    let mut peer = Peer::new(&["compact", "get_context_inventory"]).await;
    let task = peer.announce();
    for revision in ["old", "new"] {
        let req = read(&mut peer.requests).await;
        peer.reply(
            &req,
            json!({"items":[{"name":"stale"}],"revision":revision,"nextOffset":1}),
        );
    }
    task.await.unwrap();
    let commands = peer.commands().await;
    assert_eq!(commands.len(), 1);
    assert_eq!(commands[0]["name"], "compact");
}

#[tokio::test]
async fn extension_errors_do_not_fall_through_to_chat() {
    let mut peer = Peer::new(&["get_commands", "execute_command"]).await;
    let task = peer.announce();
    let req = read(&mut peer.requests).await;
    peer.reply(&req, json!({"commands":[{"name":"goal"}]}));
    task.await.unwrap();
    peer.commands().await;
    let task = peer.prompt("/goal show");
    let req = read(&mut peer.requests).await;
    peer.events
        .send(json!({"type":"response","id":req["id"],"success":false,"error":"command failed"}))
        .unwrap();
    assert!(task.await.unwrap().unwrap_err().contains("command failed"));
    assert!(peer.session.rpc.try_run_lease().is_ok());
}

#[tokio::test(start_paused = true)]
async fn slow_inventory_does_not_hide_available_extension_commands() {
    let mut peer = Peer::new(&["get_context_inventory", "get_commands", "execute_command"]).await;
    let task = peer.announce();
    for _ in 0..2 {
        let req = read(&mut peer.requests).await;
        if req["type"] == "get_commands" {
            peer.reply(&req, json!({"commands":[{"name":"todo"}]}));
        }
    }
    tokio::time::advance(DISCOVERY_TIMEOUT).await;
    task.await.unwrap();
    let commands = peer.commands().await;
    assert_eq!(commands.len(), 1);
    assert_eq!(commands[0]["name"], "todo");
}

#[tokio::test]
async fn cancellation_waits_for_dispatched_callback_and_suppresses_late_text() {
    let mut peer = Peer::new(&["get_commands", "execute_command"]).await;
    let task = peer.announce();
    let req = read(&mut peer.requests).await;
    peer.reply(&req, json!({"commands":[{"name":"goal"}]}));
    task.await.unwrap();
    peer.commands().await;
    let (cancel, rx) = watch::channel(false);
    let session = peer.session.clone();
    let writer = peer.writer.clone();
    let task = tokio::spawn(async move {
        let blocks = [ContentBlock::Text {
            text: "/goal show".into(),
        }];
        session
            .prompt_with_cancellation(&writer, "s", &blocks, Some(rx))
            .await
    });
    let req = read(&mut peer.requests).await;
    cancel.send_replace(true);
    assert!(peer.session.rpc.try_run_lease().is_err());
    peer.reply(&req, json!({"text":"late"}));
    assert_eq!(task.await.unwrap(), Ok(("cancelled", None)));
    assert!(peer.session.rpc.try_run_lease().is_ok());
    assert!(
        tokio::time::timeout(Duration::from_millis(20), peer.updates.next_line())
            .await
            .is_err()
    );
}
