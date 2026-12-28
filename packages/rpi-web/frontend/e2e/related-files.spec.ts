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
    onDownload?: (url: URL) => Promise<unknown> | unknown;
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
      readRoots: ["/workspace"],
      archived: false,
    },
    {
      id: "project-b",
      name: "rpi-package",
      path: "/workspace/rpi-package",
      readRoots: ["/workspace"],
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

    if (/\/projects\/[^/]+\/download$/.test(path) && options.onDownload) {
      const result = options.onDownload(url);
      if (result !== undefined) {
        return route.fulfill(result as Parameters<typeof route.fulfill>[0]);
      }
    }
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
  {
    path: "src/main.rs",
    ops: ["read", "edit"],
    count: 2,
    scope: "project",
    root: null,
    relative: "src/main.rs",
  },
  {
    path: "docs/report.md",
    ops: ["write"],
    count: 1,
    scope: "project",
    root: null,
    relative: "docs/report.md",
  },
  // Browser uploads are the one safe `.rpi` exception and should behave like
  // ordinary related files. Session metadata stays listed but not previewable.
  {
    path: ".rpi/uploads/b2778cc0-913a-4ff9-972c-b9290975bfb3-screenshot.jpg",
    ops: ["read"],
    count: 1,
    scope: "upload",
    root: null,
    relative:
      ".rpi/uploads/b2778cc0-913a-4ff9-972c-b9290975bfb3-screenshot.jpg",
  },
  {
    path: ".rpi/sessions/session-1.jsonl",
    ops: ["read"],
    count: 1,
    scope: "hidden",
    root: null,
    relative: ".rpi/sessions/session-1.jsonl",
  },
  {
    path: "/home/user/Desktop/notes.txt",
    ops: ["read"],
    count: 1,
    scope: "outside",
    root: null,
    relative: "/home/user/Desktop/notes.txt",
  },
  // A sibling checkout the server grants through its default read root.
  {
    path: "/workspace/sibling/docs/plan.md",
    ops: ["write"],
    count: 1,
    scope: "readRoot",
    root: "/workspace",
    relative: "sibling/docs/plan.md",
  },
  // A linked Git worktree, reported as its own root.
  {
    path: "/workspace/pi-rust-wt/src/main.rs",
    ops: ["edit"],
    count: 1,
    scope: "worktree",
    root: "/workspace/pi-rust-wt",
    relative: "src/main.rs",
  },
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
  // Related rows match the Files tab: a file icon, the basename, and a full
  // path tooltip. Every row is an actionable shortcut, including paths the
  // server may refuse to read.
  const panel = page.locator(".workbench-browser");
  const inside = panel.getByRole("button", {
    name: "main.rs",
    exact: true,
    description: "src/main.rs",
  });
  await expect(inside).toBeVisible();
  await expect(inside).toHaveAttribute("title", "src/main.rs");
  await expect(
    panel.getByRole("button", { name: "report.md", exact: true }),
  ).toBeVisible();
  const upload = panel.getByRole("button", {
    name: "screenshot.jpg",
    exact: true,
  });
  await expect(upload).toBeVisible();
  await expect(upload).toHaveAttribute(
    "title",
    ".rpi/uploads/b2778cc0-913a-4ff9-972c-b9290975bfb3-screenshot.jpg",
  );
  await expect(panel.locator(".related-file-op")).toHaveCount(0);
  // Hidden and outside paths are still listed as rows, with the recorded
  // path in the tooltip, and open through the same source view.
  const metadata = panel.getByRole("button", {
    name: "session-1.jsonl",
    exact: true,
  });
  await expect(metadata).toBeVisible();
  await expect(metadata).toHaveAttribute(
    "title",
    "/workspace/pi-rust/.rpi/sessions/session-1.jsonl",
  );
  const outside = panel.getByRole("button", {
    name: "notes.txt",
    exact: true,
  });
  await expect(outside).toHaveAttribute(
    "title",
    "/home/user/Desktop/notes.txt",
  );
  await expect(panel.locator(".related-file-scope")).toHaveCount(0);
  // A project-contained path opens the same source preview as the Files tab.
  await inside.click();
  await expect(page.getByLabel("File contents")).toBeVisible();
  await expect(page.locator(".source-heading")).toContainText("src/main.rs");
  // A row the server refuses to read opens the shared view and shows the
  // download action instead of copying an absolute path.
  await metadata.click();
  await expect(page.locator(".source-heading")).toContainText(
    "session-1.jsonl",
  );
  await expect(
    page.locator(".source-heading").getByRole("link", { name: /^Download / }),
  ).toBeVisible();
});

