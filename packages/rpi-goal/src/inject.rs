//! Goal context notices.
//!
//! A notice is a generic custom message appended at the next *safe* boundary.
//! Appending from inside a tool batch would place it between an
//! `assistant(tool_calls)` message and its `toolResult`, which strict
//! OpenAI-compatible providers reject.
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use rpi_plugin_sdk::RuntimeActionId;

use crate::state::{self, Goal, GOAL_CUSTOM_TYPE};
use crate::{prompts, runtime};

struct Pending {
    revision: u64,
    goal: Goal,
    text: String,
}

struct PromptMarker {
    revision: u64,
    goal_id: String,
    text: String,
}

#[derive(Default)]
pub(crate) struct Notices {
    pending: Mutex<Option<Pending>>,
    last: Mutex<Option<String>>,
    prompt_marker: Mutex<Option<PromptMarker>>,
    revision: AtomicU64,
}

/// State changes that the model must see. `text` overrides the default notice
/// for stop/wait transitions that explain *why* work stopped.
pub fn queue(goal: &Goal, text: Option<String>) {
    let session = runtime::state();
    let mut slot = session
        .notices
        .pending
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    if goal.waiting.is_none() {
        clear_prompt_marker(&session.notices);
    }
    let revision = session
        .notices
        .revision
        .fetch_add(1, Ordering::Relaxed)
        .wrapping_add(1);
    *slot = Some(Pending {
        revision,
        goal: goal.clone(),
        text: text.unwrap_or_else(|| prompts::notice(goal)),
    });
}

/// Append the queued notice. Returns false when an append failed; the notice is
/// kept so a later boundary retries it.
pub fn flush() -> bool {
    let session = runtime::state();
    let notice = {
        let mut pending = session
            .notices
            .pending
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let Some(notice) = pending.take() else {
            return true;
        };
        // Arm before AppendEntry: the host may use the notice at its next
        // boundary before this call returns. Don't hold either lock in the host.
        *session
            .notices
            .prompt_marker
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(PromptMarker {
            revision: notice.revision,
            goal_id: notice.goal.id.clone(),
            text: notice.text.clone(),
        });
        notice
    };
    let result = append(&notice.goal, &notice.text);
    let mut slot = session
        .notices
        .pending
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    if result.is_err() {
        let mut marker = session
            .notices
            .prompt_marker
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if marker
            .as_ref()
            .is_some_and(|m| m.revision == notice.revision)
        {
            *marker = None;
        }
    }
    // A newer notice may have been queued *and* delivered while this host call
    // was in flight, so an empty slot alone cannot prove this one is current.
    if session.notices.revision.load(Ordering::Relaxed) != notice.revision {
        return result.is_ok();
    }
    match result {
        Ok(()) => {
            remember(Some(fingerprint(&notice.goal)));
            true
        }
        Err(_) => {
            slot.get_or_insert(notice);
            false
        }
    }
}

/// Drop any queued notice (the goal was cleared or replaced).
pub fn discard() {
    let session = runtime::state();
    let mut pending = session
        .notices
        .pending
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    *pending = None;
    session.notices.revision.fetch_add(1, Ordering::Relaxed);
    clear_prompt_marker(&session.notices);
    remember(None);
}

fn clear_prompt_marker(notices: &Notices) {
    notices
        .prompt_marker
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .take();
}

/// The host flattens a custom notice to prompt text without its original kind.
/// An exact paste of the most recently sent notice can be missed once, unless
/// its append has failed. Older notices wake the goal like any other input.
pub(crate) fn consume_prompt_marker(goal: Option<&Goal>, prompt: Option<&str>) -> bool {
    let marker = runtime::state()
        .notices
        .prompt_marker
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .take();
    marker.is_some_and(|marker| {
        goal.is_some_and(|goal| goal.waiting.is_some() && goal.id == marker.goal_id)
            && prompt == Some(marker.text.as_str())
    })
}

fn append(goal: &Goal, text: &str) -> Result<(), String> {
    let message = json!({
        "kind": "custom",
        "role": "custom",
        "content": [{"type": "text", "text": text}],
        "data": {
            "customType": GOAL_CUSTOM_TYPE,
            "display": true,
            "details": {
                "goalId": goal.id,
                "title": goal.title,
                "status": goal.status.as_str(),
                "notes": goal.notes,
                "iteration": goal.iteration,
                "turnsUsed": goal.turns_used,
                "maxTurns": goal.max_turns,
                "deadlineMs": goal.deadline_ms,
                "tokenBudget": goal.token_budget,
                "tokensUsed": goal.tokens_used,
                "updatedAt": goal.updated_at,
            }
        },
        "timestamp": goal.updated_at,
    });
    crate::call_runtime(RuntimeActionId::AppendEntry, json!({"message": message}))?;
    Ok(())
}

/// Dedupe key. Live counters are excluded so a running budget does not re-inject
/// the same notice on every turn.
fn fingerprint(goal: &Goal) -> String {
    format!(
        "{}|{}|{}|{}",
        goal.id,
        goal.title,
        goal.status.as_str(),
        goal.notes
    )
}

fn remember(fingerprint: Option<String>) {
    *runtime::state()
        .notices
        .last
        .lock()
        .unwrap_or_else(|p| p.into_inner()) = fingerprint;
}

/// True when this exact goal state has not been injected yet.
pub fn should_inject(goal: &Goal) -> bool {
    runtime::state()
        .notices
        .last
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .as_deref()
        != Some(fingerprint(goal).as_str())
}

pub fn mark_injected(goal: &Goal) {
    remember(Some(fingerprint(goal)));
}

/// Test/diagnostic view of the queued notice.
pub fn pending_text() -> Option<Value> {
    runtime::state()
        .notices
        .pending
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .as_ref()
        .map(|pending| json!({"text": pending.text, "goalId": pending.goal.id}))
}

pub fn has_pending() -> bool {
    runtime::state()
        .notices
        .pending
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .is_some()
}

/// Append the current goal state right now (used by `/goal` commands, which run
/// outside a tool batch).
pub fn flush_now(_: &Goal) -> bool {
    state::flush() && flush()
}
