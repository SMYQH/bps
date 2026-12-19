import { useState } from "react";
import { Button } from "../components/ui/button";
import {
  Activity,
  ArrowRight,
  ChartSpline,
  Check,
  Clock3,
  Copy,
  Inbox,
  Layers,
  Plus,
  Timer,
  Trash2,
  Users,
  Waypoints,
} from "lucide-react";
import { available, base, type PageProps, type Row } from "../types";
import { total, buckets } from "../metrics";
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
const latency = (rows: Row[]) =>
  rows.length
    ? fmt(Math.round(rows.reduce((a, r) => a + r.ms, 0) / rows.length)) + " ms"
    : "—";
export function Dashboard(props: PageProps) {
  const { s, t, rows, go, notify, error } = props;
  const ready = s.accounts.filter((a) => available(s, a));
  const today = rows.filter((r) => r.at >= new Date().setHours(0, 0, 0, 0));
  const [range, setRange] = useState(30);
  const [chart, setChart] = useState("requests");
  const now = Date.now();
  const count = buckets(
    rows.map((r) => r.at),
    now,
    range,
  );
  const data =
    chart === "requests"
      ? count
      : count.map((n, i) =>
          n
            ? Math.round(
                rows
                  .filter(
                    (r) =>
                      Math.floor(now / 60000) - Math.floor(r.at / 60000) ===
                      range - i - 1,
                  )
                  .reduce((v, r) => v + r.ms, 0) / n,
              )
            : 0,
        );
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
          <small>
            {t("Default model", "默认模型")} · {s.config.models[0].id}
          </small>
        </div>
        <svg
          aria-hidden="true"
          className="wave"
          viewBox="0 0 440 145"
          preserveAspectRatio="none"
        >
          {Array.from({ length: 22 }, (_, i) => (
            <path
              key={i}
              d={
                "M0 " +
                (84 + i * 2) +
                " C120 " +
                (140 - i * 6) +
                " 137 " +
                (-70 + i * 10) +
                " 240 " +
                (57 + i * 2) +
                " S390 " +
                (180 - i * 10) +
                " 485 " +
                (20 + i * 3)
              }
              fill="none"
              stroke={i < 11 ? "#2686ef" : "#28bccc"}
              strokeOpacity=".37"
              strokeWidth="1.35"
            />
          ))}
        </svg>
      </section>
      <div className="stats">
        {(
          [
            [Activity, t("Requests today", "今日请求"), fmt(today.length)],
            [Waypoints, t("Active now", "当前并发"), s.active],
            [
              Check,
              t("Success today", "今日成功率"),
              pct(today.filter((r) => r.outcome === "ok").length, today.length),
            ],
            [Timer, t("Avg. duration", "平均耗时"), latency(today)],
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
              <defs>
                <linearGradient id="fill" x1="0" x2="0" y1="0" y2="1">
                  <stop stopColor="#1383da" stopOpacity=".24" />
                  <stop offset="1" stopColor="#1383da" stopOpacity=".01" />
                </linearGradient>
              </defs>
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
                fill="url(#fill)"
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
                    <span>{a.label}</span>
                    <small>
                      {available(s, a)
                        ? pct(a.weight, weights)
                        : t("Unavailable", "不可用")}
                    </small>
                  </div>
                  <progress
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
function Table({ s, rows, t }: PageProps) {
  if (!rows.length)
    return (
      <div className="empty small">
        <Inbox />
        {t("No requests yet", "暂无请求")}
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
              <td>
                {s.accounts.find((a) => a.id === r.account)?.label ??
                  (r.account.slice(0, 6) || "—")}
              </td>
              <td>
                {r.model}{" "}
                {r.test && <span className="tag">{t("Test", "测试")}</span>}
              </td>
              <td>
                <span
                  className={"tag " + (r.outcome === "ok" ? "good" : "bad")}
                >
                  {r.outcome}
                </span>
              </td>
              <td>{r.first_ms == null ? "—" : r.first_ms + " ms"}</td>
              <td>{r.ms} ms</td>
              <td>
                {fmt(r.input)} / {fmt(r.output)}
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
export function History(props: PageProps & { usage: boolean }) {
  const { s, rows, t, usage, run } = props;
  const [search, setSearch] = useState(""),
    [range, setRange] = useState("7"),
    [by, setBy] = useState("model"),
    [limit, setLimit] = useState(100);
  const account = (r: Row) =>
    s.accounts.find((a) => a.id === r.account)?.label ??
    (r.account.slice(0, 6) || "—");
  const recent = rows.filter(
    (r) =>
      r.at >=
        (range === "today"
          ? new Date().setHours(0, 0, 0, 0)
          : Date.now() - Number(range) * 86400000) &&
      [account(r), r.outcome, r.model, r.id, r.test ? "test" : ""]
        .join(" ")
        .toLowerCase()
        .includes(search.toLowerCase()),
  );
  const grouped = new Map<string, Row[]>();
  recent.forEach((r) => {
    const k =
      by === "account"
        ? account(r) + " · " + r.account.slice(0, 6)
        : by === "model"
          ? r.model
          : new Date(r.at).toLocaleDateString();
    if (!grouped.has(k)) grouped.set(k, []);
    grouped.get(k)!.push(r);
  });
  const grouping = [
    t("Model", "模型"),
    t("Account", "账号"),
    t("Date", "日期"),
  ];
  return (
    <section>
      <div className="line wrap">
        <input
          placeholder={t(
            "Filter by account, model or result",
            "按账号、模型或结果筛选",
          )}
          value={search}
          onChange={(e) => setSearch(e.target.value)}
        />
        <select value={range} onChange={(e) => setRange(e.target.value)}>
          <option value="today">{t("Today", "今天")}</option>
          <option value="1">{t("Last 24 hours", "最近 24 小时")}</option>
          <option value="7">{t("Last 7 days", "最近 7 天")}</option>
        </select>
        {usage ? (
          <select value={by} onChange={(e) => setBy(e.target.value)}>
            {["model", "account", "day"].map((x, i) => (
              <option key={x} value={x}>
                {grouping[i]}
              </option>
            ))}
          </select>
        ) : (
          <Button
            className="ml-auto"
            disabled={!rows.length}
            onClick={() =>
              confirm(
                t(
                  "Delete all request logs and usage statistics?",
                  "删除全部请求日志和统计数据？",
                ),
              ) && run("clear_logs")
            }
          >
            <Trash2 />
            {t("Clear all", "清空")}
          </Button>
        )}
      </div>
      <p>
        {usage
          ? t(
              "Only reported token counts are included. A dash means unknown.",
              "仅统计上游返回的 Token 数量。横线表示未知。",
            )
          : t(
              "Metadata retained for 7 days. Prompts and responses are excluded.",
              "元数据保留 7 天，不保存提示词和响应内容。",
            )}
      </p>
      {usage ? (
        <div className="scroll">
          <table>
            <thead>
              <tr>
                {[
                  t("Group", "分组"),
                  t("Requests", "请求"),
                  t("Input", "输入"),
                  t("Output", "输出"),
                  t("Missing usage", "缺少用量"),
                ].map((k) => (
                  <th key={k}>{k}</th>
                ))}
              </tr>
            </thead>
            <tbody>
              {[
                ...grouped.entries(),
                [t("Total", "合计"), recent] as const,
              ].map(([k, items], i) => (
                <tr key={i}>
                  <td>{k}</td>
                  <td>{items.length}</td>
                  <td>{fmt(total(items.map((r) => r.input)))}</td>
                  <td>{fmt(total(items.map((r) => r.output)))}</td>
                  <td>
                    {
                      items.filter((r) => r.input === null || r.output === null)
                        .length
                    }
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      ) : (
        <>
          <Table {...props} rows={recent.slice(0, limit)} />
          {recent.length > limit && (
            <Button onClick={() => setLimit(limit + 100)}>
              {t("Show more", "显示更多")}
            </Button>
          )}
        </>
      )}
    </section>
  );
}
