use super::*;
use crate::{host::HostSession, service::BackendConfig};
use tokio::io::{AsyncBufReadExt, BufReader};

fn assistant_tool(name: &str, arguments: Value) -> Value {
    json!({
        "role": "assistant",
        "content": [{
            "type": "toolCall",
            "id": format!("call-{}", uuid::Uuid::new_v4()),
            "name": name,
            "arguments": arguments,
        }],
    })
}

async fn fixture(
    respond: impl FnMut(Value) -> Value + Send + Sync + 'static,
) -> (
    std::sync::Arc<Service>,
    std::path::PathBuf,
    tokio::task::JoinHandle<()>,
) {
    let root = std::env::temp_dir().join(format!("rpi-related-files-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();
    let service = Service::new(BackendConfig {
        project: root.clone(),
        registry: root.join("sessions.json"),
        ..Default::default()
    })
    .unwrap();
    let project_id = service
        .projects
        .read()
        .await
        .entries
        .first()
        .unwrap()
        .id
        .clone();
    let (writer, peer) = tokio::io::duplex(8192);
    let (session, replies) = HostSession::test_connection_with_ready(
        writer,
        16,
        json!({"type":"ready","supportedCommands":["get_history"]}),
    );
    service
        .sessions
        .write()
        .await
        .insert("session".into(), session);
    {
        let mut registry = service.registry.write().await;
        registry
            .upsert(crate::registry::RegistryEntry {
                session_id: "session".into(),
                project_id: Some(project_id.clone()),
                title: None,
                title_source: None,
                parent_session_id: None,
                fork_entry_id: None,
                relation: None,
                created_at: 0,
                updated_at: 0,
                last_turn_ended_at: None,
            })
            .unwrap();
    }
    let mut respond = respond;
    let task = tokio::spawn(async move {
        let mut lines = BufReader::new(peer).lines();
        while let Some(line) = lines.next_line().await.unwrap() {
            let request: Value = serde_json::from_str(&line).unwrap();
            let mut response = respond(request.clone());
            response["type"] = json!("response");
            response["id"] = request["id"].clone();
            replies.send(response).unwrap();
        }
    });
    (service, root, task)
}

async fn cleanup(
    service: std::sync::Arc<Service>,
    root: std::path::PathBuf,
    task: tokio::task::JoinHandle<()>,
) {
    task.abort();
    service.shutdown().await;
    drop(service);
    std::fs::remove_dir_all(root).unwrap();
}

fn history_page(records: Vec<Value>, has_more: bool, last_seq: u64) -> Value {
    json!({
        "success": true,
        "data": {
            "records": records,
            "total": records.len() as u64,
            "limit": records.len() as u64,
            "hasMore": has_more,
            "lastSeq": last_seq,
        },
    })
}

#[tokio::test]
async fn aggregates_explicit_file_tools_newest_first() {
    let page = history_page(
        vec![
            assistant_tool("read", json!({"path": "src/main.rs"})),
            assistant_tool(
                "write",
                json!({"path": "docs/report.md", "content": "# report"}),
            ),
            // Bash is not a file record: its text must not leak into the list.
            assistant_tool(
                "bash",
                json!({"command": "cargo test --manifest-path src/main.rs"}),
            ),
            assistant_tool("edit", json!({"path": "src/main.rs", "edits": []})),
        ],
        false,
        4,
    );
    let (service, root, task) = fixture(move |_| page.clone()).await;
    let response = related_files(
        &service,
        service.projects.read().await.entries[0].id.clone(),
        RelatedFilesQuery {
            session_id: "session".into(),
        },
    )
    .await;
    assert_eq!(response.kind, ReplyKind::Success);
    let files = response.value["files"].as_array().unwrap();
    // Newest touch first: the edit on src/main.rs beats the write on the report.
    assert_eq!(files.len(), 2);
    assert_eq!(files[0]["path"], "src/main.rs");
    assert_eq!(files[0]["ops"], json!(["read", "edit"]));
    assert_eq!(files[0]["count"], 2);
    assert_eq!(files[1]["path"], "docs/report.md");
    assert_eq!(files[1]["ops"], json!(["write"]));
    assert_eq!(files[1]["count"], 1);
    assert_eq!(response.value["truncated"], false);
    cleanup(service, root, task).await;
}

#[tokio::test]
async fn pages_until_the_host_reports_no_more() {
    let first = history_page(
        vec![assistant_tool("read", json!({"path": "a.rs"}))],
        true,
        5,
    );
    let second = history_page(
        vec![assistant_tool("write", json!({"path": "b.rs"}))],
        false,
        6,
    );
    let mut calls = 0usize;
    let (service, root, task) = fixture(move |_| {
        calls += 1;
        if calls == 1 {
            first.clone()
        } else {
            second.clone()
        }
    })
    .await;
    let response = related_files(
        &service,
        service.projects.read().await.entries[0].id.clone(),
        RelatedFilesQuery {
            session_id: "session".into(),
        },
    )
    .await;
    assert_eq!(response.kind, ReplyKind::Success);
    let files = response.value["files"].as_array().unwrap();
    assert_eq!(files[0]["path"], "b.rs");
    assert_eq!(files[1]["path"], "a.rs");
    cleanup(service, root, task).await;
}

#[tokio::test]
async fn caps_a_long_session_and_reports_truncation() {
    let records = (0..210)
        .map(|index| assistant_tool("read", json!({"path": format!("src/{index}.rs")})))
        .collect::<Vec<_>>();
    let page = history_page(records, false, 210);
    let (service, root, task) = fixture(move |_| page.clone()).await;
    let response = related_files(
        &service,
        service.projects.read().await.entries[0].id.clone(),
        RelatedFilesQuery {
            session_id: "session".into(),
        },
    )
    .await;
    assert_eq!(response.kind, ReplyKind::Success);
    assert_eq!(response.value["files"].as_array().unwrap().len(), MAX_FILES);
    assert_eq!(response.value["truncated"], true);
    cleanup(service, root, task).await;
}

#[tokio::test]
async fn refuses_a_session_owned_by_another_project() {
    let page = history_page(
        vec![assistant_tool("read", json!({"path": "a.rs"}))],
        false,
        1,
    );
    let (service, root, task) = fixture(move |_| page.clone()).await;
    let response = related_files(
        &service,
        "0".repeat(16).into(),
        RelatedFilesQuery {
            session_id: "session".into(),
        },
    )
    .await;
    assert_eq!(response.kind, ReplyKind::InvalidInput);
    cleanup(service, root, task).await;
}

#[tokio::test]
async fn a_missing_or_offline_session_is_an_explicit_error() {
    let page = history_page(Vec::new(), false, 0);
    let (service, root, task) = fixture(move |_| page.clone()).await;
    let offline = related_files(
        &service,
        service.projects.read().await.entries[0].id.clone(),
        RelatedFilesQuery {
            session_id: "gone".into(),
        },
    )
    .await;
    assert_eq!(offline.kind, ReplyKind::NotFound);
    let empty = related_files(
        &service,
        service.projects.read().await.entries[0].id.clone(),
        RelatedFilesQuery {
            session_id: "  ".into(),
        },
    )
    .await;
    assert_eq!(empty.kind, ReplyKind::InvalidInput);
    cleanup(service, root, task).await;
}
