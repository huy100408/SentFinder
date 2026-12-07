import { useEffect, useRef, useState } from "react";
import { AnimatePresence, motion } from "motion/react";
import { Bot, ChevronRight, Navigation, Pause, Play, Smartphone, Square } from "lucide-react";
import type { AgentActivity, ControlAction, WorkspaceState } from "../lib/types";
import * as api from "../lib/api";
import { ActionConfirmation } from "./ActionConfirmation";
import { hasCommand, invokeCommand } from "./capabilities";
import { Empty, Notice, spring } from "./ui";

function isSameRunning(target: AgentActivity, current?: AgentActivity) {
  return current?.state === "running" && current.agent === target.agent
    && current.device_id === target.device_id && current.started_ms === target.started_ms;
}

export function Activity({ state }: { state: WorkspaceState }) {
  const workspaceId = state.summary.id;
  const [activity, setActivity] = useState<AgentActivity[]>([]);
  const latest = useRef(activity);
  const section = useRef<HTMLElement>(null);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [pending, setPending] = useState(false);
  const dispatching = useRef(false);
  const [canSteer, setCanSteer] = useState(false);
  const [steer, setSteer] = useState<{ agent: string; text: string }>();
  const [stop, setStop] = useState<{ run: AgentActivity; trigger: HTMLButtonElement }>();
  const active = new Map(activity.map((a) => [a.agent, a]));
  const reviewed = stop && isSameRunning(stop.run, active.get(stop.run.agent)) ? stop : undefined;
  const agents = [...new Set([...state.workspace.agents.map((a) => a.handle), ...active.keys()])].sort();
  useEffect(() => { if (stop && !reviewed) setStop(undefined); }, [stop, reviewed]);

  useEffect(() => {
    let dead = false;
    let unlisten: api.Unlisten | undefined;
    const refresh = () => void api.listActivity(workspaceId).then((list) => {
      if (!dead) { latest.current = list; setActivity(list); }
    }, () => { if (!dead) setError("Could not read crew activity."); });
    void hasCommand("steer_agent").then((yes) => { if (!dead) setCanSteer(yes); });
    void api.listenActivity((event) => { if (event.workspace_id === workspaceId) refresh(); })
      .then((off) => { if (dead) off(); else unlisten = off; }, () => {});
    refresh();
    const timer = window.setInterval(() => { if (!document.hidden) refresh(); }, 5000);
    return () => { dead = true; window.clearInterval(timer); unlisten?.(); };
  }, [workspaceId]);

  async function send(agent: string, action: ControlAction | "steer", text = "", reviewedRun?: AgentActivity) {
    if (dispatching.current) return;
    dispatching.current = true;
    setPending(true);
    setError("");
    setNotice("");
    try {
      if (action === "stop_run") {
        if (!reviewedRun) return;
        // Read the synced record again before sending the agent-scoped stop.
        const current = await api.listActivity(workspaceId);
        if (!section.current) return; // The workspace or view changed during the check.
        const sameRun = (list: AgentActivity[]) => isSameRunning(reviewedRun, list.find((a) => a.agent === agent));
        const observedSameRun = sameRun(latest.current);
        if (!observedSameRun || !sameRun(current)) {
          if (observedSameRun) { latest.current = current; setActivity(current); }
          setError("The run has changed. Review the current activity before stopping it.");
          return;
        }
      }
      if (action === "steer") {
        await invokeCommand("steer_agent", { workspaceId, agent, text });
        setSteer(undefined);
      } else {
        await api.controlAgent(workspaceId, agent, action, "");
      }
      setNotice(`Signed request sent to @${agent}. Check the receiving device for the result.`);
    } catch (e) { setError(String(e)); }
    finally { dispatching.current = false; setPending(false); }
  }

  return <section className="m-stack" aria-label="Agent activity" ref={section}>
    <details className="m-card m-disclosure" style={{ marginTop: 0 }}>
      <summary><Smartphone size={16} aria-hidden="true" />Trust this phone on a desktop<ChevronRight size={16} aria-hidden="true" /></summary>
      <p>On the agent’s device, add this ID as a trusted controller named <b>user</b>. That device decides whether to honor Pause, Resume and Stop.</p>
      <code className="m-device-id">{state.this_device_id}</code>
    </details>
    {error && <p className="m-notice m-bad" role="alert">{error}</p>}
    {notice && <Notice ok><span role="status">{notice}</span></Notice>}
    {!agents.length && <Empty icon={<Bot size={28} />} title="No agents yet" text="No agents in this workspace yet." />}
    {agents.map((agent, index) => {
      const current = active.get(agent);
      const paused = current?.paused || current?.state === "paused";
      const running = current?.state === "running" && !paused;
      const reviewing = reviewed?.run.agent === agent ? reviewed : undefined;
      return <motion.article layout className="m-card" key={agent}
        initial={{ opacity: 0, y: 14 }} animate={{ opacity: 1, y: 0 }} transition={{ ...spring, delay: Math.min(index, 6) * 0.035 }}>
        <div className="m-card-head">
          <span className={`m-icon-chip${running ? " m-ok" : paused ? " m-warn" : ""}`} aria-hidden="true"><Bot size={18} /></span>
          <div>
            <h2>@{agent}</h2>
            <p className="m-agent-state"><span className={`m-dot${running ? " m-on" : paused ? " m-paused" : ""}`} aria-hidden="true" />
              {current ? `${current.device_name} · ${current.state}${current.summary ? ` · ${current.summary}` : ""}` : "No activity synced"}</p>
          </div>
        </div>
        <div className="m-actions">
          <button className="m-btn" disabled={pending || !!reviewed} onClick={() => void send(agent, paused ? "resume" : "pause")}>
            {paused ? <Play size={16} aria-hidden="true" /> : <Pause size={16} aria-hidden="true" />}{paused ? "Resume" : "Pause"}</button>
          <button className="m-btn m-destructive" disabled={pending || (!!reviewed && !reviewing) || current?.state !== "running"}
            aria-expanded={!!reviewing} onClick={(e) => {
              if (!reviewed && !dispatching.current && current?.state === "running") setStop({ run: current, trigger: e.currentTarget });
            }}><Square size={15} aria-hidden="true" />Stop run</button>
          {canSteer && <button className="m-btn" disabled={pending || !!reviewed} onClick={() => setSteer({ agent, text: "" })}>
            <Navigation size={15} aria-hidden="true" />Steer</button>}
        </div>
        {/* No exit animation: a stale Confirm must disappear immediately. */}
        {reviewing && <ActionConfirmation title="Stop run?"
          description={`Stop @${agent}’s run on ${reviewing.run.device_name || reviewing.run.device_id || "its device"} in ${state.summary.name}${reviewing.run.summary ? `: ${reviewing.run.summary}` : ""}?`}
          confirmLabel="Confirm stop" onCancel={() => { setStop(undefined); reviewing.trigger.focus(); }}
          onConfirm={() => { setStop(undefined); void send(agent, "stop_run", "", reviewing.run); }} />}
        <AnimatePresence>{steer?.agent === agent && <motion.form style={{ overflow: "hidden" }}
          initial={{ opacity: 0, height: 0 }} animate={{ opacity: 1, height: "auto" }} exit={{ opacity: 0, height: 0 }} transition={spring}
          onSubmit={(e) => { e.preventDefault(); if (!reviewed && steer.text.trim()) void send(agent, "steer", steer.text.trim()); }}>
          <label className="m-field">Steering note<textarea className="m-input" rows={2} maxLength={2000} value={steer.text}
            onChange={(e) => setSteer({ agent, text: e.target.value })} /></label>
          <div className="m-actions">
            <button type="button" className="m-btn" onClick={() => setSteer(undefined)}>Cancel</button>
            <button className="m-btn m-primary" disabled={pending || !!reviewed || !steer.text.trim()}>Send steering note</button>
          </div>
        </motion.form>}</AnimatePresence>
        {!!current?.queue?.length && <details className="m-disclosure"><summary><ChevronRight size={15} aria-hidden="true" />Queue ({current.queue.length})</summary>
          <ul>{current.queue.map((item) => <li key={item.event_id}>{item.summary} · {item.from}</li>)}</ul>
        </details>}
        {!!current?.steps?.length && <details className="m-disclosure" open><summary><ChevronRight size={15} aria-hidden="true" />Live steps</summary>
          <ol className="m-steps">{current.steps.slice(-20).map((step, i) => <li key={`${step.ts}-${i}`}>
            <b>{step.title}</b>{step.detail && <span> — {step.detail}</span>}
          </li>)}</ol>
        </details>}
      </motion.article>;
    })}
  </section>;
}