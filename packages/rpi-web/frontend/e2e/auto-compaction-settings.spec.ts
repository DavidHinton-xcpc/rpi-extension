import { expect, test } from "@playwright/test";
import { openSettings } from "./controls";
import {
  clampCompactionPercent,
  compactionPercentOptions,
  DEFAULT_COMPACTION_SETTINGS,
  normalizeCompactionSettings,
  percentToReserveTokens,
  reserveTokensToPercent,
} from "../src/compactionSettings";

const summary = {
  sessionId: "compaction-settings",
  projectId: "workspace",
  title: "Auto-compaction settings fixture",
  status: "ready",
  tags: [],
  createdAt: 1_800_000_000_000,
  updatedAt: 1_800_000_000_000,
  lastSeq: 0,
  error: null,
  latestSettlement: null,
};

const WINDOW = 1_000_000;

test("compaction threshold converts between percent and reserveTokens", () => {
  expect(clampCompactionPercent(0)).toBe(50);
  expect(clampCompactionPercent(120)).toBe(99);
  expect(clampCompactionPercent("88")).toBe(88);
  expect(clampCompactionPercent("nope")).toBe(88);
  expect(percentToReserveTokens(88, WINDOW)).toBe(120_000);
  expect(reserveTokensToPercent(120_000, WINDOW)).toBe(88);
  expect(percentToReserveTokens(88, 0)).toBe(
    DEFAULT_COMPACTION_SETTINGS.reserveTokens,
  );
  expect(reserveTokensToPercent(16_384, 0)).toBe(88);
  expect(compactionPercentOptions(88)).toContain(88);
  expect(compactionPercentOptions(73)).toContain(73);
  expect(
    normalizeCompactionSettings({
      enabled: false,
      reserveTokens: 24_000,
      keepRecentTokens: 12_000,
    }),
  ).toEqual({
    enabled: false,
    reserveTokens: 24_000,
    keepRecentTokens: 12_000,
  });
  expect(normalizeCompactionSettings(null)).toBeNull();
});

test("Auto-compaction settings toggle and threshold persist to the host", async ({
  page,
}) => {
  await page.addInitScript(() =>
    localStorage.setItem("rpi-web-language", "en"),
  );
  let settings = {
    enabled: true,
    reserveTokens: 16_384,
    keepRecentTokens: 20_000,
  };
  const saved: Array<Record<string, unknown>> = [];

  await page.route("**/api/**", async (route) => {
    const url = new URL(route.request().url());
    const path = url.pathname;
    if (path === "/api/v1/auth")
      return route.fulfill({ json: { required: false, authenticated: true } });
    if (path === "/api/v1/capabilities")
      return route.fulfill({
        json: {
          protocol: "rpi",
          version: "9.9.9",
          supportedCommands: [
            "get_state",
            "get_compaction_settings",
            "set_compaction_settings",
          ],
          supportedActions: ["projects"],
        },
      });
    if (path === "/api/v1/projects")
      return route.fulfill({
        json: {
          projects: [
            { id: "workspace", name: "Workspace", path: "/workspace" },
          ],
          projectsRoot: "/workspace",
          defaultProjectId: "workspace",
        },
      });
    if (path === "/api/v1/sessions")
      return route.fulfill({ json: { sessions: [summary] } });
    if (path === `/api/v1/sessions/${summary.sessionId}`)
      return route.fulfill({ json: summary });
    if (path.endsWith("/snapshot"))
      return route.fulfill({
        json: {
          sessionId: summary.sessionId,
          messages: [],
          events: [],
          lastSeq: 0,
          hasMore: false,
          pendingResume: false,
        },
      });
    if (path.endsWith("/events"))
      return route.fulfill({
        contentType: "text/event-stream",
        body: 'retry: 60000\nevent: ready\ndata: {"type":"ready"}\n\n',
      });
    if (path.endsWith("/commands")) {
      const body = route.request().postDataJSON() as Record<string, unknown>;
      if (body.type === "get_state")
        return route.fulfill({
          json: {
            type: "response",
            command: "get_state",
            success: true,
            data: {
              sessionId: summary.sessionId,
              context: { tokens: 120_000, window: WINDOW, percent: 12 },
              stats: {},
              activeOperation: null,
              queue: {},
            },
          },
        });
      if (body.type === "get_compaction_settings")
        return route.fulfill({
          json: {
            type: "response",
            command: body.type,
            success: true,
            data: { ...settings },
          },
        });
      if (body.type === "set_compaction_settings") {
        saved.push(body);
        settings = {
          enabled: body.enabled as boolean,
          reserveTokens:
            typeof body.reserveTokens === "number"
              ? body.reserveTokens
              : settings.reserveTokens,
          keepRecentTokens:
            typeof body.keepRecentTokens === "number"
              ? body.keepRecentTokens
              : settings.keepRecentTokens,
        };
        return route.fulfill({
          json: {
            type: "response",
            command: body.type,
            success: true,
            data: { ...settings },
          },
        });
      }
      return route.fulfill({
        json: {
          type: "response",
          command: body.type,
          success: true,
          data: {},
        },
      });
    }
    return route.fulfill({ json: {} });
  });

  await page.goto("/");
  const dialog = await openSettings(page);
  const section = dialog.locator(".auto-compaction-settings");
  await expect(section).toBeVisible();
  await expect(
    section.getByLabel("Auto-compact conversation context"),
  ).toBeChecked();
  // 16384 reserve on a 1M window ≈ 98%. The selector keeps that exact value.
  const threshold = section.getByRole("button", {
    name: "Auto-compaction limit",
  });
  await expect(threshold).toContainText("98%");

  await section.getByLabel("Auto-compact conversation context").uncheck();
  await expect(saved.at(-1)?.enabled).toBe(false);
  await expect(
    section.getByLabel("Auto-compact conversation context"),
  ).not.toBeChecked();

  await threshold.click();
  await page.getByRole("option", { name: "80%" }).click();
  await expect(saved.at(-1)).toMatchObject({
    enabled: false,
    reserveTokens: 200_000,
  });
  await expect(threshold).toContainText("80%");
});
