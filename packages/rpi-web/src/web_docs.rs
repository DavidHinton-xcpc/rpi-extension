//! Model-facing instructions and reference for the Web renderer.
use rpi_httpcore::{ClientTool, ClientTools};
use serde_json::json;
use std::path::Path;

const PROMPT: &str = r#"<rpi_web_presentation>
Your replies in this session render as Markdown in rpi Web. Make files easy to open with links such as [Report](docs/report.pdf), and display useful project images inline, for example ![Experiment results](artifacts/results.png).
Use verified paths relative to the project root. For a registered Git worktree, use the file's absolute path. Link to actual files the browser can preview. Use descriptive link text or image alt text. For details on previews, downloads, image formats, and diagrams, call web-docs when available and relevant.
Use headings, lists, and fenced code for responses that need structure. Prefer Markdown tables for small comparisons and Mermaid for suitable diagrams. Keep wide or long output in a file and link to it. Avoid terminal layout, ANSI escapes, and box-drawing tables."#;

fn append_system_prompt(project: &Path) -> String {
    let root = json!(project.to_string_lossy());
    format!("{PROMPT}\nSelected Web project root (JSON path): {root}\n</rpi_web_presentation>")
}

const GUIDE: &str = include_str!("web-docs.md");

pub(crate) const CLIENT_TOOLS: ClientTools = ClientTools {
    append_system_prompt,
    tools: &[ClientTool {
        name: "web-docs",
        description: "Read the rpi Web guide for formatting browser replies, opening project files, embedding images, linking downloads, and displaying diagrams. Format for a browser with Markdown links and inline images for verified project artifacts. Avoid terminal-only formatting.",
        schema: || json!({"type": "object", "properties": {}, "additionalProperties": false}),
        call: |_| Ok(json!({"content": [{"type": "text", "text": GUIDE}]})),
    }],
};
