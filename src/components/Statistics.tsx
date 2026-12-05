import { RefreshCw } from "lucide-react";
import { useState, type ReactNode } from "react";
import {
  coverageLabel, coverageOf, formatAgo, formatCount, formatMs, formatPct, formatRate, formatTokens, formatUsd,
  handleOf, isEmptyReport, STATS_RANGES, useStats, type AgentStats, type Coverage, type StatsRangeDays, type StatsReport,
} from "../lib/stats";
import { BarChart, BudgetBar, LineChart, RankBars } from "./StatisticsCharts";
import { StatisticsSettings } from "./StatisticsSettings";

function Value({ value, format, coverage, estimate }: { value: number; format: (n: number) => string; coverage?: Coverage; estimate?: boolean }) {
  const status = coverageOf(coverage, value);
  const note = coverageLabel(status, estimate);
  return <><span>{status === "unavailable" ? note : format(value)}</span>{status !== "unavailable" && note && <small>{note}</small>}</>;
}

function Card({ title, children }: { title: string; children: ReactNode }) {
  return <div className="st-card"><h3>{title}</h3>{children}</div>;
}

function AgentHealth({ agents, now }: { agents: AgentStats[]; now: number }) {
  return <section className="st-card" aria-labelledby="st-health">
    <h3 id="st-health">Agent health</h3>
    {!agents.length ? <p className="st-note">No agents have joined this workspace yet.</p> : <>
      <div className="st-table-wrap" tabIndex={0} role="region" aria-label="Scrollable agent health table">
        <table className="st-table" aria-labelledby="st-health">
          <thead><tr>{["Agent", "Autopilot", "Uptime", "Runs", "Success", "Failures", "First reply", "Run time", "Quota hits", "Observed models"].map((name) => <th key={name} scope="col">{name}</th>)}</tr></thead>
          <tbody>{agents.map((a) => <tr key={a.agent}>
            <th scope="row">{handleOf(a.agent)}<small>{a.device || "Unknown device"} · {a.last_active_ms == null ? "last active unavailable" : formatAgo(a.last_active_ms, now)}</small></th>
            <td>{a.autopilot ? a.paused ? "Paused" : "Running" : a.autopilot_known === false ? "Unavailable" : a.online ? "Not running" : "Device offline"}</td>
            <td>{formatPct(a.uptime_pct)}{!!a.uptime_samples && <small>{formatCount(a.uptime_samples)} sampled</small>}</td>
            <td>{formatCount(a.runs)}</td><td>{formatRate(a.success_rate)}</td><td>{formatCount(a.failures)}</td>
            <td>{formatMs(a.avg_first_reply_ms)}</td><td>{formatMs(a.avg_run_ms)}</td><td>{formatCount(a.quota_switches)}</td>
            <td className="st-models">{Object.entries(a.models).sort(([am, an], [bm, bn]) => bn - an || am.localeCompare(bm))
              .map(([model, n]) => <span key={model}>{model} ×{formatCount(n)}</span>)}{!Object.keys(a.models).length && "—"}</td>
          </tr>)}</tbody>
        </table>
      </div>
      <p className="st-note">Uptime is the share of observed 5-minute slots, not time when nobody was sampling. Success excludes stopped runs; failures include timeouts. Model counts show actual usage, not which models were configured as fallbacks.</p>
    </>}
  </section>;
}

function BudgetProgress({ agent, kind, spent, limit, coverage, estimated, format }: {
  agent: string; kind: string; spent: number; limit?: number | null; coverage?: Coverage; estimated?: boolean; format: (n: number) => string;
}) {
  const status = coverageOf(coverage, spent);
  const note = coverageLabel(status, estimated);
  const text = `${format(spent)} / ${limit ? format(limit) : "no limit"}${note ? ` · ${note}` : ""}`;
  return <div className="st-budget-row">
    <span>{kind}</span>
    {status === "unavailable" ? <small>{limit ? `Usage unavailable · limit ${format(limit)}` : "Usage unavailable · no limit"}</small>
      : limit ? <BudgetBar spent={spent} limit={limit} label={`${agent} daily ${kind} budget`} text={text} /> : <small>{text}</small>}
  </div>;
}