test("a related row in a linked worktree or read root opens that checkout", async ({
  page,
}: {
  page: Page;
}) => {
  const opened: Array<{ path: string | null; root: string | null }> = [];
  await mockHost(page, {});
  await page.route("**/api/v1/**", async (route: Route) => {
    const url = new URL(route.request().url());
    if (url.pathname === "/api/v1/projects/project-a/related-files") {
      return route.fulfill({ json: { files: related, truncated: false } });
    }
    if (/\/projects\/[^/]+\/file$/.test(url.pathname)) {
      opened.push({
        path: url.searchParams.get("path"),
        root: url.searchParams.get("root"),
      });
    }
    return route.fallback();
  });
  await page.goto("/?session=session-1");
  await expect(
    page.getByRole("heading", { name: "Mock session" }),
  ).toBeVisible();
  await page.getByRole("button", { name: "Toggle project files" }).click();
  const panel = page.locator(".workbench-browser");
  await page.getByRole("tab", { name: "Related" }).click();
  // Both rows share the basename `main.rs` with the project file, so each
  // carries its own root instead of collapsing into one row.
  const rows = panel.locator(".workspace-file-row");
  await expect(rows).toHaveCount(related.length);
  const worktree = rows.filter({
    has: page.locator('button[title="/workspace/pi-rust-wt:src/main.rs"]'),
  });
  await expect(worktree).toBeVisible();
  await worktree.getByRole("button").click();
  await expect(page.locator(".source-heading")).toContainText("src/main.rs");
  expect(opened.at(-1)).toEqual({
    path: "src/main.rs",
    root: "/workspace/pi-rust-wt",
  });
  // The read root row opens its sibling checkout the same way.
  const sibling = rows.filter({
    has: page.locator('button[title="/workspace:sibling/docs/plan.md"]'),
  });
  await sibling.getByRole("button").click();
  expect(opened.at(-1)).toEqual({
    path: "sibling/docs/plan.md",
    root: "/workspace",
  });
  // The heading download carries the same root, so it reads that checkout too.
  const download = page
    .locator(".source-heading")
    .getByRole("link", { name: /^Download / });
  await expect(download).toHaveAttribute(
    "href",
    "/api/v1/projects/project-a/download?path=sibling%2Fdocs%2Fplan.md&root=%2Fworkspace&sessionId=session-1",
  );
});

test("every related row exposes the shared toolbar download with its owning root and session", async ({
  page,
}) => {
  await mockHost(page, {});
  await page.route("**/api/v1/**", async (route: Route) => {
    const url = new URL(route.request().url());
    if (url.pathname === "/api/v1/projects/project-a/related-files") {
      return route.fulfill({ json: { files: related, truncated: false } });
    }
    if (/\/projects\/[^/]+\/file$/.test(url.pathname)) {
      return route.fulfill({
        json: { path: url.searchParams.get("path"), content: "recorded text" },
      });
    }
    return route.fallback();
  });
  await page.goto("/?session=session-1");
  await expect(
    page.getByRole("heading", { name: "Mock session" }),
  ).toBeVisible();
  await page.getByRole("button", { name: "Toggle project files" }).click();
  await page.getByRole("tab", { name: "Related" }).click();

  const cases: Array<{
    title: string;
    expectedPath: string;
    expectedRoot: string | null;
    fileName: string;
  }> = [
    {
      title: "src/main.rs",
      expectedPath: "src/main.rs",
      expectedRoot: null,
      fileName: "main.rs",
    },
    {
      title: "/home/user/Desktop/notes.txt",
      expectedPath: "/home/user/Desktop/notes.txt",
      expectedRoot: null,
      fileName: "notes.txt",
    },
    {
      title: "/workspace/pi-rust/.rpi/sessions/session-1.jsonl",
      expectedPath: "/workspace/pi-rust/.rpi/sessions/session-1.jsonl",
      expectedRoot: null,
      fileName: "session-1.jsonl",
    },
    {
      title: "/workspace:sibling/docs/plan.md",
      expectedPath: "sibling/docs/plan.md",
      expectedRoot: "/workspace",
      fileName: "plan.md",
    },
    {
      title: "/workspace/pi-rust-wt:src/main.rs",
      expectedPath: "src/main.rs",
      expectedRoot: "/workspace/pi-rust-wt",
      fileName: "main.rs",
    },
  ];

  for (const item of cases) {
    await page
      .locator(`.workspace-file-row button[title="${item.title}"]`)
      .click();
    const download = page.locator(".source-heading").getByRole("link", {
      name: `Download ${item.expectedPath}`,
      exact: true,
    });
    await expect(download).toBeVisible();
    const href = new URL((await download.getAttribute("href"))!, "http://x");
    expect(href.pathname).toBe("/api/v1/projects/project-a/download");
    expect(href.searchParams.get("path")).toBe(item.expectedPath);
    expect(href.searchParams.get("root")).toBe(item.expectedRoot);
    expect(href.searchParams.get("sessionId")).toBe("session-1");
    await expect(download).toHaveAttribute("download", item.fileName);
    expect(page.url()).toContain("session=session-1");
  }
});

