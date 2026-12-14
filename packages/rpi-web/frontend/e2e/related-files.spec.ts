import { test, expect, type Page, type Route } from "@playwright/test";

const sessionId = "session-1";
const capabilities = {
  protocol: "rpi",
  version: "9.9.9",
  piCompatibilityTarget: "1.2.0",
  supportedCommands: [
    "get_state",
    "get_messages",
    "get_history",
    "get_stats",
    "get_queue",
    "queue_message",
    "cancel_queued",
    "clear_queue",
    "navigate",
    "prompt",
    "abort",
    "get_auth_status",
    "set_api_key",
  ],
  supportedActions: [
    "history",
    "queue",
    "queue_status",
    "fork",
    "clone",
    "stats",
    "history_mutation",
    "provider_auth",
    "session_metadata",
    "projects",
    "create_project",
    "session_organization",
    "files",
    "git_diff",
  ],
  parityComplete: false,
};

const session = {
  sessionId,
  projectId: "project-a",
  title: "Mock session",
  tags: ["frontend"],
  status: "ready",
  createdAt: 1_700_000_000_000,
  updatedAt: 1_700_000_000_100,
  lastSeq: 4,
  error: null,
  relation: null,
  parentSessionId: null,
  forkEntryId: null,
  latestSettlement: null,
};

function response(data: unknown, command = "mock") {
  return { type: "response", command, success: true, data };
}

