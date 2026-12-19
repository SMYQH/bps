export function total(values: (number | null)[]) {
  const known = values.filter((v): v is number => v != null);
  return known.length ? known.reduce((a, b) => a + b, 0) : null;
}
export function buckets(times: number[], now: number, count: number) {
  const values = Array<number>(count).fill(0);
  for (const time of times) {
    const i = count - 1 - Math.floor(now / 60000) + Math.floor(time / 60000);
    if (i >= 0 && i < count) values[i]++;
  }
  return values;
}
