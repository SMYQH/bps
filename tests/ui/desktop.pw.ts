import { test, expect } from "@playwright/test";
import { button, calls, desktop, openPage, pages, zh } from "./desktop";

for (const narrow of [false, true]) {
  for (const language of ["zh", "en"]) {
    for (const [i, name] of (language === "zh" ? zh : pages).entries()) {
      test(
        name + (narrow ? " · compact dark" : " · desktop light"),
        async ({ page }) => {
          const errors: string[] = [];
          page.on("pageerror", (e) => errors.push(e.message));
          if (narrow) await page.setViewportSize({ width: 840, height: 580 });
          await page.emulateMedia({
            colorScheme: narrow ? "dark" : "light",
            reducedMotion: "reduce",
          });
          await desktop(page, { language, stress: narrow });
          await openPage(page, name);
          await expect(page.locator("nav [aria-current]")).toHaveText(name);
          await expect(
            page.locator("main section:visible").first(),
          ).toBeVisible();
          await page.evaluate(() => document.fonts.ready);
          if (i === 0)
            await expect(page.locator(".stat b").first()).toHaveText("105");
          if (i === 2) await expect(page.locator("tbody tr")).toHaveCount(100);
          if (i === 3) await expect(page.locator("tbody tr")).toHaveCount(2);
          const overflow = await page
            .locator("main,aside,article,section:visible")
            .evaluateAll((els) =>
              els
                .filter((el) => el.scrollWidth > el.clientWidth + 1)
                .map((el) => el.tagName + " " + el.className),
            );
          expect(overflow).toEqual([]);
          expect(errors).toEqual([]);
          if (process.env.UI_CAPTURE)
            await page.screenshot({
              path:
                "target/" +
                process.env.UI_CAPTURE +
                "-" +
                language +
                "-" +
                (narrow ? "compact" : "wide") +
                "-" +
                i +
                ".png",
            });
        },
      );
    }
  }
}
test("dashboard uses aggregated counts and updates chart range", async ({
  page,
}) => {
  await desktop(page);
  await expect(page.locator(".stat b").first()).toHaveText("105");
  await page.getByLabel("Time range").selectOption("15");
  await button(page, "Duration (ms)").click();
  await expect(button(page, "Duration (ms)")).toHaveAttribute(
    "aria-pressed",
    "true",
  );
  await expect(page.locator(".chart rect")).toHaveCount(15);
  await button(page, "View all").click();
  await expect(page.locator("h1")).toHaveText("Request logs");
});
test("request logs separate parameters, highlight JSON and preserve the original", async ({
  page,
}) => {
  await desktop(page);
  await openPage(page, "Request logs");
  await button(page, "HTTP 401 token_revoked · Details").click();
  const dialog = page.getByRole("dialog");
  await expect(dialog).toBeVisible();
  const params = dialog.getByRole("group", { name: "Request parameters" });
  await expect(params).toContainText("gpt-6.2-sol");
  await expect(params).toContainText("Research");
  await expect(params).not.toContainText("private");
  const json = dialog.getByRole("group", { name: "JSON content" });
  await expect(json).not.toContainText("HTTP 401");
  await expect(dialog.getByText("HTTP 401", { exact: true })).toBeVisible();
  await expect(json.locator(".json-key").first()).toHaveText('"error"');
  await expect(json.locator(".json-string").last()).toHaveText(
    '"private <b>secret</b>"',
  );
  await expect(json.locator("b")).toHaveCount(0);
  expect(await json.textContent()).toContain('\n    "code": "token_revoked"');
  const raw =
    'HTTP 401\n{"error":{"code":"token_revoked","message":"private <b>secret</b>"}}\n';
  await page.evaluate(() => {
    Object.defineProperty(navigator, "clipboard", {
      value: {
        writeText: async (text: string) => ((window as any).copied = text),
      },
    });
  });
  await button(page, "Copy error").click();
  expect(await page.evaluate(() => (window as any).copied)).toBe(raw);
  await button(page, "Original").click();
  expect(await dialog.locator("pre").textContent()).toBe(raw);
  await dialog.getByRole("button", { name: "Close" }).click();
  await expect(dialog).toBeHidden();
});
test("success details separate request and final response and keep retry errors", async ({
  page,
}) => {
  await desktop(page);
  await openPage(page, "Request logs");
  const links = button(page, "ok · Details");
  await expect(links).toHaveCount(20);
  expect(await calls(page, "success_detail")).toHaveLength(0);
  await links.first().click();
  const dialog = page.getByRole("dialog", { name: "Request details" });
  const json = dialog.getByRole("group", { name: "JSON content" });
  await expect(
    dialog.getByRole("group", { name: "Request parameters" }),
  ).toContainText("id1");
  await expect(json.locator(".json-boolean")).toHaveText("true");
  await expect(json).not.toContainText("world");
  await button(page, "Original").click();
  await expect(dialog.locator("pre")).toHaveText(
    '{ "input": "hello", "stream": true }',
  );
  await button(page, "Final response").click();
  await expect(json.locator(".json-string").last()).toHaveText('"world"');
  await expect(json).not.toContainText("hello");
  await expect(button(page, "Upstream error")).toHaveCount(0);
  await button(page, "Close").click();
  await links.nth(1).click();
  await button(page, "Upstream error").click();
  await expect(json).toContainText("retry");
  await button(page, "Request").click();
  await expect(json).toContainText("hello");
});
test("accounts explain rejected grants and paused renewal", async ({
  page,
}) => {
  await desktop(page, {
    status: { abc123: [0, 42, true] },
    accounts: [
      {
        id: "abc123",
        label: "Work",
        enabled: true,
        weight: 1,
        expires: null,
        invalid: false,
        duplicate: false,
        refresh: "conflict",
      },
    ],
  });
  await openPage(page, "Accounts");
  await expect(
    page.getByText("Request rejected · 42 s", { exact: true }),
  ).toBeVisible();
  await expect(page.getByText(/remove duplicate credentials/i)).toBeVisible();
  await expect(page.locator(".account-card .dot.live")).toHaveCount(0);
});
test("empty dashboard links directly to account setup", async ({ page }) => {
  await desktop(page, { empty: true });
  await button(page, "Add account").click();
  await expect(button(page, "Generate link")).toBeVisible();
});
test("open access needs consent and Escape restores focus", async ({
  page,
}) => {
  await desktop(page);
  await button(page, "Start proxy").click();
  await expect(page.getByRole("alertdialog")).toHaveAccessibleName(
    "Start without an API key?",
  );
  await page.keyboard.press("Escape");
  await expect(button(page, "Start proxy")).toBeFocused();
  await button(page, "Start proxy").click();
  await button(page, "Continue").click();
  await expect(button(page, "Stop proxy")).toBeVisible();
});
test("active requests require deliberate abort", async ({ page }) => {
  await desktop(page, { running: true, active: 1 });
  await button(page, "Stop proxy").click();
  await button(page, "Cancel").click();
  expect(await calls(page, "stop_bridge")).toHaveLength(0);
  await button(page, "Stop proxy").click();
  await button(page, "Abort requests and continue").click();
  await expect(button(page, "Start proxy")).toBeVisible();
  expect(await calls(page, "stop_bridge")).toEqual([{ force: true }]);
});
for (const method of ["Device code", "Generate link"]) {
  test(
    method + " displays and copies the authorization URL without global events",
    async ({ page }) => {
      await page.setViewportSize({ width: 840, height: 580 });
      await desktop(page);
      await page.evaluate(() => {
        Object.defineProperty(navigator, "clipboard", {
          value: {
            writeText: async (text: string) => ((window as any).copied = text),
          },
        });
      });
      await openPage(page, "Accounts");
      await button(page, method).click();
      const device = method === "Device code";
      const url = device
        ? "https://example.invalid/device?client_id=test"
        : "https://example.invalid/authorize";
      const link = page.getByLabel("Sign-in link", { exact: true });
      await expect(link).toHaveValue(url);
      if (device) {
        await expect(page.getByText("CODE-123")).toBeVisible();
        await expect(page.getByLabel("Redirect URL")).toHaveCount(0);
        await button(page, "Open sign-in page").click();
        expect(await calls(page, "integration")).toContainEqual({
          action: "device",
        });
      }
      await button(page, "Copy link").click();
      expect(await page.evaluate(() => (window as any).copied)).toBe(url);
      await button(page, "Cancel").click();
      await expect(link).toHaveCount(0);
      await expect(page.getByText("CODE-123")).toHaveCount(0);
    },
  );
}
for (const method of ["Generate link", "Default browser"]) {
  test(
    method + " accepts a corrected redirect after navigation",
    async ({ page }) => {
      await desktop(page);
      await openPage(page, "Accounts");
      await button(page, method).click();
      await expect(
        page.getByLabel("Sign-in link", { exact: true }),
      ).toHaveValue("https://example.invalid/authorize");
      await openPage(page, "Dashboard");
      await openPage(page, "Accounts");
      await button(page, "Open default browser").click();
      const redirect = page.getByLabel("Redirect URL");
      await expect(redirect).toHaveAttribute("type", "password");
      await redirect.fill("invalid");
      await button(page, "Finish sign-in").click();
      await expect(redirect).toBeFocused();
      await redirect.fill("https://example.invalid/redirect");
      await button(page, "Finish sign-in").click();
      await expect(page.getByRole("status")).toContainText("Account added");
      expect(await calls(page, "open_login_link")).toHaveLength(1);
      expect(await calls(page, "login")).toEqual([
        expect.objectContaining({
          method: method === "Generate link" ? "link" : "default",
        }),
      ]);
    },
  );
}
for (const method of ["Device code", "Isolated browser"]) {
  test(method + " can be cancelled", async ({ page }) => {
    await desktop(page);
    await openPage(page, "Accounts");
    await button(page, method).click();
    if (method === "Device code")
      await expect(page.getByText("CODE-123")).toBeVisible();
    await button(page, "Cancel").click();
    await expect(button(page, method)).toBeEnabled();
    expect(await calls(page, "cancel_login")).toHaveLength(1);
    await expect(page.getByText("Account added", { exact: true })).toHaveCount(
      0,
    );
  });
}
test("copied credentials are excluded from available accounts", async ({
  page,
}) => {
  await desktop(page, {
    accounts: [
      {
        id: "abc123",
        label: "Original",
        refresh: "auto",
        enabled: true,
        invalid: false,
        duplicate: false,
        expires: null,
        weight: 1,
      },
      {
        id: "def456",
        label: "Copy",
        refresh: "auto",
        enabled: true,
        invalid: false,
        duplicate: true,
        expires: null,
        weight: 1,
      },
    ],
  });
  await expect(page.getByText("1 / 2 available")).toBeVisible();
  await openPage(page, "Accounts");
  await expect(page.getByText("Duplicate credentials")).toBeVisible();
  await expect(page.getByText(/Auto-renewal/)).toHaveCount(1);
});
test("accounts distinguish automatic and manual renewal", async ({ page }) => {
  await desktop(page, { language: "zh", running: true });
  await openPage(page, "账号");
  await expect(page.getByText(/· 自动续期/)).toBeVisible();
  await expect(page.getByText(/· 手动续期/)).toBeVisible();
});
test("disabling an account ignores incomplete drafts", async ({ page }) => {
  await desktop(page);
  await openPage(page, "Accounts");
  await page.getByLabel("Name", { exact: true }).first().fill("draft");
  await page.getByLabel("Weight").first().fill("");
  await page.getByLabel("Enabled").first().uncheck();
  expect(await calls(page, "edit_account")).toEqual([
    { id: "abc123", enabled: false },
  ]);
});
test("expired success details still show retry errors", async ({ page }) => {
  await desktop(page, { expiredDetail: true });
  await openPage(page, "Request logs");
  await button(page, "ok · Details").nth(1).click();
  await expect(
    page.getByRole("dialog", { name: "Original upstream error" }),
  ).toContainText("retry");
});
test("account weight editing preserves other fields", async ({ page }) => {
  await desktop(page);
  await openPage(page, "Accounts");
  await page.getByLabel("Weight").first().fill("8");
  await button(page, "Save").first().click();
  expect(await calls(page, "edit_account")).toEqual([
    { id: "abc123", label: "Research", weight: 8 },
  ]);
});
test("log navigation stays stable while new requests finish", async ({
  page,
}) => {
  await page.clock.setFixedTime(new Date("2026-12-19T23:59:59"));
  await desktop(page);
  await openPage(page, "Request logs");
  const rows = page.locator("tbody tr");
  await expect(rows).toHaveCount(100);
  const since = await page.evaluate(() => Date.now() - 7 * 86400000);
  await page.clock.setFixedTime(new Date("2026-12-20T00:00:01"));
  await button(page, "Next").click();
  await expect(rows).toHaveCount(5);
  expect((await calls(page, "metrics")).at(-1)).toMatchObject({
    query: { since },
  });
  await page.evaluate(() =>
    (window as unknown as { finishRequest: () => void }).finishRequest(),
  );
  await button(page, "Previous").click();
  await expect(rows).toHaveCount(100);
  await expect(rows.first()).not.toContainText("latest-model");
  await button(page, "Resume live").click();
  await expect(rows.first()).toContainText("latest-model");
  expect((await calls(page, "metrics")).at(-1)).toMatchObject({
    query: { since: since + 2000 },
  });
});
test("a pending search cannot page through the previous results", async ({
  page,
}) => {
  await desktop(page);
  await openPage(page, "Request logs");
  const next = button(page, "Next");
  await expect(next).toBeEnabled();
  await page.getByRole("searchbox").fill("archived");
  await next.evaluateAll((nodes) =>
    (nodes[0] as HTMLButtonElement | undefined)?.click(),
  );
  await expect(page.locator("tbody tr")).toHaveCount(1);
  await expect(button(page, "Resume live")).toHaveCount(0);
});
test("logs page, filter, no matches and clear", async ({ page }) => {
  await desktop(page);
  await openPage(page, "Request logs");
  await expect(page.locator("tbody tr")).toHaveCount(100);
  await button(page, "Next").click();
  await expect(page.locator("tbody tr")).toHaveCount(5);
  const search = page.getByRole("searchbox");
  await search.fill("missing");
  await expect(page.getByText("No matching requests")).toBeVisible();
  await search.fill("archived");
  await expect(page.locator("tbody tr")).toHaveCount(1);
  page.once("dialog", (d) => d.accept());
  await button(page, "Clear all").click();
  await search.fill("");
  await expect(page.getByText("No requests yet")).toBeVisible();
});
test("usage totals include every page and unknown counts", async ({ page }) => {
  await desktop(page);
  await openPage(page, "Token usage");
  await page.getByLabel("Group by").selectOption("account");
  await expect(page.locator("tbody")).toContainText("Research");
  await expect(page.locator("tbody tr").last().locator("td")).toHaveText([
    "Total",
    "105",
    "1,155",
    "336",
    "650",
    "38.1%",
    "21",
    "$0.003981*",
  ]);
});
test("early cancellation prevents dispatch", async ({ page }) => {
  await desktop(page, { running: true, delayListener: true });
  await openPage(page, "API test");
  page.on("dialog", (d) => d.accept());
  await page.getByLabel("Prompt").fill("hold");
  await button(page, "Send request").click();
  await page.waitForFunction(() => "releaseListener" in window);
  await button(page, "Cancel").click();
  await page.evaluate(() =>
    (window as unknown as { releaseListener: () => void }).releaseListener(),
  );
  await expect(button(page, "Send request")).toBeVisible();
  expect(await calls(page, "playground")).toHaveLength(0);
  expect(await calls(page, "cancel_test")).toHaveLength(0);
  await expect(page.getByLabel("Prompt")).toHaveValue("hold");
});
test("raw exchange eviction preserves chat context", async ({ page }) => {
  await desktop(page, { running: true });
  await openPage(page, "API test");
  page.on("dialog", (d) => d.accept());
  for (let i = 0; i < 22; i++) {
    await page.getByLabel("Prompt").fill("prompt " + i);
    await button(page, "Send request").click();
    await expect(button(page, "Send request")).toBeVisible();
  }
  expect((await calls(page, "playground")).at(-1)?.history).toHaveLength(21);
  await expect(button(page, "Raw request")).toHaveCount(20);
});
test("removing the selected model resets the test target", async ({ page }) => {
  await desktop(page);
  await openPage(page, "Models");
  await button(page, "Remove model").first().click();
  await button(page, "Save models").click();
  await openPage(page, "API test");
  await button(page, "Start proxy").click();
  await button(page, "Continue").click();
  await page.getByPlaceholder("Enter a prompt").fill("Hello");
  page.once("dialog", (d) => d.accept());
  await button(page, "Send request").click();
  await expect(page.getByText("Hello world", { exact: true })).toBeVisible();
  expect(await calls(page, "playground")).toEqual([
    {
      attempt: expect.any(String),
      model: "gpt-6.2-astra",
      prompt: "Hello",
      session: expect.any(String),
      history: [],
    },
  ]);
});
test("API test keeps successful turns, inspects each exchange and starts fresh", async ({
  page,
}) => {
  await desktop(page, { running: true });
  await openPage(page, "API test");
  page.on("dialog", (d) => d.accept());
  const send = async (text: string) => {
    await page.getByLabel("Prompt").fill(text);
    await button(page, "Send request").click();
    if (text === "cancel") await button(page, "Cancel").click();
    await expect(button(page, "Send request")).toBeVisible();
  };
  await send("first");
  await send("fail");
  await send("cancel");
  await openPage(page, "Dashboard");
  await openPage(page, "API test");
  await send("next");
  const turns = await calls(page, "playground");
  expect(turns[3].session).toBe(turns[0].session);
  expect(turns[3].history).toEqual([
    { user: "first", assistant: "Hello world" },
  ]);
  const dialog = page.getByRole("dialog");
  await button(page, "Raw request").first().click();
  const params = dialog.getByRole("group", { name: "Request parameters" });
  await expect(params).toContainText("POST /v1/responses HTTP/1.1");
  await expect(params).toContainText("content-type: application/json");
  await expect(params).not.toContainText("first");
  const body = dialog.getByRole("group", { name: "JSON content" });
  await expect(body).toContainText("first");
  await expect(body.locator(".json-boolean")).toHaveText("true");
  await expect(body).not.toContainText("POST");
  await button(page, "Upstream WebSocket").click();
  await expect(dialog.locator("pre")).toHaveText("ws first");
  await button(page, "Response").click();
  await expect(dialog.locator("pre")).toHaveText("raw frame 1\nraw frame 2");
  await button(page, "Close").click();
  await button(page, "Raw response").first().click();
  await expect(dialog.locator("pre")).toContainText(
    "data: partial\n\ndata: completed",
  );
  await button(page, "Close").click();
  await button(page, "Raw response").nth(1).click();
  await expect(dialog.locator("pre")).toContainText("request_rejected");
  await button(page, "Close").click();
  await button(page, "New conversation").click();
  await expect(button(page, "Raw response")).toHaveCount(0);
  await send("fresh");
  const last = (await calls(page, "playground"))[4];
  expect(last.history).toEqual([]);
  expect(last.session).not.toBe(turns[0].session);
});
test("reject duplicate model IDs before saving", async ({ page }) => {
  await desktop(page);
  await openPage(page, "Models");
  await page.getByLabel("Model ID").first().fill("gpt-6.2-sol");
  await expect(button(page, "Save models")).toBeDisabled();
  await expect(page.getByText("Model IDs must be unique.")).toBeVisible();
});
test("the default upstream proxy can be removed for direct access", async ({
  page,
}) => {
  await desktop(page);
  await openPage(page, "Settings");
  const proxy = page.getByLabel("Upstream proxy URL");
  await expect(proxy).toHaveAttribute("placeholder", "http://127.0.0.1:10808");
  await button(page, "Remove").click();
  await button(page, "Save settings").click();
  await expect(proxy).toHaveAttribute("placeholder", "Direct connection");
  expect((await calls(page, "save"))[0].proxy).toBe("");
});
test("settings enforce port bounds and persist language", async ({ page }) => {
  await desktop(page);
  await openPage(page, "Settings");
  await page.getByLabel("Port", { exact: true }).fill("65536");
  await expect(button(page, "Save settings")).toBeDisabled();
  await page.getByLabel("Port", { exact: true }).fill("9000");
  await page.getByLabel("Language").selectOption("zh");
  await button(page, "Save settings").click();
  await expect(page.locator("h1")).toHaveText("设置");
});
test("running proxy prevents configuration writes", async ({ page }) => {
  await desktop(page, { running: true });
  await openPage(page, "Settings");
  await expect(button(page, "Save settings")).toBeDisabled();
  await openPage(page, "Models");
  await expect(button(page, "Save models")).toBeDisabled();
});
test("direct apply warns before removing existing authentication", async ({
  page,
}) => {
  await desktop(page);
  await openPage(page, "Integrations");
  await button(page, "Preview changes").click();
  await expect(page.getByText(/Authorization headers/)).toBeVisible();
  let confirmation = "";
  page.once("dialog", async (dialog) => {
    confirmation = dialog.message();
    await dialog.dismiss();
  });
  await button(page, "Back up and apply").click();
  expect(confirmation).toContain("remove existing smarter_gpt authentication");
  expect(await calls(page, "codex")).toEqual([{ restore: false }]);
  page.once("dialog", (dialog) => dialog.accept());
  await button(page, "Back up and apply").click();
  expect(await calls(page, "codex")).toEqual([
    { restore: false },
    { restore: false, revision: "preview-1" },
  ]);
});
test("direct restore previews conflict before write", async ({ page }) => {
  await desktop(page);
  await openPage(page, "Integrations");
  await button(page, "Preview restore").click();
  await expect(page.getByText(/File changed since backup/)).toBeVisible();
  await expect(page.getByText(/Invalid TOML/)).toBeVisible();
  await expect(page.getByText("File absent")).toHaveCount(0);
  page.once("dialog", (d) => d.accept());
  await button(page, "Back up and restore").click();
  expect(await calls(page, "codex")).toEqual([
    { restore: true },
    { restore: true, revision: "preview-1" },
  ]);
});
test("CC Switch blocks duplicate imports and direct writes", async ({
  page,
}) => {
  await desktop(page);
  await openPage(page, "Integrations");
  await page.getByLabel("Provider management").selectOption("cc");
  await expect(button(page, "Preview changes")).toHaveCount(0);
  page.once("dialog", (d) => d.accept());
  await button(page, "Import into CC Switch").click();
  await expect(button(page, "Cancelled or removed")).toBeVisible();
  await expect(button(page, "Import into CC Switch")).toHaveCount(0);
});
test("portable update opens downloads without installer", async ({ page }) => {
  await desktop(page, { update: "2.0.0" });
  await button(page, "Download ZIP").click();
  expect(await calls(page, "integration")).toEqual([{ action: "download" }]);
  expect(await calls(page, "finish")).toEqual([]);
});
test("request burst skips history on settings screen", async ({ page }) => {
  await desktop(page);
  await openPage(page, "Settings");
  const before = (await calls(page, "metrics")).length;
  await page.evaluate(() => {
    for (let i = 0; i < 40; i++) (window as any).emit("request-finished");
  });
  await expect(page.locator("h1")).toHaveText("Settings");
  expect(await calls(page, "metrics")).toHaveLength(before);
});

