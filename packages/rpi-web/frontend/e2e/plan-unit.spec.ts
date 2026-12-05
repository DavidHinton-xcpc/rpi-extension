import { expect, test } from "@playwright/test";
import { planInfo, resultOf, rowsFromMessages } from "../src/transcript";

// Pure projection tests for the plan card's structured input.
//
// The orchestrator's `plan` tool publishes `details.nodes` (a DAG) but no
// `details.kind`, and the snapshot projection used to keep `details` only for
// `ask_user`. Both defects left the card rendering `graph.render()` prose.

const dagDetails = {
  nodes: [
    {
      id: "n1-precheck",
      task: "read-only precheck",
      deps: [],
      status: "done",
      result: "ok",
    },
    {
      id: "n2-report",
      task: "write the report",
      deps: ["n1-precheck"],
      status: "pending",
    },
  ],
};

test("an orchestrator DAG becomes structured plan nodes", () => {
  const info = planInfo(
    {},
    {
      content: [
        {
          type: "text",
          text: "0/1 done\n[x] n1-precheck done\n[ ] n2-report pending deps=[n1-precheck]",
        },
      ],
      details: dagDetails,
    },
  );
  expect(info).not.toBeNull();
  expect(info!.nodes.map((node) => node.id)).toEqual([
    "n1-precheck",
    "n2-report",
  ]);
  expect(info!.nodes[1].deps).toEqual(["n1-precheck"]);
  expect(info!.nodes[1].status).toBe("pending");
  expect(info!.done).toBe(1);
  // A DAG with pending work is still in progress, even though the tool call
  // itself returned successfully.
  expect(info!.active).toBe(true);
  expect(info!.plan).toContain("n2-report pending");
});

test("a finished DAG is inactive and counts every done node", () => {
  const info = planInfo(
    {},
    {
      content: [{ type: "text", text: "2/2 done" }],
      details: {
        nodes: [
          { id: "a", task: "first", deps: [], status: "done" },
          { id: "b", task: "second", deps: ["a"], status: "done" },
        ],
      },
    },
  );
  expect(info!.active).toBe(false);
  expect(info!.done).toBe(2);
});

test("unknown node statuses and malformed nodes do not break the card", () => {
  const info = planInfo(
    {},
    {
      content: [{ type: "text", text: "1/1 done" }],
      details: {
        nodes: [
          { id: "a", task: "one", deps: "not-an-array", status: "weird" },
          { task: "no id", deps: [], status: "done" },
          null,
        ],
      },
    },
  );
  expect(info!.nodes).toEqual([
    { id: "a", task: "one", deps: [], status: "pending", result: undefined },
  ]);
});

test("a plan-mode result without nodes keeps its markdown plan", () => {
  const plan = "# Design\n\n- Step one\n- Step two";
  const info = planInfo(
    {},
    {
      content: [{ type: "text", text: plan }],
      details: { kind: "plan", plan, outline: ["Step one"], active: false },
    },
  );
  expect(info!.nodes).toEqual([]);
  expect(info!.outline).toEqual(["Step one"]);
  expect(info!.active).toBe(false);
});

test("the snapshot keeps details for plan tools and drops them elsewhere", () => {
  const message = (toolName: string) => ({
    role: "toolResult",
    toolCallId: "call-1",
    toolName,
    content: [{ type: "text", text: "text result" }],
    details: dagDetails,
  });
  expect(resultOf(message("plan"))).toEqual({
    content: message("plan").content,
    details: dagDetails,
  });
  expect(resultOf(message("plan_mode_complete"))).toEqual({
    content: message("plan_mode_complete").content,
    details: dagDetails,
  });
  // Unrelated tools must not start echoing arbitrary details into the row.
  expect(resultOf(message("bash"))).toBe("text result");
});

test("a restored orchestrator plan row renders its DAG instead of raw text", () => {
  const rows = rowsFromMessages([
    {
      role: "assistant",
      content: [
        {
          type: "toolCall",
          id: "plan-1",
          name: "plan",
          arguments: { action: "show" },
        },
      ],
    },
    {
      role: "toolResult",
      toolCallId: "plan-1",
      toolName: "plan",
      content: [{ type: "text", text: "0/1 done\n[ ] n2-report pending" }],
      details: dagDetails,
    },
  ]);
  const tool = rows.find((row) => row.kind === "tool");
  expect(tool).toBeDefined();
  if (tool?.kind !== "tool") throw new Error("expected a tool row");
  expect(planInfo(tool.args, tool.result)?.nodes).toHaveLength(2);
});
