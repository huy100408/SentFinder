import { useEffect, useState, type FormEvent } from "react";
import { AnimatePresence, motion } from "motion/react";
import { Plus, Trash2 } from "lucide-react";
import * as api from "../lib/api";
import type { AgentCli, AutopilotStatus } from "../lib/types";
import { formatCommand, normalizeHandle, parseCommand, presetFor } from "../lib/services";
import { AgentAvatar } from "./AgentAvatar";
import { Modal } from "./Modal";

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

export function AutopilotSettings({ open, onClose, workspaceId, autopilots, clis, refresh, prefillAgent, notify }: {
  open: boolean; onClose: () => void; workspaceId: string; autopilots: AutopilotStatus[]; clis: AgentCli[];
  refresh: () => Promise<void>; prefillAgent?: string | null; notify: (text: string, kind?: "ok" | "error") => void;
}) {
  const [preset, setPreset] = useState<string>(CUSTOM);
  const [handle, setHandle] = useState("");
  const [command, setCommand] = useState("");
  const [backup, setBackup] = useState("");
  const [enable, setEnable] = useState(true);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState("");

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
                  </motion.li>
                );
              })}
            </AnimatePresence>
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
