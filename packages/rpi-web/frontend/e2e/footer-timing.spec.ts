import { expect, test } from "@playwright/test";
import {
  EMPTY_FOOTER_TIMING,
  EMPTY_FOOTER_TIMING_CLOCK,
  footerTimingStorageKey,
  formatFooterTokensPerSecond,
  formatFooterTtft,
  readFooterTiming,
  reduceFooterTiming,
  writeFooterTiming,
} from "../src/footerTiming";

// Pure reducer behind the footer TTFT and TBT readouts. The clock measures
// from the native event stream's arrival on the page: agent_start → first
// assistant message_start is TTFT, and usage output / (message_end −
// message_start) is the generation rate.

test("TTFT runs from agent_start to the first assistant chunk", () => {
  let clock = reduceFooterTiming(EMPTY_FOOTER_TIMING_CLOCK, {
    type: "agent_start",
    at: 1_000,
  });
  expect(clock.ttftMs).toBeNull();
  expect(clock.tokensPerSecond).toBeNull();
  // A user message_start is not the model's first token.
  clock = reduceFooterTiming(clock, {
    type: "message_start",
    at: 1_050,
    role: "user",
  });
  expect(clock.ttftMs).toBeNull();
  clock = reduceFooterTiming(clock, {
    type: "message_start",
    at: 1_420,
    role: "assistant",
  });
  expect(clock.ttftMs).toBe(420);
  expect(clock.tokensPerSecond).toBeNull();
  // Only the first chunk of the run latches TTFT.
  clock = reduceFooterTiming(clock, {
    type: "message_start",
    at: 9_999,
    role: "assistant",
  });
  expect(clock.ttftMs).toBe(420);
});

test("TBT is output tokens over the streamed time, excluding TTFT", () => {
  let clock = reduceFooterTiming(EMPTY_FOOTER_TIMING_CLOCK, {
    type: "operation_accepted",
    at: 0,
  });
  clock = reduceFooterTiming(clock, {
    type: "message_start",
    at: 3_000,
    role: "assistant",
  });
  clock = reduceFooterTiming(clock, {
    type: "message_end",
    at: 8_000,
    role: "assistant",
    outputTokens: 250,
  });
  // 250 tokens in 5 s of streaming, not in the 8 s since the run started.
  expect(clock.tokensPerSecond).toBe(50);
  expect(clock.ttftMs).toBe(3_000);
  // The request is closed so the next one measures its own rate.
  expect(clock.firstChunkAt).toBeNull();
});

test("tool rounds keep the run open and re-anchor the rate per request", () => {
  let clock = reduceFooterTiming(EMPTY_FOOTER_TIMING_CLOCK, {
    type: "agent_start",
    at: 10_000,
  });
  // Round 1: tool call, tiny output, 2 s of streaming.
  clock = reduceFooterTiming(clock, {
    type: "message_start",
    at: 10_500,
    role: "assistant",
  });
  clock = reduceFooterTiming(clock, {
    type: "message_end",
    at: 12_500,
    role: "assistant",
    outputTokens: 40,
  });
  expect(clock.ttftMs).toBe(500);
  expect(clock.tokensPerSecond).toBe(20);
  // Round 2 after the tool ran: a fresh first chunk re-anchors the rate.
  clock = reduceFooterTiming(clock, {
    type: "message_start",
    at: 15_000,
    role: "assistant",
  });
  // TTFT stays the run's first-token wait. A later request has no visible
  // dispatch frame (the web stream has no before_provider_request), so its
  // first chunk cannot be separated from the tool round that preceded it.
  expect(clock.ttftMs).toBe(500);
  expect(clock.tokensPerSecond).toBe(20);
  clock = reduceFooterTiming(clock, {
    type: "message_end",
    at: 16_000,
    role: "assistant",
    outputTokens: 120,
  });
  expect(clock.tokensPerSecond).toBe(120);
  // The run settles: the last readouts are kept until a later run streams.
  clock = reduceFooterTiming(clock, { type: "agent_settled", at: 16_100 });
  expect(clock.runStartedAt).toBeNull();
  expect(clock.ttftMs).toBe(500);
  expect(clock.tokensPerSecond).toBe(120);
  clock = reduceFooterTiming(clock, { type: "agent_start", at: 20_000 });
  // Starting a new run keeps the last readouts until its own first chunk arrives.
  expect(clock.ttftMs).toBe(500);
  expect(clock.tokensPerSecond).toBe(120);
  clock = reduceFooterTiming(clock, {
    type: "message_start",
    at: 20_400,
    role: "assistant",
  });
  expect(clock.ttftMs).toBe(400);
  expect(clock.tokensPerSecond).toBe(120);
  clock = reduceFooterTiming(clock, {
    type: "message_end",
    at: 21_000,
    role: "assistant",
    outputTokens: 180,
  });
  expect(clock.tokensPerSecond).toBe(300);
});

