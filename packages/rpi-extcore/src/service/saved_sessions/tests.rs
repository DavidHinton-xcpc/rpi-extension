use super::*;
use crate::service::{open_session, BackendConfig};
use serde_json::json;
use std::{fs, path::Path};

fn save(root: &Path, directory_for: &Path, recorded: &Path, created_at: i64) -> (String, PathBuf) {
    let directory = root.join(crate::history::encoded_cwd(directory_for.to_str().unwrap()));
    fs::create_dir_all(&directory).unwrap();
    let id = uuid::Uuid::new_v4().to_string();
    let path = directory.join(format!("fixture_{id}.jsonl"));
    fs::write(
        &path,
        format!(
            "{}\n",
            json!({
                "kind":"header", "version":4, "id":id, "cwd":recorded, "createdAt":created_at
            })
        ),
    )
    .unwrap();
    (id, path)
}

#[tokio::test]
async fn discovery_and_direct_open_are_project_scoped() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().canonicalize().unwrap();
    let project = root.join("a-b");
    let other = root.join("a/b");
    fs::create_dir_all(&project).unwrap();
    fs::create_dir_all(&other).unwrap();
    let sessions = root.join("sessions");
    let service = Service::new(BackendConfig {
        project: project.clone(),
        projects: vec![other.clone()],
        registry: root.join("registry.json"),
        session_dir: Some(PathBuf::from("../sessions")),
        rpi_bin: root.join("never-start"),
        ..BackendConfig::default()
    })
    .unwrap();
    // The two cwd strings encode to the same native folder name.
    let (older, _) = save(&sessions, &project, &project, 1);
    let (newer, _) = save(&sessions, &project, &project, 2);
    let (foreign, _) = save(&sessions, &other, &other, 3);
    let ids = list_saved_sessions(&service, None, 2)
        .await
        .unwrap()
        .into_iter()
        .map(|session| session.id)
        .collect::<Vec<_>>();
    assert_eq!(ids, [newer, older]);
    assert_eq!(
        open_saved_session(&service, foreign, None).await.0,
        ReplyKind::NotFound
    );
    assert_eq!(
        open_saved_session(&service, "../outside".into(), None)
            .await
            .0,
        ReplyKind::InvalidInput
    );
    assert_eq!(
        open_session(&service, ids[0].clone()).await.0,
        ReplyKind::NotFound
    );
    assert!(service.registry.read().await.entries().is_empty());
    service.shutdown().await;
}

#[cfg(unix)]
#[tokio::test]
async fn exact_native_restore_registers_once_and_checks_identity() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().canonicalize().unwrap();
    let sessions = root.join("sessions");
    let (id, path) = save(&sessions, &root, &root, 1234);
    let (other, _) = save(&sessions, &root, &root, 5678);
    let bin = root.join("native-fixture");
    // Capture native argv and return the session id selected by --session. A
    // second transcript is deliberately opened with the wrong native identity.
    let script = format!(
        r#"#!/bin/sh
printf '%s\n' "$@" > "$0.args"
while [ "$#" -gt 0 ]; do
    case "$1" in
        --session) path="$2"; shift ;;
    esac
    shift
done
[ -f "$path" ] || exit 2
printf '%s\n' '{{"type":"ready","protocol":"rpi","supportedCommands":["get_state","stop"]}}'
while IFS= read -r line; do
    request_id=$(printf '%s\n' "$line" | sed 's/.*"id":"\([^"]*\)".*/\1/')
    case "$line" in
        *'"type":"get_state"'*) printf '{{"type":"response","id":"%s","command":"get_state","success":true,"data":{{"sessionId":"{id}"}}}}\n' "$request_id" ;;
        *'"type":"stop"'*) printf '{{"type":"response","id":"%s","command":"stop","success":true}}\n' "$request_id"; exit 0 ;;
    esac
done
"#
    );
    fs::write(&bin, script).unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o700)).unwrap();
    let service = Service::new(BackendConfig {
        project: root.clone(),
        registry: root.join("registry.json"),
        session_dir: Some(sessions.clone()),
        rpi_bin: bin,
        ..BackendConfig::default()
    })
    .unwrap();
    let (kind, body) = open_saved_session(&service, id.clone(), None).await;
    assert_eq!(kind, ReplyKind::Success, "{body}");
    assert_eq!(body["createdAt"], 1234);
    let args = fs::read_to_string(root.join("native-fixture.args")).unwrap();
    assert!(args
        .lines()
        .collect::<Vec<_>>()
        .windows(2)
        .any(|args| args == ["--session", path.to_str().unwrap()]));
    let host = service.live_session(&id).await.unwrap();
    assert_eq!(
        open_saved_session(&service, id.clone(), None).await.0,
        ReplyKind::Success
    );
    assert!(std::sync::Arc::ptr_eq(
        &host,
        &service.live_session(&id).await.unwrap()
    ));
    assert_eq!(
        list_saved_sessions(&service, None, 50).await.unwrap()[0].id,
        other
    );
    let (kind, _) = open_saved_session(&service, other.clone(), None).await;
    assert_eq!(kind, ReplyKind::HostUnavailable);
    assert!(service.registry.read().await.get(&other).is_none());
    assert!(service.live_session(&other).await.is_none());
    service.shutdown().await;
}

