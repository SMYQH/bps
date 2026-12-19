import { test, expect } from "vitest";
import { total, buckets } from "./metrics";
test("unknown_usage_is_not_zero", () => {
  expect(total([null, null])).toBeNull();
  expect(total([null, 0, 2])).toBe(2);
});
test("rolling minutes use exact boundaries", () => {
  const b = buckets([1, 60000, 119999, 120000], 120000, 2);
  expect(b).toEqual([2, 1]);
});
