import { useEffect, useRef, useState } from "react";
import { Modal } from "./Modal";
import { approveSchedule, deleteSchedule, listSchedules, nextRuns, runScheduleNow, saveSchedule, scheduleConfig, type CronPreview, type Schedule, type ScheduleView } from "../lib/schedules";

const presets = [
  ["Every morning at 09:00", "0 9 * * *"], ["Weekdays at 09:00", "0 9 * * MON-FRI"],
  ["Hourly", "0 * * * *"], ["Monday at 10:00", "0 10 * * MON"],
] as const;
const newDraft = (): Schedule => ({
  id: "", name: "", cron: presets[0][1], to: [], text: "", kind: "message", enabled: false,
  created_by: "", created_ms: 0, emitter_device_id: "",
});
const displayTime = (ms: number) => new Date(ms).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });

export function Schedules({ workspaceId, agents, open, onClose }: { workspaceId: string; agents: string[]; open: boolean; onClose: () => void }) {
  const [items, setItems] = useState<ScheduleView[] | null>(null);
  const [draft, setDraft] = useState<Schedule | null>(null);
  const [pendingDelete, setPendingDelete] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [status, setStatus] = useState("");
  const loadVersion = useRef(0);
  const refresh = async () => {
    const version = ++loadVersion.current;
    try {
      const rows = await listSchedules(workspaceId);
      if (loadVersion.current === version) setItems(rows);
    } catch (e) {
      if (loadVersion.current === version) throw e;
    }
  };
  useEffect(() => {
    if (!open) return;
    setError(""); setStatus(""); setItems(null); setDraft(null); setPendingDelete("");
    const load = () => void refresh().catch((e) => setError(String(e)));
    load();
    const timer = window.setInterval(load, 20_000);
    return () => { window.clearInterval(timer); ++loadVersion.current; };
  }, [open, workspaceId]);

  const action = async (fn: () => Promise<unknown>, message: string, onSuccess?: () => void) => {
    setBusy(true); setError(""); setStatus("");
    try {
      await fn();
      onSuccess?.();
      setStatus(message);
      await refresh();
    } catch (e) { setError(String(e)); }
    finally { setBusy(false); }
  };

  return <Modal open={open} onClose={onClose} title="Schedules" wide>
    <div className="sf-schedules">
      <p className="sf-schedules-hint">Schedule messages or tasks in the emitting device’s local time. A person must review and approve each configuration on that device before it can run.</p>
      {error && <p role="alert" className="sf-schedules-error">{error}</p>}
      {status && <p role="status">{status}</p>}
      {draft ? <ScheduleForm key={draft.id} value={draft} change={setDraft} agents={agents} busy={busy} cancel={() => setDraft(null)}
        save={() => void action(() => saveSchedule(workspaceId, scheduleConfig(draft)), "Draft saved. Review it on the emitting device to allow runs.", () => setDraft(null))} />
        : <>
          <div className="sf-schedules-actions">
            <button type="button" className="sf-btn sf-primary" onClick={() => { setDraft(newDraft()); setPendingDelete(""); }} disabled={busy}>New schedule</button>
            <button type="button" className="sf-btn" onClick={() => void action(refresh, "Schedules refreshed.")} disabled={busy}>Refresh</button>
          </div>
          {!items && !error && <p role="status">Loading schedules…</p>}
          {items?.length === 0 && <p className="sf-schedules-hint">No schedules yet. Create one for a regular check-in or recurring task.</p>}
          {items?.map((s) => <article className="sf-schedule-card" key={s.id}>
            <div className="sf-schedule-head">
              <h3>{s.name}</h3>
              <span className="sf-schedule-state" data-active={s.approved_here}>
                {!s.valid ? "Invalid configuration" : s.approved_here ? "Approved" : s.can_approve_here ? "Needs approval" : !s.enabled ? "Off" : "Managed on another device"}
              </span>
            </div>
            <p>{s.description} · <code>{s.cron}</code></p>
            <p className="sf-schedules-hint">{s.kind === "task" ? "Task" : "Message"} to {s.to.map((a) => `@${a}`).join(", ")} · {s.emitter_name ? `Emitter: ${s.emitter_name}` : "Waiting to locate the first recipient’s autopilot"}</p>
            <p className="sf-schedule-text">{s.text}</p>
            {s.next_runs_ms.length > 0 && <p className="sf-schedules-hint">Next: {s.next_runs_ms.map(displayTime).join(" · ")}</p>}
            {s.approved_here && s.next_runs_ms.length === 0 && <p className="sf-schedules-hint">No upcoming run found.</p>}
            {s.last_run_ms !== null && <p className="sf-schedules-hint">Last scheduled run: {displayTime(s.last_run_ms)}</p>}
            <div className="sf-schedules-actions">
              {s.can_approve_here && !s.approved_here && <button type="button" className="sf-btn sf-primary" disabled={busy}
                onClick={() => void action(() => approveSchedule(workspaceId, scheduleConfig(s)), "Recurring runs approved.")}>Approve recurring runs</button>}
              {s.approved_here && <>
                <button type="button" className="sf-btn" disabled={busy} onClick={() => void action(() => runScheduleNow(workspaceId, s.id), "Schedule posted.")}>Run now</button>
                <button type="button" className="sf-btn" disabled={busy} onClick={() => void action(() => saveSchedule(workspaceId, { ...scheduleConfig(s), enabled: false }), "Schedule paused.")}>Pause</button>
              </>}
              {(s.can_approve_here || !s.emitter_device_id) && <>
                <button type="button" className="sf-btn" disabled={busy} onClick={() => { setDraft(scheduleConfig(s)); setPendingDelete(""); }}>Edit</button>
                {pendingDelete === s.id ? <>
                  <button type="button" className="sf-btn sf-schedule-danger" disabled={busy} onClick={() => void action(() => deleteSchedule(workspaceId, s.id), "Schedule removed.", () => setPendingDelete(""))}>Confirm removal</button>
                  <button type="button" className="sf-btn" disabled={busy} onClick={() => setPendingDelete("")}>Cancel removal</button>
                </> : <button type="button" className="sf-btn" disabled={busy} onClick={() => setPendingDelete(s.id)}>Remove</button>}
              </>}
            </div>
          </article>)}
        </>}
    </div>
  </Modal>;
}

