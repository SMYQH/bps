import { useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { invoke } from "@tauri-apps/api/core";
import {
  Copy,
  MessageSquarePlus,
  Send,
  Square,
  MessagesSquare,
} from "lucide-react";
import { Button } from "../components/ui/button";
import { MessageView } from "../components/MessageView";
import { base, type PageProps } from "../types";

type Exchange = { request: string; response: string };
type Result = Exchange & {
  text: string;
  status: "completed" | "incomplete" | "failed" | "cancelled";
  upstream: Exchange;
};
type Turn = { prompt: string; model: string; result: Result };
type Part = keyof Exchange;

function Inspector({
  turn,
  part,
  close,
  t,
  error,
}: Pick<PageProps, "t" | "error"> & {
  turn: Turn;
  part: Part;
  close: () => void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [source, setSource] = useState<"local" | "upstream">("local");
  const [view, setView] = useState(part);
  const [copied, setCopied] = useState("");
  const raw = (source === "local" ? turn.result : turn.result.upstream)[view];
  useEffect(() => {
    dialog.current?.showModal();
  }, []);
  return (
    <dialog
      ref={dialog}
      className="raw-exchange"
      aria-labelledby="exchange-title"
      onClose={close}
    >
      <section>
        <div className="line spread">
          <h2 id="exchange-title">{t("Original messages", "原始报文")}</h2>
          <Button size="sm" onClick={() => dialog.current?.close()}>
            {t("Close", "关闭")}
          </Button>
        </div>
        <p>
          {t(
            "Unredacted. Requests can include your local API key. Check before sharing.",
            "内容未经脱敏，请求可能含本地 API 密钥。分享前请检查。",
          )}
        </p>
        <div className="line spread wrap">
          <div className="charttabs line">
            {(["local", "upstream"] as const).map((name) => (
              <button
                key={name}
                aria-pressed={source === name}
                className={source === name ? "chosen" : ""}
                onClick={() => setSource(name)}
              >
                {name === "local"
                  ? t("Local HTTP", "本地 HTTP")
                  : t("Upstream WebSocket", "上游 WebSocket")}
              </button>
            ))}
          </div>
          <div className="charttabs line">
            {(["request", "response"] as const).map((name) => (
              <button
                key={name}
                aria-pressed={view === name}
                className={view === name ? "chosen" : ""}
                onClick={() => setView(name)}
              >
                {name === "request"
                  ? t("Request", "请求")
                  : t("Response", "响应")}
              </button>
            ))}
          </div>
        </div>
        <MessageView key={source + view} raw={raw} t={t} />
        <div className="line spread">
          <small>{turn.model}</small>
          <Button
            size="sm"
            disabled={!raw}
            onClick={() =>
              navigator.clipboard
                .writeText(raw)
                .then(() => setCopied(source + view))
                .catch(error)
            }
          >
            <Copy />
            {copied === source + view
              ? t("Copied", "已复制")
              : t("Copy original", "复制原文")}
          </Button>
        </div>
      </section>
    </dialog>
  );
}

export function Playground({ s, t, run, error }: PageProps) {
  const [prompt, setPrompt] = useState("");
  const [selected, choose] = useState(s.config.models[0].id);
  const model = s.config.models.some((m) => m.id === selected)
    ? selected
    : s.config.models[0].id;
  const [session, setSession] = useState(() => crypto.randomUUID());
  const [turns, setTurns] = useState<Turn[]>([]);
  const [pending, setPending] = useState<{
    prompt: string;
    text: string;
  } | null>(null);
  const [inspect, setInspect] = useState<{ turn: Turn; part: Part } | null>(
    null,
  );
  const thread = useRef<HTMLDivElement>(null);
  const stick = useRef(true);
  const editor = useRef<HTMLTextAreaElement>(null);
  const busy = pending !== null;
  const labels = {
    failed: t("Failed", "失败"),
    incomplete: t("Incomplete", "未完成"),
    cancelled: t("Cancelled", "已取消"),
    completed: t("Completed", "已完成"),
  };
  useEffect(() => {
    const node = thread.current;
    if (node && stick.current) node.scrollTop = node.scrollHeight;
  }, [turns, pending]);

  function reset() {
    if (
      !confirm(
        t(
          "Clear this conversation and its original messages? Copies saved in Request logs will remain.",
          "清除此对话及其原始报文？请求日志中保存的副本仍会保留。",
        ),
      )
    )
      return;
    setTurns([]);
    setSession(crypto.randomUUID());
    setPrompt("");
    editor.current?.focus();
  }
  async function send() {
    if (busy || !s.running || !prompt.trim()) return;
    const history = turns
      .filter(({ result }) => result.status === "completed" && result.text)
      .map(({ prompt, result }) => ({ user: prompt, assistant: result.text }));
    if (
      !confirm(
        t(
          "Send this prompt and completed turns upstream? This consumes account usage.",
          "向上游发送此提示词及已完成的对话？这将消耗账号用量。",
        ),
      )
    )
      return;
    stick.current = true;
    setPending({ prompt, text: "" });
    setPrompt("");
    let off: (() => void) | undefined;
    try {
      off = await listen<string>("delta", (e) =>
        setPending((prev) => prev && { ...prev, text: prev.text + e.payload }),
      );
      const result = await invoke<Result>("playground", {
        prompt,
        model,
        history,
        session,
      });
      setTurns((prev) => [...prev, { prompt, model, result }]);
    } catch (e) {
      setPrompt((prev) => prev || prompt);
      error(e);
    } finally {
      off?.();
      setPending(null);
    }
  }
  return (
    <section className="playground">
      <div className="line spread wrap">
        <h2>{t("Conversation", "连续对话")}</h2>
        <div className="line">
          <select
            aria-label={t("Test model", "测试模型")}
            value={model}
            disabled={busy}
            onChange={(e) => choose(e.target.value)}
          >
            {s.config.models.map((m) => (
              <option key={m.id}>{m.id}</option>
            ))}
          </select>
          <Button size="sm" disabled={busy || !turns.length} onClick={reset}>
            <MessageSquarePlus />
            {t("New conversation", "新对话")}
          </Button>
        </div>
      </div>
      <div
        className="thread"
        role="log"
        aria-label={t("Conversation", "连续对话")}
        ref={thread}
        onScroll={(e) => {
          const el = e.currentTarget;
          stick.current = el.scrollHeight - el.scrollTop - el.clientHeight < 40;
        }}
      >
        {!turns.length && !pending && (
          <div className="thread-empty">
            <MessagesSquare size={30} />
            <strong>{t("Start a conversation", "开始对话")}</strong>
            <small>
              {t(
                "Each request includes previous completed turns. View original messages after each turn.",
                "每次请求携带已完成的历史对话。每轮结束后可查看原始请求和响应。",
              )}
            </small>
          </div>
        )}
        {turns.map((turn, i) => (
          <div className="chat-turn" key={i}>
            <div className="chat-user">{turn.prompt}</div>
            <div className="line wrap">
              <strong>{turn.model}</strong>
              {turn.result.status !== "completed" && (
                <span className="tag bad">{labels[turn.result.status]}</span>
              )}
            </div>
            {turn.result.text && (
              <div className="chat-answer">{turn.result.text}</div>
            )}
            <div className="line chat-actions">
              <button onClick={() => setInspect({ turn, part: "request" })}>
                {t("Raw request", "原始请求")}
              </button>
              <button onClick={() => setInspect({ turn, part: "response" })}>
                {t("Raw response", "原始响应")}
              </button>
              {turn.result.status !== "completed" && (
                <small>{t("Excluded from context", "未加入上下文")}</small>
              )}
            </div>
          </div>
        ))}
        {pending && (
          <div className="chat-turn">
            <div className="chat-user">{pending.prompt}</div>
            <strong>{model}</strong>
            <div className="chat-answer">{pending.text || "…"}</div>
          </div>
        )}
      </div>
      <textarea
        ref={editor}
        aria-label={t("Prompt", "提示词")}
        rows={3}
        placeholder={t("Enter a prompt", "输入提示词")}
        value={prompt}
        onChange={(e) => setPrompt(e.target.value)}
        onKeyDown={(e) => {
          if (e.ctrlKey && e.key === "Enter" && !e.nativeEvent.isComposing) {
            e.preventDefault();
            void send();
          }
        }}
      />
      <div className="line spread wrap">
        <small>
          {s.running ? (
            <code>POST {base(s)}/responses</code>
          ) : (
            t("Start the proxy to test.", "请先启动代理。")
          )}
        </small>
        <div className="line">
          {busy ? (
            <Button onClick={() => run("cancel_test")}>
              <Square />
              {t("Cancel", "取消")}
            </Button>
          ) : (
            <>
              <small>Ctrl + Enter</small>
              <Button
                variant="default"
                disabled={!s.running || !prompt.trim()}
                onClick={send}
              >
                <Send />
                {t("Send request", "发送请求")}
              </Button>
            </>
          )}
        </div>
      </div>
      {inspect && (
        <Inspector
          {...inspect}
          t={t}
          error={error}
          close={() => setInspect(null)}
        />
      )}
    </section>
  );
}
