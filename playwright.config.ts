import { defineConfig } from "@playwright/test";

export default defineConfig({
  testDir: "tests/ui",
  testMatch: "**/*.pw.ts",
  outputDir: "target/ui-tests",
  workers: 3,
  fullyParallel: true,
  timeout: 20000,
  use: {
    baseURL: "http://127.0.0.1:1441",
    viewport: { width: 1150, height: 770 },
    screenshot: "only-on-failure",
    actionTimeout: 4000,
  },
  webServer: {
    command: process.env.UI_PREVIEW
      ? "pnpm exec vite preview --host 127.0.0.1 --port 1441 --strictPort"
      : "pnpm exec vite --host 127.0.0.1 --port 1441 --strictPort",
    url: "http://127.0.0.1:1441",
  },
});
