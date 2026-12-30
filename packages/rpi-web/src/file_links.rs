//! Presentation guidance owned by Web, appended through the native prompt hook.
use serde_json::{json, Value};

const MARKER: &str = "<rpi_web_file_links_v1>";
const RULES: &str = r#"When referencing files in your replies:
- Use real paths confirmed by tools. For files in the initial project root, use the complete path relative to that root, not relative to a nested package or a shell's temporary `cd`.
- For files in another Git worktree, use that checkout's absolute path so a same-named file in the main checkout is not opened instead. Confirm the checkout/path with tools; do not guess the active worktree or assume shell `cd` changes the session root.
- Prefer standard Markdown links: [report](docs/report.pdf). For a file at the project root, use [README.md](README.md), not a bare inline-code filename. An inline-code path with directories and an extension is also recognized. Optional line locations use :120 or #L120.
- Link to filesystem paths, not invented preview/download URLs, localhost URLs, file:// URLs, or a path on the user's phone/computer. When a Markdown link destination contains spaces or parentheses, enclose it in angle brackets, for example [report](<docs/monthly report.pdf>).
- Preview access is limited to the configured project, its extra read-only roots (`readRoots`, by default the project's parent directory), and its registered Git worktrees. Do not claim files outside those roots, or sensitive paths (.git, .rpi, .env*, node_modules, target, .deploy), are previewable; do not move secrets or weaken access controls to make a preview work. A sibling checkout under a read root is previewable; a path outside them still belongs in the reply as a plain filesystem path.
These rules format file references only. They do not grant filesystem access or change task instructions."#;

/// A missing/malformed base is not permission to replace the host's prompt.
fn prompt_for_event(event: &str) -> Option<String> {
    let envelope: Value = serde_json::from_str(event).ok()?;
    let base = envelope.get("systemPrompt")?.as_str()?;
    // The RPC child does not inherit --webserver. Scope this hint to the
    // current client's presentation section, even in a shared native host.
    if base.contains(MARKER)
        || !base
            .lines()
            .any(|line| matches!(line.trim(), "<rpi_web_presentation>" | "<rpi_work_desktop>"))
    {
        return None;
    }
    Some(format!(
        "{base}\n\n{MARKER}\n{RULES}\n</rpi_web_file_links_v1>"
    ))
}

rpi_plugin_sdk::string_handler! {
/// Preserve the session directory from the host's default prompt.
/// A shared host worker can inherit a different process directory.
pub(crate) fn before_agent_start(event_json, out, _owner) {
    if out.is_available() {
        out.write(match prompt_for_event(event_json) {
            Some(prompt) => json!({"systemPrompt": prompt}),
            None => json!({}),
        }.to_string());
    }
    0
}
}

#[cfg(test)]
mod tests {
    use super::*;

    const WEB: &str = "BASE\n<rpi_web_presentation>\n</rpi_web_presentation>";

    #[test]
    fn plain_sessions_do_not_receive_file_guidance() {
        for base in ["", "BASE", "Mention <rpi_web_presentation> in a reply"] {
            let event = json!({"systemPrompt":base,"prompt":WEB}).to_string();
            assert!(prompt_for_event(&event).is_none());
        }
    }

    #[test]
    fn keeps_the_entire_base_and_other_extensions_before_appending() {
        let base = "BASE\n<rpi_work_desktop>\n</rpi_work_desktop>\n项目约束\n<other-extension>keep me</other-extension>";
        let next =
            prompt_for_event(&json!({"systemPrompt": base, "prompt": "user text"}).to_string())
                .unwrap();
        assert!(next.starts_with(&format!("{base}\n\n{MARKER}")));
        assert!(next.contains("[README.md](README.md)"));
        assert!(next.contains("another Git worktree"));
        assert!(next.contains("readRoots"));
        assert!(next.contains("not relative to a nested package"));
        assert!(!next.contains("user text"));
    }

    #[test]
    fn repeated_calls_do_not_stack_guidance() {
        let event = json!({"systemPrompt":WEB}).to_string();
        let once = prompt_for_event(&event).unwrap();
        assert_eq!(once.matches(MARKER).count(), 1);
        assert!(prompt_for_event(&json!({"systemPrompt":once}).to_string()).is_none());
        // A new run with the original base still gets the instructions.
        assert!(prompt_for_event(&event).is_some());
    }

    #[test]
    fn malformed_or_missing_base_declines_instead_of_replacing_it() {
        for event in [
            "not json",
            "null",
            "[]",
            "{}",
            r#"{"systemPrompt":null}"#,
            r#"{"systemPrompt":7}"#,
            r#"{"prompt":"hello"}"#,
        ] {
            assert!(prompt_for_event(event).is_none(), "{event}");
        }
        assert!(prompt_for_event(r#"{"systemPrompt":""}"#).is_none());
    }

    #[test]
    fn sessions_in_the_same_process_keep_their_own_working_directory() {
        for directory in ["/workspace/session-a", "/workspace/session-b"] {
            let base = format!("{WEB}\nCurrent working directory: {directory}");
            let next = prompt_for_event(&json!({"systemPrompt": base}).to_string()).unwrap();
            assert_eq!(
                next,
                format!("{base}\n\n{MARKER}\n{RULES}\n</rpi_web_file_links_v1>")
            );
        }
    }
}
