//! Format existing project artifacts as links recognized by the Web renderer.
use rpi_httpcore::{image_at, resolve_project_file, ClientTool, Project};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{fmt::Write, path::Path};

pub(crate) const TOOL: ClientTool = ClientTool {
    name: "webfile",
    description: "Only for rpi Web. Before presenting an existing project file, pass its project-root-relative path or an absolute path in the project, its read-only roots (readRoots), or a linked Git worktree. Use the returned Markdown in your reply. Optionally set label and display (auto for inline raster images, link for a clickable file link).",
    schema: || {
        json!({
            "type": "object",
            "properties": {
                "path": {"type": "string", "minLength": 1, "maxLength": 4096},
                "label": {"type": "string", "minLength": 1, "maxLength": 200},
                "display": {"type": "string", "enum": ["auto", "link"]}
            },
            "required": ["path"],
            "additionalProperties": false
        })
    },
    call: |project, arguments| Box::pin(present(project, arguments)),
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Arguments {
    path: String,
    label: Option<String>,
    #[serde(default)]
    display: Display,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Display {
    #[default]
    Auto,
    Link,
}

async fn present(project: &Project, arguments: Value) -> Result<Value, &'static str> {
    let args: Arguments =
        serde_json::from_value(arguments).map_err(|_| "invalid webfile arguments")?;
    if args.path.is_empty() || args.path.len() > 4096 || args.path.ends_with(['/', '\\']) {
        return Err("provide a file path of at most 4096 bytes");
    }
    let input = if cfg!(windows) {
        args.path.replace('\\', "/")
    } else {
        args.path
    };
    if !renderable_path(&input) {
        return Err("this file path cannot be represented in a Web file link");
    }
    let reference = resolve_project_file(project, &input).await.map_err(|_| {
        "file is unavailable in the project, its read roots or linked worktrees, or exceeds 40 MiB"
    })?;
    let root = reference.worktree.as_deref().unwrap_or_default();
    let target = if root.is_empty() {
        reference.relative.clone()
    } else {
        let target = format!("{root}/{}", reference.relative);
        if cfg!(windows) {
            target.replace('\\', "/")
        } else {
            target
        }
    };
    if !renderable_path(&target) {
        return Err("this file path cannot be represented in a Web file link");
    }
    let filename = Path::new(&reference.relative)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("File");
    let label = args.label.as_deref().map(str::trim);
    if label.is_some_and(|label| {
        label.is_empty() || label.chars().count() > 200 || label.chars().any(char::is_control)
    }) {
        return Err("provide a label of 1 to 200 characters on a single line");
    }
    let label = escape_label(label.unwrap_or(filename));
    let inline = matches!(args.display, Display::Auto)
        && matches!(
            Path::new(&reference.relative)
                .extension()
                .and_then(|ext| ext.to_str())
                .map(str::to_ascii_lowercase)
                .as_deref(),
            Some("png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp")
        )
        && image_at(project, root, &reference.relative).await.is_ok();
    let prefix = if inline { "!" } else { "" };
    let markdown = format!("{prefix}[{label}]({})", encode_path(&target));
    Ok(json!({"content": [{"type": "text", "text": markdown}]}))
}

fn renderable_path(path: &str) -> bool {
    path == path.trim()
        && !path.starts_with("//")
        && !path.contains(['?', '#', '\\'])
        && !path.chars().any(char::is_control)
        && !path.as_bytes().windows(3).any(|bytes| {
            bytes[0] == b'%' && bytes[1].is_ascii_hexdigit() && bytes[2].is_ascii_hexdigit()
        })
}

fn escape_label(label: &str) -> String {
    let mut escaped = String::new();
    for character in label.chars() {
        if character.is_ascii_punctuation() {
            escaped.push('\\');
        }
        escaped.push(character);
    }
    escaped
}

fn encode_path(path: &str) -> String {
    let mut encoded = String::new();
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || b"/-_.~:".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            write!(encoded, "%{byte:02X}").expect("writing to a String cannot fail");
        }
    }
    encoded
}