test("request logs distinguish cache hits, misses and missing counts", async ({
  page,
}) => {
  await desktop(page);
  await openPage(page, "Request logs");
  await expect(
    page.getByRole("columnheader", { name: /Uncached input/ }),
  ).toBeVisible();
  const rows = page.locator("tbody tr");
  await expect(rows.nth(0)).toContainText("unsupported_call");
  await expect(rows.nth(0).locator("td").last()).toHaveText("— / —");
  await expect(rows.nth(1).locator("td").last()).toHaveText("11 / 0%");
  await expect(rows.nth(2).locator("td").last()).toHaveText("3 / 72.7%");
});
test("usage shows reported tokens separately and marks missing usage", async ({
  page,
}) => {
  await desktop(page);
  await openPage(page, "Token usage");
  const summary = page.getByRole("region", { name: "Usage summary" });
  await expect(summary).toContainText("1,155");
  await expect(summary).toContainText("336");
  await expect(summary).toContainText("Uncached input650");
  await expect(summary).toContainText("38.1%");
  await expect(summary).toContainText("Est. cost (USD)$0.003981*");
  await expect(summary).toContainText("21");
  await page.getByRole("searchbox").fill("absent");
  await expect(page.getByText("No matching requests")).toBeVisible();
});
test("empty usage distinguishes missing totals from zero", async ({ page }) => {
  await desktop(page, { empty: true });
  await openPage(page, "Token usage");
  await expect(page.getByText("No requests yet")).toBeVisible();
  await expect(
    page.getByRole("region", { name: "Usage summary" }),
  ).toContainText("—");
});
test("installed update requires confirmation and waits for active requests", async ({
  page,
}) => {
  await desktop(page, {
    portable: false,
    update: "2.0.0",
    running: true,
    active: 2,
  });
  await button(page, "Install update").click();
  await expect(page.getByRole("alertdialog")).toHaveAccessibleName(
    "Install update?",
  );
  expect(await calls(page, "finish")).toHaveLength(0);
  await button(page, "Wait and continue").click();
  expect(await calls(page, "finish")).toEqual([
    { version: "2.0.0", force: false },
  ]);
});
test("unregistered CC Switch prevents opening an import", async ({ page }) => {
  await desktop(page, { mode: "cc", cc: false });
  await openPage(page, "Integrations");
  await expect(button(page, "Import into CC Switch")).toBeDisabled();
});
test("Chinese usage shows USD and uncached input by day", async ({ page }) => {
  await desktop(page, { language: "zh" });
  await openPage(page, "Token 用量");
  await page.getByLabel("分组方式").selectOption("day");
  const summary = page.getByRole("region", { name: "用量概览" });
  await expect(summary).toContainText("未缓存输入650");
  await expect(summary).toContainText("预估费用 (USD)$0.003981*");
  await expect(
    page.locator("tbody tr").first().locator("td").last(),
  ).toHaveText("$0.003981*");
});
test("OAuth export requires consent and sends only the selected account ID", async ({
  page,
}) => {
  await desktop(page);
  await openPage(page, "Accounts");
  const action = button(page, "Export OAuth JSON").last();
  page.once("dialog", (d) => d.dismiss());
  await action.click();
  expect(await calls(page, "export_account")).toEqual([]);
  page.once("dialog", (d) => d.accept());
  await action.click();
  expect(await calls(page, "export_account")).toEqual([{ id: "def456" }]);
  await expect(page.getByRole("status")).toContainText("OAuth JSON exported");
});
test("account deletion needs confirmation", async ({ page }) => {
  await desktop(page);
  await openPage(page, "Accounts");
  page.once("dialog", (d) => d.dismiss());
  await button(page, "Remove").first().click();
  await expect(page.getByRole("heading", { name: "Research" })).toBeVisible();
  page.once("dialog", (d) => d.accept());
  await button(page, "Remove").first().click();
  await expect(page.getByRole("heading", { name: "Research" })).toHaveCount(0);
  expect(await calls(page, "remove_account")).toEqual([{ id: "abc123" }]);
});
test("import starts only from the OAuth JSON button", async ({ page }) => {
  await desktop(page);
  await openPage(page, "Accounts");
  await button(page, "Import OAuth JSON").click();
  await expect(page.getByRole("status")).toContainText("Account added");
  expect(await calls(page, "login")).toEqual([
    expect.objectContaining({ method: "import" }),
  ]);
});
test("model order and account restrictions survive save", async ({ page }) => {
  await desktop(page);
  await openPage(page, "Models");
  await button(page, "Make default").last().click();
  await page.getByLabel("Research").first().check();
  await button(page, "Save models").click();
  await openPage(page, "Dashboard");
  await openPage(page, "Models");
  await expect(page.getByLabel("Default model")).toHaveValue("gpt-6-luna");
  await expect(page.getByLabel("Research").first()).toBeChecked();
  await openPage(page, "API test");
  await expect(page.getByLabel("Test model")).toHaveValue("gpt-6-luna");
});
test("API test requires a nonempty prompt and explicit confirmation", async ({
  page,
}) => {
  await desktop(page, { running: true });
  await openPage(page, "API test");
  await page.getByLabel("Prompt").fill("   ");
  await expect(button(page, "Send request")).toBeDisabled();
  await page.getByLabel("Prompt").fill("Sample");
  page.once("dialog", (d) => d.dismiss());
  await button(page, "Send request").click();
  expect(await calls(page, "playground")).toHaveLength(0);
});
test("undoing key removal keeps the secret out of the save payload", async ({
  page,
}) => {
  await desktop(page, { key: true });
  await openPage(page, "Settings");
  await button(page, "Remove").first().click();
  await button(page, "Undo removal").click();
  await button(page, "Save settings").click();
  await expect(page.getByRole("status")).toContainText("Settings saved");
  expect((await calls(page, "save"))[0].key).toBeNull();
  expect((await calls(page, "save"))[0].proxy).toBeNull();
});
test("dashboard coalesces completions into a single metrics refresh", async ({
  page,
}) => {
  await desktop(page);
  await expect(page.locator(".stat b").first()).toHaveText("105");
  const before = (await calls(page, "metrics")).length;
  await page.evaluate(() => {
    for (let i = 0; i < 50; i++) (window as any).emit("request-finished");
  });
  await expect
    .poll(async () => (await calls(page, "metrics")).length)
    .toBe(before + 1);
});

