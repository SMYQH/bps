export function locale(preference: string, system: string) {
  return preference === "system"
    ? system.startsWith("zh")
      ? "zh"
      : "en"
    : preference;
}
