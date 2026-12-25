import { test, expect } from "vitest";
import { total, buckets, cacheRate, uncached, costUSD } from "./metrics";
test("uncached input requires a reported cache count", () => {
  expect(uncached(11, 8)).toBe(3);
  expect(uncached(11, 0)).toBe(11);
  expect(uncached(11, 11)).toBe(0);
  expect(uncached(11, null)).toBeNull();
  expect(uncached(null, 0)).toBeNull();
  expect(uncached(10, 11)).toBeNull();
});
test("USD distinguishes small, zero, partial and unknown estimates", () => {
  expect(costUSD(1, 1, 1)).toBe("$0.00000001");
  expect(costUSD(0, 1, 1)).toBe("$0.00");
  expect(costUSD(123456000000, 1, 2)).toBe("$1,234.56*");
  expect(costUSD(null, 0, 1)).toBe("—");
});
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

test("total never returns an unsafe integer across groups", () => {
  expect(total([4896262715160000, 4896262715160000])).toBeNull();
});
