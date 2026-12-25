export function uncached(input: number | null, cached: number | null) {
  if (input == null || cached == null || cached < 0 || cached > input)
    return null;
  return input - cached;
}

const usd = new Intl.NumberFormat("en-US", {
  style: "currency",
  currency: "USD",
  maximumFractionDigits: 8,
});

export function costUSD(
  microcents: number | null,
  priced: number,
  count: number,
) {
  if (microcents == null) return "—";
  return usd.format(microcents / 100_000_000) + (priced < count ? "*" : "");
}

export function cacheRate(cached: number | null, input: number | null) {
  if (cached == null || input == null || input <= 0) return "—";
  return Math.round((cached / input) * 1000) / 10 + "%";
}
export function total(values: (number | null)[]) {
  const known = values.filter((v): v is number => v != null);
  const sum = known.reduce((a, b) => a + b, 0);
  return known.length && Number.isSafeInteger(sum) ? sum : null;
}
export type Minute = [number, number, number];
export function buckets(
  minutes: Minute[],
  now: number,
  count: number,
  duration = false,
) {
  const values = Array<number>(count).fill(0);
  for (const [minute, requests, ms] of minutes) {
    const i = count - 1 - Math.floor(now / 60000) + minute;
    if (i >= 0 && i < count)
      values[i] = duration && requests ? Math.round(ms / requests) : requests;
  }
  return values;
}
