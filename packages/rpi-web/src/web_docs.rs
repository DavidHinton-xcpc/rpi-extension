//! Model-facing guidance for the Web renderer.
use crate::web_file;
use rpi_httpcore::{ClientTool, ClientTools};
use serde_json::json;

const GUIDE: &str = include_str!("web-docs.md");

const SYSTEM_PROMPT: &str = r#"<rpi_web_presentation>
The current platform is rpi Web. Your replies are rendered as Markdown in the browser.
Use `web-docs` and `webfile` only on rpi Web, when the respective tool is available.
Call `web-docs` with `{}` when you need the Web formatting guide or examples for links, previews, images, tables, or Mermaid diagrams.
Before presenting an existing file for preview, download, or inline display, call `webfile` with `{"path":"artifacts/report.pdf"}` and use the returned Markdown in your reply. `path` accepts a project-root-relative path or an absolute path within the project, its read-only roots (`readRoots`), or a linked Git worktree. Supported raster images display inline by default. Set `display` to `link` for a clickable file link, and use `label` for link text or image alt text.
Ordinary text replies need neither tool.
</rpi_web_presentation>"#;

pub(crate) const CLIENT_TOOLS: ClientTools = ClientTools {
    system_prompt: SYSTEM_PROMPT,
    tools: &[
        ClientTool {
            name: "web-docs",
            description: "Only for rpi Web. Call with {} for the browser presentation guide, including Markdown, tables, and Mermaid. For a specific existing file, use webfile to get the Markdown to include in the reply.",
            schema: || json!({"type": "object", "properties": {}, "additionalProperties": false}),
            call: |_, _| Box::pin(async { Ok(json!({"content": [{"type": "text", "text": GUIDE}]})) }),
        },
        web_file::TOOL,
    ],
};