function Usage({ r }: { r: StatsReport }) {
  const tokens = r.totals.tokens_in + r.totals.tokens_out;
  const tokenCoverage = coverageOf(r.totals.usage_coverage?.tokens, tokens);
  const costCoverage = coverageOf(r.totals.usage_coverage?.cost, r.totals.cost_usd);
  return <section className="st-card" aria-labelledby="st-usage">
    <h3 id="st-usage">Cost &amp; tokens</h3>
    <p className="st-note">Recorded input and output tokens and provider-reported or estimated USD cost. Runs without usage or prices may be missing. Daily rollups follow the reporting device’s local calendar.</p>
    <div className="st-grid-cards">
      <div><h4>Daily tokens</h4>{tokenCoverage === "unavailable" ? <p className="st-note">Token data unavailable for this range.</p> : <>
        <BarChart label="Daily tokens" fmt={formatTokens} unit="tokens" data={r.per_day.map((d) => ({ label: d.date, value: coverageOf(d.usage_coverage?.tokens, d.tokens) === "unavailable" ? null : d.tokens }))} />
        <p className="st-note">{coverageLabel(tokenCoverage)}</p>
      </>}</div>
      <div><h4>Daily cost</h4>{costCoverage === "unavailable" ? <p className="st-note">Cost data unavailable for this range.</p> : <>
        <LineChart label="Daily cost" fmt={formatUsd} data={r.per_day.map((d) => ({ label: d.date, value: coverageOf(d.usage_coverage?.cost, d.cost_usd) === "unavailable" ? null : d.cost_usd, note: coverageLabel(coverageOf(d.usage_coverage?.cost, d.cost_usd), d.cost_estimated) }))} />
        <p className="st-note">{coverageLabel(costCoverage, r.totals.cost_estimated)}</p>
      </>}</div>
    </div>
    <h4>Daily budgets</h4>
    {!r.agents.length ? <p className="st-note">No agents to show.</p> : <div className="st-grid-cards">{r.agents.map((a) => <div className="st-budget-card" key={a.agent}>
      <strong>{handleOf(a.agent)}</strong>
      <div className="st-inline-value"><Value value={a.tokens} coverage={a.usage_coverage?.tokens} format={(n) => `${formatTokens(n)} tokens`} /> · <Value value={a.cost_usd} coverage={a.usage_coverage?.cost} estimate={a.cost_estimated} format={formatUsd} /></div>
      <BudgetProgress agent={handleOf(a.agent)} kind="USD" format={formatUsd} spent={a.spent_today_usd} limit={a.budget_usd} coverage={a.today_usage_coverage?.cost} estimated={a.today_cost_estimated} />
      <BudgetProgress agent={handleOf(a.agent)} kind="tokens" format={formatCount} spent={a.spent_today_tokens ?? 0} limit={a.budget_tokens} coverage={a.today_usage_coverage?.tokens} />
    </div>)}</div>}
    <p className="st-note">Budget bars show recorded spend today, regardless of the selected range. Autopilots evaluate their daily limits in local time.</p>
  </section>;
}