for (const width of [840, 1150]) {
  test(
    "settings preserve concurrent model saves and secret edits at " + width,
    async ({ page }) => {
      await page.setViewportSize({ width, height: width === 840 ? 580 : 770 });
      await desktop(page, {
        machineAutostart: true,
        settingsRecoveryPending: true,
      });
      await page.evaluate(() => {
        const win = window as any;
        const api = win.__TAURI_INTERNALS__;
        const invoke = api.invoke;
        api.invoke = async (name: string, args: unknown) => {
          if (name === "save_models" || name === "save")
            await new Promise((resolve) => {
              win.resumeSave = resolve;
            });
          return invoke(name, args);
        };
      });
      await openPage(page, "Models");
      await page.getByLabel("Research").first().check();
      await button(page, "Save models").click();
      await page.waitForFunction(() => !!(window as any).resumeSave);
      await openPage(page, "Settings");
      await expect(page.getByText(/Settings cleanup is pending/)).toBeVisible();
      await expect(page.getByText(/system-wide startup entry/)).toBeVisible();
      await page.evaluate(() => {
        (window as any).resumeSave();
        delete (window as any).resumeSave;
      });
      await expect(page.getByRole("status")).toContainText("Saved");
      const key = page.getByLabel("Local API key", { exact: true });
      await key.fill("first");
      await button(page, "Save settings").click();
      await page.waitForFunction(() => !!(window as any).resumeSave);
      await key.fill("second");
      await page.evaluate(() => (window as any).resumeSave());
      await expect(page.getByRole("status")).toContainText("Settings saved");
      await expect(key).toHaveValue("second");
      expect((await calls(page, "save"))[0].config).not.toHaveProperty(
        "models",
      );
      await openPage(page, "Models");
      await expect(page.getByLabel("Research").first()).toBeChecked();
    },
  );
  test("draining requests can be aborted at " + width, async ({ page }) => {
    await page.setViewportSize({ width, height: width === 840 ? 580 : 770 });
    await desktop(page, { running: true, active: 1 });
    await page.evaluate(() => {
      const api = (window as any).__TAURI_INTERNALS__;
      const invoke = api.invoke;
      let release: () => void;
      api.invoke = async (name: string, args: any) => {
        if (name === "stop_bridge")
          await new Promise<void>((resolve) => {
            release = resolve;
          });
        if (name === "drain_status") {
          if (args.abort) release();
          return !args.abort;
        }
        const result = await invoke(name, args);
        if (name === "get_status") result.active = 0;
        return result;
      };
    });
    await button(page, "Stop proxy").click();
    await page.evaluate(() =>
      document.dispatchEvent(new Event("visibilitychange")),
    );
    await expect(page.getByRole("alertdialog")).toContainText(
      "Continue to stop",
    );
    await button(page, "Continue").click();
    await page.keyboard.press("Escape");
    await button(page, "Abort requests and continue").click();
    await expect(button(page, "Start proxy")).toBeVisible();
  });
}

