import { expect, type Page } from "@playwright/test";
import type { Status, Row } from "../../src/types";

export const pages = [
  "Dashboard",
  "Accounts",
  "Request logs",
  "Token usage",
  "Models",
  "API test",
  "Integrations",
  "Settings",
];
export const zh = [
  "仪表盘",
  "账号",
  "请求日志",
  "Token 用量",
  "模型",
  "API 测试",
  "集成",
  "设置",
];

export function button(page: Page, name: string) {
  return page.getByRole("button", { name, exact: true });
}
export async function openPage(page: Page, name: string) {
  await page
    .getByRole("navigation")
    .getByRole("button", { name, exact: true })
    .click();
  await expect(page.getByRole("heading", { level: 1 })).toHaveText(name);
}

type Scenario = Partial<Status> & {
  language?: string;
  empty?: boolean;
  update?: string;
  stress?: boolean;
  delayListener?: boolean;
  expiredDetail?: boolean;
};
export async function desktop(page: Page, options: Scenario = {}) {
  await page.addInitScript((options: Scenario) => {
    const { language = "en", empty, update, stress, ...flags } = options;
    const label = stress
      ? "ResearchWorkspaceNorthAmericaOperations01"
      : "Research";
    const model = stress
      ? "organization/project/experimental-coding-model-with-very-long-name-2026-12-19-extra-high-reasoning-preview"
      : "gpt-6.2-sol";
    const s: Status = {
      active: 0,
      running: false,
      key: false,
      proxy: true,
      defaultProxy: true,
      cc: true,
      mode: "direct",
      sent: null,
      backup: true,
      portable: true,
      version: "0.2.2",
      dir: "C:/Users/Developer/Documents/Smarter GPT/data",
      autostart: false,
      settingsRecoveryPending: false,
      machineAutostart: false,
      otherAutostart: null,
      status: { abc123: [0, 0, false] },
      config: {
        language,
        limit: 4,
        port: 8790,
        models: [
          { id: model, effort: "medium", accounts: [] },
          { id: "gpt-6.2-astra", effort: "high", accounts: [] },
          { id: "gpt-6-luna", effort: "medium", accounts: [] },
        ],
      },
      accounts: empty
        ? []
        : [
            {
              id: "abc123",
              label,
              refresh: "auto",
              enabled: true,
              weight: 3,
              expires: null,
              duplicate: false,
              invalid: false,
            },
            {
              id: "def456",
              label: "Personal",
              refresh: "manual",
              enabled: true,
              weight: 1,
              expires: null,
              duplicate: false,
              invalid: false,
            },
          ],
      ...flags,
    };
    const now = Date.now();
    let rows: Row[] = empty
      ? []
      : Array.from({ length: 105 }, (_, i) => ({
          id: "id" + i,
          has_upstream_error: i === 5 || i === 2,
          has_success: i < 25 && i % 5 !== 0,
          at: now - i * 11000,
          account: "abc123",
          model: i === 104 ? "archived-model" : model,
          ms: 300 + i,
          first_ms: 80,
          outcome:
            i === 0
              ? "invalid_output/unsupported_call"
              : i === 5
                ? "HTTP 401 token_revoked"
                : i % 5
                  ? "ok"
                  : "incomplete",
          input: 11,
          cached_input: i === 0 ? null : i === 1 ? 0 : 8,
          output: i % 5 ? 4 : null,
          test: i === 0,
        }));
    const callbacks: ((event: unknown) => void)[] = [];
    const events = new Map<number, string>();
    const emit = (name: string, payload?: unknown) => {
      events.forEach((event, id) => {
        if (name === event) callbacks[id]({ event, id, payload });
      });
    };
    let finishLogin: ((v: null) => void) | undefined;
    let cancelLogin: (() => void) | undefined;
    let finishTest: (() => void) | undefined;
    const calls: { name: string; args: Record<string, unknown> }[] = [];
    Object.assign(window, {
      calls,
      emit,
      finishRequest: () => {
        rows.unshift({ ...rows[0], id: "latest", model: "latest-model" });
        emit("request-finished");
      },
      __TAURI_EVENT_PLUGIN_INTERNALS__: {
        unregisterListener: (_: string, id: number) => events.delete(id),
      },
      __TAURI_INTERNALS__: {
        transformCallback: (fn: (event: unknown) => void) =>
          callbacks.push(fn) - 1,
        invoke: async (name: string, args: Record<string, any> = {}) => {
          calls.push({ name, args });
          switch (name) {
            case "plugin:event|listen":
              if (options.delayListener && args.event === "delta")
                await new Promise<void>((resolve) =>
                  Object.assign(window, { releaseListener: resolve }),
                );
              events.set(args.handler, args.event);
              return args.handler;
            case "plugin:event|unlisten":
              return;
            case "get_status":
              return structuredClone(s);
            case "check_update":
              return update ?? null;
            case "success_detail":
              if (options.expiredDetail) throw "detail_expired";
              return {
                request: '{ "input": "hello", "stream": true }',
                response: '{"status":"completed","output":["world"]}',
              };
            case "upstream_error":
              if (args.id === "id2") return 'HTTP 429\n{"error":"retry"}';
              if (args.id !== "id5") throw "wrong request";
              return 'HTTP 401\n{"error":{"code":"token_revoked","message":"private <b>secret</b>"}}\n';
            case "metrics": {
              const q = args.query;
              const snapshot = q.snapshot ?? rows.length;
              const matches = rows
                .slice(rows.length - snapshot)
                .filter((r) =>
                  [r.model, r.outcome, label]
                    .join(" ")
                    .toLowerCase()
                    .includes(q.search.toLowerCase()),
                );
              const n = matches.length;
              const minutes = Array.from({ length: 25 }, (_, i) => [
                Math.floor(now / 60000) - i,
                1 + ((i * 7) % 8),
                700 + i * 17,
              ]);
              return {
                snapshot,
                rows: matches.slice(
                  q.offset,
                  q.offset + (q.view === "dashboard" ? 5 : 100),
                ),
                more: n > q.offset + 100,
                today: [n, 84, 36750],
                minutes: n ? minutes : [],
                groups: n
                  ? [
                      [
                        q.view === "account"
                          ? "abc123"
                          : q.view === "day"
                            ? "2026-12-19"
                            : model,
                        n,
                        1155,
                        336,
                        21,
                        398100,
                        84,
                        400,
                        1050,
                      ],
                    ]
                  : [],
              };
            }
            case "clear_logs":
              rows = [];
              return;
            case "start_bridge":
              if (!s.key && !args.consent) throw "confirm_local";
              s.running = true;
              return;
            case "stop_bridge":
              s.running = false;
              s.active = 0;
              return;
            case "login":
              if (args.method === "import") return null;
              if (args.method === "device")
                args.prompt?.onmessage({
                  url: "https://example.invalid/device?client_id=test",
                  code: "CODE-123",
                });
              if (["default", "link"].includes(args.method))
                args.prompt?.onmessage({
                  url: "https://example.invalid/authorize",
                  code: null,
                });
              return new Promise<null>((resolve, reject) => {
                finishLogin = resolve;
                cancelLogin = () => reject("cancelled");
              });
            case "submit_login_link":
              if (args.callback === "invalid") throw "invalid_callback";
              finishLogin?.(null);
              return;
            case "cancel_login":
              cancelLogin?.();
              return;
            case "export_account":
              return;
            case "edit_account":
              Object.assign(
                s.accounts.find((a) => a.id === args.id)!,
                args,
              );
              return;
            case "remove_account":
              s.accounts = s.accounts.filter((a) => a.id !== args.id);
              return;
            case "remove_other_startup":
              if (args.expected !== s.otherAutostart) throw "stale";
              s.otherAutostart = null;
              return;
            case "drain_status":
              return false;
            case "save_models":
              s.config.models = args.models;
              return;
            case "save":
              Object.assign(s.config, args.config);
              if (args.autostart != null) s.autostart = args.autostart;
              if (args.key != null) s.key = !!args.key;
              if (args.proxy != null) {
                s.proxy = !!args.proxy;
                s.defaultProxy = args.proxy === "http://127.0.0.1:10808";
              }
              return;
            case "playground": {
              const failed = args.prompt === "fail";
              const cancelled = args.prompt === "cancel";
              if (!failed) emit("delta", "Hello ");
              if (cancelled)
                await new Promise<void>((resolve) => {
                  finishTest = resolve;
                });
              if (!failed && !cancelled) emit("delta", "world");
              return {
                status: failed
                  ? "failed"
                  : cancelled
                    ? "cancelled"
                    : "completed",
                text: failed ? "" : cancelled ? "Hello " : "Hello world",
                request:
                  "POST /v1/responses HTTP/1.1\r\ncontent-type: application/json\r\n\r\n" +
                  JSON.stringify({ input: args.prompt, stream: true }),
                response: failed
                  ? "HTTP/1.1 409 Conflict\r\n\r\nrequest_rejected"
                  : "HTTP/1.1 200 OK\r\n\r\ndata: partial\n\ndata: completed\n\n",
                upstream: {
                  request: "ws " + args.prompt,
                  response: "raw frame 1\nraw frame 2",
                },
              };
            }
            case "cancel_test":
              finishTest?.();
              return;
            case "integration":
              if (["direct", "cc"].includes(args.action)) s.mode = args.action;
              if (args.action === "import") s.sent = "127.0.0.1:8790";
              if (args.action === "reset") s.sent = null;
              return;
            case "codex":
              return {
                path: "C:/Users/Developer/.codex/config.toml",
                before: args.restore ? null : { model: "old" },
                invalid_current: args.restore,
                after: { model },
                conflict: args.restore,
                removed_auth: !args.restore,
                same: false,
                revision: "preview-1",
              };
            case "open_login_link":
            case "finish":
              return;
            default:
              throw new Error("Unexpected command " + name);
          }
        },
      },
    });
  }, options);
  await page.goto("/");
  await expect(page.locator("h1")).toBeVisible();
}
export function calls(page: Page, name: string) {
  return page.evaluate(
    (name) =>
      (
        window as unknown as {
          calls: { name: string; args: Record<string, unknown> }[];
        }
      ).calls
        .filter((x) => x.name === name)
        .map((x) => x.args),
    name,
  );
}
