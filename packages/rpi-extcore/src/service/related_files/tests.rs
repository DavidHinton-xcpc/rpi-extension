use super::*;
use crate::{host::HostSession, service::BackendConfig};
use tokio::io::{AsyncBufReadExt, BufReader};

fn history_record(seq: u64, tool_name: &str, arguments: Value) -> Value {
    json!({
        "kind": "record",
        "type": "tool_started",
        "id": format!("record-{seq}"),
        "seq": seq,
        "lane": "main",
        "runId": "run-1",
        "toolCallId": format!("call-{seq}"),
        "toolName": tool_name,
        "effectiveArgs": arguments,
        "replay": "safe",
    })
}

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

fn history_page(records: Vec<Value>, has_more: bool, first_seq: u64, last_seq: u64) -> Value {
    json!({
        "success": true,
        "data": {
            "records": records,
            "total": records.len() as u64,
            "limit": records.len() as u64,
            "hasMore": has_more,
            "firstSeq": first_seq,
            "lastSeq": last_seq,
        },
    })
}

#[tokio::test]
async fn aggregates_explicit_file_tools_newest_first() {
    let page = history_page(
        vec![
            history_record(1, "read", json!({"path": "src/main.rs"})),
            history_record(
                2,
                "write",
                json!({"path": "docs/report.md", "content": "# report"}),
            ),
            // Bash is not a file record: its text must not leak into the list.
            history_record(
                3,
                "bash",
                json!({"command": "cargo test --manifest-path src/main.rs"}),
            ),
            history_record(4, "edit", json!({"path": "src/main.rs", "edits": []})),
        ],
        false,
        1,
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
        vec![history_record(5, "write", json!({"path": "b.rs"}))],
        true,
        5,
        5,
    );
    let second = history_page(
        vec![history_record(4, "read", json!({"path": "a.rs"}))],
        false,
        4,
        4,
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
        .map(|index| {
            history_record(
                index + 1,
                "read",
                json!({"path": format!("src/{index}.rs")}),
            )
        })
        .collect::<Vec<_>>();
    let page = history_page(records, false, 1, 210);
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
        vec![history_record(1, "read", json!({"path": "a.rs"}))],
        false,
        1,
        1,
    );
    let (service, root, task) = fixture(move |_| page.clone()).await;
    let response = related_files(
        &service,
        "0".repeat(16),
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
    let page = history_page(Vec::new(), false, 0, 0);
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

#[tokio::test]
async fn pages_backwards_from_the_newest_record() {
    let first = history_page(
        vec![history_record(9, "edit", json!({"path": "new.rs"}))],
        true,
        9,
        9,
    );
    let second = history_page(
        vec![history_record(8, "read", json!({"path": "old.rs"}))],
        false,
        8,
        8,
    );
    let cursors = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let recorder = cursors.clone();
    let (service, root, task) = fixture(move |request| {
        let mut cursors = recorder.lock().unwrap();
        cursors.push((
            request.get("beforeSeq").and_then(Value::as_u64),
            request.get("afterSeq").and_then(Value::as_u64),
        ));
        if cursors.len() == 1 {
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
    assert_eq!(files[0]["path"], "new.rs");
    assert_eq!(files[1]["path"], "old.rs");
    {
        let cursors = cursors.lock().unwrap();
        assert_eq!(cursors[0], (None, None));
        assert_eq!(cursors[1], (Some(9), None));
    }
    cleanup(service, root, task).await;
}

#[tokio::test]
async fn aggregates_legacy_message_tool_blocks() {
    let page = history_page(
        vec![assistant_tool("read", json!({"path": "legacy/notes.md"}))],
        false,
        1,
        1,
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
    assert_eq!(files.len(), 1);
    assert_eq!(files[0]["path"], "legacy/notes.md");
    cleanup(service, root, task).await;
}

#[tokio::test]
async fn classifies_every_recorded_path_against_the_browsable_roots() {
    let base = std::env::temp_dir().join(format!("rpi-related-scope-{}", uuid::Uuid::new_v4()));
    let project = base.join("project");
    let sibling = base.join("sibling");
    // A directory outside the read root, so it can only be `outside`.
    let elsewhere =
        std::env::temp_dir().join(format!("rpi-related-elsewhere-{}", uuid::Uuid::new_v4()));
    for path in [&project, &sibling, &elsewhere] {
        std::fs::create_dir_all(path).unwrap();
    }
    let mut workspace_project = workspace::Project::new(&project).unwrap();
    workspace::apply_read_roots(&mut workspace_project, None);
    let roots = project_roots(&workspace_project).await;
    let canonical =
        |path: &std::path::Path| workspace::display_root(&std::fs::canonicalize(path).unwrap());

    // A project-relative path belongs to the project root.
    let inside = classify(&roots, "src/main.rs");
    assert_eq!(inside.scope, FileScope::Project);
    assert_eq!(inside.root, None);
    assert_eq!(inside.relative, "src/main.rs");

    // The same file spelled as an absolute path dedupes with it.
    let absolute = classify(&roots, &format!("{}/src/main.rs", canonical(&project)));
    assert_eq!(absolute.key, inside.key);
    assert_eq!(absolute.scope, FileScope::Project);

    // A sibling checkout is previewable through the default read root (the
    // project's parent directory), and reports the root to hand back.
    let read_root = classify(&roots, &format!("{}/docs/report.md", canonical(&sibling)));
    assert_eq!(read_root.scope, FileScope::ReadRoot);
    assert_eq!(read_root.root.as_deref(), Some(canonical(&base).as_str()));
    assert_eq!(read_root.relative, "sibling/docs/report.md");

    // A directory outside every root stays listed but not previewable.
    let outside = classify(&roots, &format!("{}/notes.txt", canonical(&elsewhere)));
    assert_eq!(outside.scope, FileScope::Outside);
    assert_eq!(outside.root, None);

    // Hidden components keep the server's own rule, uploads excepted.
    let hidden = classify(&roots, &format!("{}/.git/config", canonical(&project)));
    assert_eq!(hidden.scope, FileScope::Hidden);
    assert_eq!(hidden.root, None);
    let upload = classify(
        &roots,
        ".rpi/uploads/b2778cc0-913a-4ff9-972c-b9290975bfb3-shot.jpg",
    );
    assert_eq!(upload.scope, FileScope::Upload);
    assert_eq!(upload.root, None);
    // A `.rpi` path that is not an upload stays hidden.
    let transcript = classify(&roots, ".rpi/sessions/session.jsonl");
    assert_eq!(transcript.scope, FileScope::Hidden);
    // Traversal cannot turn a hidden path into a previewable one.
    let traversal = classify(&roots, "src/../../.git/config");
    assert_eq!(traversal.scope, FileScope::Outside);
    std::fs::remove_dir_all(base).unwrap();
    std::fs::remove_dir_all(elsewhere).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn a_tilde_path_is_expanded_like_the_file_tools_do() {
    let base = std::env::temp_dir().join(format!("rpi-related-tilde-{}", uuid::Uuid::new_v4()));
    let project = base.join("project");
    std::fs::create_dir_all(&project).unwrap();
    let mut workspace_project = workspace::Project::new(&project).unwrap();
    workspace::apply_read_roots(&mut workspace_project, None);
    let roots = project_roots(&workspace_project).await;
    let home = std::env::var("HOME").unwrap();
    let expanded = expand_home("~/notes/todo.md");
    assert_eq!(expanded, Some(format!("{home}/notes/todo.md")));
    // Only the service user's home is known, so `~other` stays a literal path.
    assert_eq!(expand_home("~other/notes.md"), None);
    let literal = classify(&roots, "~other/notes.md");
    assert_eq!(literal.scope, FileScope::Project);
    assert_eq!(literal.relative, "~other/notes.md");
    std::fs::remove_dir_all(base).unwrap();
}

#[tokio::test]
async fn reports_why_the_list_was_cut_short() {
    let records = (0..210)
        .map(|index| {
            history_record(
                index + 1,
                "read",
                json!({"path": format!("src/{index}.rs")}),
            )
        })
        .collect::<Vec<_>>();
    let page = history_page(records, false, 1, 210);
    let (service, root, task) = fixture(move |_| page.clone()).await;
    let response = related_files(
        &service,
        service.projects.read().await.entries[0].id.clone(),
        RelatedFilesQuery {
            session_id: "session".into(),
        },
    )
    .await;
    assert_eq!(response.value["truncated"], true);
    assert_eq!(response.value["truncatedReason"], "files");
    cleanup(service, root, task).await;
}

#[tokio::test]
async fn a_record_budget_cut_is_reported_separately_from_the_file_cap() {
    // One page of filler records, still reporting more history: the scan stops
    // at MAX_RECORDS with nothing capped by the file limit.
    let records = (0..MAX_RECORDS)
        .map(|index| history_record(index as u64 + 1, "read", json!({"path": "src/main.rs"})))
        .collect::<Vec<_>>();
    let page = history_page(records, true, 1, MAX_RECORDS as u64);
    let (service, root, task) = fixture(move |_| page.clone()).await;
    let response = related_files(
        &service,
        service.projects.read().await.entries[0].id.clone(),
        RelatedFilesQuery {
            session_id: "session".into(),
        },
    )
    .await;
    assert_eq!(response.value["truncated"], true);
    assert_eq!(response.value["truncatedReason"], "records");
    cleanup(service, root, task).await;
}

/// An archived or offline session has no live host, but its transcript still
/// records every file tool call. Answering NotFound for those made the whole
/// panel empty for most of the session history.
#[tokio::test]
async fn an_offline_session_reads_its_saved_transcript() {
    let base = std::env::temp_dir().join(format!("rpi-related-saved-{}", uuid::Uuid::new_v4()));
    let project = base.join("project");
    std::fs::create_dir_all(&project).unwrap();
    let sessions = base.join("sessions");
    let workspace_dir = sessions.join(crate::history::encoded_cwd(&project.to_string_lossy()));
    std::fs::create_dir_all(&workspace_dir).unwrap();
    let id = uuid::Uuid::new_v4().to_string();
    let transcript = workspace_dir.join(format!("2026-01-01T00-00-00-000Z_{id}.jsonl"));
    let mut lines = vec![json!({
        "kind": "header",
        "version": 4,
        "id": id,
        "createdAt": 0,
        "cwd": project.to_string_lossy(),
    })
    .to_string()];
    for seq in [1u64, 2, 3] {
        let path = if seq == 3 {
            "docs/new.md"
        } else {
            "src/main.rs"
        };
        let tool = if seq == 3 { "write" } else { "read" };
        lines.push(history_record(seq, tool, json!({"path": path})).to_string());
    }
    // A message entry repeats the tool call; it must not double the count.
    lines.push(
        json!({
            "kind": "entry",
            "lane": "main",
            "type": "message",
            "id": "entry-1",
            "seq": 4,
            "message": assistant_tool("read", json!({"path": "src/main.rs"})),
        })
        .to_string(),
    );
    std::fs::write(&transcript, lines.join("\n") + "\n").unwrap();

    let service = Service::new(BackendConfig {
        project: project.clone(),
        registry: base.join("sessions.json"),
        session_dir: Some(sessions.clone()),
        ..Default::default()
    })
    .unwrap();
    let project_id = service.projects.read().await.entries[0].id.clone();
    let response = related_files(&service, project_id, RelatedFilesQuery { session_id: id }).await;
    assert_eq!(response.kind, ReplyKind::Success, "{}", response.value);
    let files = response.value["files"].as_array().unwrap();
    assert_eq!(files.len(), 2, "{}", response.value);
    // Newest touch first: the write on docs/new.md beats the reads.
    assert_eq!(files[0]["path"], "docs/new.md");
    assert_eq!(files[0]["ops"], json!(["write"]));
    assert_eq!(files[1]["path"], "src/main.rs");
    assert_eq!(files[1]["count"], 2);
    assert_eq!(files[1]["ops"], json!(["read"]));
    assert_eq!(response.value["truncated"], false);
    service.shutdown().await;
    std::fs::remove_dir_all(base).unwrap();
}

#[tokio::test]
async fn an_unknown_offline_session_still_answers_not_found() {
    let base = std::env::temp_dir().join(format!("rpi-related-none-{}", uuid::Uuid::new_v4()));
    let project = base.join("project");
    std::fs::create_dir_all(&project).unwrap();
    let service = Service::new(BackendConfig {
        project: project.clone(),
        registry: base.join("sessions.json"),
        session_dir: Some(base.join("sessions")),
        ..Default::default()
    })
    .unwrap();
    let project_id = service.projects.read().await.entries[0].id.clone();
    let response = related_files(
        &service,
        project_id,
        RelatedFilesQuery {
            session_id: uuid::Uuid::new_v4().to_string(),
        },
    )
    .await;
    assert_eq!(response.kind, ReplyKind::NotFound);
    service.shutdown().await;
    std::fs::remove_dir_all(base).unwrap();
}

#[tokio::test]
async fn related_download_serves_recorded_outside_files_but_refuses_unrecorded_or_hidden_paths() {
    let outside_dir =
        std::env::temp_dir().join(format!("rpi-related-outside-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&outside_dir).unwrap();
    let project = std::env::temp_dir().join(format!("rpi-related-files-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&project).unwrap();
    let outside_file = outside_dir.join("artifact report.csv");
    std::fs::write(&outside_file, "a,b\n1,2\n").unwrap();
    let unrecorded_file = outside_dir.join("secret.txt");
    std::fs::write(&unrecorded_file, "unrecorded").unwrap();
    let hidden_dir = outside_dir.join(".git");
    std::fs::create_dir_all(&hidden_dir).unwrap();
    let hidden_file = hidden_dir.join("config");
    std::fs::write(&hidden_file, "hidden").unwrap();
    let inside_hidden_file = project.join("inside.txt");
    let inside_hidden = inside_hidden_file.to_string_lossy().replace('\\', "/");
    let outside_str = outside_file.to_string_lossy().replace('\\', "/");
    let hidden_str = hidden_file.to_string_lossy().replace('\\', "/");
    std::fs::write(&inside_hidden_file, "inside body").unwrap();
    std::fs::create_dir_all(project.join(".git")).unwrap();
    std::fs::write(project.join(".git/config"), "private").unwrap();

    let outside_for_respond = outside_str.clone();
    let hidden_for_respond = hidden_str.clone();
    let inside_for_respond = inside_hidden.clone();
    let (service, project, task) = fixture(move |_| {
        history_page(
            vec![
                history_record(3, "read", json!({"path": outside_for_respond})),
                history_record(2, "read", json!({"path": hidden_for_respond})),
                history_record(1, "read", json!({"path": inside_for_respond})),
            ],
            false,
            1,
            3,
        )
    })
    .await;
    let project_id = service.projects.read().await.entries[0].id.clone();

    // A recorded path outside readRoots downloads with its own filename.
    let download = download_related_file(&service, &project_id, "session", &outside_str)
        .await
        .unwrap();
    assert_eq!(download.file_name, "artifact report.csv");
    assert_eq!(download.bytes, b"a,b\n1,2\n");

    // A recorded path inside the project also downloads through the related route.
    let inside_download = download_related_file(&service, &project_id, "session", &inside_hidden)
        .await
        .unwrap();
    assert_eq!(inside_download.bytes, b"inside body");

    // Hidden files are refused even when recorded by the session.
    assert!(
        download_related_file(&service, &project_id, "session", &hidden_str)
            .await
            .is_err()
    );
    assert!(download_related_file(
        &service,
        &project_id,
        "session",
        &project
            .join(".git/config")
            .to_string_lossy()
            .replace('\\', "/")
    )
    .await
    .is_err());

    // A file the session never touched cannot be fetched through the related route.
    assert!(download_related_file(
        &service,
        &project_id,
        "session",
        &unrecorded_file.to_string_lossy().replace('\\', "/"),
    )
    .await
    .is_err());

    // A different session cannot claim this session's recorded path.
    assert!(
        download_related_file(&service, &project_id, "other-session", &outside_str)
            .await
            .is_err()
    );

    cleanup(service, project, task).await;
    std::fs::remove_dir_all(outside_dir).unwrap();
}

#[tokio::test]
async fn related_download_serves_unrecorded_uploads_but_refuses_other_hidden_paths() {
    let (service, project, task) = fixture(move |_| history_page(vec![], false, 0, 0)).await;
    std::fs::create_dir_all(project.join(".rpi/uploads")).unwrap();
    let upload_name = "b2778cc0-913a-4ff9-972c-b9290975bfb3-shot.jpg";
    let upload_rel = format!(".rpi/uploads/{upload_name}");
    std::fs::write(project.join(&upload_rel), b"jpeg-bytes").unwrap();
    let hidden_name = "b2778cc0-913a-4ff9-972c-b9290975bfb3-secret.txt";
    let hidden_rel = format!(".rpi/{hidden_name}");
    std::fs::write(project.join(&hidden_rel), b"private").unwrap();
    let bogus_upload_rel = ".rpi/uploads/not-a-uuid-shot.jpg";
    std::fs::write(project.join(bogus_upload_rel), b"private").unwrap();

    let project_id = service.projects.read().await.entries[0].id.clone();

    // A user-message attachment has no file-tool record, yet its upload path
    // is inside the controlled upload boundary and must download.
    let download = download_related_file(&service, &project_id, "session", &upload_rel)
        .await
        .unwrap();
    assert_eq!(download.file_name, upload_name);
    assert_eq!(download.bytes, b"jpeg-bytes");

    // Paths under `.rpi` that are not valid uploads remain hidden.
    assert!(
        download_related_file(&service, &project_id, "session", &hidden_rel)
            .await
            .is_err()
    );
    assert!(
        download_related_file(&service, &project_id, "session", bogus_upload_rel)
            .await
            .is_err()
    );

    cleanup(service, project, task).await;
}