test("returning mid-save preserves the active draft on either page", async ({
  page,
}) => {
  await desktop(page, { otherAutostart: "old.exe" });
  await page.evaluate(() => {
    const win = window as any;
    const api = win.__TAURI_INTERNALS__;
    const invoke = api.invoke;
    api.invoke = async (name: string, args: any) => {
      if (name === "save_models" || name === "save")
        await new Promise((resolve) => {
          win.resume = resolve;
        });
      return invoke(name, args);
    };
  });
  for (const name of ["Models", "Settings"]) {
    await openPage(page, name);
    const models = name === "Models";
    const port = page.getByLabel("Port", { exact: true });
    const selection = page.getByLabel("Research").first();
    if (models) await selection.check();
    else await port.fill("9001");
    const save = button(page, models ? "Save models" : "Save settings");
    await save.click();
    await page.waitForFunction(() => !!(window as any).resume);
    await openPage(page, "Dashboard");
    await openPage(page, name);
    await expect(save).toBeDisabled();
    await page.evaluate(() => {
      (window as any).resume();
      delete (window as any).resume;
    });
    await expect(save).toBeEnabled();
    if (models) await expect(selection).toBeChecked();
    else await expect(port).toHaveValue("9001");
  }
  await expect(page.getByText("old.exe")).toBeVisible();
  page.once("dialog", (d) => d.accept());
  await button(page, "Remove old startup entry").click();
  await expect(page.getByText("old.exe")).toHaveCount(0);
  expect(await calls(page, "remove_other_startup")).toEqual([
    { expected: "old.exe" },
  ]);
});

