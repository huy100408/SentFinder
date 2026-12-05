import { useCallback, useEffect, useState, type FormEvent } from "react";
import { AnimatePresence, motion } from "motion/react";
import { Plus, Trash2 } from "lucide-react";
import * as api from "../lib/api";
import type { Agent, AgentCli, AutopilotStatus, Device, RunRecord, TrustedController } from "../lib/types";
import { END_REASON_LABEL, formatCommand, normalizeHandle, parseCommand, presetFor, runDuration } from "../lib/services";
import { AgentAvatar } from "./AgentAvatar";
import { Modal } from "./Modal";
import { HandoffSettings } from "./HandoffSettings";
import { RunActions } from "./RunActions";

/** Animated on/off switch (role="switch") used in the sidebar rows and the Autopilot popup. */
export function AutopilotSwitch({ checked, onChange, label, busy, disabled }: {
  checked: boolean; onChange: (next: boolean) => void; label: string; busy?: boolean; disabled?: boolean;
}) {
  return (
    <button type="button" role="switch" aria-checked={checked} aria-label={label} title={label} className="ap-switch" data-on={checked} data-busy={!!busy} disabled={disabled || busy}
      onClick={(e) => { e.stopPropagation(); onChange(!checked); }}>
      <motion.span className="ap-thumb" layout transition={{ type: "spring", stiffness: 700, damping: 34 }} />
    </button>
  );
}

export type AutopilotRunState = "running" | "external" | "error" | "starting" | "off";

export function autopilotRunState(s: Pick<AutopilotStatus, "enabled" | "running" | "external_pid" | "last_error">): AutopilotRunState {
  if (s.running) return "running";
  if (s.external_pid != null) return "external";
  if (s.enabled && s.last_error) return "error";
  if (s.enabled) return "starting";
  return "off";
}

const RUN_LABEL: Record<AutopilotRunState, string> = { running: "Running", external: "Running elsewhere", error: "Error", starting: "Starting…", off: "Off" };

const CUSTOM = "custom";
const DEFAULT_TIMEOUT_MIN = 30;
const MAX_TIMEOUT_MIN = 1440;

const timeAgo = new Intl.DateTimeFormat(undefined, { month: "short", day: "numeric", hour: "numeric", minute: "2-digit" });
const trustKey = (agent: string, deviceId: string) => `${normalizeHandle(agent)}|${deviceId}`;

/** Per-agent Model + Timeout (minutes), saved with set_autopilot_options. */
function AgentOptions({ status, busy, onSave }: {
  status: AutopilotStatus; busy: boolean; onSave: (model: string | null, timeoutSecs: number) => void;
}) {
  const handle = normalizeHandle(status.agent);
  const savedMinutes = status.timeout_secs ? String(Math.round(status.timeout_secs / 60)) : String(DEFAULT_TIMEOUT_MIN);
  const [model, setModel] = useState(status.model ?? "");
  const [minutes, setMinutes] = useState(savedMinutes);
  const [error, setError] = useState("");
  useEffect(() => { setModel(status.model ?? ""); setMinutes(savedMinutes); setError(""); }, [status.model, savedMinutes]);
  function save() {
    const n = Number(minutes);
    if (!minutes.trim() || !Number.isFinite(n) || n < 1 || n > MAX_TIMEOUT_MIN) { setError(`Timeout must be 1–${MAX_TIMEOUT_MIN} minutes.`); return; }
    setError("");
    onSave(model.trim() || null, Math.round(n * 60));
  }
  return (
    <div className="ap-opts" role="group" aria-label={`Options for @${handle}`}>
      <label className="ap-opt"><span>Model</span>
        <input aria-label={`Model for @${handle}`} className="fd-input ap-input ap-mono" value={model} onChange={(e) => setModel(e.target.value)} placeholder="default" autoComplete="off" spellCheck={false} /></label>
      <label className="ap-opt ap-opt-min"><span>Timeout (minutes)</span>
        <input aria-label={`Timeout for @${handle} (minutes)`} type="number" min={1} max={MAX_TIMEOUT_MIN} step={1} className="fd-input ap-input" value={minutes} onChange={(e) => setMinutes(e.target.value)} /></label>
      <button type="button" className="sv-btn sv-btn-sm" disabled={busy} onClick={save} aria-label={`Save options for @${handle}`}>{busy ? "Saving…" : "Save"}</button>
      {error && <small className="ap-err" role="alert">{error}</small>}
    </div>
  );
}

