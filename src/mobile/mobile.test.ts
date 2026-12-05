import { describe, expect, it } from "vitest";
import { chooseMobileUi, isIosEnv } from "./platform";
import { isMissingCommand } from "./capabilities";
import { dayKey, fromReport, localStats, rangeStart } from "./stats";
import type { ApprovalRequest, FeedEvent, Task } from "../lib/types";

const env = (over: Partial<Parameters<typeof chooseMobileUi>[0]> = {}) => ({
  userAgent: "Mozilla/5.0 (Windows NT 10.0)", platform: "Win32", maxTouchPoints: 0, search: "", width: 1200, ...over,
});

describe("platform detection", () => {
  it("treats an iPhone as mobile", () => {
    expect(chooseMobileUi(env({ userAgent: "Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X)", width: 390 }))).toBe(true);
  });
  it("treats iPadOS (MacIntel with touch) as iOS but a Mac as desktop", () => {
    expect(isIosEnv({ userAgent: "Mozilla/5.0 (Macintosh)", platform: "MacIntel", maxTouchPoints: 5 })).toBe(true);
    expect(chooseMobileUi(env({ userAgent: "Mozilla/5.0 (Macintosh)", platform: "MacIntel", maxTouchPoints: 0 }))).toBe(false);
  });
  it("uses the phone layout for narrow viewports only", () => {
    expect(chooseMobileUi(env({ width: 600 }))).toBe(true);
    expect(chooseMobileUi(env({ width: 1024 }))).toBe(false);
  });
  it("lets ?ui= force a layout", () => {
    expect(chooseMobileUi(env({ search: "?ui=mobile" }))).toBe(true);
    expect(chooseMobileUi(env({ search: "?ui=desktop", userAgent: "iPhone" }))).toBe(false);
  });
});

describe("command probing", () => {
  it("only reports a command missing for the 'not found' error", () => {
    expect(isMissingCommand("Command steer_agent not found", "steer_agent")).toBe(true);
    expect(isMissingCommand(new Error("command steer_agent not found"), "steer_agent")).toBe(true);
    expect(isMissingCommand("invalid args `workspaceId` for command `steer_agent`: missing required key workspaceId", "steer_agent")).toBe(false);
    expect(isMissingCommand("Command get_stats not found", "steer_agent")).toBe(false);
  });
});

const NOW = new Date(2026, 11, 5, 15, 0, 0).getTime();
const at = (daysAgo: number, hour = 10) => new Date(2026, 11, 5 - daysAgo, hour, 0, 0).getTime();
const ev = (id: string, ts: number, author: string, kind: FeedEvent["kind"] = "message"): FeedEvent => ({
  id, ts, kind, author, device_id: "d", text: "x", mentions: [], to_agents: [], attachments: [], task_id: null, approval_id: null, pipeline_run_id: null, report_path: null,
});
const task = (id: string, created: number, done: number | null): Task => ({
  id, title: id, description: "", assigned_to: "a", created_by: "u", status: done ? "done" : "todo", handoff_report: null, pipeline_run_id: null,
  pipeline_step: null, approval_id: null, attachments: [], created_at: created, updated_at: created, completed_at: done,
});
const approval = (id: string, created: number, status: ApprovalRequest["status"]): ApprovalRequest => ({
  id, requested_by: "a", requester_device_id: "d", target_agent: "a", target_device_id: null,
  action: { kind: "shell_command", command: "ls", paths: [], description: "ls" }, task_id: null, status, created_at: created, expires_at: created + 1000, decided_at: null, decided_by: null,
});

describe("local statistics", () => {
  it("counts only what falls inside the range, per day and per sender", () => {
    const events = [ev("1", at(0), "user"), ev("2", at(0, 12), "hermes"), ev("3", at(2), "user"), ev("4", at(10), "user"), ev("5", at(0), "system", "system")];
    const s = localStats(events, [task("t1", at(1), at(0)), task("t2", at(20), null)], [approval("a1", at(0), "approved"), approval("a2", at(1), "rejected")], 7, NOW);
    expect(s.source).toBe("local");
    expect(s.totals.messages).toBe(3);
    expect(s.totals.tasks_created).toBe(1);
    expect(s.totals.tasks_done).toBe(1);
    expect(s.totals.approvals).toBe(2);
    expect(s.totals.approvals_approved).toBe(1);
    expect(s.totals.runs).toBeNull();
    expect(s.per_day).toHaveLength(7);
    expect(s.per_day.at(-1)).toMatchObject({ date: "2026-12-05", messages: 2 });
    expect(s.per_day.find((d) => d.date === "2026-12-03")?.messages).toBe(1);
    expect(s.top_senders[0]).toEqual({ who: "user", messages: 2 });
  });
  it("today means since local midnight", () => {
    expect(rangeStart(NOW, 1)).toBe(new Date(2026, 11, 5).getTime());
    expect(dayKey(NOW)).toBe("2026-12-05");
  });
});

describe("report mapping", () => {
  it("maps the desktop report and sums tokens", () => {
    const s = fromReport({
      totals: { messages: 4, tasks_created: 2, tasks_done: 1, approvals: 1, approvals_approved: 1, runs: 3, completed: 2, failed: 1, tokens_in: 100, tokens_out: 50, cost_usd: 1.5, cost_estimated: true },
      per_day: [{ date: "2026-12-05", messages: 4, runs: 3, failed: 1, tokens: 150, cost_usd: 1.5 }],
      agents: [{ agent: "hermes", device: "Mac", online: true, runs: 3, success_rate: 0.66, failures: 1, tokens: 150, cost_usd: 1.5 }],
      top_senders: [{ who: "user", messages: 4 }],
    }, 7);
    expect(s.source).toBe("report");
    expect(s.totals.tokens).toBe(150);
    expect(s.totals.cost_estimated).toBe(true);
    expect(s.agents[0].agent).toBe("hermes");
  });
});