async function mockHost(
  page: Page,
  options: {
    additionalSessions?: number;
    snapshotMessages?: unknown[];
    messageSummaries?: unknown[];
    nativeMessageQueries?: boolean;
  } = {},
) {
  // Completion notices are covered by session-loading.spec.ts. Keep this
  // broader interaction fixture from letting an overlay steal unrelated
  // clicks while testing timeline and tool-card behavior.
  await page.addLocatorHandler(
    page.locator(".session-notification-stack"),
    async (stack) => {
      const close = stack.locator(".session-notification-close").first();
      if (await close.count()) await close.click();
    },
  );
  const projects = [
    {
      id: "project-a",
      name: "pi-rust",
      path: "/workspace/pi-rust",
      archived: false,
    },
    {
      id: "project-b",
      name: "rpi-package",
      path: "/workspace/rpi-package",
      archived: false,
    },
  ];
  const sessions: Array<
    typeof session & {
      pinned?: boolean;
      archived?: boolean;
      lastTurnEndedAt?: number | null;
    }
  > = [{ ...session, pinned: false, archived: false }];
  for (let index = 0; index < (options.additionalSessions ?? 0); index += 1) {
    sessions.push({
      ...session,
      sessionId: `session-${index + 2}`,
      title: `Recent session ${index + 1}`,
      projectId: index % 2 === 0 ? "project-a" : "project-b",
      updatedAt: session.updatedAt + index + 1,
      pinned: false,
      archived: false,
    });
  }
  await page.route("**/api/v1/**", async (route: Route) => {
    const request = route.request();
    const url = new URL(request.url());
    const path = url.pathname;

    if (path === "/api/v1/projects") {
      if (request.method() === "POST") {
        const body = request.postDataJSON();
        const project = {
          id: `project-${projects.length + 1}`,
          name: body.name,
          path: body.path ?? `/workspace/projects/${body.name}`,
        };
        projects.push(project);
        return route.fulfill({ status: 201, json: { project } });
      }
      return route.fulfill({
        json: {
          projects,
          defaultProjectId: "project-a",
          projectsRoot: "/workspace/projects",
        },
      });
    }
    if (path === "/api/v1/project-folders") {
      return route.fulfill({
        json: {
          root: "/workspace/projects",
          folders: [
            { name: "demo-app", path: "demo-app" },
            { name: "rpi-package", path: "rpi-package" },
            { name: "zimt", path: "zimt" },
          ],
        },
      });
    }
    if (/\/projects\/[^/]+\/rename$/.test(path)) {
      const body = request.postDataJSON() as { name: string };
      const id = path.split("/")[4];
      const project = projects.find((entry) => entry.id === id);
      if (!project)
        return route.fulfill({ status: 404, json: { error: "missing" } });
      project.name = body.name;
      return route.fulfill({ json: { project } });
    }
    if (/\/projects\/[^/]+\/metadata$/.test(path)) {
      const body = request.postDataJSON() as { archived: boolean };
      const id = path.split("/")[4];
      const project = projects.find((entry) => entry.id === id);
      if (!project)
        return route.fulfill({ status: 404, json: { error: "missing" } });
      project.archived = body.archived;
      return route.fulfill({ json: { project } });
    }
    if (/\/projects\/[^/]+\/files$/.test(path)) {
      return route.fulfill({
        json: {
          path: "",
          entries: [
            { name: "src", path: "src", kind: "directory", size: 0 },
            { name: "README.md", path: "README.md", kind: "file", size: 30 },
          ],
        },
      });
    }
    if (
      /\/projects\/[^/]+\/upload$/.test(path) &&
      request.method() === "POST"
    ) {
      return route.fulfill({
        json: { name: "notes.txt", path: ".rpi/uploads/notes.txt", size: 5 },
      });
    }
    if (/\/projects\/[^/]+\/file$/.test(path)) {
      return route.fulfill({
        json: {
          path: url.searchParams.get("path"),
          content: path.includes("project-b")
            ? "# Package project\n"
            : "# Rust project\nHello workspace\n",
        },
      });
    }
    if (/\/projects\/[^/]+\/git\/status$/.test(path)) {
      return route.fulfill({
        json: {
          isRepository: true,
          branch: "main",
          files: [
            { path: "README.md", status: "MM", staged: true, unstaged: true },
            {
              path: "removed.txt",
              status: "D ",
              staged: true,
              unstaged: false,
            },
          ],
        },
      });
    }
    if (/\/projects\/[^/]+\/git\/diff$/.test(path)) {
      return route.fulfill({
        json: {
          path: url.searchParams.get("path"),
          patch: `--- a/README.md\n+++ b/README.md\n@@ -1 +1 @@\n-before\n+${url.searchParams.get("staged") === "true" ? "staged change" : "working change"}\n`,
        },
      });
    }

    if (path === "/api/v1/auth" && request.method() === "GET") {
      return route.fulfill({ json: { required: false, authenticated: true } });
    }
    if (path === "/api/v1/capabilities") {
      return route.fulfill({ json: capabilities });
    }
    if (path === "/api/v1/sessions" && request.method() === "GET") {
      return route.fulfill({ json: { sessions } });
    }
    if (path === "/api/v1/sessions" && request.method() === "POST") {
      const body = request.postDataJSON();
      const created = {
        ...session,
        sessionId: `session-${sessions.length + 1}`,
        title: "New session",
        projectId: body.projectId ?? "project-a",
        createdAt: Date.now(),
        updatedAt: Date.now(),
        pinned: false,
        archived: false,
      };
      sessions.push(created);
      return route.fulfill({
        status: 201,
        json: {
          sessionId: created.sessionId,
          projectId: created.projectId,
          status: "ready",
        },
      });
    }
    if (/\/sessions\/[^/]+$/.test(path) && request.method() === "DELETE") {
      const id = path.split("/")[4];
      const index = sessions.findIndex((entry) => entry.sessionId === id);
      if (index >= 0) sessions.splice(index, 1);
      return route.fulfill({ status: 204, body: "" });
    }
    if (/\/sessions\/[^/]+\/metadata$/.test(path)) {
      const entry = sessions.find((s) => s.sessionId === path.split("/")[4]);
      Object.assign(entry ?? {}, request.postDataJSON());
      return route.fulfill({ json: entry });
    }
    if (/\/sessions\/[^/]+\/rename$/.test(path)) {
      const entry = sessions.find((s) => s.sessionId === path.split("/")[4]);
      if (entry) entry.title = request.postDataJSON().title;
      return route.fulfill({ json: entry });
    }
    if (/\/sessions\/[^/]+\/message-window$/.test(path)) {
      return route.fulfill({
        json: {
          messages: options.snapshotMessages ?? [],
          firstId: "message-1",
          lastId: "message-1",
          nextBeforeId: null,
          nextAfterId: null,
          hasMoreBefore: false,
          hasMoreAfter: false,
          leafId: "leaf-1",
        },
      });
    }
    if (/\/sessions\/[^/]+\/message-summaries$/.test(path)) {
      return route.fulfill({
        json: {
          filtered: true,
          role: "user",
          messages: options.messageSummaries ?? [],
          firstId: null,
          lastId: null,
          nextBeforeId: null,
          hasMore: false,
          leafId: "leaf-1",
        },
      });
    }
    if (/\/sessions\/[^/]+\/snapshot$/.test(path)) {
      return route.fulfill({
        json: {
          sessionId,
          supportedCommands: options.nativeMessageQueries
            ? ["get_message_summaries", "get_message_window"]
            : undefined,
          messages: options.snapshotMessages ?? [],
          history: {
            records: [
              {
                id: "record-1",
                type: "operation_finished",
                seq: 4,
                runId: "run-1",
                outcome: "completed",
                timestamp: 1_700_000_000_000,
              },
            ],
            total: 1,
            limit: 100,
            hasMore: false,
            firstSeq: 4,
            lastSeq: 4,
            openOperations: [],
          },
          events: [],
          lastSeq: 4,
          leafId: "leaf-1",
          pendingResume: false,
        },
      });
    }
    if (/\/sessions\/[^/]+\/events$/.test(path)) {
      return route.fulfill({
        status: 200,
        contentType: "text/event-stream",
        body: 'event: ready\ndata: {"type":"ready"}\n\n',
      });
    }
    if (/\/sessions\/[^/]+\/commands$/.test(path)) {
      const body = request.postDataJSON() as {
        type?: string;
        includeCompleted?: boolean;
      };
      switch (body.type) {
        case "get_state":
          return route.fulfill({
            json: response(
              {
                sessionId,
                leafId: "leaf-1",
                queue: { steeringCount: 0, followUpCount: 0 },
                stats: {
                  messageCount: 0,
                  cachedTokens: 0,
                  uncachedTokens: 0,
                  totalTokens: 0,
                  costTotal: 0,
                },
              },
              body.type,
            ),
          });
        case "get_messages":
          return route.fulfill({
            json: response(
              { messages: [], total: 0, hasMore: false },
              body.type,
            ),
          });
        case "get_history":
          return route.fulfill({
            json: response(
              {
                records: [
                  {
                    id: "record-1",
                    type: "operation_finished",
                    seq: 4,
                    runId: "run-1",
                    outcome: "completed",
                    timestamp: 1_700_000_000_000,
                  },
                ],
                total: 1,
                limit: 100,
                hasMore: false,
                firstSeq: 4,
                lastSeq: 4,
                openOperations: [],
              },
              body.type,
            ),
          });
        case "get_queue":
          return route.fulfill({
            json: response(
              {
                items: body.includeCompleted
                  ? [
                      {
                        entryId: "queue-1",
                        queue: "followUp",
                        status: "cancelled",
                        text: "old",
                      },
                    ]
                  : [
                      {
                        entryId: "queue-2",
                        queue: "followUp",
                        status: "queued",
                        text: "pending",
                      },
                    ],
                count: 1,
              },
              body.type,
            ),
          });
        case "get_stats":
          return route.fulfill({
            json: response(
              {
                messageCount: 1,
                input: 100,
                output: 252,
                cacheRead: 20,
                cacheWrite: 0,
                totalTokens: 352,
                cachedTokens: 20,
                uncachedTokens: 80,
                cost: 0.01,
                costTotal: 0.01,
              },
              body.type,
            ),
          });
        case "get_auth_status":
          return route.fulfill({
            json: response({ providers: [] }, body.type),
          });
        default:
          return route.fulfill({ json: response({}, body.type ?? "mock") });
      }
    }
    return route.fulfill({ json: response({}) });
  });
}

