import { useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { Channel, invoke } from "@tauri-apps/api/core";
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
  Copy,
  ExternalLink,
  FileDown,
  FileUp,
  Fingerprint,
  Globe,
  Link2,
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
  const [used, cool, rejected] = s.status[a.id] ?? [0, 0, false];
  const edit = (enabled: boolean) =>
    run(
      "edit_account",
      { id: a.id, label: name, enabled, weight },
      t("Saved", "已保存"),
    );
  return (
    <section className="account-card">
      <div className="line spread">
        <div className="line">
          <span className={"dot " + (available(s, a) ? "live" : "")} />
          <h2 title={a.label}>{a.label}</h2>
          <span className="tag">
            {a.invalid
              ? t("Invalid file", "文件无效")
              : a.duplicate
                ? t("Duplicate token", "令牌重复")
                : expired(a)
                  ? t("Expired", "已过期")
                  : !a.enabled
                    ? t("Disabled", "停用")
                    : rejected
                      ? t("Request rejected", "请求被拒绝")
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
        {a.enabled && !a.invalid && !a.duplicate && (
          <>
            {" "}
            ·{" "}
            {a.refresh === "failed"
              ? t("Refresh failed. Sign in again.", "续期失败，请重新登录。")
              : a.refresh === "conflict"
                ? t(
                    "Remove duplicate credentials to resume renewal.",
                    "请移除重复凭据以恢复续期。",
                  )
                : a.refresh === "pending"
                  ? t("Refreshing…", "正在续期…")
                  : a.refresh === "auto"
                    ? t("Auto-renewal", "自动续期")
                    : t("Manual renewal", "手动续期")}
          </>
        )}
      </p>
      <div className="line wrap end">
        <label>
          {t("Name", "名称")}
          <input
            value={name}
            maxLength={254}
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
        <Button
          disabled={
            !name.trim() ||
            !Number.isInteger(weight) ||
            weight < 1 ||
            weight > 100
          }
          onClick={() => edit(a.enabled)}
        >
          <Save />
          {t("Save", "保存")}
        </Button>
        <Button
          className="ml-auto"
          disabled={a.invalid}
          onClick={() =>
            confirm(
              t(
                "This JSON contains plaintext OAuth credentials. Anyone with the file can use this account. Save it in a private location?",
                "此 JSON 包含明文 OAuth 凭据。持有文件的人可使用此账号。是否保存到安全的私人目录？",
              ),
            ) &&
            run(
              "export_account",
              { id: a.id },
              t("OAuth JSON exported", "已导出 OAuth JSON"),
            )
          }
        >
          <FileDown />
          {t("Export OAuth JSON", "导出 OAuth JSON")}
        </Button>
        <Button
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
type LoginPrompt = { url: string; code: string | null };

export function Accounts(props: PageProps) {
  const { s, t, error, run, notify } = props;
  const [pending, setPending] = useState(""),
    [prompt, setPrompt] = useState<LoginPrompt>(),
    [submitting, setSubmitting] = useState(false);
  async function login(method: string) {
    setPending(method);
    const channel = new Channel<LoginPrompt>(setPrompt);
    try {
      const duplicate = await invoke<string | null>("login", {
        method,
        prompt: channel,
      });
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
      channel.onmessage = () => {};
      setPrompt(undefined);
      setSubmitting(false);
      setPending("");
    }
  }
  async function copyLink(url: string) {
    try {
      await navigator.clipboard.writeText(url);
      notify(t("Sign-in link copied", "已复制登录链接"));
    } catch {
      error("copy_link_failed");
    }
  }
  async function submitLink(form: HTMLFormElement) {
    const input = form.elements.namedItem("callback") as HTMLInputElement;
    const callback = input.value.trim();
    input.value = "";
    if (!callback || submitting) return;
    setSubmitting(true);
    try {
      await invoke("submit_login_link", { callback });
    } catch (e) {
      setSubmitting(false);
      error(e);
      requestAnimationFrame(() =>
        form.querySelector<HTMLInputElement>("[name=callback]")?.focus(),
      );
    }
  }
  return (
    <>
      <section>
        <h2>{t("Add or reauthorize", "添加或重新授权")}</h2>
        <p>
          {t(
            "The running proxy renews eligible accounts automatically. Confirm replacements for duplicate accounts.",
            "代理运行时自动续期支持刷新的账号。重复账号需确认后替换。",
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
          <Button disabled={!!pending} onClick={() => login("default")}>
            <Globe />
            {t("Default browser", "默认浏览器登录")}
          </Button>
          <Button disabled={!!pending} onClick={() => login("link")}>
            <Link2 />
            {t("Generate link", "生成登录链接")}
          </Button>
          <Button disabled={!!pending} onClick={() => login("import")}>
            <FileUp />
            {t("Import OAuth JSON", "导入 OAuth JSON")}
          </Button>
        </div>
        {prompt ? (
          <div className="notice">
            {prompt.code ? (
              <h3>
                {t(
                  "Enter this code on the sign-in page",
                  "请在授权页面输入设备码",
                )}{" "}
                · <code>{prompt.code}</code>
              </h3>
            ) : (
              <>
                <h3>{t("Browser sign-in", "浏览器授权")}</h3>
                <p>
                  {t(
                    "This link expires in 15 minutes. Keep the link and redirect URL private.",
                    "登录链接 15 分钟内有效。请勿分享登录链接或回调地址。",
                  )}
                </p>
              </>
            )}
            {!submitting && (
              <>
                <div className="line wrap">
                  <input
                    className="flex-1 min-w-40"
                    readOnly
                    value={prompt.url}
                    aria-label={t("Sign-in link", "登录链接")}
                    onFocus={(e) => e.target.select()}
                  />
                  <Button onClick={() => copyLink(prompt.url)}>
                    <Copy />
                    {t("Copy link", "复制链接")}
                  </Button>
                  {prompt.code ? (
                    <Button
                      onClick={() => run("integration", { action: "device" })}
                    >
                      <ExternalLink />
                      {t("Open sign-in page", "打开登录页面")}
                    </Button>
                  ) : (
                    <Button onClick={() => run("open_login_link")}>
                      <ExternalLink />
                      {t("Open default browser", "打开默认浏览器")}
                    </Button>
                  )}
                </div>
                {!prompt.code && (
                  <p>
                    {t(
                      "After approval, paste the full bps.openai.com redirect URL from the browser address bar. If the address disappears, cancel and use device code login.",
                      "授权后，粘贴浏览器地址栏中完整的 bps.openai.com 回调地址。若地址已消失，请取消并使用设备码登录。",
                    )}
                  </p>
                )}
              </>
            )}
            {prompt.code ? (
              <Button onClick={() => run("cancel_login")}>
                {t("Cancel", "取消")}
              </Button>
            ) : (
              <form
                className="line wrap"
                autoComplete="off"
                onSubmit={(e) => {
                  e.preventDefault();
                  void submitLink(e.currentTarget);
                }}
              >
                {submitting ? (
                  <span>{t("Completing sign-in…", "正在完成登录…")}</span>
                ) : (
                  <>
                    <input
                      className="flex-1 min-w-40"
                      type="password"
                      name="callback"
                      autoComplete="off"
                      spellCheck={false}
                      required
                      maxLength={16384}
                      placeholder={t("Paste redirect URL", "粘贴完整回调地址")}
                      aria-label={t("Redirect URL", "回调地址")}
                    />
                    <Button type="submit" variant="default">
                      {t("Finish sign-in", "完成登录")}
                    </Button>
                  </>
                )}
                <Button type="button" onClick={() => run("cancel_login")}>
                  {t("Cancel", "取消")}
                </Button>
              </form>
            )}
          </div>
        ) : (
          pending && (
            <div className="notice line">
              {t("Waiting for authorization…", "等待授权…")}
              {pending !== "import" && (
                <Button onClick={() => run("cancel_login")}>
                  {t("Cancel", "取消")}
                </Button>
              )}
            </div>
          )
        )}
        <p>
          {t(
            "Credentials are stored in plaintext JSON. Copying the data directory copies your tokens.",
            "凭据明文保存在 JSON 中。复制数据目录会同时复制令牌。",
          )}
        </p>
      </section>
      <div className="pool-heading">
        <h2>
          {t("Account pool", "账号池")}{" "}
          <span className="tag">{s.accounts.length}</span>
        </h2>
        <p>
          {t(
            "New sessions follow weights. Active sessions keep their account until it becomes unavailable.",
            "新会话按权重分配。原账号不可用时切换，此后沿用新账号。",
          )}
        </p>
      </div>
      {s.accounts.map((a) => (
        <AccountRow key={a.id} a={a} {...props} />
      ))}
    </>
  );
}
export function Models({ s, t, run }: PageProps) {
  const [models, set] = useState(s.config.models);
  const invalid = models.some((m) => !/^[a-zA-Z0-9._/-]{1,120}$/.test(m.id));
  const duplicate = new Set(models.map((m) => m.id)).size !== models.length;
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
          <div className="line wrap end model-fields">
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
          <div className="line wrap mt-3 account-choices">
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
      {(invalid || duplicate) && (
        <span className="validation" role="alert">
          {invalid
            ? t(
                "Enter a model ID using letters, digits, dots, underscores, slashes or hyphens (1–120 characters).",
                "模型 ID 需为 1–120 个字符，可使用英文字母、数字、点、下划线、斜线或连字符。",
              )
            : t("Model IDs must be unique.", "模型 ID 不能重复。")}
        </span>
      )}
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
          disabled={s.running || invalid || duplicate}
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
    [selected, choose] = useState(s.config.models[0].id),
    [busy, pending] = useState(false);
  const model = s.config.models.some((m) => m.id === selected)
    ? selected
    : s.config.models[0].id;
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
          <select
            aria-label={t("Test model", "测试模型")}
            value={model}
            onChange={(e) => choose(e.target.value)}
          >
            {s.config.models.map((m) => (
              <option key={m.id}>{m.id}</option>
            ))}
          </select>
        </div>
        <textarea
          aria-label={t("Prompt", "提示词")}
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
        <pre className="output">
          {output ||
            (busy
              ? "…"
              : t(
                  "Send a request to see the response here.",
                  "发送请求后，响应将显示在这里。",
                ))}
        </pre>
      </section>
    </>
  );
}
export function Settings({ s, t, run }: PageProps) {
  const [config, set] = useState(s.config),
    [auto, toggle] = useState(s.autostart),
    [key, setKey] = useState<string | null>(null),
    [proxy, setProxy] = useState<string | null>(null);
  const invalidPort =
    !Number.isInteger(config.port) || config.port < 1 || config.port > 65535;
  const invalidLimit =
    !Number.isInteger(config.limit) || config.limit < 1 || config.limit > 128;
  const secret = (
    label: string,
    exists: boolean,
    field: string | null,
    change: (v: string | null) => void,
    placeholder: string,
    saved = t("Saved · leave unchanged", "已保存 · 保持不变"),
  ) => (
    <div className="line end wrap">
      <label>
        {label}
        <input
          type="password"
          autoComplete="off"
          placeholder={exists && field === null ? saved : placeholder}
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
              aria-invalid={invalidPort}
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
              aria-invalid={invalidLimit}
              value={config.limit}
              onChange={(e) => set({ ...config, limit: +e.target.value })}
            />
          </label>
        </div>
        {(invalidPort || invalidLimit) && (
          <p className="validation" role="alert">
            {invalidPort
              ? t(
                  "Port must be an integer from 1 to 65535.",
                  "端口必须是 1 到 65535 的整数。",
                )
              : t(
                  "Concurrency must be an integer from 1 to 128.",
                  "并发上限必须是 1 到 128 的整数。",
                )}
          </p>
        )}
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
            t("Direct connection", "直连"),
            s.defaultProxy ? "http://127.0.0.1:10808" : undefined,
          )}
        </div>
        <p>
          {t(
            "Blank fields keep saved values. To connect directly, remove the upstream proxy and save.",
            "留空保留已保存值。如需直连，请移除上游代理并保存。",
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
          disabled={s.running || invalidPort || invalidLimit}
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
