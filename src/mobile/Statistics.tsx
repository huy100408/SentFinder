import { useEffect, useState } from "react";
import { motion } from "motion/react";
import { CircleCheck, DollarSign, MessageCircle, Play, Coins, ListChecks, Bot } from "lucide-react";
import type { ApprovalRequest, FeedEvent, Task } from "../lib/types";
import { loadStats, localStats, RANGE_DAYS, type MobileStats, type RangeDays } from "./stats";
import { spring } from "./ui";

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
  const tiles: [typeof MessageCircle, string, string][] = [
    [MessageCircle, "Messages", String(totals.messages)],
    [ListChecks, "Tasks completed", String(totals.tasks_done)],
    [CircleCheck, "Approvals granted", `${totals.approvals_approved} / ${totals.approvals}`],
  ];
  if (totals.runs !== null) tiles.push([Play, "Runs", String(totals.runs)]);
  if (totals.tokens !== null) tiles.push([Coins, "Tokens", totals.tokens.toLocaleString()]);
  if (totals.cost_usd !== null) tiles.push([DollarSign, `Cost${totals.cost_estimated ? " (est.)" : ""}`, `$${totals.cost_usd.toFixed(2)}`]);

  return <section aria-label="Read-only statistics">
    <h2 className="m-section-title">Workspace statistics</h2>
    <div className="m-seg" role="radiogroup" aria-label="Period">
      {RANGE_DAYS.map((day) => <button key={day} role="radio" aria-checked={days === day} onClick={() => setDays(day)}>
        {days === day && <motion.span layoutId="m-seg-thumb" className="m-seg-thumb" transition={spring} />}
        {day === 1 ? "Today" : `${day} days`}
      </button>)}
    </div>
    {stats.source === "local" && <p className="m-meta" style={{ margin: "10px 6px 0" }}>From the feed loaded on this phone. Run and cost totals are unavailable.</p>}
    <dl className="m-tiles">
      {tiles.map(([Icon, label, value], i) => <motion.div className="m-tile" key={label}
        initial={{ opacity: 0, y: 12, scale: 0.97 }} animate={{ opacity: 1, y: 0, scale: 1 }} transition={{ ...spring, delay: i * 0.04 }}>
        <dt><Icon size={15} aria-hidden="true" />{label}</dt>
        <motion.dd key={`${days}-${value}`} initial={{ opacity: 0.3, y: 4 }} animate={{ opacity: 1, y: 0 }}>{value}</motion.dd>
      </motion.div>)}
    </dl>
    {!!stats.agents.length && <>
      <h2 className="m-section-title">Agents</h2>
      <div className="m-card"><ul className="m-rows">{stats.agents.map((a, i) =>
        <li key={`${a.agent}-${a.device}-${i}`}><span className="m-icon-chip" aria-hidden="true"><Bot size={17} /></span>
          <span><b>@{a.agent}</b><br /><span className="m-meta">{a.device}</span></span>
          <span>{a.runs ?? "—"} runs</span></li>,
      )}</ul></div>
    </>}
  </section>;
}
