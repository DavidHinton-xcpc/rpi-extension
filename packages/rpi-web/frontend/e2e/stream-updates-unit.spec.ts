import { expect, test } from "@playwright/test";
import { createUpdateScheduler } from "../src/streamUpdates";

// Streamed assistant updates arrive once per token, and every frame carries
// the whole accumulated message. Applying each one re-projects the transcript
// and re-renders every row, so the scheduler keeps the newest frame per
// assistant message and applies the queue once per animation frame.

type Event = { type: string; text: string };

function harness(active = "session-a") {
  let session = active;
  const applied: Array<[string, number]> = [];
  const scheduled: Array<() => void> = [];
  const cancelled: number[] = [];
  let handle = 0;
  const scheduler = createUpdateScheduler<Event>({
    activeSessionId: () => session,
    apply: (event, seq) => applied.push([event.text, seq]),
    schedule: (callback) => {
      scheduled.push(callback);
      return ++handle;
    },
    cancel: (value) => cancelled.push(value),
  });
  return {
    scheduler,
    applied,
    scheduled,
    cancelled,
    switchTo(next: string) {
      session = next;
    },
    /** Run the pending animation frame, if any. */
    frame() {
      const pending = scheduled.shift();
      pending?.();
    },
  };
}

test("a burst of frames applies once, with the newest frame per message", () => {
  const h = harness();
  h.scheduler.queue("prefix-1", { type: "message_update", text: "a" }, 1);
  h.scheduler.queue("prefix-1", { type: "message_update", text: "ab" }, 2);
  h.scheduler.queue("prefix-1", { type: "message_update", text: "abc" }, 3);
  // One animation frame is scheduled for the whole burst.
  expect(h.scheduled).toHaveLength(1);
  expect(h.applied).toEqual([]);
  h.frame();
  // Only the newest frame is applied, and it runs once.
  expect(h.applied).toEqual([["abc", 3]]);
  expect(h.scheduled).toHaveLength(0);
});

test("two assistant messages in one frame keep their own newest frame", () => {
  const h = harness();
  h.scheduler.queue("prefix-1", { type: "message_update", text: "first" }, 1);
  h.scheduler.queue("prefix-2", { type: "message_update", text: "second" }, 2);
  h.frame();
  expect(h.applied).toEqual([
    ["first", 1],
    ["second", 2],
  ]);
});

test("a flush applies the queue immediately, preserving native order", () => {
  const h = harness();
  h.scheduler.queue("prefix-1", { type: "message_update", text: "a" }, 1);
  h.scheduler.queue("prefix-1", { type: "message_update", text: "ab" }, 2);
  h.scheduler.flush();
  // The pending frame was cancelled, so nothing applies twice.
  expect(h.cancelled).toHaveLength(1);
  expect(h.applied).toEqual([["ab", 2]]);
  h.frame();
  expect(h.applied).toEqual([["ab", 2]]);
});

test("a frame queued before navigation does not paint into the new session", () => {
  const h = harness("session-a");
  h.scheduler.queue("prefix-1", { type: "message_update", text: "old" }, 1);
  h.switchTo("session-b");
  h.frame();
  expect(h.applied).toEqual([]);
});

test("discard drops queued frames and cancels the pending frame", () => {
  const h = harness();
  h.scheduler.queue("prefix-1", { type: "message_update", text: "a" }, 1);
  h.scheduler.discard();
  expect(h.cancelled).toEqual([1]);
  h.frame();
  expect(h.applied).toEqual([]);
});

test("queueing after a flush schedules a new frame", () => {
  const h = harness();
  h.scheduler.queue("prefix-1", { type: "message_update", text: "a" }, 1);
  h.frame();
  h.scheduler.queue("prefix-1", { type: "message_update", text: "ab" }, 2);
  expect(h.scheduled).toHaveLength(1);
  h.frame();
  expect(h.applied).toEqual([
    ["a", 1],
    ["ab", 2],
  ]);
});
