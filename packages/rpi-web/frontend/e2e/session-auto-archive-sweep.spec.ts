import { expect, test, type Route } from "@playwright/test";

// The service rejects a bulk metadata batch above its ceiling as a whole
// (rpi-extcore MAX_BULK_METADATA_SESSIONS). A stale set larger than one
// batch used to be sent oversized, rejected, and silently abandoned by the
// bootstrap sweep: sessions expired for days, none archived, forever.
const BATCH_LIMIT = 64;
const STALE_COUNT = BATCH_LIMIT + 6;
const DAY = 86_400_000;

test("a stale set above the batch ceiling archives in chunks", async ({
  page,
}) => {
  const batchBodies: { sessionIds: string[] }[] = [];
  const rejectedBodies: { sessionIds: string[] }[] = [];
  const archived = new Set<string>();
  const staleAt = Date.now() - 20 * DAY;
  const sessionIds = Array.from(
    { length: STALE_COUNT },
    (_, index) => `stale-${index + 1}`,
  );

  await page.route("**/api/v1/**", async (route: Route) => {
    const request = route.request();
    const path = new URL(request.url()).pathname;

    if (path === "/api/v1/auth" && request.method() === "GET") {
      return route.fulfill({ json: { required: false, authenticated: true } });
    }
    if (path === "/api/v1/capabilities") {
      return route.fulfill({
        json: {
          supportedActions: ["session_bulk_metadata"],
          limits: { bulkMetadataSessionLimit: BATCH_LIMIT },
        },
      });
    }
    if (path === "/api/v1/sessions" && request.method() === "GET") {
      return route.fulfill({
        json: {
          sessions: sessionIds.map((sessionId) => ({
            sessionId,
            projectId: "project-a",
            title: `Stale ${sessionId}`,
            status: "ready",
            archived: archived.has(sessionId),
            deleting: false,
            updatedAt: staleAt,
            lastTurnEndedAt: staleAt,
          })),
        },
      });
    }
    if (path === "/api/v1/sessions/metadata/batch") {
      const body = request.postDataJSON() as { sessionIds: string[] };
      if (body.sessionIds.length > BATCH_LIMIT) {
        rejectedBodies.push(body);
        // Mirror the service: an oversized batch is rejected whole.
        return route.fulfill({
          status: 400,
          contentType: "application/json",
          json: {
            error: "Too many sessions in one metadata request",
            code: "bulk_metadata_limit",
          },
        });
      }
      batchBodies.push(body);
      for (const id of body.sessionIds) archived.add(id);
      return route.fulfill({
        json: {
          updated: body.sessionIds,
          updatedSessions: body.sessionIds.map((sessionId) => ({
            sessionId,
            pinned: false,
            archived: true,
            tags: [],
          })),
          skipped: [],
        },
      });
    }
    return route.fulfill({ status: 404, json: { error: "unexpected route" } });
  });

  await page.goto("/");
  await page.waitForLoadState("networkidle");

  // Chunked, never oversized: the ceiling splits the sweep into
  // ceil(70 / 64) = 2 requests.
  expect(rejectedBodies).toEqual([]);
  expect(batchBodies.length).toBe(2);
  for (const body of batchBodies) {
    expect(body.sessionIds.length).toBeLessThanOrEqual(BATCH_LIMIT);
  }
  const archivedNow = batchBodies.flatMap((body) => body.sessionIds);
  expect(archivedNow.sort()).toEqual([...sessionIds].sort());
});
