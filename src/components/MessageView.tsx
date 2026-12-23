import { useMemo, useState } from "react";
import { parseMessage } from "../message";
import type { Lang } from "../types";

export function MessageView({
  raw,
  t,
  parameters,
}: {
  raw: string;
  t: Lang;
  parameters?: [string, string][];
}) {
  const [original, setOriginal] = useState(false);
  const { head, json, parts } = useMemo(() => parseMessage(raw), [raw]);
  const content = useMemo(
    () =>
      parts.map((part, i) =>
        typeof part === "string" ? (
          part
        ) : (
          <span className={"json-" + part.kind} key={i}>
            {part.text}
          </span>
        ),
      ),
    [parts],
  );
  if (!raw) return <pre>{t("No data captured.", "未捕获到报文。")}</pre>;
  const request = t("Request parameters", "请求参数");
  const header = head.startsWith("POST ")
    ? request
    : t("Response headers", "响应头");
  const title = json
    ? t("JSON content", "JSON 内容")
    : t("Message body", "报文内容");
  const heading = parameters ? request : head ? header : title;
  return (
    <>
      <div className="line spread">
        <h3>{original ? t("Original message", "原始报文") : heading}</h3>
        <div className="charttabs line">
          {[false, true].map((value) => (
            <button
              key={String(value)}
              aria-pressed={original === value}
              className={original === value ? "chosen" : ""}
              onClick={() => setOriginal(value)}
            >
              {value ? t("Original", "原文") : t("Parsed", "解析")}
            </button>
          ))}
        </div>
      </div>
      <div className="message-view" key={String(original)}>
        {original ? (
          <pre>{raw}</pre>
        ) : (
          <>
            {parameters && (
              <dl role="group" aria-label={request} className="message-params">
                {parameters.map(([name, value]) => (
                  <div key={name}>
                    <dt>{name}</dt>
                    <dd>{value}</dd>
                  </div>
                ))}
              </dl>
            )}
            {head && !parameters && (
              <div role="group" aria-label={header} className="message-head">
                <code>{head}</code>
              </div>
            )}
            {(parameters || head) && (
              <h3 className="line">
                {title}
                {parameters && head && <span className="tag">{head}</span>}
              </h3>
            )}
            <pre role="group" aria-label={title}>
              <code>{content}</code>
            </pre>
          </>
        )}
      </div>
    </>
  );
}
