import { useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { invoke } from "@tauri-apps/api/core";
import { Button } from "../components/ui/button";
import {
  available,
  expired,
  base,
  type PageProps,
  type Account,
  type Model,
} from "../types";
import {
  AppWindow,
  FileUp,
  Fingerprint,
  Plus,
  Save,
  Star,
  Trash2,
  Play,
  Square,
  Settings2,
} from "lucide-react";

function AccountRow({ a, s, run, t }: PageProps & { a: Account }) {
  const [name, setName] = useState(a.label),
    [weight, setWeight] = useState(a.weight);
  const [used, cool] = s.status[a.id] ?? [0, 0];
  const edit = (enabled: boolean) =>
    run(
      "edit_account",
      { id: a.id, label: name, enabled, weight },
      t("Saved", "已保存"),
    );
  return (
    <section>
      <div className="line spread">
        <div className="line">
          <span className={"dot " + (available(s, a) ? "live" : "")} />
          <h2>{a.label}</h2>
          <span className="tag">
            {a.invalid
              ? t("Invalid file", "文件无效")
              : expired(a)
                ? t("Expired", "已过期")
                : !a.enabled
                  ? t("Disabled", "停用")
                  : cool
                    ? cool + " s"
                    : used + " / " + s.config.limit}
          </span>
        </div>
        <label className="line">
          <input
            type="checkbox"
            checked={a.enabled}
            onChange={(e) => edit(e.target.checked)}
          />
          {t("Enabled", "启用")}
        </label>
      </div>
      <p>
        {t("Expires", "有效期")} ·{" "}
        {a.expires
          ? new Date(a.expires * 1000).toLocaleString()
          : t("Unknown", "未知")}{" "}
        · {a.id.slice(0, 8)}
      </p>
      <div className="line wrap end">
        <label>
          {t("Name", "名称")}
          <input
            value={name}
            maxLength={40}
            onChange={(e) => setName(e.target.value)}
          />
        </label>
        <label>
          {t("Weight", "权重")}
          <input
            type="number"
            min="1"
            max="100"
            value={weight}
            onChange={(e) => setWeight(+e.target.value)}
          />
        </label>
        <Button onClick={() => edit(a.enabled)}>
          <Save />
          {t("Save", "保存")}
        </Button>
        <Button
          className="ml-auto"
          variant="ghost"
          title={t("Remove", "删除")}
          onClick={() =>
            confirm(
              t(
                "Remove the saved OAuth file and session bindings? Active requests can finish.",
                "删除已保存的 OAuth 文件和会话绑定？在途请求可继续完成。",
              ),
            ) && run("remove_account", { id: a.id })
          }
        >
          <Trash2 />
        </Button>
      </div>
    </section>
  );
}
export function Accounts(props: PageProps) {
  const { s, t, error, run, notify } = props;
  const [pending, setPending] = useState(""),
    [code, setCode] = useState("");
  useEffect(() => {
    const off = listen<string>("device-code", (e) => setCode(e.payload));
    return () => {
      void off.then((f) => f());
    };
  }, []);
  async function login(method: string) {
    setPending(method);
    setCode("");
    try {
      const duplicate = await invoke<string | null>("login", { method });
      if (duplicate) {
        const name = s.accounts.find((a) => a.id === duplicate)?.label;
        const replace = confirm(
          t(
            "Replace the existing credentials for ",
            "替换此账号的现有凭据？ ",
          ) +
            name +
            "?",
        );
        await run(
          "confirm_login",
          { replace },
          replace ? t("Credentials replaced", "凭据已替换") : undefined,
        );
      } else notify(t("Account added", "账号已添加"));
    } catch (e) {
      error(e);
    } finally {
      setPending("");
      setCode("");
    }
  }
  return (
    <>
      <section>
        <h2>{t("Add or reauthorize", "添加或重新授权")}</h2>
        <p>
          {t(
            "Sign in again to renew an account. Duplicate accounts require confirmation.",
            "重新登录可更新授权。重复账号需确认后替换。",
          )}
        </p>
        <div className="line wrap">
          <Button
            disabled={!!pending}
            variant="default"
            onClick={() => login("device")}
          >
            <Fingerprint />
            {t("Device code", "设备码登录")}
          </Button>
          <Button disabled={!!pending} onClick={() => login("browser")}>
            <AppWindow />
            {t("Isolated browser", "独立浏览器登录")}
          </Button>
          <Button disabled={!!pending} onClick={() => login("import")}>
            <FileUp />
            {t("Import OAuth JSON", "导入 OAuth JSON")}
          </Button>
        </div>
        {pending && (
          <div className="notice line">
            {code ? (
              <>
                <code>{code}</code>
                <Button
                  onClick={() => run("integration", { action: "device" })}
                >
                  {t("Open sign-in page", "打开登录页面")}
                </Button>
              </>
            ) : (
              t("Waiting for authorization…", "等待授权…")
            )}
            {pending !== "import" && (
              <Button onClick={() => run("cancel_login")}>
                {t("Cancel", "取消")}
              </Button>
            )}
          </div>
        )}
        <p>
          {t(
            "Credentials are stored in plaintext JSON. Copying the data directory copies your tokens.",
            "凭据明文保存在 JSON 中。复制数据目录会同时复制令牌。",
          )}
        </p>
      </section>
      <p>
        {t(
          "New sessions follow weights. Active sessions keep their account until it becomes unavailable.",
          "新会话按权重分配。原账号不可用时切换，此后沿用新账号。",
        )}
      </p>
      {s.accounts.map((a) => (
        <AccountRow key={a.id} a={a} {...props} />
      ))}
    </>
  );
}
export function Models({ s, t, run }: PageProps) {
  const [models, set] = useState(s.config.models);
  function update(i: number, v: Partial<Model>) {
    set(models.map((m, j) => (j === i ? { ...m, ...v } : m)));
  }
  return (
    <>
      <p>
        {t(
          "First model is the default. Empty account selection allows all enabled accounts.",
          "首个模型为默认模型。未选择账号时可使用全部已启用账号。",
        )}
      </p>
      {models.map((m, i) => (
        <section key={i}>
          <div className="line wrap end">
            <label>
              {i === 0
                ? t("Default model", "默认模型")
                : t("Model ID", "模型 ID")}
              <input
                value={m.id}
                onChange={(e) => update(i, { id: e.target.value })}
              />
            </label>
            <label>
              {t("Reasoning effort", "推理强度")}
              <select
                value={m.effort}
                onChange={(e) => update(i, { effort: e.target.value })}
              >
                {["low", "medium", "high", "xhigh", "max"].map((x) => (
                  <option key={x}>{x}</option>
                ))}
              </select>
            </label>
            <Button
              title={t("Make default", "设为默认")}
              onClick={() => set([m, ...models.filter((x) => x !== m)])}
              disabled={!i}
            >
              <Star fill={i ? "none" : "currentColor"} />
            </Button>
            <Button
              title={t("Remove model", "移除模型")}
              onClick={() => set(models.filter((x) => x !== m))}
              disabled={models.length === 1}
            >
              <Trash2 />
            </Button>
          </div>
          <div className="line wrap mt-3">
            {s.accounts.map((a) => (
              <label key={a.id} className="line">
                <input
                  type="checkbox"
                  checked={m.accounts.includes(a.id)}
                  onChange={(e) =>
                    update(i, {
                      accounts: e.target.checked
                        ? [...m.accounts, a.id]
                        : m.accounts.filter((id) => id !== a.id),
                    })
                  }
                />
                {a.label}
              </label>
            ))}
            {m.accounts.some((id) => !s.accounts.some((a) => a.id === id)) && (
              <Button
                onClick={() =>
                  update(i, {
                    accounts: m.accounts.filter((id) =>
                      s.accounts.some((a) => a.id === id),
                    ),
                  })
                }
              >
                {t("Clear deleted accounts", "清理已删除账号")}
              </Button>
            )}
          </div>
        </section>
      ))}
      <div className="line wrap">
        <Button
          onClick={() =>
            set([...models, { id: "", effort: "medium", accounts: [] }])
          }
        >
          <Plus />
          {t("Add model", "新增模型")}
        </Button>
        <Button
          variant="default"
          disabled={s.running}
          onClick={() =>
            run(
              "save",
              { config: { ...s.config, models }, autostart: s.autostart },
              t("Saved", "已保存"),
            )
          }
        >
          <Save />
          {t("Save models", "保存模型")}
        </Button>
        {s.running && (
          <small>{t("Stop proxy to save.", "请停止代理后保存。")}</small>
        )}
      </div>
    </>
  );
}
export function Playground({ s, t, run, error }: PageProps) {
  const [prompt, set] = useState(""),
    [output, write] = useState(""),
    [model, choose] = useState(s.config.models[0].id),
    [busy, pending] = useState(false);
  async function send() {
    if (
      !confirm(
        t(
          "Send this prompt upstream? This consumes account usage.",
          "向上游发送此提示词？这将消耗账号用量。",
        ),
      )
    )
      return;
    pending(true);
    write("");
    const off = await listen<string>("delta", (e) =>
      write((prev) => prev + e.payload),
    );
    try {
      await invoke("playground", { prompt, model });
    } catch (e) {
      error(e);
    } finally {
      off();
      pending(false);
    }
  }
  return (
    <>
      <section>
        <div className="line spread wrap">
          <code>POST {base(s)}/responses</code>
          <select value={model} onChange={(e) => choose(e.target.value)}>
            {s.config.models.map((m) => (
              <option key={m.id}>{m.id}</option>
            ))}
          </select>
        </div>
        <textarea
          rows={6}
          placeholder={t("Enter a prompt", "输入提示词")}
          value={prompt}
          onChange={(e) => set(e.target.value)}
        />
        <div className="line">
          {busy ? (
            <Button onClick={() => run("cancel_test")}>
              <Square />
              {t("Cancel", "取消")}
            </Button>
          ) : (
            <Button
              variant="default"
              disabled={!s.running || !prompt.trim()}
              onClick={send}
            >
              <Play />
              {t("Send request", "发送请求")}
            </Button>
          )}
          <small>
            {s.running
              ? t(
                  "Uses the active proxy and account pool.",
                  "使用当前代理与账号池。",
                )
              : t("Start the proxy to test.", "请先启动代理。")}
          </small>
        </div>
      </section>
      <section>
        <h2>{t("Streaming output", "流式输出")}</h2>
        <pre>{output || (busy ? "…" : "—")}</pre>
      </section>
    </>
  );
}
export function Settings({ s, t, run }: PageProps) {
  const [config, set] = useState(s.config),
    [auto, toggle] = useState(s.autostart),
    [key, setKey] = useState<string | null>(null),
    [proxy, setProxy] = useState<string | null>(null);
  const secret = (
    label: string,
    exists: boolean,
    field: string | null,
    change: (v: string | null) => void,
    placeholder: string,
  ) => (
    <div className="line end wrap">
      <label>
        {label}
        <input
          type="password"
          autoComplete="off"
          placeholder={
            exists && field === null
              ? t("Saved · leave unchanged", "已保存 · 保持不变")
              : placeholder
          }
          value={field ?? ""}
          onChange={(e) => change(e.target.value || null)}
        />
      </label>
      {exists && (
        <Button onClick={() => change(field === "" ? null : "")}>
          {field === "" ? t("Undo removal", "撤销移除") : t("Remove", "移除")}
        </Button>
      )}
    </div>
  );
  return (
    <>
      <section>
        <div className="line">
          <Settings2 size={18} />
          <h2>{t("Local proxy", "本地代理")}</h2>
        </div>
        <p>
          {t(
            "Only 127.0.0.1 is allowed. Without a key, any local process can use your accounts.",
            "仅允许监听 127.0.0.1。未启用密钥时，本机其他进程可使用你的账号。",
          )}
        </p>
        <div className="line wrap">
          <label>
            {t("Port", "端口")}
            <input
              type="number"
              min={1}
              max={65535}
              value={config.port}
              onChange={(e) => set({ ...config, port: +e.target.value })}
            />
          </label>
          <label>
            {t("Concurrent requests per account", "单账号并发上限")}
            <input
              type="number"
              min={1}
              max={128}
              value={config.limit}
              onChange={(e) => set({ ...config, limit: +e.target.value })}
            />
          </label>
        </div>
        <div className="fields">
          {secret(
            t("Local API key", "本地 API 密钥"),
            s.key,
            key,
            setKey,
            t("Optional Bearer key", "可选 Bearer 密钥"),
          )}
          {secret(
            t("Upstream proxy URL", "上游代理地址"),
            s.proxy,
            proxy,
            setProxy,
            "http://127.0.0.1:10808",
          )}
        </div>
        <p>
          {t(
            "Blank fields keep saved values. Use Remove to clear them.",
            "留空保留已保存值。选择移除以清空。",
          )}
        </p>
      </section>
      <section>
        <h2>{t("Application", "应用")}</h2>
        <div className="fields">
          <label>
            {t("Language", "语言")}
            <select
              value={config.language}
              onChange={(e) => set({ ...config, language: e.target.value })}
            >
              <option value="system">{t("System", "跟随系统")}</option>
              <option value="en">English</option>
              <option value="zh">简体中文</option>
            </select>
          </label>
          <label className="line">
            <input
              type="checkbox"
              checked={auto}
              onChange={(e) => toggle(e.target.checked)}
            />
            {t("Launch at Windows sign-in", "登录 Windows 时启动")}
          </label>
        </div>
        <p>
          {t(
            "Proxy starts manually. Closing the window keeps the app in the tray.",
            "代理始终手动启动。关闭窗口后应用驻留托盘。",
          )}
        </p>
        <code>{s.dir}</code>
        <p>
          {t(
            "Secrets are stored as plaintext JSON. Protect this folder.",
            "凭据以明文 JSON 保存。请保护此文件夹。",
          )}
        </p>
      </section>
      <div className="line">
        <Button
          disabled={s.running}
          variant="default"
          onClick={async () => {
            if (
              await run(
                "save",
                { config, key, proxy, autostart: auto },
                t("Settings saved", "设置已保存"),
              )
            ) {
              setKey(null);
              setProxy(null);
            }
          }}
        >
          <Save />
          {t("Save settings", "保存设置")}
        </Button>
        {s.running && (
          <small>{t("Stop proxy to save.", "请停止代理后保存。")}</small>
        )}
      </div>
    </>
  );
}
