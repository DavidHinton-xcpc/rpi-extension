import type { Root, RootContent } from "mdast";
import remarkGfm from "remark-gfm";
import remarkParse from "remark-parse";
import { unified } from "unified";

const speechMarkdown = unified().use(remarkParse).use(remarkGfm).freeze();

/** Upper bound for one synthesis request: a few sentences, not a reply. */
export const MAX_SPEECH_CHARS = 320;

/**
 * Very short utterances sound clipped and are the least reliable synthesis
 * requests, so a fragment like "原因" joins its neighbour instead of becoming a
 * request of its own.
 */
export const MIN_SPEECH_CHARS = 24;

/** Read the prose of the same CommonMark and GFM structures shown in chat. */
export function speakableText(markdown: string): string {
  return (
    speechNode(speechMarkdown.parse(markdown))
      // Chinese punctuation can leave emphasis as literal text, including a
      // pair split across an autolink and the text node immediately after it.
      .replace(/(\*{1,3}|~~|==)(?=\S)([^*\n]*?\S)\1/g, "$2")
      // The parser may already have consumed the closing stars as emphasis.
    .replace(/(?<=[。！？；，：])\*{2,3}(?=\p{Script=Han})/gu, "")
    .replace(/^[ \t]*[*#]+[ \t]*$/gm, "")
      .replace(/[ \t]+/g, " ")
      .replace(/ *\n */g, "\n")
      .replace(/\n{3,}/g, "\n\n")
      .trim()
  );
}

function speechNode(node: Root | RootContent): string {
  switch (node.type) {
    case "root":
    case "blockquote":
    case "listItem":
      return node.children.map(speechNode).filter(Boolean).join("\n\n");
    case "list":
    case "table":
      return node.children.map(speechNode).filter(Boolean).join("\n");
    case "tableRow":
      return node.children.map(speechNode).filter(Boolean).join("，");
    case "link": {
      const label = node.children.map(speechNode).join("");
      // GFM can include Chinese sentence punctuation and all following prose
      // in a bare URL, up to the next space. Preserve that spoken sentence.
      if (/^(?:https?:\/\/|www\.)/i.test(label)) {
        const boundary = label.search(/[。！？；，]/u);
        return boundary < 0 ? "" : label.slice(boundary);
      }
      return node.url === `mailto:${label}` ? "" : label;
    }
    case "paragraph":
    case "heading":
    case "tableCell":
    case "linkReference":
    case "emphasis":
    case "strong":
    case "delete":
      return node.children.map(speechNode).join("");
    case "text":
      return node.value.replace(/^#{1,6}(?=\p{Script=Han})/gmu, "");
    case "break":
      return "\n";
    case "html": {
      // Raw HTML blocks can contain prose. Skip tags, comments and code-like
      // elements, then parse the remaining text for Markdown.
      const prose = node.value
        .replace(/<!--[\s\S]*?(?:-->|$)/g, "")
        .replace(
          /<(script|style|pre|code)\b[^>]*>[\s\S]*?(?:<\/\1\s*>|$)/gi,
          "",
        )
        .replace(/<[^>]+>/g, "");
      return prose && prose !== node.value
        ? speechNode(speechMarkdown.parse(prose))
        : "";
    }
    default:
      // Code, images, link/footnote definitions and thematic breaks.
      return "";
  }
}

/** Sentence-sized request bodies, in reading order. */
export function splitForSpeech(
  text: string,
  maxChars = MAX_SPEECH_CHARS,
): string[] {
  const chunks: string[] = [];
  let current = "";
  const flush = () => {
    const value = current.trim();
    if (value) chunks.push(value);
    current = "";
  };
  for (const paragraph of text.split(/\n{2,}/)) {
    const paragraphText = paragraph.replace(/\s*\n\s*/g, " ").trim();
    if (!paragraphText) continue;
    for (const sentence of splitSentences(paragraphText)) {
      for (const piece of breakLongSentence(sentence, maxChars)) {
        if (!current) current = piece;
        else {
          const separator = joinSeparator(current, piece);
          if (current.length + separator.length + piece.length <= maxChars)
            current += `${separator}${piece}`;
          else {
            flush();
            current = piece;
          }
        }
      }
    }
    // Paragraphs never share a chunk: they are the natural pause.
    flush();
  }
  flush();
  return mergeShortChunks(chunks, maxChars);
}

/** Fold fragments under `MIN_SPEECH_CHARS` into a neighbour, staying bounded. */
function mergeShortChunks(chunks: string[], maxChars: number): string[] {
  const merged: string[] = [];
  for (const chunk of chunks) {
    const previous = merged[merged.length - 1];
    if (previous === undefined) {
      merged.push(chunk);
      continue;
    }
    const short =
      previous.length < MIN_SPEECH_CHARS || chunk.length < MIN_SPEECH_CHARS;
    const combined = `${previous}${joinSeparator(previous, chunk)}${chunk}`;
    // Only merge a fragment when the result still fits one request; a short
    // lone chunk is left alone rather than merged past the limit.
    if (short && combined.length <= maxChars)
      merged[merged.length - 1] = combined;
    else merged.push(chunk);
  }
  return merged;
}

/** Latin text needs a space between sentences; CJK punctuation already pauses. */
function joinSeparator(left: string, right: string) {
  return /[A-Za-z0-9)\]"'.:!?;]$/.test(left) && /^[A-Za-z0-9("'\[]/.test(right)
    ? " "
    : "";
}

function splitSentences(text: string): string[] {
  return text
    .split(/(?<=[。！？!?；;])|(?<=\.)\s+/)
    .map((sentence) => sentence.trim())
    .filter(Boolean);
}

/** Prefer clause/word boundaries; only hard-cut text that has neither. */
function breakLongSentence(sentence: string, maxChars: number): string[] {
  const parts: string[] = [];
  let rest = sentence;
  while (rest.length > maxChars) {
    const window = rest.slice(0, maxChars);
    let cut = -1;
    for (const boundary of [/(?<=[，,、])/g, /(?<=\s)/g]) {
      const matches = [...window.matchAll(boundary)];
      const last = matches[matches.length - 1];
      // Lookbehind boundaries are zero-width: the match index is already the
      // position just after the clause mark.
      if (last && last.index > 0) {
        cut = last.index;
        break;
      }
    }
    if (cut <= 0) cut = [...window].length;
    const piece = rest.slice(0, cut).trim();
    if (piece) parts.push(piece);
    rest = rest.slice(cut).trim();
  }
  if (rest) parts.push(rest);
  return parts;
}
