import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { Statistics } from "./Statistics";
import type { AgentStats, StatsReport } from "../lib/stats";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

const unavailable = { tokens: "unavailable", cost: "unavailable" } as const;
const partial = { tokens: "partial", cost: "partial" } as const;
const agent: AgentStats = {
  agent: "claude", device: "Desk", online: true, autopilot: true, runs: 2, success_rate: 0.5,
  avg_first_reply_ms: 2400, avg_run_ms: 60_000, failures: 1, quota_switches: 1,
  models: { "claude-sonnet-4-5": 1, "claude-haiku-4-5": 1 }, tokens: 1175, cost_usd: 0.12,
  budget_usd: 0.15, spent_today_usd: 0.12, last_active_ms: 1796385000000, uptime_pct: null,
  cost_estimated: true, budget_tokens: 10_000, spent_today_tokens: 1175, state: "idle", paused: false,
  usage_coverage: partial, today_usage_coverage: partial, today_cost_estimated: true,
};
const report: StatsReport = {
  range: { from_ms: 1796292000000, to_ms: 1796385000000, days: 7 },
  totals: {
    messages: 5, tasks_created: 1, tasks_done: 1, approvals: 1, approvals_approved: 1,
    runs: 2, completed: 1, failed: 1, interrupted: 0, timed_out: 0, stopped: 0,
    tokens_in: 900, tokens_out: 275, cost_usd: 0.12, cost_estimated: true,
    avg_receipt_ms: null, avg_first_reply_ms: 2400, avg_run_ms: 60_000,
    quota_switches: 1, handoffs: 0, steers: 0, usage_coverage: partial,
  },
  per_day: [
    { date: "2026-12-03", messages: 1, runs: 0, failed: 0, tokens: 0, cost_usd: 0, usage_coverage: unavailable },
    { date: "2026-12-04", messages: 4, runs: 2, failed: 1, tokens: 1175, cost_usd: 0.12, cost_estimated: true, usage_coverage: partial },
  ],
  agents: [agent], devices: [{ id: "desk", name: "Desk", online: true, last_seen_ms: 1796385000000 }],
  top_senders: [{ who: "alice", messages: 5 }], models: [{ model: "claude-sonnet-4-5", runs: 1 }], has_usage: true,
};

beforeEach(() => {
  invoke.mockReset().mockImplementation(async (command: string, args: Record<string, unknown>) => {
    if (args.workspaceId !== "crew") throw new Error("wrong workspace");
    if (command === "get_stats") return { ...report, range: { ...report.range, days: args.days } };
    if (command === "get_budgets") return [{ agent: "claude", daily_usd: 0.15, daily_tokens: 10_000 }];
    if (command === "get_prices") return [{ model: "claude-sonnet-*", input_per_m: 3, output_per_m: 15, cache_read_per_m: 0.3, cache_write_per_m: 3.75 }];
    if (command === "set_budgets") return args.budgets;
    if (command === "set_prices") return args.prices;
    throw new Error(`unexpected command ${command}`);
  });
});
afterEach(cleanup);

describe("Statistics", () => {
  it("shows health and cost coverage without calling other models confirmed backups", async () => {
    render(<Statistics workspaceId="crew" />);
    const table = await screen.findByRole("table", { name: "Agent health" });
    expect(within(table).getByText("2.4 s")).toBeTruthy();
    expect(within(table).getByText("50%")).toBeTruthy();
    expect(within(table).getByText(/claude-sonnet-4-5/)).toBeTruthy();
    expect(screen.queryByText(/backup models/i)).toBeNull();
    expect(screen.getByRole("img", { name: /Daily cost.*1 of 2 days/i })).toBeTruthy();
    expect(screen.getByRole("progressbar", { name: "@claude daily USD budget" }).getAttribute("aria-valuetext")).toMatch(/estimated.*partial/i);
    fireEvent.click(screen.getByRole("button", { name: "Today" }));
    expect(await screen.findByRole("button", { name: "Today", pressed: true })).toBeTruthy();
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("get_stats", { workspaceId: "crew", days: 1 }));
  });

  it("edits an agent's daily budget using the saved result", async () => {
    render(<Statistics workspaceId="crew" />);
    fireEvent.click(await screen.findByRole("button", { name: "Edit budgets" }));
    const budget = await screen.findByLabelText("Daily USD limit 1");
    fireEvent.change(budget, { target: { value: "12.50" } });
    fireEvent.click(screen.getByRole("button", { name: "Save budgets" }));
    expect((await screen.findByRole("status", { name: "Budget settings" })).textContent).toContain("Budgets saved");
    expect(invoke).toHaveBeenCalledWith("set_budgets", { workspaceId: "crew", budgets: [{ agent: "claude", daily_usd: 12.5, daily_tokens: 10_000 }] });
  });

  it("keeps mobile statistics read-only", async () => {
    render(<Statistics workspaceId="crew" readOnly />);
    await screen.findByRole("table", { name: "Agent health" });
    expect(screen.queryByRole("button", { name: /Edit prices|Edit budgets/ })).toBeNull();
  });
});
