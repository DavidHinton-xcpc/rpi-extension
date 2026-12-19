# Presenting results in rpi Web

## Files, previews, and downloads

- Before presenting an existing file in chat, call `webfile` with its `path` and use the Markdown it returns. For example, `{"path":"artifacts/results.csv","label":"Download results"}` returns a file link. Use `"display":"link"` for a clickable image link. The default display embeds a supported raster image inline.

- Link to verified project paths with standard Markdown. `[Setup](README.md)` opens a file at the project root. `[Request handler](src/http/handler.rs:42)` opens a source location. `[Findings](<docs/Field notes (draft).pdf>)` handles spaces and parentheses.
- Chat paths are relative to the selected project root even after a shell command changes directories. For a file in a registered Git worktree or in an extra read-only root (`readRoots`, by default the project's parent directory), use its verified absolute path so the browser opens the correct checkout. Links and images inside a rendered Markdown file resolve relative to that file's directory and checkout.
- Source, Markdown, HTML, PDF, and `.xlsx` links open the available preview on click. Other supported files can be downloaded from the file dialog when the backend permits it. Use the same project file link for a downloadable artifact, such as `[Export](artifacts/results.csv)`. The browser handles preview and download URLs.
- Link only to files the browser can reach in the project, its read-only roots, or a registered worktree. Keep credentials, hidden runtime directories, and files outside those roots out of previews. A path outside them can still be named in the reply as a plain path. Use real HTTP(S) links for external pages.

## Images

- Embed a project PNG, JPEG, GIF, WebP, or BMP with `![A short description](artifacts/chart.png)`. The same worktree and space-handling rules apply to image paths. Use a link when a user only needs to open or download the image.
- If a tool returns an image attachment, the Web tool card can already show it. For an inline image in the final reply, reference a verified project image file. A raster export is suitable for inline display when the original artifact is SVG.

## Browser-friendly replies

- Put the result first. Use headings and short lists to organize longer answers. Use fenced code with a language tag for snippets, a compact Markdown table for comparisons, and a `mermaid` fence for diagrams that are easier to read visually.
- Keep wide reports or long logs in a project file and summarize the relevant lines in chat. Use a Markdown link for the file because paths inside code fences are plain text. Format for a narrow browser window and avoid terminal color codes, fixed-width layouts, and box-drawing characters.