#[tokio::test]
async fn exact_file_restore_checks_the_owner_root_identity_and_workspace_without_discovery() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().canonicalize().unwrap();
    let sessions = root.join("sessions");
    let workspace = root.join("project");
    let foreign = root.join("foreign");
    fs::create_dir_all(&workspace).unwrap();
    fs::create_dir_all(&foreign).unwrap();
    let (id, file) = save(&sessions, &workspace, &workspace, 42);
    let (foreign_id, foreign_file) = save(&sessions, &workspace, &foreign, 43);
    let outside = root.join("outside.jsonl");
    fs::copy(&file, &outside).unwrap();
    for i in 0..257 {
        fs::create_dir(sessions.join(format!("neighbor-{i}"))).unwrap();
    }
    let service = Service::new(BackendConfig {
        project: workspace.clone(),
        session_dir: Some(sessions),
        registry: root.join("registry.json"),
        ..BackendConfig::default()
    })
    .unwrap();
    let project = Project::new(&workspace).unwrap();
    assert_eq!(
        resolve_path(&service, &project, &id, Some(file.clone()))
            .await
            .unwrap(),
        (file.clone(), 42)
    );
    assert_eq!(
        resolve_path(&service, &project, &id, Some(outside))
            .await
            .unwrap_err()
            .0,
        ReplyKind::AccessDenied
    );
    assert!(resolve_path(&service, &project, &foreign_id, Some(file))
        .await
        .is_err());
    assert_eq!(
        resolve_path(&service, &project, &foreign_id, Some(foreign_file))
            .await
            .unwrap_err()
            .0,
        ReplyKind::NotFound
    );
    service.shutdown().await;
}

#[tokio::test]
async fn local_index_scopes_and_pages_native_summaries_without_opening_sessions() {
    use std::io::Write;
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().canonicalize().unwrap();
    let sessions = root.join("sessions");
    let other = root.join("other");
    fs::create_dir(&other).unwrap();
    let service = Service::new(BackendConfig {
        project: root.clone(),
        registry: root.join("registry.json"),
        session_dir: Some(sessions.clone()),
        rpi_bin: root.join("never-start"),
        ..BackendConfig::default()
    })
    .unwrap();
    let project = &service.default_project_id;
    let (id, path) = save(&sessions, &root, &root, 1);
    let (foreign_id, foreign) = save(&sessions, &other, &other, 2);
    for _ in 0..33 {
        save(&sessions, &root, &root, 3);
    }
    let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
    writeln!(file, "{}",json!({"kind":"entry","type":"message","message":{"role":"user","content":[{"type":"image"},{"type":"text","text":" 你好 \n 世界 "}]}})).unwrap();
    writeln!(file, "{}", "x".repeat(300_000)).unwrap();
    writeln!(
        file,
        "{}",
        json!({"kind":"fact","fact":"name","name":" Latest title "})
    )
    .unwrap();
    let mut second = fs::OpenOptions::new().append(true).open(foreign).unwrap();
    writeln!(
        second,
        "{}",
        json!({"kind":"fact","fact":"name","name":"cleared"})
    )
    .unwrap();
    writeln!(
        second,
        "{}",
        json!({"kind":"fact","fact":"name","name":null})
    )
    .unwrap();
    writeln!(second, "{}", json!({"kind":"entry","type":"message","message":{"role":"user","content":"你".repeat(100)}})).unwrap();
    let mut index = local_session_index(&service, project, false).await.unwrap();
    let mut rows = index.next_page().await.unwrap();
    assert!(index.has_more());
    rows.extend(index.next_page().await.unwrap());
    assert!(!index.has_more());
    assert_eq!(rows.len(), 34);
    rows.retain(|row| !row.header_only);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].session.id, id);
    assert_eq!(rows[0].bytes, file.metadata().unwrap().len());
    assert_eq!(rows[0].first_prompt.as_deref(), Some("你好 世界"));
    assert_eq!(rows[0].session.title.as_deref(), Some("Latest title"));
    let mut all = local_session_index(&service, project, true).await.unwrap();
    let mut rows = Vec::new();
    while all.has_more() {
        rows.extend(all.next_page().await.unwrap());
    }
    rows.retain(|row| !row.header_only);
    assert_eq!(rows.len(), 2);
    let other = rows.iter().find(|r| r.session.id == foreign_id).unwrap();
    assert!(other.session.title.is_none());
    assert_eq!(other.first_prompt, Some("你".repeat(80)));
    assert!(service.registry.read().await.entries().is_empty());
    service.shutdown().await;
}

