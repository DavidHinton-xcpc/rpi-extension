// Adapted from pi-rust f1ebb788, rpi-cli/src/native_durable. See LICENSE in this directory.
use super::{enabled, view};
use crate::session::Session;
use rpi_durable::runtime::DurableSnapshot;
use serde_json::json;
use std::time::Duration;
const READ_TIMEOUT: Duration = Duration::from_millis(250);
const MAX_NOTICE_BYTES: usize = 4 * 1024;
const HELP: &str = "View-entry observation only; inspect /durable for current state and /durable help. Recovery is intent only; this notice starts no recovery or replay and provides no exactly-once guarantee. Open != Interrupted; Unknown/Safe do not authorize replay.";

/// Read once on entering a view. Paging remounts the existing notice.
pub(crate) async fn read(session: &Session) -> Option<String> {
    let host = enabled(session)?;
    let result = host
        .send_timeout(
            json!({"type":"get_durable_state","version":1}),
            READ_TIMEOUT,
        )
        .await;
    match result {
        Ok(reply) if reply["success"] == true && reply["data"]["version"] == 1 => {
            match view::snapshot(&reply["data"]["state"]) {
                Ok(snapshot) => observation(&snapshot),
                Err(_) => Some(unavailable("invalid_journal")),
            }
        }
        Ok(reply) => Some(unavailable(
            reply["errorDetails"]["code"]
                .as_str()
                .unwrap_or("read_failure"),
        )),
        Err(error) if error.contains("timed out") => Some(unavailable("timeout")),
        Err(_) => Some(unavailable("read_failure")),
    }
}

fn unavailable(code: &str) -> String {
    // Defense in depth: this function also cannot reflect an arbitrary code.
    let code = match code {
        "closed"
        | "sealed"
        | "recovering"
        | "conflict"
        | "permission_denied"
        | "invalid_request"
        | "invalid_journal"
        | "unsupported_journal"
        | "limit_exceeded"
        | "commit_uncertain"
        | "execution_unavailable"
        | "execution_error"
        | "control_error"
        | "timeout" => code,
        _ => "read_failure",
    };
    format!(
        "Observed native durable state: unavailable ({code}); not an empty-state observation. No recovery was started by this notice. {HELP}"
    )
}

fn observation(snapshot: &DurableSnapshot) -> Option<String> {
    // Validate before deciding idle: invalid schema is unavailable, not empty.
    if snapshot.state.validate().is_err() || snapshot.execution_control.validate().is_err() {
        return Some(unavailable("invalid_journal"));
    }
    let workflow = snapshot.state.workflow.as_ref().map(|w| w.status.as_str());
    let active_workflow = matches!(workflow, Some("running" | "paused" | "failed"));
    let queued = snapshot
        .state
        .queue
        .iter()
        .filter(|item| item.status.as_str() == "queued")
        .count();
    let claimed = snapshot
        .state
        .queue
        .iter()
        .filter(|item| item.status.as_str() == "claimed")
        .count();
    let recovery = snapshot.execution_control.recovery_request.as_ref();
    if !active_workflow && queued == 0 && claimed == 0 && recovery.is_none() {
        return None;
    }
    // Project only status/counts and the explicit saved recovery target. Never
    // serialize scope, workflow names, queue content, owners, or hidden run IDs.
    let prefix = format!(
        "Observed native durable state: workflow={}; queue queued={queued}, claimed={claimed}.",
        workflow.unwrap_or("none")
    );
    let mut text = format!("{prefix} {HELP}");
    if let Some(request) = recovery {
        let lead = format!(
            " Saved recovery intent: unknown invocation count={}; recovery.runId=",
            request.unknown_invocation_ids.len()
        );
        let budget = MAX_NOTICE_BYTES.saturating_sub(text.len() + lead.len() + 1);
        text.push_str(&lead);
        if let Some(id) = escaped_id(&request.run_id, budget) {
            text.push_str(&id);
        } else {
            // No partial business IDs: omit the whole ID, explicitly.
            text.push_str("[entire ID omitted for display budget; inspect /durable]");
        }
        text.push('.');
    }
    debug_assert!(text.len() <= MAX_NOTICE_BYTES);
    Some(text)
}

/// Escape all C0/DEL/C1 controls and directional/line-formatting characters.
/// Quotes make the saved run's boundaries visible without interpreting markup.
/// Returning None omits the WHOLE ID rather than truncating its business value.
fn escaped_id(id: &str, budget: usize) -> Option<String> {
    let mut out = String::from("\"");
    for ch in id.chars() {
        let escaped = if ch.is_control()
            || matches!(ch, '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        {
            format!("\\u{{{:x}}}", ch as u32)
        } else if matches!(ch, '"' | '\\') {
            format!("\\{ch}")
        } else {
            ch.to_string()
        };
        if out.len() + escaped.len() + 1 > budget {
            return None;
        }
        out.push_str(&escaped);
    }
    out.push('"');
    (out.len() <= budget).then_some(out)
}