test("related rows download with session context on iPadOS Safari blob path", async ({
  browser,
}) => {
  const context = await browser.newContext({
    userAgent:
      "Mozilla/5.0 (iPad; CPU OS 27_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/27.0 Mobile/15E148 Safari/604.1",
  });
  const page = await context.newPage();
  const downloads: Array<{
    path: string | null;
    root: string | null;
    sessionId: string | null;
  }> = [];
  try {
    await mockHost(page, {});
    await page.route("**/api/v1/**", async (route: Route) => {
      const url = new URL(route.request().url());
      if (url.pathname === "/api/v1/projects/project-a/related-files") {
        return route.fulfill({
          json: {
            files: [
              {
                path: "/tmp/报表.csv",
                relative: "/tmp/报表.csv",
                scope: "outside",
                ops: ["read"],
                count: 1,
                root: null,
              },
              {
                path: "/workspace/sibling/report.pdf",
                relative: "sibling/report.pdf",
                scope: "readRoot",
                root: "/workspace",
                ops: ["read"],
                count: 1,
              },
            ],
            truncated: false,
          },
        });
      }
      if (url.pathname.endsWith("/download")) {
        downloads.push({
          path: url.searchParams.get("path"),
          root: url.searchParams.get("root"),
          sessionId: url.searchParams.get("sessionId"),
        });
        return route.fulfill({
          status: 200,
          contentType: "application/octet-stream",
          body: Buffer.from("file body"),
        });
      }
      if (url.pathname.endsWith("/file")) {
        return route.fulfill({
          status: 403,
          json: { error: "path is outside the browsable project" },
        });
      }
      return route.fallback();
    });
    await page.goto("/?session=session-1");
    await expect(
      page.getByRole("heading", { name: "Mock session" }),
    ).toBeVisible();
    await page.getByRole("button", { name: "Toggle project files" }).click();
    await page.getByRole("tab", { name: "Related" }).click();

    // Outside text-like file: preview fails with 403, download still succeeds.
    await page.getByRole("button", { name: "报表.csv", exact: true }).click();
    const outsideDownload = page
      .locator(".source-heading")
      .getByRole("link", { name: "Download /tmp/报表.csv", exact: true });
    const first = page.waitForEvent("download");
    await outsideDownload.click();
    expect((await first).suggestedFilename()).toBe("报表.csv");
    expect(page.url()).toContain("session=session-1");

    // Binary readRoot file: opens the shared rich preview dialog, whose
    // download button must also carry the session context.
    await page.getByRole("button", { name: "report.pdf", exact: true }).click();
    const dialog = page.getByRole("dialog", { name: "File preview" });
    await expect(dialog).toBeVisible();
    const second = page.waitForEvent("download");
    await dialog.locator(".file-preview-icon[aria-label='Download']").click();
    expect((await second).suggestedFilename()).toBe("report.pdf");

    expect(downloads).toEqual([
      { path: "/tmp/报表.csv", root: null, sessionId: "session-1" },
      {
        path: "sibling/report.pdf",
        root: "/workspace",
        sessionId: "session-1",
      },
    ]);
  } finally {
    await context.close();
  }
});