function ScheduleForm({ value, change, agents, busy, cancel, save }: {
  value: Schedule; change: (s: Schedule) => void; agents: string[]; busy: boolean; cancel: () => void; save: () => void;
}) {
  const [preview, setPreview] = useState<{ cron: string; data: CronPreview } | null>(null);
  const current = preview?.cron === value.cron ? preview.data : null;
  useEffect(() => {
    let ignore = false;
    const t = window.setTimeout(() => {
      void nextRuns(value.cron, 3).then((data) => { if (!ignore) setPreview({ cron: value.cron, data }); }).catch((e) => {
        if (!ignore) setPreview({ cron: value.cron, data: { ok: false, error: String(e), description: "", runs_ms: [] } });
      });
    }, 150);
    return () => { ignore = true; window.clearTimeout(t); };
  }, [value.cron]);
  const first = value.emitter_device_id ? value.to[0] : undefined;
  return <form className="sf-schedule-form" onSubmit={(e) => { e.preventDefault(); if (current?.ok && !busy && value.to.length) save(); }}>
    <label>Name<input required maxLength={80} value={value.name} onChange={(e) => change({ ...value, name: e.target.value })} /></label>
    <div className="sf-schedules-actions" aria-label="Cron presets">
      {presets.map(([label, cron]) => <button type="button" key={cron} className="sf-btn" aria-pressed={value.cron === cron} onClick={() => change({ ...value, cron })}>{label}</button>)}
    </div>
    <label>Cron expression<input required maxLength={256} value={value.cron} onChange={(e) => change({ ...value, cron: e.target.value })} aria-describedby="sf-cron-hint" /></label>
    <p id="sf-cron-hint" className="sf-schedules-hint">Minute, hour, day of month, month, day of week. Preview uses this device’s time zone; the emitter may use a different one.</p>
    {current && (current.ok ? <p>{current.description} · {current.runs_ms.length ? current.runs_ms.map(displayTime).join(" · ") : "No upcoming run found"}</p> : <p role="alert" className="sf-schedules-error">{current.error}</p>)}
    <fieldset>
      <legend>Recipients (first selected determines the emitting device)</legend>
      <div className="sf-schedule-targets">{[...new Set([...value.to, ...agents])].map((a) => <label key={a}>
        <input type="checkbox" checked={value.to.includes(a)} disabled={a === first} aria-label={`@${a}`} onChange={(e) => change({ ...value,
          to: e.target.checked ? [...value.to, a] : value.to.filter((item) => item !== a),
        })} /> @{a}{value.to[0] === a && " (first)"}
      </label>)}</div>
      {agents.length === 0 && value.to.length === 0 && <p className="sf-schedules-hint">Connect an agent before creating a schedule.</p>}
    </fieldset>
    <label>Delivery<select value={value.kind} onChange={(e) => change({ ...value, kind: e.target.value === "task" ? "task" : "message" })}>
      <option value="message">Message</option><option value="task">Task for each recipient</option>
    </select></label>
    <label>Message or task instructions<textarea required maxLength={4000} rows={4} value={value.text} onChange={(e) => change({ ...value, text: e.target.value })} /></label>
    <div className="sf-schedules-actions">
      <button className="sf-btn sf-primary" type="submit" disabled={busy || !current?.ok || !value.to.length || !value.name.trim() || !value.text.trim()}>Save draft</button>
      <button className="sf-btn" type="button" disabled={busy} onClick={cancel}>Cancel</button>
    </div>
  </form>;
}
