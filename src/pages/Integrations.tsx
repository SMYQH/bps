import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Button } from "../components/ui/button";
import { base, type PageProps } from "../types";
import { ArrowDownToLine, Eye, Undo2 } from "lucide-react";
type Preview = {
  before: unknown;
  after: unknown;
  path: string;
  revision: string;
  restore: boolean;
  conflict: boolean;
  invalid_current: boolean;
  removed_auth: boolean;
  same: boolean;
};
export function Integrations({ s, run, error, t }: PageProps) {
  const [view, set] = useState<Preview | null>(null);
  const cc = s.mode === "cc";
  const action = (action: string) => {
    set(null);
    return run("integration", { action });
  };
  async function preview(restore: boolean) {
    try {
      set({ ...(await invoke<Preview>("codex", { restore })), restore });
    } catch (e) {
      error(e);
    }
  }
  async function apply() {
    if (
      !view ||
      !confirm(
        view.removed_auth
          ? t(
              "Back up the config, remove existing smarter_gpt authentication and apply these settings?",
              "备份配置、移除 smarter_gpt 的旧认证设置并应用更改？",
            )
          : t(
              "Back up the current config and apply this change?",
              "备份当前配置并应用此更改？",
            ),
      )
    )
      return;
    if (
      await run(
        "codex",
        { restore: view.restore, revision: view.revision },
        t(
          "Codex configuration saved. Restart Codex.",
          "已保存配置。请重启 Codex。",
        ),
      )
    )
      set(null);
  }
  return (
    <>
      <section>
        <div className="line spread">
          <h2>{t("Provider management", "供应商管理")}</h2>
          <select
            aria-label={t("Provider management", "供应商管理")}
            value={s.mode}
            onChange={(e) => action(e.target.value)}
          >
            <option value="direct">{t("Direct", "直接管理")}</option>
            <option value="cc">CC Switch</option>
          </select>
        </div>
        <p>
          CC Switch ·{" "}
          {s.cc
            ? t("Detected", "已检测到")
            : t("Protocol not registered", "协议未注册")}
        </p>
        <div className="line wrap">
          <code>{base(s)}</code>
          <span className="tag model-tag" title={s.config.models[0].id}>
            {s.config.models[0].id}
          </span>
          <span className="tag">{s.key ? "API Key" : t("No key", "免密")}</span>
        </div>
      </section>
      {cc ? (
        <section>
          <h2>CC Switch</h2>
          <p>
            {t(
              "CC Switch owns provider selection. Import only if Smarter GPT is absent. Confirm inside CC Switch.",
              "由 CC Switch 负责切换。仅当没有 Smarter GPT 时导入，并在 CC Switch 内确认。",
            )}
          </p>
          <p>
            {s.key
              ? t(
                  "Replace local-placeholder with the local API key inside CC Switch.",
                  "请在 CC Switch 中将 local-placeholder 替换为本地 API 密钥。",
                )
              : t(
                  "The placeholder has no privileges.",
                  "占位密钥没有任何权限。",
                )}
          </p>
          {s.sent ? (
            <>
              <div className="notice">
                {t(
                  "Import sent to Windows · confirm in CC Switch",
                  "导入请求已发送给 Windows，请在 CC Switch 中确认",
                )}
                <br />
                {s.sent}
              </div>
              <p>
                {t(
                  "To update, edit the existing provider with the values above. Reimport creates duplicates.",
                  "更新时请按上方参数编辑已有供应商。重复导入将新增条目。",
                )}
              </p>
              <Button
                onClick={() =>
                  confirm(
                    t(
                      "Was the import cancelled or provider removed in CC Switch?",
                      "确认导入已取消或已删除 CC Switch 中的供应商？",
                    ),
                  ) && action("reset")
                }
              >
                {t("Cancelled or removed", "已取消或移除")}
              </Button>
            </>
          ) : (
            <Button
              variant="default"
              disabled={!s.cc}
              onClick={() =>
                confirm(
                  t(
                    "Confirm Smarter GPT is absent from CC Switch.",
                    "请确认 CC Switch 内没有 Smarter GPT。",
                  ),
                ) && action("import")
              }
            >
              <ArrowDownToLine />
              {t("Import into CC Switch", "导入 CC Switch")}
            </Button>
          )}
        </section>
      ) : (
        <section>
          <h2>Codex · config.toml</h2>
          <p>
            {t(
              "Preview the dedicated provider and model settings before writing. Backup and restore cover the whole file.",
              "写入前预览专用供应商和模型设置。备份和恢复针对完整文件。",
            )}
          </p>
          {s.key && (
            <div className="notice">
              {t(
                "Set SMARTER_GPT_API_KEY in the Codex process environment before starting Codex.",
                "启动 Codex 前，在进程环境中设置 SMARTER_GPT_API_KEY。",
              )}
            </div>
          )}
          <div className="line">
            <Button onClick={() => preview(false)}>
              <Eye />
              {t("Preview changes", "预览更改")}
            </Button>
            <Button disabled={!s.backup} onClick={() => preview(true)}>
              <Undo2 />
              {t("Preview restore", "预览恢复")}
            </Button>
          </div>
          {view && (
            <>
              <p>{view.path}</p>
              {view.removed_auth && (
                <div className="notice">
                  {t(
                    "Applying these settings removes existing auth commands, bearer tokens, Authorization headers and OpenAI login requirements from smarter_gpt. The backup retains them.",
                    "应用后将移除 smarter_gpt 的旧认证命令、Bearer 令牌、Authorization 请求头和 OpenAI 登录要求。备份会保留这些设置。",
                  )}
                </div>
              )}
              {view.conflict && (
                <div className="notice">
                  {t(
                    "File changed since backup. Restore overwrites unrelated changes too.",
                    "备份后文件已变化。恢复也会覆盖其他更改。",
                  )}
                </div>
              )}
              <div className="preview">
                {[view.before, view.after].map((x, i) => (
                  <div key={i}>
                    <h3>{i ? t("After", "更改后") : t("Before", "更改前")}</h3>
                    <pre>
                      {!i && view.invalid_current
                        ? t(
                            "Invalid TOML. A copy will be saved before restoring.",
                            "当前 TOML 语法错误。恢复前将备份原文件。",
                          )
                        : x
                          ? JSON.stringify(x, null, 2)
                          : t("File absent", "文件不存在")}
                    </pre>
                  </div>
                ))}
              </div>
              <Button variant="default" disabled={view.same} onClick={apply}>
                {view.same
                  ? t("No changes", "无需更改")
                  : view.restore
                    ? t("Back up and restore", "备份并恢复")
                    : t("Back up and apply", "备份并应用")}
              </Button>
            </>
          )}
        </section>
      )}
    </>
  );
}