const related = [
  { path: "src/main.rs", ops: ["read", "edit"], count: 2 },
  { path: "docs/report.md", ops: ["write"], count: 1 },
  // Outside the browsable project: copy-only, never a preview or download.
  { path: "/home/user/Desktop/notes.txt", ops: ["read"], count: 1 },
];

test("related files list every touched path and previews project files", async ({
  page,
}: {
  page: Page;
}) => {
  await mockHost(page, {});
  await page.route("**/api/v1/**", async (route: Route) => {
    const url = new URL(route.request().url());
    if (url.pathname === `/api/v1/projects/project-a/related-files`) {
      expect(url.searchParams.get("sessionId")).toBe("session-1");
      return route.fulfill({ json: { files: related, truncated: false } });
    }
    return route.fallback();
  });
  await page.goto("/?session=session-1");
  await expect(
    page.getByRole("heading", { name: "Mock session" }),
  ).toBeVisible();
  await page.getByRole("button", { name: "Toggle project files" }).click();
  await expect(page.getByRole("tab", { name: "Files" })).toBeVisible();
  await page.getByRole("tab", { name: "Related" }).click();
  // Rows show the file name and op badges; the repeat count hides when
  // every tool call was a distinct op.
  const panel = page.locator(".workbench-browser");
  await expect(panel.getByText("main.rs")).toBeVisible();
  await expect(panel.getByText("report.md")).toBeVisible();
  // One op badge per distinct tool op: read+edit on main.rs (2), write on report.md,
  // read on notes.txt.
  await expect(panel.locator(".related-file-op")).toHaveCount(4);
  // An outside-project path renders its absolute path and a copy button,
  // and never offers the preview a server download would refuse.
  const outside = page
    .locator(".related-file-row.outside", { hasText: "notes.txt" })
    .first();
  await expect(outside).toBeVisible();
  await expect(
    outside.getByRole("button", { name: /Copy path/ }),
  ).toBeVisible();
  await expect(outside.getByRole("button", { name: "Preview" })).toHaveCount(0);
  // Project-contained rows expose a download action; outside paths never do.
  await expect(
    panel.getByRole("button", { name: "Download src/main.rs", exact: true }),
  ).toBeVisible();
  await expect(outside.getByRole("button", { name: /Download/ })).toHaveCount(
    0,
  );
  // A project-contained path opens the shared preview, with download.
  await panel.getByText("main.rs").click();
  await expect(page.getByText("src/main.rs")).toBeVisible({
    timeout: 10_000,
  });
});

