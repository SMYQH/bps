import { test, expect } from "vitest";
import { total, buckets } from "./metrics";
test("unknown_usage_is_not_zero", () => {
  expect(total([null, null])).toBeNull();
  expect(total([null, 0, 2])).toBe(2);
});
test("rolling minutes use exact boundaries", () => {
  const b = buckets(
    [
      [0, 1, 20],
      [1, 2, 180],
      [2, 1, 40],
    ],
    120000,
    2,
  );
  expect(buckets([[1, 2, 181]], 120000, 2, true)).toEqual([91, 0]);
  expect(b).toEqual([2, 1]);
});