export function AutopilotSettings({ open, onClose, workspaceId, autopilots, clis, refresh, prefillAgent, notify, agents = [], devices = [], thisDeviceId = "" }: {
  open: boolean; onClose: () => void; workspaceId: string; autopilots: AutopilotStatus[]; clis: AgentCli[];
  refresh: () => Promise<void>; prefillAgent?: string | null; notify: (text: string, kind?: "ok" | "error") => void;
  /** Workspace agents and devices, for the "who can pause/stop" checklist. */
  agents?: Agent[]; devices?: Device[]; thisDeviceId?: string;
}) {
  const [preset, setPreset] = useState<string>(CUSTOM);
  const [handle, setHandle] = useState("");
  const [command, setCommand] = useState("");
  const [backup, setBackup] = useState("");
  const [enable, setEnable] = useState(true);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState("");
  const [localId, setLocalId] = useState("");
  const [trusted, setTrustedList] = useState<TrustedController[]>([]);
  const [trustBusy, setTrustBusy] = useState<string | null>(null);
  const [history, setHistory] = useState<{ agent: string; run: RunRecord }[]>([]);

  const loadTrust = useCallback(async () => {
    try {
      const [id, list] = await Promise.all([api.localDeviceId(workspaceId), api.listTrusted(workspaceId)]);
      setLocalId(id || ""); setTrustedList(Array.isArray(list) ? list : []);
    } catch { /* keep what we had */ }
  }, [workspaceId]);
  useEffect(() => { if (open && workspaceId) void loadTrust(); }, [open, workspaceId, loadTrust]);

  const historyKey = autopilots.map((a) => `${normalizeHandle(a.agent)}:${a.activity?.finished_ms ?? 0}:${a.activity?.runs_today ?? 0}`).join("|");
  useEffect(() => {
    if (!open || !workspaceId) return;
    let dead = false;
    void Promise.all(autopilots.map(async (a) => {
      try { return (await api.listRuns(workspaceId, a.agent)).map((run) => ({ agent: a.agent, run })); } catch { return []; }
    })).then((parts) => {
      if (!dead) setHistory(parts.flat().sort((x, y) => y.run.finished_ms - x.run.finished_ms).slice(0, 12));
    });
    return () => { dead = true; };
    // Re-read when the popup opens or an agent finishes a run, not on every status refresh.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, workspaceId, historyKey]);

  const deviceName = (id: string) => devices.find((d) => d.id === id)?.name ?? `${id.slice(0, 8)}…`;
  const isLocalDevice = (id: string) => id === localId || (!!thisDeviceId && id === thisDeviceId);
  const remoteRows = agents.filter((a) => a.device_id && !isLocalDevice(a.device_id))
    .map((a) => ({ agent: normalizeHandle(a.handle), deviceId: a.device_id as string, label: `@${normalizeHandle(a.handle)}` }));
  const shown = new Set(remoteRows.map((r) => trustKey(r.agent, r.deviceId)));
  const extraRows = trusted.filter((t) => !isLocalDevice(t.device_id) && !shown.has(trustKey(t.agent, t.device_id)))
    .map((t) => ({ agent: normalizeHandle(t.agent), deviceId: t.device_id, label: t.agent === "*" ? "Any agent" : `@${normalizeHandle(t.agent)}` }));
  const trustedKeys = new Set(trusted.map((t) => trustKey(t.agent, t.device_id)));

  async function toggleTrust(agent: string, deviceId: string, next: boolean) {
    const key = trustKey(agent, deviceId);
    setTrustBusy(key);
    try {
      await api.setTrusted(workspaceId, agent, deviceId, next);
      await loadTrust();
      notify(next ? `@${agent} on ${deviceName(deviceId)} can now pause/stop your agents.` : `Removed @${agent} on ${deviceName(deviceId)}.`);
    } catch { notify("Could not change who can pause your agents.", "error"); }
    finally { setTrustBusy(null); }
  }

  function choose(id: string, nextHandle?: string) {
    setPreset(id);
    setBackup("");
    const cli = clis.find((c) => c.id === id);
    setCommand(cli ? formatCommand(cli.preset) : "");
    if (nextHandle !== undefined) setHandle(nextHandle);
    else if (cli && (!handle || clis.some((c) => c.id === handle))) setHandle(cli.id);
  }

  useEffect(() => {
    if (!open) return;
    setError("");
    setBackup("");
    if (prefillAgent) {
      const cli = presetFor(prefillAgent, clis);
      setHandle(normalizeHandle(prefillAgent));
      setPreset(cli?.id ?? CUSTOM);
      setCommand(cli ? formatCommand(cli.preset) : "");
    } else {
      const first = clis.find((c) => c.found && !autopilots.some((a) => normalizeHandle(a.agent) === c.id));
      if (first) { setPreset(first.id); setHandle(first.id); setCommand(formatCommand(first.preset)); }
      else { setPreset(CUSTOM); setHandle(""); setCommand(""); }
    }
    // Re-seed only when the popup opens (or its prefill target changes), not on every status refresh.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, prefillAgent]);

  async function run(key: string, work: () => Promise<unknown>, ok: string) {
    setBusy(key); setError("");
    try { await work(); await refresh(); notify(ok); }
    catch (e) { const msg = String(e instanceof Error ? e.message : e); setError(msg); notify("Autopilot change failed.", "error"); }
    finally { setBusy(null); }
  }

  async function submit(e: FormEvent) {
    e.preventDefault();
    const agent = normalizeHandle(handle);
    const argv = parseCommand(command);
    if (!/^[a-z0-9][a-z0-9_-]*$/.test(agent)) { setError("Agent handle can use letters, numbers, - and _."); return; }
    if (!argv.length) { setError("Enter the command that runs the agent."); return; }
    const model = backup.trim();
    if (preset === "claude" && model) {
      if (argv[0] !== "claude" || !argv.includes("-p") || argv.some((arg) => arg === "--fallback-model" || arg.startsWith("--fallback-model=")) || !/^[a-zA-Z0-9][a-zA-Z0-9._-]*$/.test(model)) {
        setError("Use the Claude preset with one valid backup model, or set --fallback-model in your command directly.");
        return;
      }
      argv.push("--fallback-model", model);
    }
    await run("add", () => api.setAutopilot(workspaceId, agent, argv, enable), `@${agent} autopilot ${enable ? "enabled" : "saved"}.`);
    setHandle(""); setCommand(""); setPreset(CUSTOM);
  }

  const known = clis.length > 0;
  return (
    <Modal open={open} onClose={onClose} title="Autopilot" wide>
      <div className="ap-body">
        <p className="ap-intro">Autopilot wakes an agent on this device when work arrives, runs it, and shows live progress. It starts with SentFinder.</p>
        {!api.isTauri() && <p className="ap-hint">Open the desktop app to manage autopilots.</p>}

        <section aria-label="Configured autopilots">
          <h3 className="ap-h">On this device</h3>
          {!autopilots.length && <p className="ap-empty">No autopilots yet. Add one below.</p>}
          <ul className="ap-list">
            <AnimatePresence initial={false}>
              {autopilots.map((a) => {
                const state = autopilotRunState(a);
                return (
                  <motion.li key={a.agent} layout="position" className="ap-row" data-state={state} initial={{ opacity: 0, y: 6 }} animate={{ opacity: 1, y: 0 }} exit={{ opacity: 0, scale: 0.97 }}>
                    <AgentAvatar handle={a.agent} size={30} />
                    <div className="ap-row-text">
                      <strong>@{normalizeHandle(a.agent)} <span className="ap-state" data-state={state}>{state === "running" && <i className="ac-pulse" aria-hidden />}{RUN_LABEL[state]}</span></strong>
                      <code>{formatCommand(a.command)}</code>
                      {state === "external" && <small>Already running outside the app (pid {a.external_pid}).</small>}
                      {a.last_error && state !== "running" && <small className="ap-err" role="alert">{a.last_error}</small>}
                    </div>
                    <div className="ap-row-actions">
                      {state === "external" && <button type="button" className="sv-btn sv-btn-sm" disabled={busy === `take-${a.agent}`} onClick={() => void run(`take-${a.agent}`, () => api.takeOver(workspaceId, "autopilot", a.agent), `Took over @${normalizeHandle(a.agent)}.`)}>Take over</button>}
                      <AutopilotSwitch checked={a.enabled} busy={busy === `sw-${a.agent}`} label={`Autopilot for @${normalizeHandle(a.agent)}`}
                        onChange={(next) => void run(`sw-${a.agent}`, () => api.setAutopilot(workspaceId, a.agent, a.command, next), `@${normalizeHandle(a.agent)} autopilot ${next ? "on" : "off"}.`)} />
                      <button type="button" className="ap-icon" aria-label={`Remove @${normalizeHandle(a.agent)} autopilot`} disabled={busy === `rm-${a.agent}`}
                        onClick={() => void run(`rm-${a.agent}`, () => api.removeAutopilot(workspaceId, a.agent), `Removed @${normalizeHandle(a.agent)}.`)}><Trash2 size={15} /></button>
                    </div>
                    <AgentOptions status={a} busy={busy === `opt-${a.agent}`}
                      onSave={(model, secs) => void run(`opt-${a.agent}`, () => api.setAutopilotOptions(workspaceId, a.agent, model, secs), `@${normalizeHandle(a.agent)} options saved — used from the next run.`)} />
                  </motion.li>
                );
              })}
            </AnimatePresence>
          </ul>
        </section>

        <section className="ap-trust" aria-label="Who can pause or stop this device's agents">
          <h3 className="ap-h">Who can pause/stop this device's agents</h3>
          <p className="ap-sub">A trusted agent on another device can pause, resume, stop or request handoff of a run here. An explicitly trusted pair can also receive handoffs. Trust never grants permissions or runs commands directly.</p>
          <ul className="ap-checklist">
            <li><label className="ap-check"><input type="checkbox" checked disabled readOnly aria-label="This device (always)" /><span>This device (always)</span></label></li>
            {[...remoteRows, ...extraRows].map((r) => {
              const key = trustKey(r.agent, r.deviceId);
              return (
                <li key={key}><label className="ap-check">
                  <input type="checkbox" checked={trustedKeys.has(key)} disabled={trustBusy === key || !api.isTauri()} aria-label={`${r.label} on ${deviceName(r.deviceId)}`}
                    onChange={(e) => void toggleTrust(r.agent, r.deviceId, e.target.checked)} />
                  <span><strong>{r.label}</strong> <small>on {deviceName(r.deviceId)}</small></span>
                </label></li>
              );
            })}
          </ul>
          {!remoteRows.length && !extraRows.length && <p className="ap-empty">No agents on other devices yet.</p>}
        </section>

        <HandoffSettings key={workspaceId} workspaceId={workspaceId} agents={agents} autopilots={autopilots} trusted={trusted} localId={localId} reloadTrust={loadTrust} notify={notify} />

        <section className="ap-history" aria-label="Run history">
          <h3 className="ap-h">Run history</h3>
          {!history.length && <p className="ap-empty">No finished runs yet.</p>}
          <ul className="ap-runs">
            {history.map(({ agent, run }) => (
              <li key={`${agent}-${run.started_ms}`} className="ap-run" data-reason={run.end_reason ?? "unknown"}>
                <div className="ap-run-head">
                  <span className="ap-run-reason">{run.end_reason ? END_REASON_LABEL[run.end_reason] : "Ended"}</span>
                  <strong>@{normalizeHandle(agent)}</strong>
                  <span className="ap-run-meta">{runDuration(run)} · {run.steps} {run.steps === 1 ? "step" : "steps"} · <time dateTime={new Date(run.finished_ms).toISOString()}>{timeAgo.format(run.finished_ms)}</time></span>
                </div>
                {run.summary && <p className="ap-run-summary">{run.summary}</p>}
                {run.end_detail && run.end_reason !== "completed" && <small className="ap-run-detail">{run.end_detail}</small>}
                <RunActions workspaceId={workspaceId} agent={agent} startedMs={run.started_ms} />
              </li>
            ))}
          </ul>
        </section>

        <form className="ap-form" onSubmit={(e) => void submit(e)} aria-label="Add autopilot">
          <h3 className="ap-h">Add an agent</h3>
          <div className="ap-presets" role="radiogroup" aria-label="Agent CLI">
            {clis.map((c) => (
              <button key={c.id} type="button" role="radio" aria-checked={preset === c.id} className="ap-preset" data-active={preset === c.id} data-found={c.found} onClick={() => choose(c.id)}>
                <AgentAvatar handle={c.id} size={20} /> {c.id}<small>{c.found ? "detected" : "not found"}</small>
              </button>
            ))}
            <button type="button" role="radio" aria-checked={preset === CUSTOM} className="ap-preset" data-active={preset === CUSTOM} onClick={() => { setPreset(CUSTOM); setCommand(""); }}>Custom</button>
          </div>
          {known && preset !== CUSTOM && !clis.find((c) => c.id === preset)?.found && <p className="ap-hint">That CLI was not found on this device's PATH; the command may fail until it is installed.</p>}
          <label className="ap-field"><span>Agent handle</span>
            <input aria-label="Agent handle" className="fd-input ap-input" value={handle} onChange={(e) => setHandle(e.target.value)} placeholder={preset === CUSTOM ? "e.g. my-agent" : `e.g. ${preset}-mac`} autoComplete="off" spellCheck={false} /></label>
          <label className="ap-field"><span>Command</span>
            <input aria-label="Command" className="fd-input ap-input ap-mono" value={command} onChange={(e) => setCommand(e.target.value)} placeholder='hermes chat -Q -q' autoComplete="off" spellCheck={false} />
            <small>The wake-up prompt is appended as the last argument.</small></label>
          {preset === "claude" && <label className="ap-field"><span>Backup model (optional)</span>
            <input className="fd-input ap-input" value={backup} onChange={(e) => setBackup(e.target.value)} placeholder="e.g. haiku" />
            <small>Claude retries within the same run when the provider supports failover. SentFinder never replays the task.</small>
          </label>}
          {preset === "hermes" && <p className="ap-hint">Hermes uses its configured fallback chain to retry quota failures within the same run.</p>}
          <label className="ap-enable"><input type="checkbox" className="sf-switch-input" role="switch" checked={enable} onChange={(e) => setEnable(e.target.checked)} /> Start it now and at every launch</label>
          {error && <p className="fd-error" role="alert">{error}</p>}
          <button type="submit" className="fd-primary ap-submit" disabled={busy === "add" || !api.isTauri()}><Plus size={15} aria-hidden /> {busy === "add" ? "Saving…" : "Save autopilot"}</button>
        </form>
      </div>
    </Modal>
  );
}
