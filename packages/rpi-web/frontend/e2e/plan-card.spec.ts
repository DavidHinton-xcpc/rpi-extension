import { expect, test, type Page } from "@playwright/test";

// plan-mode's `plan_mode_complete` result is a structured plan; the workspace
// used to route only a tool literally named `plan` to the plan card, so the
// design a reviewer was asked to read arrived as raw JSON.
const sessionId = "session-plan-card";

async function mockPlan(page: Page, toolName: string, messages?: unknown[]) {
  await page.addInitScript(() =>
    localStorage.setItem("rpi-web-language", "en"),
  );
  await page.route("**/api/v1/**", async (route) => {
    const request = route.request();
    const path = new URL(request.url()).pathname;
    const json = (data: unknown) => route.fulfill({ json: data });
    const response = (data: unknown, command = "mock") =>
      json({ type: "response", command, success: true, data });

    if (path === "/api/v1/auth")
      return json({ required: false, authenticated: true });
    if (path === "/api/v1/capabilities")
      return json({
        protocol: "rpi",
        version: "9.9.9",
        piCompatibilityTarget: "1.2.0",
        supportedCommands: [
          "get_state",
          "get_messages",
          "get_stats",
          "get_queue",
        ],
        supportedActions: [],
        parityComplete: false,
      });
    if (path === "/api/v1/projects")
      return json({
        projects: [{ id: "p", name: "plans", path: "/workspace/plans" }],
        defaultProjectId: "p",
        projectsRoot: "/workspace",
      });
    if (path === "/api/v1/sessions" && request.method() === "GET")
      return json({
        sessions: [
          {
            sessionId,
            projectId: "p",
            title: "Plans",
            tags: [],
            status: "ready",
            createdAt: 1_800_000_000_000,
            updatedAt: 1_800_000_000_000,
            lastSeq: 9,
            error: null,
            relation: null,
            parentSessionId: null,
            forkEntryId: null,
            latestSettlement: null,
          },
        ],
      });
    if (/^\/api\/v1\/sessions\/[^/]+\/snapshot$/.test(path)) {
      const plan = "# Design\n\n- Step one\n- Step two\n\nDone.";
      return json({
        sessionId,
        status: "ready",
        lastSeq: 9,
        events: [],
        messages: messages ?? [
          {
            role: "assistant",
            content: [
              {
                type: "toolCall",
                id: "plan-1",
                name: toolName,
                arguments: { plan },
              },
            ],
          },
          {
            role: "toolResult",
            toolCallId: "plan-1",
            toolName,
            content: [{ type: "text", text: plan }],
            details: {
              kind: "plan",
              plan,
              outline: ["Step one", "Step two"],
              active: false,
              markdown: true,
            },
          },
        ],
      });
    }
    if (/^\/api\/v1\/sessions\/[^/]+\/events/.test(path))
      return route.fulfill({
        contentType: "text/event-stream",
        body: 'event: ready\ndata: {"type":"ready"}\n\n',
      });
    if (/^\/api\/v1\/sessions\/[^/]+\/commands$/.test(path)) {
      const body = request.postDataJSON() as Record<string, any>;
      if (body.type === "get_state")
        return response(
          {
            sessionId,
            leafId: "leaf",
            queue: { steeringCount: 0, followUpCount: 0 },
            stats: {
              messageCount: 0,
              cachedTokens: 0,
              uncancelledTokens: 0,
              totalTokens: 0,
              costTotal: 0,
            },
          },
          "get_state",
        );
      return response({}, String(body.type ?? "unknown"));
    }
    return json({});
  });
}

for (const toolName of ["plan_mode_complete", "plan"]) {
  test(`${toolName} renders its structured plan as a plan card`, async ({
    page,
  }) => {
    await mockPlan(page, toolName);
    await page.goto(`/?session=${sessionId}`);
    const card = page.locator(".plan-card");
    await expect(card).toBeVisible();
    await card.locator(":scope > summary").click();
    await expect(card.locator(".plan-outline li")).toHaveCount(2);
    await expect(card.locator(".plan-detail")).toContainText("Step one");
  });
}

// The orchestrator publishes `details.nodes` with no `kind`, so the card has to
// read the DAG rather than the `graph.render()` text in the result content.
const dagMessages = () => [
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
    content: [
      {
        type: "text",
        text: "1/2 done\n[x] n1-precheck done\n[ ] n2-report pending deps=[n1-precheck]",
      },
    ],
    details: {
      nodes: [
        {
          id: "n1-precheck",
          task: "read-only precheck",
          deps: [],
          role: null,
          provider: null,
          model: null,
          expectFile: null,
          verify: null,
          maxTurns: 8,
          timeoutSeconds: 300,
          status: "done",
          result: "ok",
        },
        {
          id: "n2-report",
          task: "write the report",
          deps: ["n1-precheck"],
          role: null,
          provider: null,
          model: null,
          expectFile: null,
          verify: null,
          maxTurns: 8,
          timeoutSeconds: 300,
          status: "pending",
          result: null,
        },
      ],
    },
  },
];

// The orchestrator publishes `details.nodes` with no `kind`, so the card has to
// read the DAG rather than the `graph.render()` text in the result content.
test("an orchestrator DAG renders as a node list", async ({ page }) => {
  await mockPlan(page, "plan", dagMessages());
  await page.goto(`/?session=${sessionId}`);
  const card = page.locator(".plan-card");
  await expect(card).toBeVisible();
  await expect(card.locator(".tool-summary-meta")).toHaveText("1/2 done");
  await card.locator(":scope > summary").click();
  const nodes = card.locator(".plan-dag-node");
  await expect(nodes).toHaveCount(2);
  await expect(nodes.nth(0).locator(".plan-dag-id")).toHaveText("n1-precheck");
  await expect(nodes.nth(0)).toHaveClass(/plan-dag-done/);
  await expect(nodes.nth(1).locator(".plan-dag-id")).toHaveText("n2-report");
  await expect(nodes.nth(1)).toHaveClass(/plan-dag-pending/);
  await expect(nodes.nth(1).locator(".plan-dag-task")).toHaveText(
    "write the report",
  );
  await expect(nodes.nth(1).locator(".plan-dag-dep")).toHaveText("n1-precheck");
  // The raw render text must not also appear as prose.
  await expect(card.locator(".plan-dag")).toBeVisible();
  await expect(card.locator(".tool-detail .prose")).toHaveCount(0);
});