const memoryStorage = () => {
  const values = new Map<string, string>();
  return {
    getItem: (key: string) => values.get(key) ?? null,
    setItem: (key: string, value: string) => {
      values.set(key, value);
    },
    removeItem: (key: string) => {
      values.delete(key);
    },
  };
};

function withStorage<T>(fn: () => T): T {
  const previous = globalThis.localStorage;
  Object.defineProperty(globalThis, "localStorage", {
    configurable: true,
    value: memoryStorage(),
  });
  try {
    return fn();
  } finally {
    Object.defineProperty(globalThis, "localStorage", {
      configurable: true,
      value: previous,
    });
  }
}

test("each session keeps its own measurement and a new session starts empty", () => {
  withStorage(() => {
    let clock = reduceFooterTiming(EMPTY_FOOTER_TIMING_CLOCK, {
      type: "agent_start",
      at: 1_000,
    });
    clock = reduceFooterTiming(clock, {
      type: "message_start",
      at: 1_420,
      role: "assistant",
    });
    clock = reduceFooterTiming(clock, {
      type: "message_end",
      at: 2_420,
      role: "assistant",
      outputTokens: 100,
    });
    expect(clock.ttftMs).toBe(420);
    expect(clock.tokensPerSecond).toBe(100);
    writeFooterTiming("session-a", clock);
    // The same session keeps its readouts after settlement and reload.
    const restored = reduceFooterTiming(readFooterTiming("session-a"), {
      type: "agent_settled",
      at: 2_500,
    });
    expect(restored.ttftMs).toBe(420);
    expect(restored.tokensPerSecond).toBe(100);
    expect(readFooterTiming("session-a")).toEqual({
      ttftMs: 420,
      tokensPerSecond: 100,
    });
    // Another session never reads session-a's value: switching to a session
    // without a measurement clears the readouts.
    expect(readFooterTiming("session-b")).toEqual(EMPTY_FOOTER_TIMING);

    // A new run that produces no tokens (stop, abort, or failure) leaves the
    // last computed result intact.
    let silent = reduceFooterTiming(restored, {
      type: "agent_start",
      at: 3_000,
    });
    silent = reduceFooterTiming(silent, { type: "agent_settled", at: 3_500 });
    expect(silent.ttftMs).toBe(420);
    expect(silent.tokensPerSecond).toBe(100);
    expect(readFooterTiming("session-a")).toEqual({
      ttftMs: 420,
      tokensPerSecond: 100,
    });

    // A later streamed run replaces the stored value with its own result.
    let next = reduceFooterTiming(silent, {
      type: "agent_start",
      at: 4_000,
    });
    next = reduceFooterTiming(next, {
      type: "message_start",
      at: 4_300,
      role: "assistant",
    });
    next = reduceFooterTiming(next, {
      type: "message_end",
      at: 5_300,
      role: "assistant",
      outputTokens: 200,
    });
    writeFooterTiming("session-a", next);
    expect(readFooterTiming("session-a")).toEqual({
      ttftMs: 300,
      tokensPerSecond: 200,
    });
    // Sessions stay isolated in both directions.
    writeFooterTiming("session-b", {
      ttftMs: 900,
      tokensPerSecond: 40,
    });
    expect(readFooterTiming("session-a")).toEqual({
      ttftMs: 300,
      tokensPerSecond: 200,
    });
    expect(readFooterTiming("session-b")).toEqual({
      ttftMs: 900,
      tokensPerSecond: 40,
    });
  });
});

test("stored timing rejects malformed values and stores no run anchors", () => {
  withStorage(() => {
    expect(readFooterTiming("session-a")).toEqual(EMPTY_FOOTER_TIMING);
    localStorage.setItem(
      footerTimingStorageKey("session-a"),
      JSON.stringify({
        ttftMs: 420,
        tokensPerSecond: 100,
        runStartedAt: 1_000,
        firstChunkAt: 1_420,
      }),
    );
    expect(readFooterTiming("session-a")).toEqual({
      ttftMs: 420,
      tokensPerSecond: 100,
    });
    writeFooterTiming("session-a", readFooterTiming("session-a"));
    expect(localStorage.getItem(footerTimingStorageKey("session-a"))).toBe(
      '{"ttftMs":420,"tokensPerSecond":100}',
    );
    for (const raw of [
      "null",
      "[]",
      "{}",
      '{"ttftMs":-1,"tokensPerSecond":"fast"}',
      '{"ttftMs":1e309,"tokensPerSecond":null}',
      "not json",
    ]) {
      localStorage.setItem(footerTimingStorageKey("session-a"), raw);
      expect(readFooterTiming("session-a")).toEqual(EMPTY_FOOTER_TIMING);
    }
    writeFooterTiming("session-a", EMPTY_FOOTER_TIMING);
    expect(
      localStorage.getItem(footerTimingStorageKey("session-a")),
    ).toBeNull();
    // Without a session id nothing is stored or read.
    writeFooterTiming("", { ttftMs: 1, tokensPerSecond: 1 });
    expect(readFooterTiming("")).toEqual(EMPTY_FOOTER_TIMING);
  });
});

