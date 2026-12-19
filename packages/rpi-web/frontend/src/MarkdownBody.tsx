import {
  cloneElement,
  isValidElement,
  memo,
  useContext,
  useEffect,
  useMemo,
  useState,
  type ComponentProps,
  type ReactNode,
  useLayoutEffect,
  useRef,
} from "react";
import { Check, Copy } from "lucide-react";
import Markdown, { defaultUrlTransform, type Components } from "react-markdown";
import remarkGfm from "remark-gfm";
import remarkBreaks from "remark-breaks";
import { writeClipboardText } from "./clipboard";
import { translate, type Language } from "./i18n";
import { ZoomableImage } from "./ZoomableImage";
import { MermaidBlock } from "./MermaidBlock";
import { ProjectImageContext, projectImageSource } from "./projectImages";
import { ProjectBaseContext } from "./projectBase";
import { FilePreview } from "./FilePreview";
import {
  browserLink,
  inlineFileLink,
  outsideFilePath,
  projectFileLink,
  type ProjectFileLink,
} from "./messageLinks";
import type { Root, Element } from "hast";

// Preserve fenced/indented code, including fences without a language, and avoid
// interactive controls inside authored links.
function markCodeContext() {
  return (tree: Root) => {
    function visit(node: Root | Element, blocked = false) {
      const inside =
        blocked ||
        (node.type === "element" && ["pre", "a"].includes(node.tagName));
      if (node.type === "element" && node.tagName === "code" && blocked)
        node.properties["data-block-code"] = true;
      for (const child of node.children)
        if (child.type === "element") visit(child, inside);
    }
    visit(tree);
  };
}

const remarkPlugins = [remarkGfm, remarkBreaks];
// Data URLs are needed for inline images, never for navigable Markdown links.
const imageUrlTransform: ComponentProps<typeof Markdown>["urlTransform"] = (
  url,
  key,
  node,
) =>
  node.tagName === "img" &&
  key === "src" &&
  /^data:image\/[a-z0-9.+-]+(?:;[^,]*)?,/i.test(url)
    ? url
    : defaultUrlTransform(url);
type HighlightPlugin = typeof import("rehype-highlight").default;

function codeText(value: ReactNode): string {
  if (typeof value === "string" || typeof value === "number")
    return String(value);
  if (Array.isArray(value)) return value.map(codeText).join("");
  if (isValidElement(value))
    return codeText((value.props as { children?: ReactNode }).children);
  return "";
}

/** Split highlighted tokens at newlines while preserving their inline style. */
function sourceLines(value: ReactNode): ReactNode[][] {
  const lines: ReactNode[][] = [[]];
  for (const part of Array.isArray(value) ? value : [value]) {
    if (typeof part === "string") {
      part.split("\n").forEach((text, index) => {
        if (index > 0) lines.push([]);
        if (text) lines.at(-1)!.push(text);
      });
    } else if (isValidElement<{ children?: ReactNode }>(part)) {
      sourceLines(part.props.children).forEach((tokens, index) => {
        if (index > 0) lines.push([]);
        if (tokens.length) lines.at(-1)!.push(cloneElement(part, { key: lines.at(-1)!.length }, tokens));
      });
    }
  }
  return lines;
}

