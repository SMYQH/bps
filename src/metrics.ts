export function total(values: (number | null)[]) {
  const known = values.filter((v): v is number => v != null);
  return known.length ? known.reduce((a, b) => a + b, 0) : null;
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