test("related upload rows download without session context on iPadOS Safari blob path", async ({
  browser,
}) => {
  const context = await browser.newContext({
    userAgent:
      "Mozilla/5.0 (iPad; CPU OS 27_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/27.0 Mobile/15E148 Safari/604.1",
  });
  const page = await context.newPage();
  const uploadPath =
    ".rpi/uploads/b2778cc0-913a-4ff9-972c-b9290975bfb3-shot.jpg";
  const downloads: Array<{
    path: string | null;
    root: string | null;
    sessionId: string | null;
  }> = [];
  try {
    await mockHost(page, {});
    await page.route("**/api/v1/**", async (route: Route) => {
      const url = new URL(route.request().url());
      if (url.pathname === "/api/v1/projects/project-a/related-files") {
        return route.fulfill({
          json: {
            files: [
              {
                path: uploadPath,
                relative: uploadPath,
                scope: "upload",
                ops: ["read"],
                count: 1,
                root: null,
              },
            ],
            truncated: false,
          },
        });
      }
      if (url.pathname.endsWith("/download")) {
        downloads.push({
          path: url.searchParams.get("path"),
          root: url.searchParams.get("root"),
          sessionId: url.searchParams.get("sessionId"),
        });
        return route.fulfill({
          status: 200,
          contentType: "application/octet-stream",
          body: Buffer.from("jpeg-bytes"),
        });
      }
      if (url.pathname.endsWith("/image")) {
        return route.fulfill({
          status: 200,
          contentType: "image/jpeg",
          body: Buffer.from("jpeg-bytes"),
        });
      }
      return route.fallback();
    });
    await page.goto("/?session=session-1");
    await expect(
      page.getByRole("heading", { name: "Mock session" }),
    ).toBeVisible();
    await page.getByRole("button", { name: "Toggle project files" }).click();
    await page.getByRole("tab", { name: "Related" }).click();
    await page.getByRole("button", { name: "shot.jpg", exact: true }).click();

    const dialog = page.getByRole("dialog", { name: "File preview" });
    await expect(dialog).toBeVisible();
    const started = page.waitForEvent("download");
    await dialog.locator(".file-preview-icon[aria-label='Download']").click();
    expect((await started).suggestedFilename()).toBe(
      "b2778cc0-913a-4ff9-972c-b9290975bfb3-shot.jpg",
    );
    expect(downloads).toEqual([
      { path: uploadPath, root: null, sessionId: null },
    ]);
  } finally {
    await context.close();
  }
});

test("related files report which limit cut the list short", async ({
  page,
}: {
  page: Page;
}) => {
  await mockHost(page, {});
  await page.route("**/api/v1/**", async (route: Route) => {
    const url = new URL(route.request().url());
    if (url.pathname === "/api/v1/projects/project-a/related-files") {
      return route.fulfill({
        json: { files: related, truncated: true, truncatedReason: "records" },
      });
    }
    return route.fallback();
  });
  await page.goto("/?session=session-1");
  await expect(
    page.getByRole("heading", { name: "Mock session" }),
  ).toBeVisible();
  await page.getByRole("button", { name: "Toggle project files" }).click();
  const panel = page.locator(".workbench-browser");
  await page.getByRole("tab", { name: "Related" }).click();
  await expect(panel).toContainText("Only the last 2000 records were scanned");
  await expect(panel).not.toContainText(
    "Showing the 200 most recently touched files",
  );
});