function Report({ report: r }: { report: StatsReport }) {
  const t = r.totals;
  const kpis: { label: string; value: ReactNode; detail?: string }[] = [
    { label: "Messages", value: formatCount(t.messages) },
    { label: "Tasks completed", value: formatCount(t.tasks_done), detail: `${formatCount(t.tasks_created)} created` },
    { label: "Approvals", value: formatCount(t.approvals), detail: `${formatCount(t.approvals_approved)} approved` },
    { label: "Recorded runs", value: formatCount(t.runs), detail: `${formatCount(t.completed)} completed · ${formatCount(t.failed + t.timed_out)} failed or timed out` },
    { label: "Avg. first reply", value: formatMs(t.avg_first_reply_ms), detail: `Avg. receipt ${formatMs(t.avg_receipt_ms)}` },
    { label: "Tokens", value: <Value value={t.tokens_in + t.tokens_out} coverage={t.usage_coverage?.tokens} format={formatTokens} /> },
    { label: "Cost (USD)", value: <Value value={t.cost_usd} coverage={t.usage_coverage?.cost} estimate={t.cost_estimated} format={formatUsd} /> },
    { label: "Handoffs", value: formatCount(t.handoffs), detail: `${formatCount(t.steers)} steers · ${formatCount(t.quota_switches)} quota hits` },
  ];
  return <>
    <dl className="st-kpis">{kpis.map(({ label, value, detail }) => <div className="st-card st-kpi" key={label}>
      <dt>{label}</dt><dd>{value}{detail && <small>{detail}</small>}</dd>
    </div>)}</dl>
    {isEmptyReport(r) ? <p className="st-card st-note">No activity recorded for this range.</p> : <div className="st-grid-cards">
      <Card title="Daily messages"><BarChart label="Daily messages" data={r.per_day.map((d) => ({ label: d.date, value: d.messages }))} unit="messages" /></Card>
      <Card title="Daily runs"><BarChart label="Daily runs" data={r.per_day.map((d) => ({ label: d.date, value: Math.max(0, d.runs - d.failed), value2: d.failed }))} name1="Other runs" name2="Failed or timed out" unit="runs" /></Card>
    </div>}
    <AgentHealth agents={r.agents} now={r.range.to_ms} />
    <Usage r={r} />
    <div className="st-grid-cards">
      <Card title="Top senders">{r.top_senders.length ? <RankBars label="Top senders" rows={r.top_senders.map((s) => ({ name: s.who, value: s.messages }))} /> : <p className="st-note">No messages in this range.</p>}</Card>
      <Card title="Devices">{r.devices.length ? <ul className="st-devices">{r.devices.map((d) => <li key={d.id}>
        <span><strong>{d.name || d.id}</strong>{d.is_this_device && <small> · This device</small>}</span>
        <span>{d.online ? "Online" : "Offline"}{!d.is_this_device && <small> · Last seen {d.last_seen_ms == null ? "unavailable" : formatAgo(d.last_seen_ms, r.range.to_ms)}</small>}</span>
      </li>)}</ul> : <p className="st-note">No device records yet.</p>}</Card>
    </div>
  </>;
}

export function Statistics({ workspaceId, readOnly = false }: { workspaceId: string; readOnly?: boolean }) {
  const [days, setDays] = useState<StatsRangeDays>(7);
  const { report, loading, error, refresh } = useStats(workspaceId, days);
  return <section className="st-page" aria-labelledby="st-title" tabIndex={0}>
    <header className="st-heading">
      <div><h2 id="st-title">Statistics</h2><p className="st-note">Workspace activity, agent health and recorded usage.</p></div>
      <div className="st-tools">
        <div className="st-range" role="group" aria-label="Statistics time range">{STATS_RANGES.map((r) => <button className="sf-btn" type="button" key={r.days} aria-pressed={r.days === days} onClick={() => setDays(r.days)}>{r.label}</button>)}</div>
        <button className="sf-btn sf-icon" type="button" aria-label="Refresh statistics" title="Refresh statistics" onClick={() => void refresh()} disabled={loading}><RefreshCw size={15} aria-hidden /></button>
      </div>
    </header>
    {error && <p className="st-error" role="alert">Could not refresh statistics: {error}{report && " Showing the last report."}</p>}
    {loading && !report && <p className="st-card st-note" role="status">Loading statistics…</p>}
    {report && <Report report={report} />}
    {!readOnly && <StatisticsSettings key={workspaceId} workspaceId={workspaceId} agents={report?.agents.map((a) => a.agent) ?? []} onSaved={refresh} />}
  </section>;
}
