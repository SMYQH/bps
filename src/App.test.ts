import { test, expect } from "vitest";
import { locale } from "./i18n";
test("locale_override", () => {
  expect(locale("en", "zh-CN")).toBe("en");
  expect(locale("system", "zh-CN")).toBe("zh");
  expect(locale("system", "de-DE")).toBe("en");
});
