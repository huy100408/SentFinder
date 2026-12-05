/** Statistics tab: types, Tauri wrappers, formatting helpers and the polling hook. */
import { useCallback, useEffect, useRef, useState } from "react";

export type StatsRangeDays = 1 | 7 | 30 | 90;
export const STATS_RANGES: readonly { days: StatsRangeDays; label: string; long: string }[] = [
  { days: 1, label: "Today", long: "today" },
  { days: 7, label: "7d", long: "the last 7 days" },
  { days: 30, label: "30d", long: "the last 30 days" },
  { days: 90, label: "90d", long: "the last 90 days" },
];

export type Coverage = "unavailable" | "partial" | "unknown" | "complete";
export interface UsageCoverage { tokens: Coverage; cost: Coverage }

export interface StatsTotals {
  usage_coverage?: UsageCoverage;
  messages: number; tasks_created: number; tasks_done: number; approvals: number; approvals_approved: number; runs: number; completed: number; failed: number;
  interrupted: number; timed_out: number; stopped: number; tokens_in: number; tokens_out: number; cost_usd: number; cost_estimated: boolean;
  avg_receipt_ms: number | null; avg_first_reply_ms: number | null; avg_run_ms: number | null; quota_switches: number; handoffs: number; steers: number;
}
export interface StatsDay {
  usage_coverage?: UsageCoverage; cost_estimated?: boolean;
  date: string; messages: number; runs: number; failed: number; tokens: number; cost_usd: number;
  completed?: number; tasks_done?: number; tokens_in?: number; tokens_out?: number;
}
export interface AgentStats {
  usage_coverage?: UsageCoverage; today_usage_coverage?: UsageCoverage; today_cost_estimated?: boolean;
  autopilot_known?: boolean; uptime_samples?: number;
  agent: string; device: string; online: boolean; autopilot: boolean; runs: number; success_rate: number | null; avg_first_reply_ms: number | null;
  avg_run_ms: number | null; failures: number; quota_switches: number; models: Record<string, number>; tokens: number; cost_usd: number;
  budget_usd: number | null; spent_today_usd: number; last_active_ms: number | null; uptime_pct: number | null;
  completed?: number; timed_out?: number; interrupted?: number; stopped?: number; avg_receipt_ms?: number | null; cost_estimated?: boolean;
  budget_tokens?: number | null; spent_today_tokens?: number; state?: string; paused?: boolean;
}
export interface StatsDevice { id: string; name: string; online: boolean; last_seen_ms: number | null; platform?: string; is_this_device?: boolean }
export interface StatsReport {
  range: { from_ms: number; to_ms: number; days: number };
  totals: StatsTotals;
  per_day: StatsDay[];
  agents: AgentStats[];
  devices: StatsDevice[];
  top_senders: { who: string; messages: number }[];
  models?: { model: string; runs: number }[];
  now?: { pending_approvals: number; open_tasks: number; agents_working: number; today: string; spent_today_usd: number; spent_today_tokens: number; usage_coverage?: UsageCoverage; cost_estimated?: boolean };
  has_usage?: boolean;
}
export interface Price { model: string; input_per_m: number; output_per_m: number; cache_read_per_m: number; cache_write_per_m: number }
export interface Budget { agent: string; daily_usd: number | null; daily_tokens: number | null }

async function invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  const { invoke: tauriInvoke } = await import("@tauri-apps/api/core");
  return tauriInvoke<T>(cmd, args);
}

export const getStats = (workspaceId: string, days: StatsRangeDays) => invoke<StatsReport>("get_stats", { workspaceId, days });
export const getPrices = (workspaceId: string) => invoke<Price[]>("get_prices", { workspaceId });
export const setPrices = (workspaceId: string, prices: Price[]) => invoke<Price[]>("set_prices", { workspaceId, prices });
export const getBudgets = (workspaceId: string) => invoke<Budget[]>("get_budgets", { workspaceId });
export const setBudgets = (workspaceId: string, budgets: Budget[]) => invoke<Budget[]>("set_budgets", { workspaceId, budgets });

export function errorText(e: unknown): string {
  if (typeof e === "string") return e;
  if (e && typeof e === "object" && "message" in e && typeof (e as { message: unknown }).message === "string") return (e as { message: string }).message;
  return "Something went wrong.";
}

// ───────────────────────── formatting ─────────────────────────

export function formatCount(n: number): string {
  if (!Number.isFinite(n)) return "0";
  return Math.round(n).toLocaleString("en-US");
}

/** 1234 → 1.2k, 2_500_000 → 2.5M. */
export function formatTokens(n: number): string {
  if (!Number.isFinite(n) || n <= 0) return "0";
  if (n < 1000) return String(Math.round(n));
  if (n < 1_000_000) return `${(n / 1000).toFixed(n < 10_000 ? 1 : 0)}k`;
  if (n < 1_000_000_000) return `${(n / 1_000_000).toFixed(n < 10_000_000 ? 2 : 1)}M`;
  return `${(n / 1_000_000_000).toFixed(2)}B`;
}

