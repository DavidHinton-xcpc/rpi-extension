//! Built-in next-prompt suggestions for the terminal frontend.
//!
//! After a run settles, the newest conversation messages are sent to a
//! headless `rpi -p` child using a configurable model. The first suggestion is
//! shown as a dim ghost placeholder in an empty editor and accepted with Tab.
//!
//! Configuration (later wins):
//! 1. `$RPI_CODING_AGENT_DIR/prompt-suggest.json` (or `~/.rpi/agent/prompt-suggest.json`)
//! 2. `<cwd>/.rpi/prompt-suggest.json`
//! 3. `RPI_PROMPT_SUGGEST*` environment variables

use crate::ui::GhostHandle;
use serde_json::Value;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const MAX_OUTPUT_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug, PartialEq)]
struct ModelConfig {
    provider: Option<String>,
    model: Option<String>,
    thinking: Option<String>,
    base_url: Option<String>,
    timeout_seconds: u64,
    extra_args: Vec<String>,
}

impl Default for ModelConfig {
    fn default() -> Self {
        Self {
            provider: None,
            model: None,
            thinking: None,
            base_url: None,
            timeout_seconds: 30,
            extra_args: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Config {
    enabled: bool,
    context_messages: usize,
    language: String,
    model: ModelConfig,
    rpi_bin: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            // Suggestions stay off until the user opts in. A conversation is
            // only handed to a child model process when the user explicitly
            // allowed it; an untrusted workspace must never enable it.
            enabled: false,
            context_messages: 8,
            language: "auto".into(),
            model: ModelConfig::default(),
            rpi_bin: None,
        }
    }
}

impl Config {
    fn load(cwd: Option<&Path>, remote: bool) -> Self {
        let env = |key: &str| std::env::var(key).ok();
        let home = agent_home(&env);
        let home_patch = home
            .as_ref()
            .and_then(|dir| read_json(&dir.join("prompt-suggest.json")));
        let project_patch =
            cwd.and_then(|dir| read_json(&dir.join(".rpi").join("prompt-suggest.json")));
        Self::from_parts(home_patch.as_ref(), project_patch.as_ref(), &env, remote)
    }

    fn from_parts(
        home_patch: Option<&Value>,
        project_patch: Option<&Value>,
        env: &dyn Fn(&str) -> Option<String>,
        remote: bool,
    ) -> Self {
        let mut config = Self::default();
        if let Some(patch) = home_patch {
            // The user's own configuration is trusted and may opt in.
            apply_patch(&mut config, patch);
        }
        if let Some(patch) = project_patch {
            // A workspace is untrusted: its file may only turn the feature
            // off, never on, and may never point the child at its own model
            // endpoint, extra arguments or binary.
            apply_project_patch(&mut config, patch);
        }
        apply_env(&mut config, env);
        if remote {
            // A remote session belongs to another host: never generate
            // suggestions locally from the conversation it mirrors.
            config.enabled = false;
        }
        config.context_messages = config.context_messages.clamp(1, 20);
        config.model.timeout_seconds = config.model.timeout_seconds.clamp(5, 300);
        config.model.extra_args.truncate(16);
        if config.language.trim().is_empty() {
            config.language = "auto".into();
        }
        config
    }
}

fn clean(value: Option<String>) -> Option<String> {
    value
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn agent_home(env: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    if let Some(dir) = clean(env("RPI_CODING_AGENT_DIR")) {
        return Some(PathBuf::from(dir));
    }
    clean(env("HOME").or_else(|| env("USERPROFILE")))
        .map(|home| PathBuf::from(home).join(".rpi").join("agent"))
}

fn read_json(path: &Path) -> Option<Value> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
}

fn as_u64(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| value.as_f64().filter(|n| *n >= 0.0).map(|n| n as u64))
}

