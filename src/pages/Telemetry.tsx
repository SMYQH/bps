import { useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Button } from "../components/ui/button";
import { MessageView } from "../components/MessageView";
import {
  Activity,
  ArrowRight,
  Check,
  Copy,
  Inbox,
  Plus,
  Timer,
  Trash2,
  Users,
  Waypoints,
} from "lucide-react";
import { available, base, type PageProps, type Row } from "../types";
import {
  total,
  buckets,
  cacheRate,
  uncached,
  costUSD,
  type Minute,
} from "../metrics";
const fmt = (v: number | null) => (v == null ? "—" : v.toLocaleString());
const time = (v: number) =>
  new Date(v).toLocaleTimeString([], {
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
    hour12: false,
  });
const pct = (n: number, d: number) =>
  d ? Math.round((n / d) * 100) + "%" : "—";
type Group = [
  key: string,
  count: number,
  input: number | null,
  output: number | null,
  missing: number,
  microcents: number | null,
  priced: number,
  cached: number | null,
  inputWithCacheData: number | null,
];
type LogSnapshot = { rowid: number; since: number };
type Metrics = {
  rows: Row[];
  more: boolean;
  snapshot: number | null;
  today: [number, number, number];
  minutes: Minute[];
  groups: Group[];
  totals?: Group | null;
};
const empty: Metrics = {
  rows: [],
  more: false,
  snapshot: null,
  today: [0, 0, 0],
  minutes: [],
  groups: [],
};

function useMetrics(
  { revision, error }: PageProps,
  view: string,
  range = "today",
  search = "",
  offset = 0,
  snapshot: LogSnapshot | null = null,
) {
  const query = useMemo(
    () => ({ view, range, search, offset, snapshot }),
    [view, range, search, offset, snapshot],
  );
  const [data, setData] = useState({ ...empty, since: 0, query });
  const liveRevision = snapshot === null ? revision : 0;
  const report = useRef(error);
  report.current = error;
  useEffect(() => {
    const { view, range, search, offset, snapshot } = query;
    let stale = false;
    const timer = setTimeout(
      () => {
        const since =
          snapshot?.since ??
          (range === "today"
            ? new Date().setHours(0, 0, 0, 0)
            : Date.now() - Number(range) * 86400000);
        invoke<Metrics>("metrics", {
          query: {
            view,
            since,
            search,
            offset,
            snapshot: snapshot?.rowid ?? null,
          },
        })
          .then((value) => {
            if (!stale) setData({ ...value, since, query });
          })
          .catch((e) => {
            if (!stale) report.current(e);
          });
      },
      search ? 180 : 0,
    );
    return () => {
      stale = true;
      clearTimeout(timer);
    };
  }, [liveRevision, query]);
  return { ...data, current: data.query === query };
}