function CodeBlock({
  children,
  header,
  language,
  allowWrap,
  firstLine,
}: {
  children?: ReactNode;
  header?: ReactNode;
  language: Language;
  allowWrap: boolean;
  firstLine?: number;
}) {
  const [copied, setCopied] = useState(false);
  const [copyFailed, setCopyFailed] = useState(false);
  const [wrap, setWrap] = useState(false);
  const text = codeText(children).replace(/\n$/, "");
  const numbered = useMemo(() => {
    if (firstLine === undefined || !isValidElement<{ children?: ReactNode }>(children)) return children;
    const lines = sourceLines(children.props.children);
    if (lines.length > 1 && lines.at(-1)?.length === 0) lines.pop();
    const gutter = String(firstLine + lines.length - 1).length;
    return cloneElement(children, {}, lines.map((tokens, index) => (
      <span
        className="source-code-line"
        data-line={String(firstLine + index).padStart(gutter, " ")}
        key={index}
      >
        <span>{tokens}</span>
      </span>
    )));
  }, [children, firstLine]);

  async function copyCode() {
    if (!text) return;
    const success = await writeClipboardText(text);
    setCopied(success);
    setCopyFailed(!success);
    window.setTimeout(() => {
      setCopied(false);
      setCopyFailed(false);
    }, 1600);
  }

  return (
    <div className="markdown-code-block" data-wrap={wrap || undefined}>
      <div className="markdown-code-heading">
        {header ?? <span>{translate(language, "code")}</span>}
        {allowWrap && (
          <button
            type="button"
            className="markdown-copy markdown-wrap"
            aria-pressed={wrap}
            onClick={() => setWrap(!wrap)}
          >
            {translate(language, "wrapCode")}
          </button>
        )}
        <button
          type="button"
          className="markdown-copy"
          onClick={() => void copyCode()}
          disabled={!text}
          aria-label={
            copied
              ? translate(language, "copied")
              : copyFailed
                ? translate(language, "copyFailed")
                : translate(language, "copyCode")
          }
        >
          {copied ? <Check size={12} /> : <Copy size={12} />}
          {!header &&
            translate(
              language,
              copied ? "copied" : copyFailed ? "copyFailed" : "copyCode",
            )}
        </button>
      </div>
      <pre>{numbered}</pre>
    </div>
  );
}