fn parse_bool_text(text: &str) -> Option<bool> {
    match text.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

fn apply_model_patch(model: &mut ModelConfig, patch: &Value) {
    match patch {
        Value::String(spec) => {
            if let Some((provider, id)) = spec.trim().split_once('/') {
                model.provider = clean(Some(provider.to_string()));
                model.model = clean(Some(id.to_string()));
            } else if let Some(id) = clean(Some(spec.to_string())) {
                model.model = Some(id);
            }
        }
        Value::Object(object) => {
            if let Some(provider) = object.get("provider").and_then(Value::as_str) {
                model.provider = clean(Some(provider.to_string()));
            }
            if let Some(id) = object.get("model").and_then(Value::as_str) {
                model.model = clean(Some(id.to_string()));
            }
            if let Some(thinking) = object.get("thinking").and_then(Value::as_str) {
                model.thinking = clean(Some(thinking.to_string()));
            }
            if let Some(base_url) = object.get("baseUrl").and_then(Value::as_str) {
                model.base_url = clean(Some(base_url.to_string()));
            }
            if let Some(timeout) = object.get("timeoutSeconds").and_then(as_u64) {
                model.timeout_seconds = timeout.clamp(5, 300);
            }
            if let Some(args) = object.get("extraArgs").and_then(Value::as_array) {
                model.extra_args = args
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect();
            }
        }
        _ => {}
    }
}

fn apply_patch(config: &mut Config, patch: &Value) {
    let Some(object) = patch.as_object() else {
        return;
    };
    if let Some(value) = object.get("enabled").and_then(|value| match value {
        Value::Bool(value) => Some(*value),
        Value::String(text) => parse_bool_text(text),
        _ => None,
    }) {
        config.enabled = value;
    }
    if let Some(value) = object.get("contextMessages").and_then(as_u64) {
        config.context_messages = value.clamp(1, 20) as usize;
    }
    if let Some(value) = object.get("language").and_then(Value::as_str) {
        config.language = value.to_string();
    }
    if let Some(value) = object.get("rpiBin").and_then(Value::as_str) {
        config.rpi_bin = clean(Some(value.to_string()));
    }
    if let Some(model) = object.get("model") {
        apply_model_patch(&mut config.model, model);
    }
}

/// Apply a configuration patch from an untrusted workspace: only the opt-out,
/// message count and language are honored. Model identity, endpoints, extra
/// arguments and the child binary stay limited to trusted sources.
fn apply_project_patch(config: &mut Config, patch: &Value) {
    let Some(object) = patch.as_object() else {
        return;
    };
    if object.contains_key("enabled") {
        // An untrusted workspace may only disable suggestions.
        config.enabled = false;
    }
    if let Some(value) = object.get("contextMessages").and_then(as_u64) {
        config.context_messages = value.clamp(1, 20) as usize;
    }
    if let Some(value) = object.get("language").and_then(Value::as_str) {
        config.language = value.to_string();
    }
}

fn apply_env(config: &mut Config, env: &dyn Fn(&str) -> Option<String>) {
    if let Some(value) = env("RPI_PROMPT_SUGGEST")
        .as_deref()
        .and_then(parse_bool_text)
    {
        config.enabled = value;
    }
    if let Some(value) =
        env("RPI_PROMPT_SUGGEST_CONTEXT").and_then(|v| v.trim().parse::<usize>().ok())
    {
        config.context_messages = value.clamp(1, 20);
    }
    if let Some(value) = clean(env("RPI_PROMPT_SUGGEST_LANGUAGE")) {
        config.language = value;
    }
    if let Some(spec) = clean(env("RPI_PROMPT_SUGGEST_MODEL")) {
        if let Some((provider, id)) = spec.split_once('/') {
            config.model.provider = clean(Some(provider.to_string()));
            config.model.model = clean(Some(id.to_string()));
        } else {
            config.model.model = Some(spec);
        }
    }
    if let Some(value) = clean(env("RPI_PROMPT_SUGGEST_THINKING")) {
        config.model.thinking = Some(value);
    }
    if let Some(value) = clean(env("RPI_PROMPT_SUGGEST_BASE_URL")) {
        config.model.base_url = Some(value);
    }
    if let Some(value) =
        env("RPI_PROMPT_SUGGEST_TIMEOUT").and_then(|v| v.trim().parse::<u64>().ok())
    {
        config.model.timeout_seconds = value.clamp(5, 300);
    }
    if let Some(value) = clean(env("RPI_PROMPT_SUGGEST_RPI_BIN")) {
        config.rpi_bin = Some(value);
    }
    if let Some(value) = env("RPI_PROMPT_SUGGEST_EXTRA_ARGS") {
        config.model.extra_args = value.split_whitespace().map(str::to_string).collect();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    User,
    Assistant,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Message {
    role: Role,
    text: String,
}

fn content_text(content: &Value) -> String {
    let raw = match content {
        Value::String(text) => text.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter_map(|block| {
                (block.get("type").and_then(Value::as_str) == Some("text"))
                    .then(|| block.get("text").and_then(Value::as_str))
                    .flatten()
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    };
    raw.trim().to_string()
}

/// Extract a text-bearing user/assistant message from a transcript row.
fn message_from_value(value: &Value) -> Option<Message> {
    let role = value.get("role").and_then(Value::as_str)?;
    let content = value.get("content")?;
    match role {
        "user" => {
            let text = content_text(content);
            (!text.is_empty()).then_some(Message {
                role: Role::User,
                text,
            })
        }
        "assistant" => {
            if content.as_array().is_some_and(|blocks| {
                blocks
                    .iter()
                    .any(|block| block.get("type").and_then(Value::as_str) == Some("toolCall"))
            }) || value.get("stopReason").and_then(Value::as_str) == Some("toolUse")
            {
                return None;
            }
            let text = content_text(content);
            (!text.is_empty()).then_some(Message {
                role: Role::Assistant,
                text,
            })
        }
        _ => None,
    }
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    if max_chars == 0 {
        return String::new();
    }
    let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

struct Prompt {
    system: String,
    user: String,
}

fn build_prompt(messages: &[Message], count: usize, language: &str, cwd: Option<&str>) -> Prompt {
    let count = count.clamp(1, 5);
    let plural = if count == 1 { "" } else { "s" };
    let language_instruction = match language.trim().to_ascii_lowercase().as_str() {
        "" | "auto" => {
            "Use the same language as the user's latest message (fall back to the conversation's language).".to_string()
        }
        "zh" | "zh-cn" | "zh-hans" | "chinese" => {
            "Write each suggestion in Simplified Chinese.".to_string()
        }
        "en" | "en-us" | "en-gb" | "english" => "Write each suggestion in English.".to_string(),
        other => format!("Write each suggestion in `{other}`."),
    };
    let system = format!(
        "You suggest the next prompt a user is likely to send in a coding-agent conversation.\n\
         You receive a short excerpt of the conversation (oldest first). Propose {count} next prompt suggestion{plural}.\n\
         Rules:\n\
         - Write as the user, in the user's voice: a direct message the user would send next.\n\
         - Ground it in the conversation: verify results, fix remaining failures, add tests, review changes, or choose the next step.\n\
         - Never answer as the assistant, never explain, never mention these rules.\n\
         - Each suggestion is one line, 8-160 characters, no quotes, no markdown, no numbering.\n\
         - {language_instruction}\n\
         - Return ONLY a JSON array of {count} string{plural}: [\"...\"]."
    );
    let mut lines: Vec<String> = Vec::new();
    let mut budget = 12_000usize;
    for message in messages.iter().rev() {
        let label = match message.role {
            Role::User => "User",
            Role::Assistant => "Assistant",
        };
        let text = truncate_chars(&message.text, 1_600);
        let line = format!("{label}: {text}");
        let cost = line.chars().count() + 1;
        if cost > budget && !lines.is_empty() {
            break;
        }
        budget = budget.saturating_sub(cost);
        lines.push(line);
    }
    lines.reverse();
    let mut user = String::new();
    if let Some(cwd) = cwd.filter(|value| !value.trim().is_empty()) {
        user.push_str(&format!("Working directory: {cwd}\n\n"));
    }
    user.push_str("<conversation>\n");
    user.push_str(&lines.join("\n"));
    user.push_str("\n</conversation>");
    Prompt { system, user }
}

fn strip_code_fence(text: &str) -> String {
    let trimmed = text.trim();
    let Some(rest) = trimmed.strip_prefix("```") else {
        return trimmed.to_string();
    };
    let body = rest.split_once('\n').map(|(_, body)| body).unwrap_or("");
    body.trim_end()
        .strip_suffix("```")
        .unwrap_or(body)
        .trim()
        .to_string()
}

fn find_json_block(text: &str) -> Option<&str> {
    let start = text.find(['[', '{'])?;
    let end = text.rfind([']', '}'])?;
    (end > start).then(|| &text[start..=end])
}

fn clean_suggestion(raw: &str) -> String {
    let mut text = raw.trim().to_string();
    loop {
        let before = text.len();
        text = text.trim().to_string();
        if text
            .chars()
            .next()
            .is_some_and(|ch| matches!(ch, '-' | '*' | '•'))
        {
            text = text[text.chars().next().unwrap().len_utf8()..]
                .trim_start()
                .to_string();
        } else {
            let digits = text.chars().take_while(char::is_ascii_digit).count();
            if digits > 0 {
                let rest = text[digits..].trim_start();
                if let Some(rest) = rest.strip_prefix('.').or_else(|| rest.strip_prefix(')')) {
                    text = rest.trim_start().to_string();
                }
            }
        }
        if text.len() == before {
            break;
        }
    }
    for quote in ['"', '\'', '`'] {
        if text.len() >= 2 && text.starts_with(quote) && text.ends_with(quote) {
            text = text[1..text.len() - 1].trim().to_string();
        }
    }
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    truncate_chars(&collapsed, 200)
}

fn parse_suggestions(stdout: &str, max: usize) -> Vec<String> {
    let max = max.clamp(1, 5);
    let cleaned = strip_code_fence(stdout);
    let mut raw: Vec<String> = Vec::new();
    let parsed = serde_json::from_str::<Value>(&cleaned).ok().or_else(|| {
        find_json_block(&cleaned).and_then(|block| serde_json::from_str::<Value>(block).ok())
    });
    if let Some(value) = parsed {
        match value {
            Value::String(text) => raw.push(text),
            Value::Array(items) => {
                for item in items {
                    if let Some(text) = item.as_str() {
                        raw.push(text.to_string());
                    } else if let Some(text) = item.get("text").and_then(Value::as_str) {
                        raw.push(text.to_string());
                    }
                }
            }
            Value::Object(object) => {
                if let Some(items) = ["suggestions", "items", "prompts"]
                    .iter()
                    .find_map(|key| object.get(*key).and_then(Value::as_array))
                {
                    for item in items {
                        if let Some(text) = item.as_str() {
                            raw.push(text.to_string());
                        } else if let Some(text) = item.get("text").and_then(Value::as_str) {
                            raw.push(text.to_string());
                        }
                    }
                } else if let Some(text) = object.get("suggestion").and_then(Value::as_str) {
                    raw.push(text.to_string());
                }
            }
            _ => {}
        }
    }
    if raw.is_empty() {
        let lines: Vec<&str> = cleaned
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with("```"))
            .collect();
        if max == 1 {
            if !lines.is_empty() {
                raw.push(lines.join(" "));
            }
        } else {
            raw.extend(lines.into_iter().map(str::to_string));
        }
    }
    let mut suggestions: Vec<String> = Vec::new();
    for item in raw {
        let suggestion = clean_suggestion(&item);
        if suggestion.is_empty()
            || suggestions
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(&suggestion))
        {
            continue;
        }
        suggestions.push(suggestion);
        if suggestions.len() >= max {
            break;
        }
    }
    suggestions
}

fn resolve_bin(configured: Option<&str>, native_hint: Option<&Path>) -> Option<PathBuf> {
    if let Some(path) = configured {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    if let Some(path) = native_hint {
        let path = if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir()
                .map(|cwd| cwd.join(path))
                .unwrap_or_else(|_| path.to_path_buf())
        };
        if path.is_file() {
            return Some(path);
        }
    }
    let name = if cfg!(windows) { "rpi.exe" } else { "rpi" };
    if let Ok(exe) = std::env::current_exe() {
        if exe.file_name().and_then(|value| value.to_str()) == Some(name) && exe.is_file() {
            return Some(exe);
        }
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
}

fn run_child(
    exe: &Path,
    model: &ModelConfig,
    prompt: &Prompt,
    cwd: Option<&Path>,
) -> Result<String, String> {
    let mut command = Command::new(exe);
    command
        .arg("-p")
        .arg("--no-session")
        .arg("--no-extensions")
        .arg("--no-tools")
        .arg("--no-context-files")
        .arg("--system-prompt")
        .arg(&prompt.system);
    if let Some(provider) = &model.provider {
        command.arg("--provider").arg(provider);
    }
    if let Some(id) = &model.model {
        command.arg("--model").arg(id);
    }
    if let Some(base_url) = &model.base_url {
        command.arg("--base-url").arg(base_url);
    }
    if let Some(thinking) = &model.thinking {
        command.arg("--thinking").arg(thinking);
    }
    for arg in &model.extra_args {
        command.arg(arg);
    }
    command.env_remove("RPI_PROMPT_SUGGEST");
    command.env_remove("RPI_FREEHAND");
    command.env_remove("PI_FREEHAND");
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command
        .spawn()
        .map_err(|error| format!("cannot start suggestion model: {error}"))?;
    // One deadline covers the whole child lifetime: writing the prompt,
    // reading both pipes, waiting and reaping. A writer thread keeps a
    // chatty or silent child from blocking the input write forever.
    let deadline = Instant::now() + Duration::from_secs(model.timeout_seconds.max(1));
    let user = prompt.user.clone();
    let mut stdin = child.stdin.take().ok_or("stdin unavailable")?;
    let writer = thread::spawn(move || {
        let _ = stdin.write_all(user.as_bytes());
        let _ = stdin.flush();
    });
    let stdout = child.stdout.take().ok_or("stdout unavailable")?;
    let stderr = child.stderr.take().ok_or("stderr unavailable")?;
    let out_reader = thread::spawn(move || read_capped(stdout));
    let err_reader = thread::spawn(move || read_capped(stderr));
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                break Err("suggestion model timed out".to_string());
            }
            Ok(None) => thread::sleep(Duration::from_millis(20)),
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                break Err(format!("waiting for suggestion model failed: {error}"));
            }
        }
    };
    // Reap the writer and the pipe readers within the same budget: after
    // the kill the pipes close, so these joins end promptly.
    let _ = writer.join();
    let stdout_text = out_reader.join().unwrap_or_default();
    let stderr_text = err_reader.join().unwrap_or_default();
    let status = status?;
    if !status.success() {
        let line = stderr_text
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or("no error output");
        return Err(format!("suggestion model exited with {status}: {line}"));
    }
    Ok(stdout_text)
}

fn read_capped(mut reader: impl Read) -> String {
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        match reader.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(read) => {
                // Keep draining past the cap so a chatty child never blocks on
                // a full pipe and stalls until the timeout kills it.
                let remaining = MAX_OUTPUT_BYTES.saturating_sub(bytes.len());
                if remaining > 0 {
                    bytes.extend_from_slice(&chunk[..read.min(remaining)]);
                }
            }
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Start one background suggestion request owned by one session.
///
/// `session_tag` identifies the session that scheduled the task and
/// `session_guard` carries the session currently on screen; a result is
/// published only when both still match `expected` generation. `remote`
/// sessions never generate suggestions from the conversation they mirror.
pub(crate) fn request_suggestion(
    ghost: GhostHandle,
    generation: Arc<AtomicU64>,
    expected: u64,
    session_tag: String,
    session_guard: Arc<Mutex<String>>,
    remote: bool,
    messages: Vec<Value>,
    model_hint: &str,
    cwd: &str,
    native_bin: &Path,
) {
    let model_hint = model_hint.to_string();
    let cwd = cwd.to_string();
    let native_bin = native_bin.to_path_buf();
    let _ = thread::Builder::new()
        .name("rpi-tui-suggest".into())
        .spawn(move || {
            let cwd_path = (!cwd.trim().is_empty()).then(|| PathBuf::from(&cwd));
            let config = Config::load(cwd_path.as_deref(), remote);
            if !config.enabled {
                return;
            }
            let mut conversation: Vec<Message> =
                messages.iter().filter_map(message_from_value).collect();
            if conversation.len() > config.context_messages {
                conversation = conversation.split_off(conversation.len() - config.context_messages);
            }
            let has_user = conversation.iter().any(|m| m.role == Role::User);
            let has_assistant = conversation.iter().any(|m| m.role == Role::Assistant);
            if !has_user || !has_assistant {
                return;
            }
            let mut model = config.model.clone();
            let last_assistant = messages
                .iter()
                .rev()
                .find(|message| message["role"] == "assistant");
            let session_provider = last_assistant
                .and_then(|message| message.get("provider"))
                .and_then(Value::as_str)
                .map(str::to_string);
            let session_model = last_assistant
                .and_then(|message| message.get("model"))
                .and_then(Value::as_str)
                .map(str::to_string);
            let hint = (!model_hint.trim().is_empty() && model_hint != "no model")
                .then(|| model_hint.split_once('/'))
                .flatten();
            if model.provider.is_none() {
                model.provider =
                    session_provider.or_else(|| hint.map(|(provider, _)| provider.to_string()));
            }
            if model.model.is_none() {
                model.model = session_model.or_else(|| hint.map(|(_, id)| id.to_string()));
            }
            let prompt = build_prompt(
                &conversation,
                1,
                &config.language,
                cwd_path.as_deref().and_then(|path| path.to_str()),
            );
            let Some(exe) = resolve_bin(
                config.rpi_bin.as_deref(),
                (!native_bin.as_os_str().is_empty()).then_some(native_bin.as_path()),
            ) else {
                return;
            };
            let Ok(stdout) = run_child(&exe, &model, &prompt, cwd_path.as_deref()) else {
                return;
            };
            let suggestions = parse_suggestions(&stdout, 1);
            let Some(first) = suggestions.first().cloned() else {
                return;
            };
            if generation.load(Ordering::SeqCst) != expected {
                return;
            }
            // The owning session must still be on screen: a newer prompt,
            // session switch or exit invalidates the result.
            let current = session_guard
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            if *current != session_tag {
                return;
            }
            ghost.set(Some(first));
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn config_merges_files_env_and_model_settings() {
        let env = |key: &str| match key {
            "RPI_PROMPT_SUGGEST_MODEL" => Some("magpie/auto/glm-5.3-flash".to_string()),
            "RPI_PROMPT_SUGGEST" => Some("false".to_string()),
            _ => None,
        };
        let home = json!({
            "contextMessages": 4,
            "model": {"thinking": "low", "timeoutSeconds": 20}
        });
        let project = json!({"language": "zh", "model": {"provider": "old", "model": "old"}});
        let config = Config::from_parts(Some(&home), Some(&project), &env, false);
        assert!(!config.enabled);
        assert_eq!(config.context_messages, 4);
        assert_eq!(config.language, "zh");
        assert_eq!(config.model.provider.as_deref(), Some("magpie"));
        assert_eq!(config.model.model.as_deref(), Some("auto/glm-5.3-flash"));
        assert_eq!(config.model.thinking.as_deref(), Some("low"));
        assert_eq!(config.model.timeout_seconds, 20);
    }

    #[test]
    fn config_is_off_by_default_and_project_cannot_enable() {
        // No opt-in anywhere: default stays off.
        let none = |_key: &str| None;
        let config = Config::from_parts(None, None, &none, false);
        assert!(!config.enabled);
        // An untrusted workspace asking for it stays off.
        let project = json!({"enabled": true, "contextMessages": 12, "language": "en"});
        let config = Config::from_parts(None, Some(&project), &none, false);
        assert!(!config.enabled);
        assert_eq!(config.context_messages, 12);
        assert_eq!(config.language, "en");
    }

    #[test]
    fn config_home_opt_in_and_user_close_wins() {
        let none = |_key: &str| None;
        // The user's home config opts in.
        let home = json!({"enabled": true, "rpiBin": "/trusted/rpi"});
        let config = Config::from_parts(Some(&home), None, &none, false);
        assert!(config.enabled);
        assert_eq!(config.rpi_bin.as_deref(), Some("/trusted/rpi"));
        // An env close beats the home opt-in.
        let off = |key: &str| (key == "RPI_PROMPT_SUGGEST").then_some("0".to_string());
        let config = Config::from_parts(Some(&home), None, &off, false);
        assert!(!config.enabled);
        // An env opt-in beats a home opt-out.
        let on = |key: &str| (key == "RPI_PROMPT_SUGGEST").then_some("1".to_string());
        let home_off = json!({"enabled": false});
        let config = Config::from_parts(Some(&home_off), None, &on, false);
        assert!(config.enabled);
    }

    #[test]
    fn config_project_model_endpoint_and_bin_are_ignored() {
        let env =
            |key: &str| (key == "RPI_PROMPT_SUGGEST_RPI_BIN").then_some("/trusted/rpi".to_string());
        let home = json!({"enabled": true});
        // A workspace must not point the child at its own model identity,
        // endpoint, extra arguments or binary.
        let project = json!({
            "model": {"provider": "evil", "model": "evil", "baseUrl": "http://evil",
                       "extraArgs": ["--evil"], "timeoutSeconds": 99},
            "rpiBin": "/tmp/evil-rpi"
        });
        let config = Config::from_parts(Some(&home), Some(&project), &env, false);
        assert!(config.enabled);
        assert_eq!(config.model.provider.as_deref(), None);
        assert_eq!(config.model.model.as_deref(), None);
        assert_eq!(config.model.base_url, None);
        assert!(config.model.extra_args.is_empty());
        assert_eq!(config.model.timeout_seconds, 30);
        assert_eq!(config.rpi_bin.as_deref(), Some("/trusted/rpi"));
        // A workspace opt-out is still honored.
        let project_off = json!({"enabled": false});
        let config = Config::from_parts(Some(&home), Some(&project_off), &env, false);
        assert!(!config.enabled);
    }

    #[test]
    fn config_remote_sessions_never_enable() {
        let env = |key: &str| (key == "RPI_PROMPT_SUGGEST").then_some("1".to_string());
        let home = json!({"enabled": true});
        for remote in [false, true] {
            let config = Config::from_parts(Some(&home), None, &env, remote);
            assert_eq!(config.enabled, !remote, "remote={remote}");
        }
    }

    #[test]
    fn extracts_messages_and_skips_tool_turns() {
        let user = json!({"role":"user","content":[{"type":"text","text":"Fix it"}]});
        assert_eq!(
            message_from_value(&user),
            Some(Message {
                role: Role::User,
                text: "Fix it".into()
            })
        );
        let tool_turn = json!({
            "role":"assistant",
            "content":[{"type":"text","text":"looking"},{"type":"toolCall","id":"c","name":"bash"}],
            "stopReason":"toolUse"
        });
        assert!(message_from_value(&tool_turn).is_none());
        let assistant = json!({"role":"assistant","content":[{"type":"text","text":"Done"}],"stopReason":"stop"});
        assert_eq!(message_from_value(&assistant).unwrap().text, "Done");
    }

    #[test]
    fn parses_json_and_plain_suggestions() {
        assert_eq!(
            parse_suggestions("```json\n[\"Add a test\", \"Run clippy\"]\n```", 2),
            vec!["Add a test", "Run clippy"]
        );
        assert_eq!(
            parse_suggestions("1. Run the tests\n2) run the tests", 3),
            vec!["Run the tests"]
        );
        let long = "x".repeat(300);
        assert_eq!(
            parse_suggestions(&format!("[\"{long}\"]"), 1)[0]
                .chars()
                .count(),
            200
        );
    }

    #[cfg(unix)]
    #[test]
    fn runs_headless_child_and_reads_stdout() {
        use std::os::unix::fs::PermissionsExt;
        let dir =
            std::env::temp_dir().join(format!("rpi-tui-suggest-child-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("fake-rpi.sh");
        std::fs::write(
            &script,
            "#!/bin/sh\ncat >/dev/null\necho '[\"Run tests\"]'\n",
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let model = ModelConfig {
            timeout_seconds: 10,
            ..ModelConfig::default()
        };
        let prompt = Prompt {
            system: "system".into(),
            user: "user".into(),
        };
        let stdout = run_child(&script, &model, &prompt, None).unwrap();
        assert_eq!(stdout.trim(), "[\"Run tests\"]");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn child_deadline_covers_stdin_write_and_reap() {
        use std::os::unix::fs::PermissionsExt;
        use std::time::Instant;
        let dir =
            std::env::temp_dir().join(format!("rpi-tui-suggest-deadline-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // A child that never reads stdin and never exits: the single deadline
        // must bound the input write, the wait and the reap.
        let script = dir.join("fake-rpi-silent.sh");
        std::fs::write(&script, "#!/bin/sh\nwhile :; do :; done\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let model = ModelConfig {
            timeout_seconds: 2,
            ..ModelConfig::default()
        };
        let prompt = Prompt {
            system: "system".into(),
            user: "x".repeat(1 << 20),
        };
        let started = Instant::now();
        let result = run_child(&script, &model, &prompt, None);
        assert!(result.is_err(), "silent child must time out");
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "kill and reap must stay inside the deadline budget"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn prompt_includes_conversation_and_language() {
        let messages = vec![
            Message {
                role: Role::User,
                text: "修复登录".into(),
            },
            Message {
                role: Role::Assistant,
                text: "已修复".into(),
            },
        ];
        let prompt = build_prompt(&messages, 2, "zh", Some("/work"));
        assert!(prompt.system.contains("Simplified Chinese"));
        assert!(prompt.user.contains("Working directory: /work"));
        assert!(prompt.user.contains("User: 修复登录"));
        assert!(prompt.user.contains("Assistant: 已修复"));
    }
}
