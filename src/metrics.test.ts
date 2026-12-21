import { test, expect } from "vitest";
import { total, buckets, cacheRate } from "./metrics";
test("cache rate distinguishes missing counts, zero inputs and misses", () => {
  expect(cacheRate(null, 100)).toBe("—");
  expect(cacheRate(0, 0)).toBe("—");
  expect(cacheRate(0, 100)).toBe("0%");
  expect(cacheRate(8, 11)).toBe("72.7%");
  expect(cacheRate(100, 100)).toBe("100%");
});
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
