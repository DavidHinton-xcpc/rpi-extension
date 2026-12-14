import { expect, test } from "@playwright/test";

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
    "stop_run",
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
    "session_bulk_metadata",
    "projects",
    "create_project",
    "session_organization",
    "files",
    "git_diff",
  ],
  autoName: false,
  parityComplete: false,
};

// The transcript copy buttons must actually write the message, and show
// feedback that the click was handled. Cover both roles because the assistant
// row and the user prompt render through the same component but differ in
// whether the Markdown body is present.
for (const role of ["user", "assistant"] as const) {
  test(`copying a ${role} message writes its exact text and shows feedback`, async ({
    page,
    context,
  }) => {
    await context.grantPermissions(["clipboard-read", "clipboard-write"]);
    const text = `${role} message to copy`;
    await page.addInitScript(() => {
      localStorage.setItem("rpi-web-tool-message-display", "flat");
      const writes: string[] = [];
      Object.defineProperty(navigator, "clipboard", {
        configurable: true,
        value: {
          writeText(value: string) {
            writes.push(value);
            window.__copyWrites = writes;
            return Promise.resolve();
          },
          readText() {
            return Promise.resolve(writes.at(-1) ?? "");
          },
        },
      });
    });
    await page.route("**/api/v1/**", async (route) => {
      const request = route.request();
      const url = new URL(request.url());
      if (url.pathname === "/api/v1/projects") {
        return route.fulfill({
          json: {
            projects: [
              {
                id: "project-a",
                name: "Project A",
                path: "/workspace/project-a",
                archived: false,
              },
            ],
          },
        });
      }
      if (url.pathname === "/api/v1/sessions") {
        return route.fulfill({
          json: {
            sessions: [
              {
                sessionId: "session-1",
                title: "Copy test",
                projectId: "project-a",
                createdAt: 1_700_000_000_000,
                updatedAt: 1_700_000_000_000,
                lastSeq: 1,
                error: null,
                relation: null,
                parentSessionId: null,
                forkEntryId: null,
                latestSettlement: null,
              },
            ],
          },
        });
      }
      if (url.pathname === "/api/v1/sessions/session-1/snapshot") {
        return route.fulfill({
          json: {
            sessionId: "session-1",
            lastSeq: 1,
            events: [],
            leafId: "leaf-1",
            pendingResume: false,
            history: {
              records: [],
              total: 0,
              hasMore: false,
              firstSeq: 1,
              lastSeq: 1,
              openOperations: [],
            },
            messages: [
              {
                role: "user",
                entryId: "entry-user",
                content: `user message to copy`,
              },
              {
                role: "assistant",
                entryId: "entry-assistant",
                content: [{ type: "text", text: `assistant message to copy` }],
              },
            ],
          },
        });
      }
      if (url.pathname.endsWith("/events")) {
        return route.fulfill({
          contentType: "text/event-stream",
          body: 'retry: 3600000\nevent: ready\ndata: {"type":"ready"}\n\n',
          headers: { "cache-control": "no-store" },
        });
      }
      if (url.pathname === "/api/v1/capabilities") {
        return route.fulfill({
          json: capabilities,
        });
      }
      return route.fulfill({ json: {} });
    });
    await page.goto("/?session=session-1");
    const row = page.locator(`.message.${role}`).first();
    await expect(row).toContainText(text);
    const copy = row.getByRole("button", {
      name: role === "user" ? "Copy prompt" : "Copy as Markdown",
      exact: true,
    });
    const observed = page.evaluate((role) => {
      const button = document.querySelector(
        `.message.${role} .message-copy-markdown`,
      );
      if (!button) throw new Error("copy button not found");
      return new Promise<string>((resolve) => {
        const observer = new MutationObserver(() => {
          const label = button.getAttribute("aria-label");
          if (
            label === "Copied" ||
            label === "Copy failed — select text manually"
          ) {
            observer.disconnect();
            resolve(label);
          }
        });
        observer.observe(button, {
          attributes: true,
          attributeFilter: ["aria-label"],
        });
      });
    }, role);
    await copy.click();
    expect(await observed).toBe("Copied");
    expect(await page.evaluate(() => window.__copyWrites)).toEqual([text]);
  });
}