export function Dashboard(props: PageProps) {
  const { s, t, go, notify, error } = props;
  const {
    rows,
    today: [requests, success, ms],
    minutes,
  } = useMetrics(props, "dashboard");
  const ready = s.accounts.filter((a) => available(s, a));
  const [range, setRange] = useState(30);
  const [chart, setChart] = useState("requests");
  const now = Date.now();
  const data = buckets(minutes, now, range, chart === "duration");
  const max = Math.max(4, Math.ceil(Math.max(...data) / 4) * 4);
  const points = data
    .map((n, i) => [(i * 600) / (range - 1), 122 - (116 * n) / max].join(","))
    .join(" ");
  const weights = ready.reduce((w, a) => w + a.weight, 0);
  return (
    <>
      <section className="hero">
        <div>
          <div className="line">
            <span className={"dot " + (s.running ? "live" : "")} />
            <strong>
              {s.running
                ? t("Proxy running", "代理运行中")
                : t("Proxy stopped", "代理已停止")}
            </strong>
            <span className="tag">
              {s.key ? "API Key" : t("Local only", "仅本机")}
            </span>
          </div>
          <div className="line">
            <code>{base(s)}</code>
            <Button
              title={t("Copy base URL", "复制基础地址")}
              variant="ghost"
              size="icon"
              onClick={() =>
                navigator.clipboard
                  .writeText(base(s))
                  .then(() => notify(t("Base URL copied", "已复制基础地址")))
                  .catch(error)
              }
            >
              <Copy />
            </Button>
          </div>
          <small title={s.config.models[0].id}>
            {t("Default model", "默认模型")} · {s.config.models[0].id}
          </small>
        </div>
        <svg
          aria-hidden="true"
          className="wave"
          viewBox="0 0 440 145"
          preserveAspectRatio="none"
        >
          {Array.from({ length: 12 }, (_, i) => (
            <path
              key={i}
              d={
                "M0 78 C120 " +
                (140 - i * 11) +
                " 137 " +
                (-70 + i * 18) +
                " 240 " +
                (57 + i * 3) +
                " S390 " +
                (180 - i * 18) +
                " 485 " +
                (20 + i * 5)
              }
              fill="none"
              stroke="var(--blue)"
              strokeOpacity=".28"
              strokeWidth="1.35"
            />
          ))}
        </svg>
      </section>
      <div className="stats">
        {(
          [
            [Activity, t("Requests today", "今日请求"), fmt(requests)],
            [Waypoints, t("Active now", "当前并发"), s.active],
            [Check, t("Success today", "今日成功率"), pct(success, requests)],
            [
              Timer,
              t("Avg. duration", "平均耗时"),
              requests ? fmt(Math.round(ms / requests)) + " ms" : "—",
            ],
          ] as const
        ).map(([Icon, label, v]) => (
          <section key={label} className="stat">
            <div className="line">
              <Icon size={17} />
              {label}
            </div>
            <b>{v}</b>
          </section>
        ))}
      </div>
      <div className="panels">
        <section>
          <div className="line spread">
            <h2>{t("Live traffic", "实时流量")}</h2>
            <select
              aria-label={t("Time range", "时间范围")}
              value={range}
              onChange={(e) => setRange(+e.target.value)}
            >
              {[15, 30, 60].map((n) => (
                <option key={n} value={n}>
                  {n} {t("min", "分钟")}
                </option>
              ))}
            </select>
          </div>
          <div className="line charttabs">
            {["requests", "duration"].map((name, i) => (
              <button
                key={name}
                aria-pressed={chart === name}
                className={chart === name ? "chosen" : ""}
                onClick={() => setChart(name)}
              >
                {i
                  ? t("Duration (ms)", "耗时 (ms)")
                  : t("Requests / min", "每分钟请求")}
              </button>
            ))}
          </div>
          <div className="chart">
            <div className="scale">
              {[4, 3, 2, 1, 0].map((v) => (
                <span key={v}>{(max * v) / 4}</span>
              ))}
            </div>
            <svg
              viewBox="0 0 600 130"
              preserveAspectRatio="none"
              role="img"
              aria-label={data.join(", ")}
            >
              {[0, 1, 2, 3, 4].map((i) => (
                <path
                  key={i}
                  d={"M0 " + (6 + i * 29) + "h600"}
                  stroke="var(--line)"
                  strokeDasharray="4 3"
                />
              ))}
              <polygon
                points={"0,122 " + points + " 600,122"}
                fill="var(--blue)"
                fillOpacity=".10"
              />
              <polyline
                points={points}
                stroke="var(--blue)"
                strokeWidth="2"
                fill="none"
                vectorEffect="non-scaling-stroke"
              />
              {data.map((v, i) => (
                <rect
                  key={i}
                  x={((i - 0.5) * 600) / (range - 1)}
                  y="0"
                  height="130"
                  width={600 / (range - 1)}
                  fill="transparent"
                >
                  <title>
                    {time(now - (range - 1 - i) * 60000)} · {v}
                  </title>
                </rect>
              ))}
            </svg>
            {!data.some(Boolean) && (
              <small className="center">
                {t("No traffic in this period", "这段时间内暂无流量")}
              </small>
            )}
          </div>
          <div className="line spread times">
            <span>{time(now - (range - 1) * 60000).slice(0, 5)}</span>
            <span>{time(now - (range - 1) * 30000).slice(0, 5)}</span>
            <span>{t("Now", "现在")}</span>
          </div>
        </section>
        <section className="pool">
          <div className="line spread">
            <h2>{t("Account pool", "账号池")}</h2>
            <Button
              variant="ghost"
              size="icon"
              title={t("Manage accounts", "管理账号")}
              onClick={() => go(1)}
            >
              <ArrowRight />
            </Button>
          </div>
          {s.accounts.length ? (
            <>
              <p>
                {ready.length} / {s.accounts.length} {t("available", "可用")}
              </p>
              {s.accounts.slice(0, 4).map((a) => (
                <div className="weight" key={a.id}>
                  <div className="line spread">
                    <span title={a.label}>{a.label}</span>
                    <small>
                      {available(s, a)
                        ? pct(a.weight, weights)
                        : t("Unavailable", "不可用")}
                    </small>
                  </div>
                  <progress
                    aria-label={a.label}
                    max={weights || 1}
                    value={available(s, a) ? a.weight : 0}
                  />
                </div>
              ))}
            </>
          ) : (
            <div className="empty">
              <Users />
              <h3>{t("Add your first account", "添加首个账号")}</h3>
              <p>
                {t("Sign in or import BPS OAuth.", "登录或导入 BPS OAuth。")}
              </p>
              <Button onClick={() => go(1)}>
                <Plus />
                {t("Add account", "添加账号")}
              </Button>
            </div>
          )}
        </section>
      </div>
      <section>
        <div className="line spread">
          <h2>{t("Recent requests", "最近请求")}</h2>
          <Button variant="ghost" size="sm" onClick={() => go(2)}>
            {t("View all", "查看全部")}
            <ArrowRight />
          </Button>
        </div>
        <Table {...props} rows={rows.slice(0, 5)} />
      </section>
    </>
  );
}
type DetailPart = "request" | "response" | "error";
type LogDetail = { row: Row } & Partial<Record<DetailPart, string>>;