export function formatUsd(v: number): string {
  if (!Number.isFinite(v) || v <= 0) return "$0.00";
  if (v < 0.001) return "<$0.001";
  if (v < 0.01) return `$${v.toFixed(3)}`;
  return `$${v.toLocaleString("en-US", { minimumFractionDigits: 2, maximumFractionDigits: 2 })}`;
}

export function coverageOf(coverage: Coverage | undefined, value: number): Coverage {
  return coverage ?? (value > 0 ? "unknown" : "unavailable");
}

export function coverageLabel(coverage: Coverage, estimated = false): string {
  if (coverage === "unavailable") return "Unavailable";
  return [estimated && "Includes estimated cost", coverage === "partial" && "Partial coverage", coverage === "unknown" && "Coverage unknown"].filter(Boolean).join(" · ");
}

/** 850 → 850 ms, 4200 → 4.2 s, 125000 → 2m 05s, null → —. */
export function formatMs(ms: number | null | undefined): string {
  if (ms == null || !Number.isFinite(ms)) return "—";
  if (ms < 1000) return `${Math.round(ms)} ms`;
  if (ms < 60_000) return `${(ms / 1000).toFixed(ms < 10_000 ? 1 : 0)} s`;
  const total = Math.round(ms / 1000);
  const h = Math.floor(total / 3600), m = Math.floor((total % 3600) / 60), s = total % 60;
  return h ? `${h}h ${String(m).padStart(2, "0")}m` : `${m}m ${String(s).padStart(2, "0")}s`;
}

/** 0.8333 → 83%; null → —. Takes a 0..1 fraction. */
export function formatRate(v: number | null | undefined): string {
  return v == null || !Number.isFinite(v) ? "—" : `${Math.round(v * 100)}%`;
}

/** Takes a 0..100 percentage. */
export function formatPct(v: number | null | undefined): string {
  return v == null || !Number.isFinite(v) ? "—" : `${v >= 99.95 || v === 0 ? Math.round(v) : v.toFixed(v < 10 ? 1 : 0)}%`;
}

export function formatAgo(ms: number | null | undefined, now: number): string {
  if (ms == null || ms <= 0) return "never";
  const s = Math.max(0, Math.round((now - ms) / 1000));
  if (s < 45) return "just now";
  const m = Math.round(s / 60);
  if (m < 60) return `${m} min ago`;
  const h = Math.round(m / 60);
  if (h < 36) return `${h} h ago`;
  return `${Math.round(h / 24)} d ago`;
}

/** `2026-12-05` → `Dec 5` (no timezone shifts: parsed as plain parts). */
export function formatDay(date: string): string {
  const [y, m, d] = date.split("-").map(Number);
  if (!y || !m || !d) return date;
  return new Date(y, m - 1, d).toLocaleDateString("en-US", { month: "short", day: "numeric" });
}

export function handleOf(agent: string): string {
  return `@${agent.replace(/^@/, "")}`;
}

/** True when the report has nothing worth charting (fresh workspace). */
export function isEmptyReport(r: StatsReport): boolean {
  const t = r.totals;
  return t.messages === 0 && t.runs === 0 && t.tasks_created === 0 && t.tasks_done === 0 && t.approvals === 0
    && t.approvals_approved === 0 && t.steers === 0 && t.handoffs === 0 && t.tokens_in + t.tokens_out === 0 && t.cost_usd === 0 && !r.has_usage;
}

// ───────────────────────── hook ─────────────────────────

export const STATS_REFRESH_MS = 30_000;

/** Loads the report for a range and refreshes it every 30 s while mounted. */
export function useStats(workspaceId: string, days: StatsRangeDays) {
  const [report, setReport] = useState<StatsReport | null>(null);
  const [error, setError] = useState("");
  const [loading, setLoading] = useState(true);
  const ticket = useRef(0);
  const load = useCallback(async () => {
    const mine = ++ticket.current;
    try {
      const r = await getStats(workspaceId, days);
      if (mine !== ticket.current) return;
      setReport(r); setError("");
    } catch (e) {
      if (mine === ticket.current) setError(errorText(e));
    } finally {
      if (mine === ticket.current) setLoading(false);
    }
  }, [workspaceId, days]);
  useEffect(() => {
    setReport(null);
    setError("");
    setLoading(true);
    void load();
    const t = setInterval(() => void load(), STATS_REFRESH_MS);
    return () => { clearInterval(t); ++ticket.current; };
  }, [load]);
  return { report: report?.range.days === days ? report : null, error, loading, refresh: load };
}
