import { expect, test } from "@playwright/test";
import {
  armMonitor,
  armPayload,
  disarmMonitor,
  isFailedSettlementOutcome,
  listenToMonitor,
  monitorOpenRequest,
  monitorSettlement,
  monitorShellAvailable,
  settlementIsNew,
} from "../src/monitorBridge";

type Shell = { arm: (payload: string) => void; disarm: () => void };

/** A minimal stand-in for `window`: just enough EventTarget for the tests. */
const fakeWindow = Object.assign(new EventTarget(), {
  RpiMonitor: undefined as Shell | undefined,
}) as EventTarget & { RpiMonitor?: Shell };
(globalThis as unknown as { window: typeof fakeWindow }).window = fakeWindow;

function installShell(): { calls: string[]; disarmed: number } & Shell {
  const shell = {
    calls: [] as string[],
    disarmed: 0,
    arm(payload: string) {
      shell.calls.push(payload);
    },
    disarm() {
      shell.disarmed++;
    },
  };
  fakeWindow.RpiMonitor = shell;
  return shell;
}

test("the shell is optional: a plain browser tab never arms or throws", () => {
  delete fakeWindow.RpiMonitor;
  expect(monitorShellAvailable()).toBe(false);
  expect(() =>
    armMonitor({ sessionId: "s", after: 3, title: "t" }),
  ).not.toThrow();
  expect(() => disarmMonitor()).not.toThrow();
  installShell();
  expect(monitorShellAvailable()).toBe(true);
});

test("arming sends a bounded payload with the page's cursor", () => {
  const shell = installShell();
  armMonitor({ sessionId: "abc", after: 41.9, title: "x".repeat(300) });
  expect(shell.calls).toHaveLength(1);
  const payload = JSON.parse(shell.calls[0]);
  expect(payload.sessionId).toBe("abc");
  expect(payload.after).toBe(41);
  expect(payload.title).toHaveLength(160);
  expect(armPayload({ sessionId: "abc", after: -5, title: "t" })).toBe(
    JSON.stringify({ sessionId: "abc", after: 0, title: "t" }),
  );
});

test("disarming reaches the shell", () => {
  const shell = installShell();
  disarmMonitor();
  disarmMonitor();
  expect(shell.disarmed).toBe(2);
});

test("a broken shell cannot break the page", () => {
  fakeWindow.RpiMonitor = {
    arm() {
      throw new Error("bridge went away");
    },
    disarm() {
      throw new Error("bridge went away");
    },
  };
  expect(() =>
    armMonitor({ sessionId: "abc", after: 0, title: "" }),
  ).not.toThrow();
  expect(() => disarmMonitor()).not.toThrow();
});

test("settlement details are validated, not coerced", () => {
  expect(monitorSettlement(null)).toBeNull();
  expect(monitorSettlement("x")).toBeNull();
  expect(monitorSettlement({})).toBeNull();
  expect(monitorSettlement({ sessionId: "", outcome: "completed" })).toBeNull();
  expect(monitorSettlement({ sessionId: "s", outcome: 7 })).toBeNull();
  expect(
    monitorSettlement({ sessionId: "s", outcome: "completed", seq: -1 }),
  ).toEqual({
    sessionId: "s",
    outcome: "completed",
    seq: null,
  });
  expect(
    monitorSettlement({ sessionId: "s", outcome: "failed", seq: 12 }),
  ).toEqual({ sessionId: "s", outcome: "failed", seq: 12 });
});

test("open-session details are validated against a conservative id", () => {
  expect(monitorOpenRequest({ sessionId: "0a228e00-4c39_1" })).toBe(
    "0a228e00-4c39_1",
  );
  for (const bad of [
    null,
    "x",
    {},
    { sessionId: "" },
    { sessionId: "a b" },
    { sessionId: "x".repeat(129) },
  ])
    expect(monitorOpenRequest(bad)).toBeNull();
});

test("a settlement the page already applied is not reported twice", () => {
  const seen = new Set<string>();
  const observed = { sessionId: "s", outcome: "completed", seq: 10 };
  expect(settlementIsNew(observed, 9, seen)).toBe(true);
  expect(settlementIsNew(observed, 9, seen)).toBe(false);
  expect(settlementIsNew({ ...observed, seq: 4 }, 9, seen)).toBe(false);
  // Without a sequence on either side, only the identity key can dedupe.
  expect(settlementIsNew({ ...observed, seq: null }, null, new Set())).toBe(
    true,
  );
});

test("failed outcomes match the page's own failure list", () => {
  for (const outcome of [
    "failed",
    "error",
    "interrupted",
    "aborted",
    "stopped",
  ])
    expect(isFailedSettlementOutcome(outcome)).toBe(true);
  for (const outcome of ["completed", "settled", "compacted"])
    expect(isFailedSettlementOutcome(outcome)).toBe(false);
});

test("shell events are routed and unsubscribed", () => {
  const settlements: unknown[] = [];
  const opened: string[] = [];
  const stop = listenToMonitor(
    (value) => settlements.push(value),
    (value) => opened.push(value),
    fakeWindow,
  );
  const fire = (type: string, detail: unknown) =>
    fakeWindow.dispatchEvent(new CustomEvent(type, { detail }));
  fire("rpi:monitor", { sessionId: "s", outcome: "failed", seq: 3 });
  fire("rpi:monitor", { bogus: true });
  fire("rpi:open-session", { sessionId: "abc" });
  fire("rpi:open-session", { sessionId: "not allowed" });
  stop();
  fire("rpi:monitor", { sessionId: "s", outcome: "completed" });
  fire("rpi:open-session", { sessionId: "later" });
  expect(settlements).toEqual([{ sessionId: "s", outcome: "failed", seq: 3 }]);
  expect(opened).toEqual(["abc"]);
});
