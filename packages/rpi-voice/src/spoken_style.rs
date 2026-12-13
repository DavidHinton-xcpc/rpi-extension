//! Spoken-style system prompt — injected only while replies are being read
//! aloud.
//!
//! ## Why this exists
//!
//! Text replies are read; spoken replies are *heard*. The two want different
//! writing: a reply that scans fine on screen is often unbearable when
//! synthesised — nested clauses, tables, file paths and tool names all become
//! noise a listener cannot re-read or skim.
//!
//! With Auto-TTS enabled, the prompt asks for speakable replies and short
//! updates when longer tasks make progress.
//!
//! ## Why the system prompt and not a file
//!
//! A global `APPEND_SYSTEM.md` would apply to every session from the moment it
//! is written until the file is deleted — including purely typed conversation,
//! where the style is unnecessary. This hook is asked **once per turn**, so the
//! section is present exactly while `/voice on` is in effect and disappears the
//! moment it is turned off, with nothing to clean up and no file to remember.
//!
//! ## Scope
//!
//! The hook is `before_agent_start`, whose contract is **replacement**: the
//! returned text becomes the prompt. This module therefore reads the prompt the
//! host hands over and returns prompt + section, and returns "no change" (an
//! empty object) when speech is off — so a session without voice is untouched.

use serde_json::{json, Value};
use std::sync::atomic::Ordering;

#[cfg(test)]
use rpi_plugin_sdk::{StbString, StbStringRef};

/// Heading the section is introduced by. Distinctive so a reader who sees it in
/// a transcript can tell where it came from.
const SECTION_HEADING: &str = "## How to speak your replies";

/// Per-turn guidance for listeners.
pub const SPOKEN_STYLE: &str = "\
The user hears your replies through text-to-speech. Use short, conversational sentences.
When a claim conflicts with the evidence, explain the discrepancy without speculating about motives.
During longer tasks, briefly report meaningful progress or a change of plan about once a minute. Skip updates when nothing has changed.
Describe tool names, file paths, JSON, code and URLs instead of reading them aloud. Avoid Markdown syntax and verbatim tables or lists.";

/// The section as it is appended, with the heading.
fn section() -> String {
    format!("\n\n{SECTION_HEADING}\n\n{SPOKEN_STYLE}\n")
}

/// Build the prompt to install for this turn, or `None` to leave it untouched.
///
/// `base` is the prompt the run would otherwise use; `enabled` is whether
/// replies are currently being spoken. Returns `Some(base + section)` when
/// enabled, `None` when not — the "no change" signal, which leaves a session
/// without voice byte-identical to one that never loaded this plugin.
///
/// Idempotent: a base that already carries the section is returned unchanged,
/// so two registrations (or a chained handler that already appended it) cannot
/// stack the text.
pub fn prompt_for_turn(base: &str, enabled: bool) -> Option<String> {
    if !enabled {
        return None;
    }
    if has_spoken_style(base) {
        return Some(base.to_string());
    }
    Some(format!("{base}{}", section()))
}

/// Whether a system prompt already carries the spoken-style section.
///
/// The idempotence guard in [`prompt_for_turn`], and the predicate the tests
/// assert against.
pub fn has_spoken_style(prompt: &str) -> bool {
    prompt.contains(SECTION_HEADING)
}
rpi_plugin_sdk::string_handler! {

/// `before_agent_start` handler: append the spoken-style section while speech is
/// on.
///
/// Writes `{"systemPrompt": "..."}` to `out` when it changed the prompt, and an
/// empty object (⇒ no change) when it did not. Returns `0` on success; the host
/// treats a nonzero return as a handled error and leaves the prompt alone.
///
/// Reads the current prompt from the event envelope (`systemPrompt`), because
/// the contract is replacement — a handler that wants to append must do it
/// itself. A malformed or missing envelope is treated as an empty base rather
/// than a failure: losing the host's base prompt is worse than not appending, so
/// in that case this returns "no change".
fn on_before_agent_start(event_json, out, user_data) {
    let Some(voice) = super::registration::callback(user_data) else {
        write_out(out, json!({}));
        return 0;
    };
    let raw = event_json;
    let enabled = voice.auto_tts_enabled.load(Ordering::Relaxed);

    // Nothing to say, and the cheapest exit — most turns in a typed session.
    if !enabled && !super::pet::enabled(&voice) {
        write_out(out, json!({}));
        return 0;
    }

    let parsed: Value = match serde_json::from_str(raw) {
        Ok(v) => v,
        Err(_) => {
            // Without a usable envelope there is no base to append to. Decline
            // rather than replacing the host's prompt with our section alone.
            super::debug_log("spoken style: unparseable before_agent_start envelope");
            write_out(out, json!({}));
            return 0;
        }
    };
    let base = parsed
        .get("systemPrompt")
        .and_then(Value::as_str)
        .unwrap_or_default();

    let spoken = prompt_for_turn(base, enabled);
    let next = super::pet::prompt(&voice, spoken.as_deref().unwrap_or(base)).or(spoken);
    match next {
        Some(next) => {
            super::debug_log(&format!(
                "spoken style: appended {} chars (prompt {} -> {})",
                next.len().saturating_sub(base.len()),
                base.len(),
                next.len()
            ));
            write_out(out, json!({ "systemPrompt": next }));
        }
        None => write_out(out, json!({})),
    }
    0
}
}

