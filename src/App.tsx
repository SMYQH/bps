import { createRoot } from "react-dom/client";
import { useState, useEffect, useRef } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  LayoutDashboard,
  Users,
  ScrollText,
  ChartNoAxesCombined,
  Layers,
  FlaskConical,
  Unplug,
  Settings as Gear,
  Play,
  Square,
  ArrowDownToLine,
  Power,
  RefreshCw,
  X,
} from "lucide-react";
import { Button } from "./components/ui/button";
import { locale, errors } from "./i18n";
import type { PageProps, Status, Lang } from "./types";
import { Dashboard, History } from "./pages/Telemetry";
import { Accounts, Models, Settings } from "./pages/Manage";
import { Playground } from "./pages/Playground";
import { Integrations } from "./pages/Integrations";
import mark from "./mark.svg";
import "./theme.css";

function App() {
  const [page, go] = useState(0),
    [s, status] = useState<Status>(),
    [revision, invalidate] = useState(0),
    [message, notice] = useState(""),
    [update, setUpdate] = useState<string | null>(null);
  const [pending, ask] = useState(""),
    [working, busy] = useState(false),
    [draining, setDraining] = useState(false),
    [checking, check] = useState(false);
  const timer = useRef<number>(0);
  const lang = locale(s?.config.language ?? "system", navigator.language);
  const t: Lang = (en, zh) => (lang === "zh" ? zh : en);
  const notify = (msg: string) => {
    clearTimeout(timer.current);
    notice(msg);
    timer.current = window.setTimeout(() => notice(""), 5500);
  };
  const error = (e: unknown) => {
    const k = String(e);
    if (k === "cancelled") return;
    if (k === "confirm_local") {
      ask("consent");
      return;
    }
    notify(
      errors[k]
        ? t(...errors[k])
        : t("Operation failed", "操作失败") + " · " + k.slice(0, 90),
    );
  };
  const requested = useRef(0);
  const applied = useRef(0);
  const refresh = async () => {
    const sequence = ++requested.current;
    const next = await invoke<Status>("get_status");
    if (sequence > applied.current) {
      applied.current = sequence;
      status(next);
    }
  };
  const modal = useRef<HTMLDialogElement>(null);
  const run: PageProps["run"] = async (name, args = {}, msg) => {
    try {
      await invoke(name, args);
      await refresh();
      if (
        name === "clear_logs" ||
        name === "edit_account" ||
        name === "remove_account"
      )
        invalidate((n) => n + 1);
      if (msg) notify(msg);
      return true;
    } catch (e) {
      error(e);
      return false;
    }
  };
  async function updates(manual = false) {
    check(true);
    try {
      const version = await invoke<string | null>("check_update");
      setUpdate(version);
      if (manual && !version) notify(t("Up to date", "已是最新版本"));
    } catch (e) {
      if (manual) error(e);
    } finally {
      check(false);
    }
  }
  const latest = useRef({ error, refresh });
  latest.current = { error, refresh };
  useEffect(() => {
    const poll = () => latest.current.refresh().catch(latest.current.error);
    let dirty = false;
    let minute = Math.floor(Date.now() / 60000);
    const tick = () => {
      if (document.hidden) return;
      void poll();
      const next = Math.floor(Date.now() / 60000);
      if (dirty || next !== minute) {
        invalidate((n) => n + 1);
        dirty = false;
        minute = next;
      }
    };
    tick();
    void updates();
    document.addEventListener("visibilitychange", tick);
    const clock = setInterval(tick, 2000);
    const listeners = [
      listen("request-finished", () => {
        dirty = true;
      }),
      listen<string>("notice", (e) => latest.current.error(e.payload)),
      listen<string>("tray", (e) => ask(e.payload)),
    ];
    return () => {
      clearInterval(clock);
      document.removeEventListener("visibilitychange", tick);
      listeners.forEach((l) => void l.then((off) => off()));
    };
  }, []);
  useEffect(() => {
    document.documentElement.lang = lang;
    document.querySelector("main")?.scrollTo(0, 0);
  }, [lang, page]);
  useEffect(() => {
    const dialog = modal.current;
    if (!dialog) return;
    if (pending || working) {
      if (!dialog.open) dialog.showModal();
      dialog.querySelector<HTMLButtonElement>("[data-cancel]")?.focus();
    } else dialog.close();
  }, [pending, working, !!s]);
  useEffect(() => {
    if (!working) return;
    let stale = false;
    const timer = window.setInterval(() => {
      void invoke<boolean>("drain_status", { abort: false })
        .then((value) => {
          if (!stale) setDraining(value);
        })
        .catch(latest.current.error);
    }, 500);
    return () => {
      stale = true;
      clearInterval(timer);
      setDraining(false);
    };
  }, [working]);
  async function action(name: string, force?: boolean) {
    if (!name || (name === "update" && !update)) return;
    if (
      force === undefined &&
      ((s?.active && name !== "start") || name === "update")
    ) {
      ask(name);
      return;
    }
    ask("");
    busy(true);
    try {
      if (name === "start" || name === "consent")
        await run("start_bridge", { consent: name === "consent" });
      else if (name === "stop") await run("stop_bridge", { force: !!force });
      else
        await run("finish", {
          version: name === "update" ? update : null,
          force: !!force,
        });
    } finally {
      busy(false);
    }
  }
  const nav = [
    [LayoutDashboard, t("Dashboard", "仪表盘")],
    [Users, t("Accounts", "账号")],
    [ScrollText, t("Request logs", "请求日志")],
    [ChartNoAxesCombined, t("Token usage", "Token 用量")],
    [Layers, t("Models", "模型")],
    [FlaskConical, t("API test", "API 测试")],
    [Unplug, t("Integrations", "集成")],
    [Gear, t("Settings", "设置")],
  ] as const;
  if (!s)
    return (
      <div className="splash">
        <img width="56" src={mark} alt="" />
        {message || "Smarter GPT"}
      </div>
    );
  const props = { s, t, go, revision, run, error, notify };
  return (
    <div className="shell">
      <aside>
        <div className="brand">
          <img src={mark} width={34} alt="" />
          Smarter GPT
        </div>
        <nav>
          {nav.map(([Icon, text], i) => (
            <button
              key={i}
              className={page === i ? "selected" : ""}
              aria-current={page === i ? "page" : undefined}
              onClick={() => go(i)}
            >
              <Icon size={18} />
              {text}
            </button>
          ))}
        </nav>
        <div className="foot">
          <div className="line spread">
            <small>
              {s.portable ? t("Portable", "便携版") : t("Installed", "安装版")}{" "}
              · {s.version}
            </small>
            <Button
              title={t("Quit", "退出")}
              variant="ghost"
              size="icon"
              onClick={() => action("quit")}
            >
              <Power />
            </Button>
          </div>
        </div>
      </aside>
      <main>
        <article>
          <header className="line spread">
            <h1>{nav[page][1]}</h1>
            <div className="line">
              {page !== 0 && (
                <small className="line">
                  <span className={"dot " + (s.running ? "live" : "")} />
                  {s.running ? t("Running", "运行中") : t("Stopped", "已停止")}
                </small>
              )}
              <Button
                variant={s.running ? "outline" : "default"}
                aria-disabled={working}
                onClick={() => !working && action(s.running ? "stop" : "start")}
              >
                {s.running ? (
                  <>
                    <Square />
                    {t("Stop proxy", "停止代理")}
                  </>
                ) : (
                  <>
                    <Play fill="currentColor" />
                    {t("Start proxy", "启动代理")}
                  </>
                )}
              </Button>
            </div>
          </header>
          {update && (
            <section className="line spread">
              <h3>
                {t("Update available", "有可用更新")} · {update}
              </h3>
              <Button
                onClick={() =>
                  s.portable
                    ? run("integration", { action: "download" })
                    : action("update")
                }
              >
                <ArrowDownToLine />
                {s.portable
                  ? t("Download ZIP", "下载 ZIP")
                  : t("Install update", "安装更新")}
              </Button>
            </section>
          )}
          {page === 0 && <Dashboard {...props} />}
          <div hidden={page !== 1}>
            <Accounts {...props} />
          </div>
          {(page === 2 || page === 3) && (
            <History key={page} {...props} usage={page === 3} />
          )}
          <div hidden={page !== 4}>
            <Models {...props} />
          </div>
          <div hidden={page !== 5}>
            <Playground {...props} />
          </div>
          {page === 6 && <Integrations {...props} />}
          <div hidden={page !== 7}>
            <Settings {...props} />
            <section className="line spread">
              <div>
                <h2>Smarter GPT · {s.version}</h2>
                <p>
                  {s.portable
                    ? t(
                        "Portable builds prompt for downloads.",
                        "便携版提示下载更新。",
                      )
                    : t(
                        "Installed builds verify downloads before running the installer.",
                        "安装版在启动安装程序前校验下载文件。",
                      )}
                </p>
              </div>
              <Button disabled={checking} onClick={() => updates(true)}>
                <RefreshCw className={checking ? "animate-spin" : ""} />
                {t("Check updates", "检查更新")}
              </Button>
            </section>
          </div>
        </article>
      </main>
      {message && (
        <div role="status" className="toast line">
          {message}
          <Button
            aria-label={t("Dismiss", "关闭通知")}
            variant="ghost"
            size="icon"
            onClick={() => notice("")}
          >
            <X />
          </Button>
        </div>
      )}
      <dialog
        ref={modal}
        role="alertdialog"
        aria-labelledby="dialog-title"
        onCancel={(e) => {
          e.preventDefault();
          if (!working) ask("");
        }}
      >
        <section>
          <h2 id="dialog-title">
            {working
              ? t("Please wait…", "请稍候…")
              : pending === "consent"
                ? t("Start without an API key?", "免密启动代理？")
                : pending === "update"
                  ? t("Install update?", "安装更新？")
                  : pending === "quit"
                    ? t("Exit Smarter GPT?", "退出 Smarter GPT？")
                    : t("Stop proxy?", "停止代理？")}
          </h2>
          {working && draining && (
            <Button
              variant="destructive"
              onClick={() =>
                void invoke("drain_status", { abort: true }).catch(error)
              }
            >
              {t("Abort requests and continue", "终止请求并继续")}
            </Button>
          )}
          {!working && (
            <>
              <p>
                {pending === "consent"
                  ? t(
                      "Any local process can send requests using your accounts. Set a key in Settings to restrict access.",
                      "本机其他进程可通过你的账号发起请求。可在设置中启用密钥。",
                    )
                  : s.active
                    ? t(
                        "Requests are in progress. Cancelled requests may still incur usage.",
                        "请求正在进行。取消后仍可能产生用量。",
                      )
                    : pending === "update"
                      ? t(
                          "The proxy will stop before installation.",
                          "安装前将停止代理。",
                        )
                      : pending === "quit"
                        ? t(
                            "No active requests. Continue to exit.",
                            "已无在途请求。继续将退出应用。",
                          )
                        : t(
                            "No active requests. Continue to stop the proxy.",
                            "已无在途请求。继续将停止代理。",
                          )}
              </p>
              <div className="line wrap">
                <Button
                  variant="default"
                  onClick={() => action(pending, false)}
                >
                  {s.active
                    ? t("Wait and continue", "等待完成并继续")
                    : t("Continue", "继续")}
                </Button>
                {s.active > 0 && (
                  <Button
                    variant="destructive"
                    onClick={() => action(pending, true)}
                  >
                    {t("Abort requests and continue", "终止请求并继续")}
                  </Button>
                )}
                <Button data-cancel="" onClick={() => ask("")}>
                  {t("Cancel", "取消")}
                </Button>
              </div>
            </>
          )}
        </section>
      </dialog>
    </div>
  );
}
createRoot(document.getElementById("root")!).render(<App />);
