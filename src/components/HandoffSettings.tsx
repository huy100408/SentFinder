import { useEffect, useState } from "react";
import * as api from "../lib/api";
import { getHandoff, setHandoff, type HandoffRule } from "../lib/engine";
import { normalizeHandle } from "../lib/services";
import type { Agent, AutopilotStatus, TrustedController } from "../lib/types";

export function HandoffSettings({ workspaceId, agents, autopilots, trusted, localId, reloadTrust, notify }: {
  workspaceId: string; agents: Agent[]; autopilots: AutopilotStatus[]; trusted: TrustedController[];
  localId: string; reloadTrust: () => Promise<void>; notify: (text: string, kind?: "ok" | "error") => void;
}) {
  const [rules, setRules] = useState<HandoffRule[]>([]);
  const [source, setSource] = useState("");
  const [target, setTarget] = useState("");
  const [seconds, setSeconds] = useState("600");
  const [busy, setBusy] = useState(false);
  const sources = autopilots.map((a) => normalizeHandle(a.agent));
  const destinations = agents.filter((a) => a.device_id && normalizeHandle(a.handle) !== source);
  const isTrusted = (a: Agent) => trusted.some((t) => t.agent === normalizeHandle(a.handle) && t.device_id === a.device_id);
  const options = destinations.filter(isTrusted).map((a) => normalizeHandle(a.handle));
  const saved = rules.find((r) => r.agent === source);
  const sec = Number(seconds);
  const canSave = !!source && options.includes(target) && Number.isSafeInteger(sec) && sec >= 30;

  useEffect(() => {
    if (!api.isTauri()) return;
    let active = true;
    void getHandoff(workspaceId).then((r) => { if (active) setRules(r); }).catch(() => {});
    return () => { active = false; };
  }, [workspaceId]);
  useEffect(() => {
    setTarget(saved?.to ?? "");
    setSeconds(String(saved?.after_secs ?? 600));
  }, [source, saved]);

  async function change(remove: boolean) {
    setBusy(true);
    try {
      const current = await getHandoff(workspaceId);
      const next = current.filter((r) => r.agent !== source);
      if (!remove) next.push({ agent: source, to: target, after_secs: sec });
      await setHandoff(workspaceId, next, source);
      setRules(await getHandoff(workspaceId));
      notify(remove ? "Stalled-run handoff removed." : "Stalled-run handoff authorized on this device.");
    } catch (e) { notify(String(e), "error"); }
    finally { setBusy(false); }
  }
  async function toggleLocal(a: Agent) {
    setBusy(true);
    try {
      await api.setTrusted(workspaceId, normalizeHandle(a.handle), localId, !isTrusted(a));
      await reloadTrust();
    } catch (e) { notify(String(e), "error"); }
    finally { setBusy(false); }
  }
  if (!sources.length) return null;
  return (
    <section className="ap-trust" aria-label="Stalled-run handoff">
      <h3 className="ap-h">Stalled-run handoff</h3>
      <p className="ap-sub">Rules sync as proposals. Authorize each rule on the device running the source agent. Changing the timeout or destination requires a new authorization. Handoff creates a workspace-visible task; active pipeline steps are not handed off.</p>
      {!!localId && agents.filter((a) => a.device_id === localId).map((a) => (
        <label key={a.handle} className="ap-check">
          <input type="checkbox" checked={isTrusted(a)} disabled={busy || !api.isTauri()} onChange={() => void toggleLocal(a)} />
          Trust @{normalizeHandle(a.handle)} as a handoff destination (this device)
        </label>
      ))}
      <form onSubmit={(e) => { e.preventDefault(); if (canSave) void change(false); }}>
        <label>Source agent <select value={source} onChange={(e) => setSource(e.target.value)}>
          <option value="">Choose source</option>
          {sources.map((agent) => <option key={agent} value={agent}>@{agent}</option>)}
        </select></label>
        <label>Handoff destination <select value={target} disabled={!source} onChange={(e) => setTarget(e.target.value)}>
          <option value="">Choose trusted destination</option>
          {target && !options.includes(target) && <option value={target} disabled>@{target} (not trusted here)</option>}
          {options.map((agent) => <option key={agent} value={agent}>@{agent}</option>)}
        </select></label>
        <label>Seconds without progress <input type="number" min={30} value={seconds} onChange={(e) => setSeconds(e.target.value)} /></label>
        <button type="submit" className="sf-btn sf-primary" disabled={!canSave || busy || !api.isTauri()}>Save and authorize here</button>
        {source && <button type="button" className="sf-btn" disabled={busy || !api.isTauri()} onClick={() => void change(true)}>Remove rule and local authorization</button>}
      </form>
    </section>
  );
}