test("a single token result keeps TTFT and stores no rate", () => {
  withStorage(() => {
    let clock = reduceFooterTiming(EMPTY_FOOTER_TIMING_CLOCK, {
      type: "agent_start",
      at: 0,
    });
    clock = reduceFooterTiming(clock, {
      type: "message_start",
      at: 700,
      role: "assistant",
    });
    clock = reduceFooterTiming(clock, {
      type: "message_end",
      at: 700,
      role: "assistant",
      outputTokens: 1,
    });
    writeFooterTiming("session-a", clock);
    expect(readFooterTiming("session-a")).toEqual({
      ttftMs: 700,
      tokensPerSecond: null,
    });
  });
});

test("frames without timing, or before a run, cannot invent a measurement", () => {
  const untouched = reduceFooterTiming(EMPTY_FOOTER_TIMING_CLOCK, {
    type: "message_start",
    at: 5_000,
    role: "assistant",
  });
  expect(untouched).toBe(EMPTY_FOOTER_TIMING_CLOCK);
  let clock = reduceFooterTiming(EMPTY_FOOTER_TIMING_CLOCK, {
    type: "agent_start",
    at: 0,
  });
  // Unrelated native frames are forwarded but ignored, same object back.
  expect(reduceFooterTiming(clock, { type: "turn_start", at: 1 })).toBe(clock);
  expect(reduceFooterTiming(clock, { type: "tool_execution_end", at: 1 })).toBe(
    clock,
  );
  // A non-assistant message_end does not close the request.
  expect(
    reduceFooterTiming(clock, {
      type: "message_end",
      at: 2,
      role: "compactionSummary",
      outputTokens: 99,
    }),
  ).toBe(clock);
  // A second agent_start during the run does not restart the clock.
  expect(reduceFooterTiming(clock, { type: "agent_start", at: 3 })).toBe(clock);
  // message_end without a latched first chunk (missed start) is dropped.
  expect(
    reduceFooterTiming(clock, {
      type: "message_end",
      at: 4,
      role: "assistant",
      outputTokens: 10,
    }),
  ).toBe(clock);
  // Auto-compaction is a host model call, not the prompt's first token.
  expect(
    reduceFooterTiming(EMPTY_FOOTER_TIMING_CLOCK, {
      type: "operation_accepted",
      command: "compact",
      at: 5,
    }),
  ).toBe(EMPTY_FOOTER_TIMING_CLOCK);
});

test("zero or missing usage yields no rate instead of infinity", () => {
  let clock = reduceFooterTiming(EMPTY_FOOTER_TIMING_CLOCK, {
    type: "agent_start",
    at: 0,
  });
  clock = reduceFooterTiming(clock, {
    type: "message_start",
    at: 100,
    role: "assistant",
  });
  clock = reduceFooterTiming(clock, {
    type: "message_end",
    at: 1_100,
    role: "assistant",
    outputTokens: null,
  });
  expect(clock.tokensPerSecond).toBeNull();
  clock = reduceFooterTiming(clock, {
    type: "message_start",
    at: 2_000,
    role: "assistant",
  });
  clock = reduceFooterTiming(clock, {
    type: "message_end",
    at: 3_000,
    role: "assistant",
    outputTokens: 0,
  });
  expect(clock.tokensPerSecond).toBeNull();
  // Same-millisecond start and end cannot divide by zero.
  clock = reduceFooterTiming(clock, {
    type: "message_start",
    at: 5_000,
    role: "assistant",
  });
  clock = reduceFooterTiming(clock, {
    type: "message_end",
    at: 5_000,
    role: "assistant",
    outputTokens: 12,
  });
  expect(clock.tokensPerSecond).toBeNull();
  // A clock that moves backwards never produces a negative TTFT.
  clock = reduceFooterTiming(EMPTY_FOOTER_TIMING_CLOCK, {
    type: "agent_start",
    at: 9_000,
  });
  clock = reduceFooterTiming(clock, {
    type: "message_start",
    at: 8_000,
    role: "assistant",
  });
  expect(clock.ttftMs).toBe(0);
});

test("formatting keeps the footer strip narrow", () => {
  expect(formatFooterTtft(null)).toBe("—");
  expect(formatFooterTtft(Number.NaN)).toBe("—");
  expect(formatFooterTtft(420)).toBe("420ms");
  expect(formatFooterTtft(999)).toBe("999ms");
  expect(formatFooterTtft(1_420)).toBe("1.4s");
  expect(formatFooterTtft(9_960)).toBe("10.0s");
  expect(formatFooterTtft(75_400)).toBe("1m15s");
  expect(formatFooterTokensPerSecond(null)).toBe("—");
  expect(formatFooterTokensPerSecond(Number.POSITIVE_INFINITY)).toBe("—");
  expect(formatFooterTokensPerSecond(4.25)).toBe("4.3t/s");
  expect(formatFooterTokensPerSecond(52.6)).toBe("53t/s");
  expect(formatFooterTokensPerSecond(1_520)).toBe("1.5kt/s");
});