/// Write the handler's payload into the host's out-slot.
fn write_out(out: &mut rpi_plugin_sdk::callbacks::Output<'_>, value: Value) {
    if out.is_available() {
        out.write(value.to_string());
    }
}

// Reclaim a [`StbString`] this plugin produced.
//
// The host calls this to free the `{"systemPrompt": ...}` payload we hand back
// — it is the plugin's allocation, so only the plugin can release it. The same
// function [`crate::set_output`] relies on via the SDK's own free slot.
use rpi_plugin_sdk::callbacks::free_string;

/// Register the `before_agent_start` transformer, if the host offers the slot.
///
/// A host that predates the slot leaves it `None`; skipping the call then means
/// the prompt is simply never modified, which is that host's behaviour anyway.
///
/// Returns whether the handler was registered, so the caller can say so in the
/// debug log — a plugin that silently does nothing on an older host is hard to
/// diagnose from a transcript alone.
pub fn register(api: &rpi_plugin_sdk::PluginApi) -> bool {
    let Some(register) = api.register_before_agent_start else {
        return false;
    };
    register(on_before_agent_start, free_string, api.user_data) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_speech_never_touches_the_prompt() {
        // The whole point of the per-turn hook: a typed session must be
        // byte-identical to one without this plugin.
        assert_eq!(prompt_for_turn("BASE", false), None);
    }

    #[test]
    fn enabled_speech_appends_the_section_to_the_base() {
        let out = prompt_for_turn("BASE", true).expect("changes the prompt");
        assert!(out.starts_with("BASE"), "base must come first: {out}");
        assert!(out.contains(SECTION_HEADING));
        assert!(out.contains("text-to-speech"));
        assert!(out.contains("file paths"));
        assert!(out.contains("URLs"));
        assert!(!out.contains("Acknowledge first"));
    }

    #[test]
    fn appending_twice_does_not_stack_the_section() {
        // Guards two registrations, or a chained handler that already appended.
        let once = prompt_for_turn("BASE", true).unwrap();
        let twice = prompt_for_turn(&once, true).unwrap();
        assert_eq!(once, twice);
    }

    #[test]
    fn an_empty_base_still_yields_a_usable_prompt() {
        let out = prompt_for_turn("", true).expect("changes the prompt");
        assert!(has_spoken_style(&out));
    }

    /// Drive the real FFI handler the way the host does.
    fn call(owner: &std::sync::Arc<crate::RuntimeContext>, event: &str) -> String {
        crate::registration::with_test_callback(owner, || {
            let event_ref = StbStringRef::from_str(event);
            let mut out = StbString::empty();
            assert_eq!(
                on_before_agent_start(event_ref, &mut out, owner.api.user_data),
                0
            );
            rpi_plugin_sdk::stb_take!(out, Some(rpi_plugin_sdk::callbacks::free_string))
        })
    }

    #[test]
    fn prompt_handler_uses_the_calling_registrations_speech_preference() {
        let quiet = crate::registration::test_runtime();
        let spoken = crate::registration::test_runtime();
        spoken.auto_tts_enabled.store(true, Ordering::Relaxed);
        let event = r#"{"prompt":"hi","systemPrompt":"BASE"}"#;
        assert_eq!(call(&quiet, event), "{}");
        let payload: Value = serde_json::from_str(&call(&spoken, event)).unwrap();
        let prompt = payload["systemPrompt"]
            .as_str()
            .expect("systemPrompt present");
        assert!(prompt.starts_with("BASE"));
        assert!(has_spoken_style(prompt));
        assert_eq!(call(&spoken, "not json"), "{}");
        assert_eq!(call(&quiet, event), "{}");
    }
}
