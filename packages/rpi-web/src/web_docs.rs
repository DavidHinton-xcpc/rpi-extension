//! Model-facing instructions and reference for the Web renderer.
use rpi_httpcore::ClientTool;
use serde_json::json;

const GUIDE: &str = include_str!("web-docs.md");

pub(crate) const CLIENT_TOOLS: &[ClientTool] = &[ClientTool {
    name: "web-docs",
    description: "In rpi Web replies, link verified project files with Markdown and embed relevant images inline. Use compact Markdown tables for comparisons and Mermaid for diagrams when helpful. Call this tool for examples of file paths, previews, downloads, images, or diagrams.",
    schema: || json!({"type": "object", "properties": {}, "additionalProperties": false}),
    call: |_| Ok(json!({"content": [{"type": "text", "text": GUIDE}]})),
}];
