/**
 * Single source of truth for file preview classification.
 *
 * Both `FilePreview` (chat links) and `Workbench` (file panel) use this so a
 * file that needs a rich preview route (PDF, spreadsheet, image, Markdown,
 * HTML) is never accidentally fed to the text-only `/file` endpoint.
 */

export type ProjectFilePreviewKind =
  "image" | "markdown" | "html" | "pdf" | "sheet" | "office" | "text";

/** Classify a project-relative path into its preview kind. */
export function projectFilePreviewKind(path: string): ProjectFilePreviewKind {
  if (/\.(?:png|jpe?g|gif|webp|bmp)$/i.test(path)) return "image";
  if (/\.(?:md|markdown|mdx)$/i.test(path)) return "markdown";
  if (/\.html?$/i.test(path)) return "html";
  if (/\.pdf$/i.test(path)) return "pdf";
  if (/\.xlsx?$/i.test(path)) return "sheet";
  if (/\.(?:docx?|pptx?)$/i.test(path)) return "office";
  return "text";
}

/** True when the path needs a rich preview dialog instead of a source tab.
 * Text, Markdown and HTML already preview fine as source; only binary
 * formats (PDF, spreadsheet, Office, images) need the document/image route.
 */
export function isRichPreviewPath(path: string): boolean {
  const kind = projectFilePreviewKind(path);
  return (
    kind === "image" || kind === "pdf" || kind === "sheet" || kind === "office"
  );
}
