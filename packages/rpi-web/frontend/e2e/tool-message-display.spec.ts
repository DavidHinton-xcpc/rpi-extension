import { expect, test } from "@playwright/test";
import { groupConsecutiveTools, type Row } from "../src/transcript";
import {
  TOOL_MESSAGE_DISPLAY_STORAGE_KEY,
  normalizeToolMessageDisplay,
} from "../src/toolMessageDisplay";

type ToolRow = Extract<Row, { kind: "tool" }>;

function tool(id: string, entryId = "entry-1"): ToolRow {
  return {
    kind: "tool",
    id,
    nativeToolCallId: id,
    name: "bash",
    args: { command: `echo ${id}` },
    status: "done",
    entryId,
  };
}

const groupable = () => true;
const noBreak: ReadonlySet<string> = new Set();

test("adjacent tool calls fold into the first row of the run", () => {
  const rows: Row[] = [
    tool("call-1"),
    // A folded result leaves this boundary behind; it is not a visual break.
    { kind: "boundary", id: "message-2:end" },
    tool("call-2"),
    { kind: "boundary", id: "message-3:end" },
  ];
  const { groups, folded } = groupConsecutiveTools(rows, groupable, noBreak);
  expect(groups.get("call-1")?.map((row) => row.id)).toEqual(["call-2"]);
  expect([...folded]).toEqual(["call-2"]);
});

test("text, boundaries, footers and ineligible cards break a group", () => {
  const rows: Row[] = [
    tool("call-1"),
    tool("call-2"),
    { kind: "text", id: "text-1", role: "assistant", text: "status" },
    tool("call-3"),
    tool("call-4"),
    // A real boundary (failed run, goal notice) ends the run even without text.
    { kind: "boundary", id: "run-end" },
    tool("call-5"),
    tool("call-6"),
    // call-7 carries a run footer, which renders below its card.
    tool("call-7"),
    tool("call-8"),
    { ...tool("call-9"), images: [{ url: "data:image/png;base64,AA" }] },
    tool("call-10"),
    tool("call-11"),
  ];
  const { groups, folded } = groupConsecutiveTools(
    rows,
    (row) => !row.images?.length && row.id !== "call-10",
    new Set(["call-7"]),
  );
  expect(groups.get("call-1")?.map((row) => row.id)).toEqual(["call-2"]);
  expect(groups.get("call-3")?.map((row) => row.id)).toEqual(["call-4"]);
  // call-5 and call-6 start a fresh group after the boundary.
  expect(groups.get("call-5")?.map((row) => row.id)).toEqual(["call-6"]);
  // call-7 carries a run footer: it renders alone, so neither call-6 above it
  // nor call-8 below it may fold across that footer.
  expect(groups.get("call-7")).toBeUndefined();
  expect(groups.get("call-8")).toBeUndefined();
  // An image row and an ineligible card cannot be folded or own a group.
  expect(groups.get("call-9")).toBeUndefined();
  expect(groups.get("call-10")).toBeUndefined();
  expect(groups.get("call-11")).toBeUndefined();
  expect([...folded].sort()).toEqual(["call-2", "call-4", "call-6"]);
});

test("tool display preference defaults to grouped and rejects unknown values", () => {
  expect(normalizeToolMessageDisplay(undefined)).toBe("grouped");
  expect(normalizeToolMessageDisplay("flat")).toBe("flat");
  expect(normalizeToolMessageDisplay("grouped")).toBe("grouped");
  expect(normalizeToolMessageDisplay("other")).toBe("grouped");
  expect(TOOL_MESSAGE_DISPLAY_STORAGE_KEY).toBe("rpi-web-tool-message-display");
});