test("workbench downloads the working copy and labels staged or deleted files", async ({
  page,
}) => {
  const downloads: Array<{ path: string; root: string | null; bytes: string }> =
    [];
  await mockHost(page, {});
  await page.route("**/api/v1/**", async (route: Route) => {
    const url = new URL(route.request().url());
    if (url.pathname === "/api/v1/projects/project-a/related-files") {
      return route.fulfill({ json: { files: related, truncated: false } });
    }
    if (/\/projects\/[^/]+\/download$/.test(url.pathname)) {
      const path = url.searchParams.get("path") ?? "";
      const bytes = `bytes for ${path}`;
      downloads.push({ path, root: url.searchParams.get("root"), bytes });
      return route.fulfill({
        status: 200,
        contentType: "application/octet-stream",
        body: bytes,
      });
    }
    return route.fallback();
  });
  await page.goto("/?session=session-1");
  await expect(
    page.getByRole("heading", { name: "Mock session" }),
  ).toBeVisible();
  await page.getByRole("button", { name: "Toggle project files" }).click();
  const workbench = page.getByRole("complementary", {
    name: "Project files and changes",
  });
  const panel = workbench.locator(".workbench-browser");
  // Files tab: a download icon next to each file, not directories.
  const workingLabel = "Download README.md (working copy)";
  await expect(
    panel
      .getByRole("button", { name: "Download README.md", exact: true })
      .first(),
  ).toBeVisible();
  await panel
    .getByRole("button", { name: "Download README.md", exact: true })
    .first()
    .click();
  await expect(workbench.getByRole("status")).toContainText("Download started");
  // Open the file so the heading-level download action appears.
  await panel.getByRole("button", { name: "README.md", exact: true }).click();
  await expect(workbench.getByLabel("File contents")).toBeVisible();
  await workbench
    .locator(".source-heading")
    .getByRole("button", { name: workingLabel, exact: true })
    .click();
  // Changes tab: staged and working rows are explicit; deleted rows are disabled.
  await workbench.getByRole("tab", { name: /Changes/ }).click();
  await workbench
    .locator(".change-group")
    .filter({ hasText: "Staged" })
    .getByRole("button", {
      name: "Download README.md (staged version)",
      exact: true,
    })
    .click();
  const deleted = workbench
    .locator(".change-group")
    .filter({ hasText: "Staged" })
    .getByRole("button", {
      name: "Download removed.txt (staged version)",
      exact: true,
    });
  await expect(deleted).toBeDisabled();
  await workbench.getByRole("tab", { name: "Related" }).click();
  await panel
    .getByRole("button", { name: "Download src/main.rs", exact: true })
    .click();
  expect(downloads).toEqual([
    { path: "README.md", root: null, bytes: "bytes for README.md" },
    { path: "README.md", root: null, bytes: "bytes for README.md" },
    { path: "README.md", root: null, bytes: "bytes for README.md" },
    { path: "src/main.rs", root: null, bytes: "bytes for src/main.rs" },
  ]);
});