#[tokio::test]
async fn local_index_rechecks_identity_and_owner_before_reading_each_page() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().canonicalize().unwrap();
    let sessions = root.join("sessions");
    let service = Service::new(BackendConfig {
        project: root.clone(),
        registry: root.join("registry.json"),
        session_dir: Some(sessions.clone()),
        ..BackendConfig::default()
    })
    .unwrap();
    let (id, path) = save(&sessions, &root, &root, 1);
    let mut index = local_session_index(&service, &service.default_project_id, false)
        .await
        .unwrap();
    assert!(index.has_more());
    fs::write(
        &path,
        format!(
            "{}\n{}\n",
            json!({"kind":"header","version":4,"id":id,"cwd":root.join("other"),"createdAt":1}),
            json!({"kind":"entry","type":"message","message":{"role":"user","content":"wrong cwd"}})
        ),
    )
    .unwrap();
    assert!(index.next_page().await.unwrap().is_empty());
    service.shutdown().await;
    assert!(index.next_page().await.is_err());
}

#[tokio::test]
async fn local_selector_prefers_names_and_continues_past_empty_files() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().canonicalize().unwrap();
    let sessions = root.join("sessions");
    let service = Service::new(BackendConfig {
        project: root.clone(),
        registry: root.join("registry.json"),
        session_dir: Some(sessions.clone()),
        ..BackendConfig::default()
    })
    .unwrap();
    let index = || local_session_index(&service, &service.default_project_id, true);
    let (id, path) = save(&sessions, &root, &root, 1);
    let first = index().await.unwrap();
    assert_eq!(first.latest(None).await.unwrap().unwrap().id, id);
    let content = fs::read_to_string(&path).unwrap();
    fs::write(
        &path,
        format!(
            "{content}{}\n",
            json!({"kind":"fact","fact":"name","name":"example"})
        ),
    )
    .unwrap();
    let (empty, _) = save(&sessions, &root, &root, 2);
    let files = index().await.unwrap();
    assert_eq!(files.matching(&id).unwrap().id, id);
    assert_eq!(
        files.matching(&format!("fixture_{id}.jsonl")).unwrap().id,
        id
    );
    assert_eq!(files.matching(&format!("fixture_{id}")).unwrap().id, id);
    assert_eq!(files.matching(&id[1..]).unwrap().id, id);
    assert!(files.matching("fixture").is_err());
    assert!(files.matching("").is_err());
    assert_eq!(files.latest(None).await.unwrap().unwrap().id, id);
    assert_eq!(
        index()
            .await
            .unwrap()
            .latest(Some(&id))
            .await
            .unwrap()
            .unwrap()
            .id,
        empty
    );
    service.shutdown().await;
}

#[tokio::test]
async fn discovery_skips_an_unreadable_transcript_instead_of_hiding_the_project() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().canonicalize().unwrap();
    let project = root.join("project");
    fs::create_dir_all(&project).unwrap();
    let sessions = root.join("sessions");
    let service = Service::new(BackendConfig {
        project: project.clone(),
        session_dir: Some(sessions.clone()),
        registry: root.join("registry.json"),
        rpi_bin: root.join("never-start"),
        ..BackendConfig::default()
    })
    .unwrap();
    let (good, _) = save(&sessions, &project, &project, 2);
    let directory = sessions.join(crate::history::encoded_cwd(project.to_str().unwrap()));
    // A torn fragment with no header (the shape left by an interrupted
    // native rewrite) used to fail the entire discovery with
    // "invalid saved session header".
    let bad = directory.join(format!("fixture_{}.jsonl", uuid::Uuid::new_v4()));
    fs::write(
        &bad,
        format!(
            "{}\n",
            json!({"kind":"entry","type":"message","id":"torn","seq":1,"parentId":null,
                   "message":{"kind":"user","role":"user","content":"torn fragment"}})
        ),
    )
    .unwrap();
    assert_eq!(
        list_saved_sessions(&service, None, 50)
            .await
            .unwrap()
            .into_iter()
            .map(|session| session.id)
            .collect::<Vec<_>>(),
        [good.clone()]
    );
    let mut index = local_session_index(&service, &service.default_project_id, false)
        .await
        .unwrap();
    let mut rows = Vec::new();
    while index.has_more() {
        rows.extend(index.next_page().await.unwrap());
    }
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].session.id, good);
    // A strict single-ID restore still rejects the malformed file.
    let bad_id = bad
        .file_stem()
        .unwrap()
        .to_str()
        .unwrap()
        .rsplit_once('_')
        .unwrap()
        .1;
    assert!(
        open_saved_session(&service, bad_id.to_owned(), None)
            .await
            .0
            != ReplyKind::Success
    );
    service.shutdown().await;
}