test("the workbench downloads blob URLs with the exact Unicode name on iPadOS", async ({
  browser,
}) => {
  const context = await browser.newContext({
    userAgent:
      "Mozilla/5.0 (iPad; CPU OS 27_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/27.0 Mobile/15E148 Safari/604.1",
  });
  const page = await context.newPage();
  try {
    await mockHost(page, {});
    await page.route("**/api/v1/**", async (route: Route) => {
      const url = new URL(route.request().url());
      if (/\/projects\/[^/]+\/download$/.test(url.pathname)) {
        return route.fulfill({
          status: 200,
          contentType: "application/octet-stream",
          body: Buffer.from("# Rust project\n"),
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
    await workbench
      .locator(".workbench-browser")
      .getByRole("button", { name: "README.md", exact: true })
      .click();
    await expect(workbench.getByLabel("File contents")).toBeVisible();
    const download = workbench
      .locator(".source-heading")
      .getByRole("link", { name: "Download README.md", exact: true });
    const started = page.waitForEvent("download");
    await download.click();
    const file = await started;
    expect(file.url()).toMatch(/^blob:/);
    expect(file.suggestedFilename()).toBe("README.md");
  } finally {
    await context.close();
  }
});

test("the workbench reports a failed iPadOS blob download", async ({
  browser,
}) => {
  const context = await browser.newContext({
    userAgent:
      "Mozilla/5.0 (iPad; CPU OS 27_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/27.0 Mobile/15E148 Safari/604.1",
  });
  const page = await context.newPage();
  try {
    await mockHost(page, {});
    await page.route("**/api/v1/**", async (route: Route) => {
      const url = new URL(route.request().url());
      if (/\/projects\/[^/]+\/download$/.test(url.pathname)) {
        return route.fulfill({ status: 500, json: { error: "disk full" } });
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
    await workbench
      .locator(".workbench-browser")
      .getByRole("button", { name: "README.md", exact: true })
      .click();
    await expect(workbench.getByLabel("File contents")).toBeVisible();
    await workbench
      .locator(".source-heading")
      .getByRole("link", { name: "Download README.md", exact: true })
      .click();
    await expect(workbench.getByRole("alert")).toHaveText(
      "Download failed: disk full",
    );
  } finally {
    await context.close();
  }
});

test("the workbench downloads only from the active file toolbar", async ({
  page,
}) => {
  const downloads: Array<{ path: string; root: string | null }> = [];
  await mockHost(page, {});
  await page.route("**/api/v1/**", async (route: Route) => {
    const url = new URL(route.request().url());
    if (url.pathname === "/api/v1/projects/project-a/related-files") {
      return route.fulfill({ json: { files: related, truncated: false } });
    }
    if (/\/projects\/[^/]+\/download$/.test(url.pathname)) {
      const path = url.searchParams.get("path") ?? "";
      downloads.push({ path, root: url.searchParams.get("root") });
      return route.fulfill({
        status: 200,
        contentType: "application/octet-stream",
        body: Buffer.from("# Rust project\n"),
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
  await expect(panel.getByRole("button", { name: /^Download / })).toHaveCount(
    0,
  );
  // Open the file so the heading-level download action appears.
  await panel.getByRole("button", { name: "README.md", exact: true }).click();
  await expect(workbench.getByLabel("File contents")).toBeVisible();
  const download = workbench
    .locator(".source-heading")
    .getByRole("link", { name: "Download README.md", exact: true });
  await expect(download).toHaveAttribute(
    "href",
    "/api/v1/projects/project-a/download?path=README.md",
  );
  const started = page.waitForEvent("download");
  await download.click();
  const file = await started;
  expect(file.suggestedFilename()).toBe("README.md");
  // Changes rows stay clean; related rows expose only the basename.
  await workbench.getByRole("tab", { name: /Changes/ }).click();
  await expect(
    workbench
      .locator(".change-group")
      .getByRole("button", { name: /^Download / }),
  ).toHaveCount(0);
  await workbench.getByRole("tab", { name: "Related" }).click();
  await expect(
    panel.getByRole("button", {
      name: "main.rs",
      exact: true,
      description: "src/main.rs",
    }),
  ).toBeVisible();
  await expect(
    panel.getByRole("button", { name: "src/main.rs", exact: true }),
  ).toHaveCount(0);
});

test("preview preserves an outside PDF's absolute path after a refusal", async ({
  page,
}: {
  page: Page;
}) => {
  const path = "/home/user/Desktop/notes.pdf";
  await mockHost(page, {});
  await page.addInitScript(() => {
    Object.defineProperty(navigator.clipboard, "writeText", {
      value: async (text: string) => {
        document.body.dataset.copied = text;
      },
    });
  });
  await page.route("**/api/v1/**", async (route: Route) => {
    const url = new URL(route.request().url());
    if (url.pathname === `/api/v1/projects/project-a/related-files`) {
      return route.fulfill({
        json: {
          files: [
            {
              path,
              relative: path,
              scope: "outside",
              ops: ["read"],
              count: 1,
              root: null,
            },
          ],
          truncated: false,
        },
      });
    }
    if (url.pathname.endsWith("/document"))
      return route.fulfill({
        status: 403,
        json: { error: "Outside the project" },
      });
    return route.fallback();
  });
  await page.goto("/?session=session-1");
  await page.getByRole("button", { name: "Toggle project files" }).click();
  await page.getByRole("tab", { name: "Related" }).click();
  await page.getByRole("button", { name: "notes.pdf", exact: true }).click();
  const dialog = page.getByRole("dialog", { name: "File preview" });
  await expect(dialog.locator(".file-preview-path")).toHaveText(path);
  await expect(dialog).toContainText("Outside the project");
  await dialog.getByRole("button", { name: "Copy path", exact: true }).click();
  await expect(page.locator("body")).toHaveAttribute("data-copied", path);
  await expect(
    dialog.getByRole("button", { name: "Copy relative path" }),
  ).toBeDisabled();
});
