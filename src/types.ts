export type Account = {
  id: string;
  label: string;
  enabled: boolean;
  weight: number;
  invalid: boolean;
  duplicate: boolean;
  refresh: "auto" | "manual" | "pending" | "failed" | "conflict";
  expires: number | null;
};
export type Model = { id: string; effort: string; accounts: string[] };
export type Config = {
  port: number;
  limit: number;
  models: Model[];
  language: string;
};
export type Status = {
  running: boolean;
  active: number;
  config: Config;
  accounts: Account[];
  portable: boolean;
  key: boolean;
  proxy: boolean;
  defaultProxy: boolean;
  cc: boolean;
  sent: string | null;
  mode: string;
  version: string;
  autostart: boolean;
  settingsRecoveryPending: boolean;
  machineAutostart: boolean;
  otherAutostart: string | null;
  backup: boolean;
  dir: string;
  status: Record<string, [number, number, boolean]>;
};
export type Row = {
  id: string;
  model: string;
  account: string;
  at: number;
  first_ms: number | null;
  input: number | null;
  cached_input: number | null;
  output: number | null;
  ms: number;
  outcome: string;
  has_upstream_error: boolean;
  has_success: boolean;
  test: boolean;
};
export type Lang = (en: string, zh: string) => string;
export type PageProps = {
  s: Status;
  t: Lang;
  go: (i: number) => void;
  revision: number;
  run: (
    name: string,
    args?: Record<string, unknown>,
    message?: string,
  ) => Promise<boolean>;
  error: (e: unknown) => void;
  notify: (msg: string) => void;
};
export const base = (s: Status) => "http://127.0.0.1:" + s.config.port + "/v1";
export const expired = (a: Account) =>
  a.expires != null && a.expires * 1000 <= Date.now();
export const available = (s: Status, a: Account) =>
  a.enabled &&
  !a.invalid &&
  !a.duplicate &&
  !expired(a) &&
  !s.status[a.id]?.[1] &&
  !s.status[a.id]?.[2] &&
  (s.status[a.id]?.[0] ?? 0) < s.config.limit;