/** Chat Markdown preserves authored line breaks without changing code whitespace. */
export const MarkdownBody = memo(function MarkdownBody({
  text,
  language,
  streaming = false,
  codeHeader,
  allowCodeWrap = false,
  firstCodeLine,
}: {
  text: string;
  language: Language;
  codeHeader?: ReactNode;
  allowCodeWrap?: boolean;
  firstCodeLine?: number;
  /** Hold the rendered height while a streamed message keeps growing. */
  streaming?: boolean;
}) {
  const project = useContext(ProjectImageContext);
  // A rendered file resolves relative links against its own directory; chat
  // messages have no base and keep project-root semantics.
  const base = useContext(ProjectBaseContext);
  const [preview, setPreview] = useState<{
    owner: string;
    file: ProjectFileLink;
  } | null>(null);
  const owner = project ? JSON.stringify([project.id, project.path]) : "";
  useEffect(() => setPreview(null), [owner]);
  // A path outside every browsable root stays a link: clicking copies it and
  // the title explains why no preview opens. Reset when the owner changes.
  const [copiedOutside, setCopiedOutside] = useState("");
  useEffect(() => setCopiedOutside(""), [owner]);
  const bodyRef = useRef<HTMLDivElement>(null);
  const [highlighter, setHighlighter] = useState<HighlightPlugin>();
  const rehypePlugins = useMemo<
    ComponentProps<typeof Markdown>["rehypePlugins"]
  >(
    () =>
      highlighter
        ? [[highlighter, { ignoreMissing: true }], markCodeContext]
        : [markCodeContext],
    [highlighter],
  );
  useEffect(() => {
    if (
      highlighter ||
      !bodyRef.current?.querySelector(
        'pre > code[class^="language-"], pre > code[class*=" language-"]',
      )
    )
      return;
    let active = true;
    void import("rehype-highlight").then(
      ({ default: plugin }) => {
        if (active) setHighlighter(() => plugin);
      },
      () => {
        // Highlighting is optional. Leave the rendered code selectable.
      },
    );
    return () => {
      active = false;
    };
  }, [highlighter, text]);
  const streamedHeight = useRef(0);
  useLayoutEffect(() => {
    const node = bodyRef.current;
    if (!node) return;
    if (!streaming) {
      streamedHeight.current = 0;
      node.style.removeProperty("min-height");
      return;
    }
    const height = node.getBoundingClientRect().height;
    if (height > streamedHeight.current) {
      streamedHeight.current = height;
      node.style.minHeight = `${height}px`;
    }
  }, [streaming, text, language]);
  const components = useMemo<Components>(
    () => ({
      a: ({ href, children, title }) => {
        const file = href ? projectFileLink(href, project, base) : null;
        if (file)
          return (
            <button
              type="button"
              className="message-file-link"
              title={
                title ??
                (language === "zh" ? "打开文件预览" : "Open file preview")
              }
              onClick={() => setPreview({ owner, file })}
            >
              {children}
            </button>
          );
        const kind = href ? browserLink(href) : null;
        if (kind)
          return (
            <a
              href={href}
              title={title}
              target={kind === "web" ? "_blank" : undefined}
              rel={kind === "web" ? "noopener noreferrer" : undefined}
            >
              {children}
            </a>
          );
        // A real filesystem path outside every browsable root cannot be
        // previewed. Say so and offer its path: silently rendering it as
        // plain text makes a refused link look like an unrecognized one.
        const outside = href ? outsideFilePath(href, project) : null;
        if (outside)
          return (
            <button
              type="button"
              className="message-file-link message-file-outside"
              title={
                language === "zh"
                  ? `${outside}\n此路径不在可预览范围，点击复制路径`
                  : `${outside}\nNot in a previewable root; click to copy the path`
              }
              onClick={() => {
                void writeClipboardText(outside).then((ok) => {
                  setCopiedOutside(ok ? outside : "");
                  window.setTimeout(() => setCopiedOutside(""), 1600);
                });
              }}
            >
              {children}
            </button>
          );
        // Fragment links remain local; unsafe/unknown schemes have no navigation.
        return href?.startsWith("#") ? (
          <a href={href}>{children}</a>
        ) : (
          <span>{children}</span>
        );
      },
      code: ({ node, children, className }) => {
        const file = !node?.properties["data-block-code"]
          ? inlineFileLink(codeText(children), project, base)
          : null;
        return file ? (
          <button
            type="button"
            className="message-file-link"
            title={language === "zh" ? "打开文件预览" : "Open file preview"}
            onClick={() => setPreview({ owner, file })}
          >
            <code className={className}>{children}</code>
          </button>
        ) : (
          <code className={className}>{children}</code>
        );
      },
      img: ({ src, alt, title }) => (
        <ZoomableImage src={src} alt={alt} title={title} language={language} />
      ),
      table: ({ children }) => (
        <div
          className="markdown-table"
          tabIndex={0}
          role="region"
          aria-label={
            language === "zh"
              ? "表格，可横向滚动"
              : "Table, scroll horizontally"
          }
        >
          <table>{children}</table>
        </div>
      ),
      pre: ({ children }) => {
        const props = isValidElement(children)
          ? (children.props as { className?: string })
          : undefined;
        return /(?:^|\s)language-mermaid(?:\s|$)/i.test(
          props?.className ?? "",
        ) ? (
          <MermaidBlock source={codeText(children)} language={language} />
        ) : (
          <CodeBlock language={language} header={codeHeader} allowWrap={allowCodeWrap} firstLine={firstCodeLine}>
            {children}
          </CodeBlock>
        );
      },
    }),
    [allowCodeWrap, base, codeHeader, firstCodeLine, language, project, owner],
  );

  return (
    <div ref={bodyRef} className="prose markdown-body">
      <Markdown
        remarkPlugins={remarkPlugins}
        rehypePlugins={rehypePlugins}
        components={components}
        urlTransform={(url, key, node) => {
          if (node.tagName === "a" && key === "href") {
            // Native drive paths must be classified before defaultUrlTransform,
            // which treats a drive letter as an unknown protocol. An outside
            // path keeps its href so the link component can explain itself.
            return projectFileLink(url, project, base) ||
              outsideFilePath(url, project) ||
              browserLink(url) ||
              url.startsWith("#")
              ? url
              : "";
          }
          return imageUrlTransform(
            node.tagName === "img" && key === "src"
              ? projectImageSource(url, project, base)
              : url,
            key,
            node,
          );
        }}
        skipHtml
      >
        {text}
      </Markdown>
      {copiedOutside && (
        <p className="message-file-outside-note" role="status">
          {language === "zh"
            ? `已复制路径：${copiedOutside}`
            : `Copied path: ${copiedOutside}`}
        </p>
      )}
      {project && preview?.owner === owner && (
        <FilePreview
          key={owner}
          project={project}
          file={preview.file}
          language={language}
          onClose={() => setPreview(null)}
        />
      )}
    </div>
  );
});
