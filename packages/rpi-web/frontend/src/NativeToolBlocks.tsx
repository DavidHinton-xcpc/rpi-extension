import type { ReactNode } from "react";
import "./native-tool-blocks.css";

function text(value: unknown): value is string {
  return typeof value === "string" && value.length <= 320 &&
    !/[\p{Cc}\u2028-\u202e\u2066-\u2069]/u.test(value);
}

function strings(value: unknown, limit: number): value is string[] {
  return Array.isArray(value) && value.length > 0 && value.length <= limit && value.every(text);
}

// A remote server can send arbitrary JSON. Never infer an action, URL, CSS
// class or markup from an extension's text.
function blockView(value: unknown): ReactNode {
  if (!value || typeof value !== "object" || Array.isArray(value)) return null;
  const block = value as Record<string, unknown>;
  switch (block.type) {
    case "text":
      return text(block.value) ? <span>{block.value}</span> : null;
    case "badge":
      return text(block.value) ? <span className="native-tool-badge">{block.value}</span> : null;
    case "progress":
      return typeof block.value === "number" && Number.isInteger(block.value) &&
        block.value >= 0 && block.value <= 100 ? (
        <label className="native-tool-progress">
          <progress max={100} value={block.value} /> {block.value}%
        </label>
      ) : null;
    case "list":
      return strings(block.items, 12) ? (
        <ul>{block.items.map((item, i) => <li key={i}>{item}</li>)}</ul>
      ) : null;
    case "table": {
      const { columns, rows } = block;
      if (!strings(columns, 6) || !Array.isArray(rows) || !rows.length || rows.length > 12) return null;
      if (!rows.every(row => strings(row, 6) && row.length === columns.length)) return null;
      return (
        <div className="native-tool-table">
          <table>
            <thead><tr>{columns.map((name, i) => <th scope="col" key={i}>{name}</th>)}</tr></thead>
            <tbody>{rows.map((row: string[], i) => (
              <tr key={i}>{row.map((cell, j) => <td key={j}>{cell}</td>)}</tr>
            ))}</tbody>
          </table>
        </div>
      );
    }
    default:
      return null;
  }
}

export function NativeToolBlocks({ blocks }: { blocks: unknown }) {
  if (!Array.isArray(blocks) || blocks.length > 6) return null;
  const views = blocks.map(blockView).filter(Boolean);
  if (!views.length) return null;
  return <div className="native-tool-blocks">{views.map((view, i) => <div key={i}>{view}</div>)}</div>;
}
