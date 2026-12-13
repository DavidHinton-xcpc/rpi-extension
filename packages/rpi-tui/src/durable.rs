//! Terminal-only durable views. The native host validates each original
//! command, owns every mutation and issues all continuation cursors.
pub(crate) mod notice;
mod runs;
mod view;

use crate::session::Session;
use rpi_durable::runtime::{
    validate_identity, DurableExecutionCursor, DurableExecutionIndexSnapshot, DurableExecutionPage,
};
use rpi_extcore::host::HostSession;
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

const SCOPE_FIELDS: &[&str] = &[
    "sessionId",
    "lane",
    "bindingToken",
    "leafId",
    "historyRevision",
    "historyGeneration",
    "entryId",
    "controlRevision",
];
const REQUEST_LIMIT: usize = 64 * 1024;
const WORK_LIMIT: usize = 64;
const MAX_PAGES: usize = 16;

pub(crate) fn enabled(session: &Session) -> Option<&HostSession> {
    let Session::Local { host, .. } = session else {
        return None;
    };
    let ready = host.ready();
    let capability = &ready["durable"];
    (capability["enabled"] == true
        && capability["version"] == 1
        && session.supports("execute_command"))
    .then_some(host)
}

fn valid_identity(text: &str) -> bool {
    validate_identity(text).is_ok()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Failure {
    code: String,
    message: String,
    request_id: Option<String>,
}

fn failure(code: &str, message: &str) -> String {
    view::error_text(&Failure {
        code: code.into(),
        message: message.into(),
        request_id: None,
    })
}

fn limit() -> String {
    failure("limit_exceeded", "Durable bounded budget exceeded")
}

fn invalid() -> String {
    failure("invalid_request", "Invalid native durable request")
}

async fn request(host: &HostSession, frame: Value) -> Result<Value, String> {
    // Preserve structured failure data including any business request ID.
    let mut reply = host.send_timeout(frame, Duration::from_secs(30)).await
        .map_err(|_| "Durable response unavailable. A mutation may already have committed. Check its requestId before retrying.".to_owned())?;
    if reply["success"] == true {
        return Ok(reply["data"].take());
    }
    let error: Failure = serde_json::from_value(reply["errorDetails"].take())
        .map_err(|_| view::SCHEMA.to_string())?;
    Err(view::error_text(&error))
}

pub(crate) async fn command(session: &Session, args: &str) -> Result<String, String> {
    let host = enabled(session).ok_or("Native durable commands unavailable")?;
    if matches!(args.trim(), "help" | "?" | "--help") {
        return Ok(view::HELP.to_owned());
    }
    if args.len() > REQUEST_LIMIT {
        return Err(failure("limit_exceeded", "Durable request exceeds 64 KiB"));
    }
    if args.trim() == "runs" {
        return index(host).await;
    }
    if args.split_whitespace().next() == Some("runs-page") {
        let tail = args.trim()["runs-page".len()..].trim();
        let cursor = parse_cursor(tail)?;
        return runs::page(&read_page(host, cursor.as_ref()).await?);
    }
    // Do not parse, normalize, decorate or retry a user mutation. In
    // particular duplicate keys must still be visible to native admission.
    let value = request(
        host,
        json!({"type":"execute_command","command":"durable","args":args}),
    )
    .await?;
    view::render(&value)
}

fn parse_cursor(text: &str) -> Result<Option<DurableExecutionCursor>, String> {
    if text.is_empty() || text == "null" {
        return Ok(None);
    }
    // Typed deserialization rejects duplicate keys. Require explicit nulls
    // and the generation too, rather than filling in historical defaults.
    let cursor = serde_json::from_str(text).map_err(|_| invalid())?;
    let value: Value = serde_json::from_str(text).map_err(|_| invalid())?;
    view::scope_shape(&value["scope"]).map_err(|_| invalid())?;
    Ok(Some(cursor))
}

async fn read_page(
    host: &HostSession,
    cursor: Option<&DurableExecutionCursor>,
) -> Result<DurableExecutionPage, String> {
    let data = request(
        host,
        json!({"type":"get_durable_runs","version":1,"cursor":cursor}),
    )
    .await?;
    if data["version"] != 1 {
        return Err(view::SCHEMA.into());
    }
    view::scope_shape(&data["page"]["scope"])?;
    if !data["page"]["next"].is_null() {
        view::scope_shape(&data["page"]["next"]["scope"])?;
    }
    let page: DurableExecutionPage = view::dto(&data["page"])?;
    validate_page(&page, cursor)?;
    Ok(page)
}

fn validate_page(
    page: &DurableExecutionPage,
    cursor: Option<&DurableExecutionCursor>,
) -> Result<(), String> {
    if page.scanned_records > WORK_LIMIT
        || page.runs.len().saturating_add(page.unavailable_runs) > page.scanned_records
        || page.control.validate().is_err()
        || cursor.is_some_and(|start| start.scope != page.scope)
        || page.next.as_ref().is_some_and(|next| {
            next.scope != page.scope
                || next.before_seq == 0
                || next.before_seq > page.scope.history_revision
                || page.scanned_records != WORK_LIMIT
                || cursor.is_some_and(|start| next.before_seq >= start.before_seq)
        })
    {
        return Err(view::SCHEMA.into());
    }
    let mut upper = cursor.map(|c| c.before_seq);
    for run in &page.runs {
        if run.started_seq == 0
            || run.started_seq > page.scope.history_revision
            || upper.is_some_and(|prior| run.started_seq >= prior)
            || page
                .next
                .as_ref()
                .is_some_and(|next| run.started_seq < next.before_seq)
        {
            return Err(view::SCHEMA.into());
        }
        upper = Some(run.started_seq);
    }
    Ok(())
}

// RPC pages count all records, while the index lists verified starts.
// Never display a partial scan as a complete index.
async fn index(host: &HostSession) -> Result<String, String> {
    let mut page = read_page(host, None).await?;
    for _ in 1..MAX_PAGES {
        let Some(cursor) = page.next.take() else {
            break;
        };
        let next = read_page(host, Some(&cursor)).await?;
        if page.control != next.control {
            return Err(view::SCHEMA.into());
        }
        page.runs.extend(next.runs);
        page.unavailable_runs += next.unavailable_runs;
        if page.runs.len() + page.unavailable_runs > WORK_LIMIT {
            return Err(limit());
        }
        page.next = next.next;
    }
    if page.next.is_some() {
        return Err(limit());
    }
    runs::index(&DurableExecutionIndexSnapshot {
        scope: page.scope,
        runs: page.runs,
        control: page.control,
        unavailable_runs: page.unavailable_runs,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cursor() -> Value {
        json!({"scope":{"sessionId":"session-1","lane":"main","bindingToken":"binding-1",
              "leafId":null,"historyRevision":180,"historyGeneration":0,"entryId":null,
              "controlRevision":0},"beforeSeq":100})
    }

    #[test]
    fn copied_cursor_requires_exact_fields_without_duplicates() {
        let mut raw = cursor();
        let valid = raw.to_string();
        let duplicate = valid.replace("\"lane\":", r#""la\u006ee":"other","lane":"#);
        assert!(parse_cursor(&duplicate).is_err());
        assert_eq!(parse_cursor(&valid).unwrap().unwrap().before_seq, 100);
        raw["scope"]
            .as_object_mut()
            .unwrap()
            .remove("historyGeneration");
        assert!(parse_cursor(&raw.to_string()).is_err());
        assert!(parse_cursor("null").unwrap().is_none());
    }

    #[test]
    fn empty_window_requires_progress_and_matching_scope() {
        let raw = cursor();
        let start = parse_cursor(&raw.to_string()).unwrap().unwrap();
        let mut page: DurableExecutionPage = serde_json::from_value(json!({
            "scope":raw["scope"],"runs":[],"control":{},"scannedRecords":64,
            "unavailableRuns":0,"next":raw,
        }))
        .unwrap();
        assert!(validate_page(&page, Some(&start)).is_err());
        page.next.as_mut().unwrap().before_seq = 36;
        assert!(validate_page(&page, Some(&start)).is_ok());
        let text = runs::page(&page).unwrap();
        assert!(text.contains("Next page command: /durable runs-page"));
        page.next.as_mut().unwrap().scope.history_revision += 1;
        assert!(validate_page(&page, Some(&start)).is_err());
        page.next = None;
        page.unavailable_runs = 65;
        assert!(validate_page(&page, Some(&start)).is_err());
    }
}
