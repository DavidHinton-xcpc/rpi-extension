import { expect, test } from "@playwright/test";
import { BoundedSet } from "../src/boundedSet";

// The page keeps in-memory dedupe sets for settlements and connection errors.
// Those sets grew one string per event for the life of the tab; the bounded
// version forgets the oldest entry instead.

test("a bounded set keeps at most its limit and forgets the oldest entry", () => {
  const set = new BoundedSet<string>(3);
  set.add("a").add("b").add("c");
  expect(set.size).toBe(3);
  expect(set.has("a")).toBe(true);
  set.add("d");
  // The oldest entry is evicted, the newest three stay.
  expect(set.size).toBe(3);
  expect(set.has("a")).toBe(false);
  expect(set.has("b")).toBe(true);
  expect(set.has("d")).toBe(true);
});

test("re-adding a known value does not evict anything", () => {
  const set = new BoundedSet<string>(2);
  set.add("a").add("b");
  set.add("a");
  expect(set.size).toBe(2);
  expect(set.has("a")).toBe(true);
  expect(set.has("b")).toBe(true);
});

test("clear empties the set and it keeps working afterwards", () => {
  const set = new BoundedSet<string>(2);
  set.add("a").add("b").add("c");
  set.clear();
  expect(set.size).toBe(0);
  expect(set.has("c")).toBe(false);
  set.add("d");
  expect(set.has("d")).toBe(true);
  expect(set.size).toBe(1);
});

test("a non-positive limit is rejected instead of silently unbounded", () => {
  expect(() => new BoundedSet<string>(0)).toThrow(RangeError);
  expect(() => new BoundedSet<string>(-1)).toThrow(RangeError);
});