test("new drafts survive navigation after a background save", async ({
  page,
}) => {
  await desktop(page, { autostart: true });
  await page.evaluate(() => {
    const win = window as any;
    const api = win.__TAURI_INTERNALS__;
    const invoke = api.invoke;
    api.invoke = async (name: string, args: any) => {
      if (name === "save" || name === "save_models")
        await new Promise((resolve) => {
          win.resume = resolve;
        });
      return invoke(name, args);
    };
  });
  for (const models of [false, true]) {
    const name = models ? "Models" : "Settings";
    await openPage(page, name);
    const field = page.getByLabel(models ? "Default model" : "Port", {
      exact: true,
    });
    const value = models ? "new-model" : "9002";
    await field.fill(models ? "old-model" : "9001");
    await button(page, models ? "Save models" : "Save settings").click();
    await page.waitForFunction(() => !!(window as any).resume);
    await field.fill(value);
    await openPage(page, "Dashboard");
    await page.evaluate(() => {
      (window as any).resume();
      delete (window as any).resume;
    });
    await expect(page.getByRole("status")).toHaveText(
      models ? "Saved" : "Settings saved",
    );
    await openPage(page, name);
    await expect(field).toHaveValue(value);
  }
  expect((await calls(page, "save"))[0].autostart).toBeNull();
});

for (const language of ["en", "zh"]) {
  test("unsaved credential notice " + language, async ({ page }) => {
    await page.setViewportSize({ width: 840, height: 580 });
    await desktop(page, { language });
    await page.evaluate(() =>
      (window as any).emit("notice", "rotation_unsaved"),
    );
    const message = page.getByRole("status");
    await expect(message).toContainText(
      language === "zh" ? "磁盘空间" : "disk space",
    );
    await expect(message).toBeInViewport();
  });
}
