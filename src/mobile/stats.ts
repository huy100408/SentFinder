import type { ApprovalRequest, FeedEvent, Task } from "../lib/types";
import { hasCommand, invokeCommand } from "./capabilities";

/** The part of the desktop `StatsReport` (contract §2) the phone shows. All read-only. */
export interface MobileStats {
  source: "report" | "local";
  days: number;
  totals: {
    messages: number; tasks_created: number; tasks_done: number; approvals: number; approvals_approved: number;
    runs: number | null; completed: number | null; failed: number | null; tokens: number | null; cost_usd: number | null;
    cost_estimated: boolean;
  };
  per_day: { date: string; messages: number; runs: number | null; failed: number | null; tokens: number | null; cost_usd: number | null }[];
  agents: { agent: string; device: string; online: boolean | null; runs: number | null; success_rate: number | null; failures: number | null; tokens: number | null; cost_usd: number | null }[];
  top_senders: { who: string; messages: number }[];
}

export const RANGE_DAYS = [1, 7, 30, 90] as const;
export type RangeDays = (typeof RANGE_DAYS)[number];

/** Local calendar day as YYYY-MM-DD. */
export function dayKey(ms: number): string {
  const d = new Date(ms);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}

/** Start of the local day `days - 1` days ago (so `days = 1` means "today"). */
export function rangeStart(now: number, days: number): number {
  const d = new Date(now);
  d.setHours(0, 0, 0, 0);
  d.setDate(d.getDate() - (Math.max(1, days) - 1));
  return d.getTime();
}

const isMessage = (e: FeedEvent) => e.kind === "message" || e.kind === "image";

/**
 * Statistics computed from what the phone already syncs (feed, tasks, approvals) — used when the app build
 * has no `get_stats` command. Run/token/cost numbers need that report, so they stay `null` here.
 */
export function localStats(events: FeedEvent[], tasks: Task[], approvals: ApprovalRequest[], days: number, now = Date.now()): MobileStats {
  const from = rangeStart(now, days);
  const inRange = (ts: number) => ts >= from && ts <= now;
  const msgs = events.filter((e) => inRange(e.ts) && isMessage(e));

  const perDay = new Map<string, number>();
  for (let t = from; t <= now; ) {
    perDay.set(dayKey(t), 0);
    const d = new Date(t);
    d.setDate(d.getDate() + 1);
    t = d.getTime();
  }
  for (const m of msgs) {
    const k = dayKey(m.ts);
    perDay.set(k, (perDay.get(k) ?? 0) + 1);
  }

  const senders = new Map<string, number>();
  for (const m of msgs) senders.set(m.author, (senders.get(m.author) ?? 0) + 1);

  const decided = approvals.filter((a) => inRange(a.created_at));
  return {
    source: "local",
    days,
    totals: {
      messages: msgs.length,
      tasks_created: tasks.filter((t) => inRange(t.created_at)).length,
      tasks_done: tasks.filter((t) => t.completed_at != null && inRange(t.completed_at)).length,
      approvals: decided.length,
      approvals_approved: decided.filter((a) => a.status === "approved").length,
      runs: null, completed: null, failed: null, tokens: null, cost_usd: null, cost_estimated: false,
    },
    per_day: [...perDay].map(([date, messages]) => ({ date, messages, runs: null, failed: null, tokens: null, cost_usd: null })),
    agents: [],
    top_senders: [...senders].map(([who, messages]) => ({ who, messages })).sort((a, b) => b.messages - a.messages).slice(0, 5),
  };
}

interface Report {
  totals: Record<string, number | boolean | null>;
  per_day: { date: string; messages: number; runs: number; failed: number; tokens: number; cost_usd: number }[];
  agents: { agent: string; device: string; online: boolean; runs: number; success_rate: number | null; failures: number; tokens: number; cost_usd: number }[];
  top_senders: { who: string; messages: number }[];
}

const num = (v: unknown): number => (typeof v === "number" && Number.isFinite(v) ? v : 0);

/** Map the desktop `StatsReport` onto the phone view. */
export function fromReport(r: Report, days: number): MobileStats {
  const t = r.totals ?? {};
  return {
    source: "report",
    days,
    totals: {
      messages: num(t.messages), tasks_created: num(t.tasks_created), tasks_done: num(t.tasks_done),
      approvals: num(t.approvals), approvals_approved: num(t.approvals_approved),
      runs: num(t.runs), completed: num(t.completed), failed: num(t.failed),
      tokens: num(t.tokens_in) + num(t.tokens_out), cost_usd: num(t.cost_usd), cost_estimated: t.cost_estimated === true,
    },
    per_day: (r.per_day ?? []).map((d) => ({ ...d })),
    agents: (r.agents ?? []).map((a) => ({
      agent: a.agent, device: a.device, online: a.online, runs: a.runs, success_rate: a.success_rate, failures: a.failures, tokens: a.tokens, cost_usd: a.cost_usd,
    })),
    top_senders: (r.top_senders ?? []).slice(0, 5),
  };
}

/** The workspace statistics report when this build has it, else numbers computed from the synced feed. */
export async function loadStats(
  workspaceId: string, days: number, local: { events: FeedEvent[]; tasks: Task[]; approvals: ApprovalRequest[] },
): Promise<MobileStats> {
  if (await hasCommand("get_stats")) {
    try {
      return fromReport(await invokeCommand<Report>("get_stats", { workspaceId, days }), days);
    } catch { /* fall back to the local numbers below */ }
  }
  return localStats(local.events, local.tasks, local.approvals, days);
}
