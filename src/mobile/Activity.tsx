import { useEffect, useRef, useState } from "react";
import type { AgentActivity, ControlAction, WorkspaceState } from "../lib/types";
import * as api from "../lib/api";
import { ActionConfirmation } from "./ActionConfirmation";
import { hasCommand, invokeCommand } from "./capabilities";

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

  return <section aria-label="Agent activity" ref={section}>
    <details className="sf-phone-card">
      <summary>Trust this phone on a desktop</summary>
      <p>On the agent’s device, add this ID as a trusted controller named <b>user</b>. That device decides whether to honor Pause, Resume and Stop.</p>
      <code className="sf-phone-device-id">{state.this_device_id}</code>
    </details>
    {error && <p role="alert">{error}</p>}
    {notice && <p role="status">{notice}</p>}
    {!agents.length && <p>No agents in this workspace yet.</p>}
    {agents.map((agent) => {
      const current = active.get(agent);
      const paused = current?.paused || current?.state === "paused";
      const reviewing = reviewed?.run.agent === agent ? reviewed : undefined;
      return <article className="sf-phone-card" key={agent}>
        <h2>@{agent}</h2>
        <p>{current ? `${current.device_name} · ${current.state}${current.summary ? ` · ${current.summary}` : ""}` : "No activity synced"}</p>
        <div className="sf-phone-actions">
          <button className="sf-btn" disabled={pending || !!reviewed} onClick={() => void send(agent, paused ? "resume" : "pause")}>{paused ? "Resume" : "Pause"}</button>
          <button className="sf-btn" disabled={pending || (!!reviewed && !reviewing) || current?.state !== "running"}
            aria-expanded={!!reviewing} onClick={(e) => {
              if (!reviewed && !dispatching.current && current?.state === "running") setStop({ run: current, trigger: e.currentTarget });
            }}>Stop run</button>
          {canSteer && <button className="sf-btn" disabled={pending || !!reviewed} onClick={() => setSteer({ agent, text: "" })}>Steer</button>}
        </div>
        {reviewing && <ActionConfirmation title="Stop run?"
          description={`Stop @${agent}’s run on ${reviewing.run.device_name || reviewing.run.device_id || "its device"} in ${state.summary.name}${reviewing.run.summary ? `: ${reviewing.run.summary}` : ""}?`}
          confirmLabel="Confirm stop" onCancel={() => { setStop(undefined); reviewing.trigger.focus(); }}
          onConfirm={() => { setStop(undefined); void send(agent, "stop_run", "", reviewing.run); }} />}
        {steer?.agent === agent && <form onSubmit={(e) => { e.preventDefault(); if (!reviewed && steer.text.trim()) void send(agent, "steer", steer.text.trim()); }}>
          <label>Steering note<textarea rows={2} maxLength={2000} value={steer.text}
            onChange={(e) => setSteer({ agent, text: e.target.value })} /></label>
          <button className="sf-btn sf-primary" disabled={pending || !!reviewed || !steer.text.trim()}>Send steering note</button>
        </form>}
        {!!current?.queue?.length && <details><summary>Queue ({current.queue.length})</summary>
          <ul>{current.queue.map((item) => <li key={item.event_id}>{item.summary} · {item.from}</li>)}</ul>
        </details>}
        {!!current?.steps?.length && <details open><summary>Live steps</summary>
          <ol>{current.steps.slice(-20).map((step, i) => <li key={`${step.ts}-${i}`}>
            <b>{step.title}</b>{step.detail && <span> — {step.detail}</span>}
          </li>)}</ol>
        </details>}
      </article>;
    })}
  </section>;
}