function Table({
  s,
  rows,
  t,
  error,
  filtered,
}: PageProps & { rows: Row[]; filtered?: boolean }) {
  const modal = useRef<HTMLDialogElement>(null);
  const [detail, setDetail] = useState<LogDetail | null>(null);
  const [part, setPart] = useState<DetailPart>("request");
  const raw = detail?.[part] ?? "";
  const [copied, setCopied] = useState(false);
  function account(row: Row) {
    return (
      s.accounts.find((a) => a.id === row.account)?.label ??
      (row.account.slice(0, 6) || "—")
    );
  }
  async function showDetail(row: Row) {
    try {
      const args = { id: row.id };
      const exchange = row.has_success
        ? await invoke<{ request: string; response: string }>(
            "success_detail",
            args,
          ).catch((e) => {
            if (e === "detail_expired" && row.has_upstream_error) return null;
            throw e;
          })
        : null;
      const upstream = row.has_upstream_error
        ? await invoke<string>("upstream_error", args)
        : undefined;
      setDetail({
        row: { ...row, has_success: !!exchange },
        ...exchange,
        error: upstream,
      });
      setPart(exchange ? "request" : "error");
      setCopied(false);
      modal.current?.showModal();
    } catch (e) {
      error(e);
    }
  }
  if (!rows.length)
    return (
      <div className="empty small">
        <Inbox />
        {filtered
          ? t("No matching requests", "没有匹配的请求")
          : t("No requests yet", "暂无请求")}
      </div>
    );
  return (
    <div className="scroll">
      <table>
        <thead>
          <tr>
            {[
              t("Time", "时间"),
              t("Account", "账号"),
              t("Model", "模型"),
              t("Result", "结果"),
              t("First delta", "首个增量"),
              t("Duration", "耗时"),
              t("In / Out", "输入 / 输出"),
              t("Uncached input / Hit rate", "未缓存输入 / 命中率"),
            ].map((v) => (
              <th key={v}>{v}</th>
            ))}
          </tr>
        </thead>
        <tbody>
          {rows.map((r) => (
            <tr key={r.id}>
              <td title={r.id}>
                {new Date(r.at).toLocaleDateString()} {time(r.at)}
              </td>
              <td>{account(r)}</td>
              <td title={r.model}>
                {r.model}{" "}
                {r.test && <span className="tag">{t("Test", "测试")}</span>}
              </td>
              <td>
                {r.has_success || r.has_upstream_error ? (
                  <button
                    className={"tag " + (r.outcome === "ok" ? "good" : "bad")}
                    title={t("View request details", "查看请求详情")}
                    aria-haspopup="dialog"
                    onClick={() => void showDetail(r)}
                  >
                    {r.outcome.split("/")[0]} · {t("Details", "详情")}
                  </button>
                ) : (
                  <span
                    title={r.outcome}
                    className={"tag " + (r.outcome === "ok" ? "good" : "bad")}
                  >
                    {r.outcome.split("/")[0]}
                  </span>
                )}
                {r.outcome.includes("/") && (
                  <small className="block">{r.outcome.split("/")[1]}</small>
                )}
              </td>
              <td>{r.first_ms == null ? "—" : r.first_ms + " ms"}</td>
              <td>{r.ms} ms</td>
              <td>
                {fmt(r.input)} / {fmt(r.output)}
              </td>
              <td>
                {fmt(uncached(r.input, r.cached_input))} /{" "}
                {cacheRate(r.cached_input, r.input)}
              </td>
            </tr>
          ))}
        </tbody>
      </table>
      <dialog
        ref={modal}
        className={detail?.row.has_success ? "raw-exchange" : "error-detail"}
        aria-labelledby="error-title"
        onClose={() => setDetail(null)}
      >
        <section>
          <div className="line spread">
            <h2 id="error-title">
              {detail?.row.has_success
                ? t("Request details", "请求详情")
                : t("Original upstream error", "上游原始错误")}
            </h2>
            <Button size="sm" onClick={() => modal.current?.close()}>
              {t("Close", "关闭")}
            </Button>
          </div>
          <p>
            {t(
              "Unredacted. Check for sensitive data before sharing.",
              "内容未经脱敏，分享前请检查敏感信息。",
            )}
          </p>
          {detail?.row.has_success && (
            <div className="charttabs line w-fit">
              {(["request", "response", "error"] as const).map((name) =>
                detail[name] !== undefined ? (
                  <button
                    key={name}
                    aria-pressed={part === name}
                    className={part === name ? "chosen" : ""}
                    onClick={() => {
                      setPart(name);
                      setCopied(false);
                    }}
                  >
                    {name === "request"
                      ? t("Request", "请求")
                      : name === "response"
                        ? t("Final response", "最终响应")
                        : t("Upstream error", "上游错误")}
                  </button>
                ) : null,
              )}
            </div>
          )}
          {detail && (
            <MessageView
              key={part}
              raw={raw}
              t={t}
              parameters={[
                [t("Model", "模型"), detail.row.model],
                [t("Account", "账号"), account(detail.row)],
                [t("Request ID", "请求 ID"), detail.row.id],
              ]}
            />
          )}
          <Button
            size="sm"
            className="mt-3"
            onClick={() =>
              detail &&
              navigator.clipboard
                .writeText(raw)
                .then(() => setCopied(true))
                .catch(error)
            }
          >
            <Copy />
            {copied
              ? t("Copied", "已复制")
              : part === "error"
                ? t("Copy error", "复制错误详情")
                : t("Copy original", "复制原文")}
          </Button>
        </section>
      </dialog>
    </div>
  );
}
export function History(props: PageProps & { usage: boolean }) {
  const { s, t, usage, run } = props;
  const [search, setSearch] = useState(""),
    [range, setRange] = useState("7"),
    [by, setBy] = useState("model"),
    [offset, setOffset] = useState(0),
    [snapshot, freeze] = useState<LogSnapshot | null>(null);
  const {
    rows,
    groups,
    totals: checkedTotals,
    more,
    snapshot: boundary,
    since,
    current,
  } = useMetrics(props, usage ? by : "logs", range, search, offset, snapshot);
  function groupName(key: string) {
    if (by === "account")
      return (
        (s.accounts.find((a) => a.id === key)?.label ?? "—") +
        " · " +
        key.slice(0, 6)
      );
    if (by === "day") return new Date(key + "T00:00:00").toLocaleDateString();
    return key;
  }
  const totals: Group = checkedTotals
    ? [...checkedTotals]
    : [
        t("Total", "合计"),
        groups.reduce((n, g) => n + g[1], 0),
        total(groups.map((g) => g[2])),
        total(groups.map((g) => g[3])),
        groups.reduce((n, g) => n + g[4], 0),
        total(groups.map((g) => g[5])),
        groups.reduce((n, g) => n + g[6], 0),
        total(groups.map((g) => g[7])),
        total(groups.map((g) => g[8])),
      ];
  totals[0] = t("Total", "合计");
  const grouping = [
    t("Model", "模型"),
    t("Account", "账号"),
    t("Date", "日期"),
  ];
  function showPage(next: number) {
    if (!current || boundary === null) return;
    freeze({ rowid: boundary, since });
    setOffset(next);
    document.querySelector("main")?.scrollTo(0, 0);
  }
  function resume() {
    freeze(null);
    setOffset(0);
  }
  return (
    <section>
      <div className="line wrap">
        <input
          type="search"
          aria-label={t("Filter requests", "筛选请求")}
          placeholder={t(
            "Filter by account, model or result",
            "按账号、模型或结果筛选",
          )}
          value={search}
          onChange={(e) => {
            setSearch(e.target.value);
            resume();
          }}
        />
        <select
          aria-label={t("Time range", "时间范围")}
          value={range}
          onChange={(e) => {
            setRange(e.target.value);
            resume();
          }}
        >
          <option value="today">{t("Today", "今天")}</option>
          <option value="1">{t("Last 24 hours", "最近 24 小时")}</option>
          <option value="7">{t("Last 7 days", "最近 7 天")}</option>
        </select>
        {usage ? (
          <select
            aria-label={t("Group by", "分组方式")}
            value={by}
            onChange={(e) => setBy(e.target.value)}
          >
            {["model", "account", "day"].map((x, i) => (
              <option key={x} value={x}>
                {grouping[i]}
              </option>
            ))}
          </select>
        ) : (
          <Button
            className="ml-auto"
            disabled={!rows.length && !search && !offset && range === "7"}
            onClick={() =>
              confirm(
                t(
                  "Delete all request logs and usage statistics?",
                  "删除全部请求日志和统计数据？",
                ),
              ) &&
              void run("clear_logs").then((ok) => {
                if (ok) resume();
              })
            }
          >
            <Trash2 />
            {t("Clear all", "清空")}
          </Button>
        )}
      </div>
      {snapshot !== null && (
        <div className="line spread notice">
          <span>
            {t(
              "Live updates paused while browsing history.",
              "浏览历史记录时已暂停实时更新。",
            )}
          </span>
          <Button size="sm" onClick={resume}>
            {t("Resume live", "恢复实时更新")}
          </Button>
        </div>
      )}
      <p>
        {usage
          ? t(
              "Uncached input and hit rate use reported cache counts. USD estimates use Standard API token rates. * excludes requests with missing counts or unknown rates. A dash means unknown.",
              "未缓存输入和命中率仅统计上游报告缓存数量的请求。费用按标准 API Token 单价估算（USD）。* 表示未计入用量或单价未知的请求。横线表示未知。",
            )
          : t(
              "Logs and upstream errors are kept for 7 days. Click Details to see unredacted errors or the request and final response for the latest 20 successes.",
              "日志和上游错误保留 7 天。最近 20 条成功请求保留请求和最终响应。点击「详情」查看，内容未经脱敏。",
            )}
      </p>
      {usage && (
        <div
          className="usage-summary"
          role="region"
          aria-label={t("Usage summary", "用量概览")}
        >
          {(
            [
              [t("Requests", "请求"), totals[1]],
              [t("Input tokens", "输入 Token"), totals[2]],
              [t("Output tokens", "输出 Token"), totals[3]],
              [
                t("Est. cost (USD)", "预估费用 (USD)"),
                costUSD(totals[5], totals[6], totals[1]),
              ],
              [
                t("Uncached input", "未缓存输入"),
                uncached(totals[8], totals[7]),
              ],
              [
                t("Cache hit rate", "缓存命中率"),
                cacheRate(totals[7], totals[8]),
              ],
              [t("Missing usage", "缺少用量"), totals[4]],
              [t("Priced requests", "已计费请求"), totals[6]],
            ] as const
          ).map(([label, value]) => (
            <div key={label}>
              <small>{label}</small>
              <strong>{typeof value === "string" ? value : fmt(value)}</strong>
            </div>
          ))}
        </div>
      )}
      {usage && !groups.length ? (
        <Table {...props} rows={[]} filtered={!!search} />
      ) : usage ? (
        <div className="scroll usage-table">
          <table>
            <thead>
              <tr>
                {[
                  t("Group", "分组"),
                  t("Requests", "请求"),
                  t("Input", "输入"),
                  t("Output", "输出"),
                  t("Uncached input", "未缓存输入"),
                  t("Cache hit rate", "缓存命中率"),
                  t("Missing usage", "缺少用量"),
                  t("Est. cost (USD)", "预估费用 (USD)"),
                ].map((k) => (
                  <th key={k}>{k}</th>
                ))}
              </tr>
            </thead>
            <tbody>
              {[...groups, totals].map(
                (
                  [
                    key,
                    count,
                    input,
                    output,
                    missing,
                    microcents,
                    priced,
                    cached,
                    inputWithCacheData,
                  ],
                  i,
                ) => (
                  <tr key={i}>
                    <td title={i === groups.length ? key : groupName(key)}>
                      {i === groups.length ? key : groupName(key)}
                      {i !== groups.length && (
                        <progress
                          aria-label={groupName(key)}
                          value={count}
                          max={totals[1] || 1}
                        />
                      )}
                    </td>
                    <td>{count}</td>
                    <td>{fmt(input)}</td>
                    <td>{fmt(output)}</td>
                    <td>{fmt(uncached(inputWithCacheData, cached))}</td>
                    <td>{cacheRate(cached, inputWithCacheData)}</td>
                    <td>{missing}</td>
                    <td>{costUSD(microcents, priced, count)}</td>
                  </tr>
                ),
              )}
            </tbody>
          </table>
        </div>
      ) : (
        <>
          <Table {...props} rows={rows} filtered={!!search} />
          {(offset > 0 || more) && (
            <div className="line pagination">
              <Button
                disabled={!current || !offset}
                onClick={() => showPage(offset - 100)}
              >
                {t("Previous", "上一页")}
              </Button>
              <span>
                {t("Page", "页")} {offset / 100 + 1}
              </span>
              <Button
                disabled={!current || !more}
                onClick={() => showPage(offset + 100)}
              >
                {t("Next", "下一页")}
              </Button>
            </div>
          )}
        </>
      )}
    </section>
  );
}
