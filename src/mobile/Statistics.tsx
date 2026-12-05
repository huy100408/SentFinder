import { useEffect, useState } from "react";
import type { ApprovalRequest, FeedEvent, Task } from "../lib/types";
import { loadStats, localStats, RANGE_DAYS, type MobileStats, type RangeDays } from "./stats";

export function Statistics({ workspaceId, events, tasks, approvals }: {
  workspaceId: string; events: FeedEvent[]; tasks: Task[]; approvals: ApprovalRequest[];
}) {
  const [days, setDays] = useState<RangeDays>(7);
  const [report, setReport] = useState<MobileStats>();
  useEffect(() => {
    let dead = false;
    void loadStats(workspaceId, days, { events, tasks, approvals }).then((result) => {
      if (!dead) setReport(result);
    });
    return () => { dead = true; };
  }, [workspaceId, days, events, tasks, approvals]);
  const stats = report?.days === days ? report : localStats(events, tasks, approvals, days);
  const totals = stats.totals;
  return <section aria-label="Read-only statistics">
    <div className="sf-phone-card">
      <h2>Workspace statistics</h2>
      <label>Period <select value={days} onChange={(e) => setDays(Number(e.target.value) as RangeDays)}>
        {RANGE_DAYS.map((day) => <option key={day} value={day}>{day === 1 ? "Today" : `Last ${day} days`}</option>)}
      </select></label>
      {stats.source === "local" && <p>From the feed loaded on this phone. Run and cost totals are unavailable.</p>}
      <dl className="sf-phone-totals">
        <div><dt>Messages</dt><dd>{totals.messages}</dd></div>
        <div><dt>Tasks completed</dt><dd>{totals.tasks_done}</dd></div>
        <div><dt>Approvals granted</dt><dd>{totals.approvals_approved} / {totals.approvals}</dd></div>
        {totals.runs !== null && <div><dt>Runs</dt><dd>{totals.runs}</dd></div>}
        {totals.tokens !== null && <div><dt>Tokens</dt><dd>{totals.tokens.toLocaleString()}</dd></div>}
        {totals.cost_usd !== null && <div><dt>Cost{totals.cost_estimated ? " (est.)" : ""}</dt><dd>${totals.cost_usd.toFixed(2)}</dd></div>}
      </dl>
    </div>
    {!!stats.agents.length && <div className="sf-phone-card"><h2>Agents</h2><ul>{stats.agents.map((a, i) =>
      <li key={`${a.agent}-${a.device}-${i}`}>@{a.agent} · {a.device} · {a.runs ?? "—"} runs</li>,
    )}</ul></div>}
  </section>;
}
