import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { AnimatePresence, motion, useReducedMotion } from "motion/react";
import { Accessibility, Bell, Check, CircleAlert, CircleX, Copy, Minus, MonitorUp, RefreshCw, Settings2, TriangleAlert, type LucideIcon } from "lucide-react";
import * as api from "../lib/api";
import type { CheckGroup, CheckStatus, Permission, PermissionId, StartupCheck, StartupStatus } from "../lib/types";
import { LilFinderMascot } from "./LilFinderMascot";

const GROUPS: { id: CheckGroup; label: string }[] = [
  { id: "system", label: "System" },
  { id: "workspace", label: "Workspaces" },
  { id: "agents", label: "Agents" },
  { id: "permissions", label: "Permissions" },
];

const PERM_ICON: Record<PermissionId, LucideIcon> = { screen_recording: MonitorUp, accessibility: Accessibility, notifications: Bell };

const spring = { type: "spring", stiffness: 520, damping: 26 } as const;

export function StatusIcon({ status }: { status: CheckStatus }) {
  const reduce = useReducedMotion();
  const body =
    status === "starting" ? <span className="sv-spinner" aria-hidden />
    : status === "ok" || status === "running" ? <Check size={14} strokeWidth={3} aria-hidden />
    : status === "warn" ? <TriangleAlert size={14} aria-hidden />
    : status === "error" ? <CircleX size={14} aria-hidden />
    : <Minus size={14} aria-hidden />;
  return (
    <span className="sv-status" data-status={status} data-testid={`status-${status}`}>
      <AnimatePresence mode="wait" initial={false}>
        <motion.span key={status} className="sv-status-inner"
          initial={reduce ? false : { scale: 0.4, opacity: 0 }} animate={{ scale: 1, opacity: 1 }} exit={reduce ? undefined : { scale: 0.5, opacity: 0 }} transition={spring}>
          {body}
        </motion.span>
      </AnimatePresence>
    </span>
  );
}

/** The MCP setup text the user needs for a failing "MCP configured" check. */
export function mcpCommandFor(check: Pick<StartupCheck, "id" | "label" | "detail"> & { action?: StartupCheck["action"] }): string {
  if (check.action?.value) return check.action.value;
  const found = check.detail.match(/(claude mcp add[^\n]*|sentfinder mcp[^\n]*)/);
  if (found) return found[1].trim();
  const family = (/hermes|claude|codex/i.exec(`${check.id} ${check.label}`)?.[0] ?? "claude").toLowerCase();
  return family === "claude"
    ? "claude mcp add sentfinder -- sentfinder mcp /path/to/workspace --agent claude"
    : `sentfinder mcp /path/to/workspace --agent ${family}`;
}

export interface StartupScreenProps {
  onDone: () => void;
  /** Minimum time the screen stays up so it never flashes. */
  minMs?: number;
  /** Delay before the "Open anyway" escape hatch appears. */
  skipAfterMs?: number;
}

export function StartupScreen({ onDone, minMs = 900, skipAfterMs = 8000 }: StartupScreenProps) {
  const reduce = useReducedMotion();
  const [status, setStatus] = useState<StartupStatus | null>(null);
  const [perms, setPerms] = useState<Permission[] | null>(null);
  const [autostart, setAutostart] = useState<boolean | null>(null);
  const [minElapsed, setMinElapsed] = useState(false);
  const [canSkip, setCanSkip] = useState(false);
  const [skipped, setSkipped] = useState<Set<string>>(() => new Set());
  const [error, setError] = useState("");
  const [note, setNote] = useState("");
  const [busyPerm, setBusyPerm] = useState<string | null>(null);
  const doneRef = useRef(false);
  const onDoneRef = useRef(onDone);
  onDoneRef.current = onDone;
  const tauri = api.isTauri();

  const finish = useCallback(() => {
    if (doneRef.current) return;
    doneRef.current = true;
    onDoneRef.current();
  }, []);

  const start = useCallback(() => {
    setError("");
    api.runStartup().then((s) => setStatus((prev) => (prev?.phase === "ready" && s.phase !== "ready" ? prev : s)))
      .catch((e) => setError(`Startup hit a problem: ${String(e)}`));
  }, []);

  // Kick everything off, listen for progress, poll as a safety net until ready.
  useEffect(() => {
    let dead = false;
    const cleanups: api.Unlisten[] = [];
    api.listenStartup((s) => { if (!dead) setStatus(s); }).then((fn) => { if (dead) fn(); else cleanups.push(fn); }).catch(() => {});
    api.startupStatus().then((s) => { if (!dead) setStatus((prev) => prev ?? s); }).catch(() => {});
    start();
    api.getAutostart().then((v) => { if (!dead) setAutostart(v); }).catch(() => {});
    const poll = setInterval(() => {
      api.startupStatus().then((s) => { if (!dead) setStatus(s); }).catch(() => {});
    }, 1500);
    const min = setTimeout(() => setMinElapsed(true), minMs);
    const skip = setTimeout(() => setCanSkip(true), skipAfterMs);
    return () => { dead = true; clearInterval(poll); clearTimeout(min); clearTimeout(skip); cleanups.forEach((fn) => fn()); };
  }, [start, minMs, skipAfterMs]);

  // Permissions: every 2 s and whenever the window regains focus (user returns from System Settings).
  useEffect(() => {
    let dead = false;
    const load = () => api.getPermissions().then((p) => { if (!dead) setPerms(p); }).catch(() => {});
    void load();
    const t = setInterval(load, 2000);
    window.addEventListener("focus", load);
    return () => { dead = true; clearInterval(t); window.removeEventListener("focus", load); };
  }, []);

  const permissionsChecked = perms !== null;
  const missing = (perms ?? []).filter((p) => !p.granted);
  const blocking = missing.filter((p) => p.required && !skipped.has(p.id));
  const ready = status?.phase === "ready";
  const [restartLater, setRestartLater] = useState(false);
  const restartPending = !restartLater && (perms ?? []).some((p) => p.granted && p.needs_restart);

  useEffect(() => {
    if (ready && minElapsed && permissionsChecked && blocking.length === 0 && !restartPending) finish();
  }, [ready, minElapsed, permissionsChecked, blocking.length, restartPending, finish]);

  const checks = useMemo(() => (status?.checks ?? []).filter((c) => !(c.group === "permissions" && !!perms?.length)), [status, perms?.length]);
  const grouped = GROUPS.map((g) => ({ ...g, items: checks.filter((c) => c.group === g.id) })).filter((g) => g.items.length);
  const settled = checks.filter((c) => c.status !== "starting").length;
  const problems = checks.filter((c) => c.status === "error").length;
  const title = restartPending && !blocking.length ? "Permission granted — restart to finish" : blocking.length ? "One more step" : ready ? (problems ? "SentFinder is up — with a few issues" : "Everything is running") : "Getting SentFinder ready";
  const sub = restartPending && !blocking.length ? "macOS applies Screen Recording after SentFinder restarts. It takes a second." : blocking.length ? "Grant access or choose Continue without. SentFinder notices as soon as you switch it on in System Settings."
    : !permissionsChecked ? "Checking system permissions…"
    : ready ? "Opening your crew…" : checks.length ? `${settled} of ${checks.length} checks done` : "Checking your services…";

  async function grant(p: Permission) {
    setBusyPerm(p.id);
    try { await api.requestPermission(p.id); } catch { setNote(`Could not ask for ${p.label}. Use Open System Settings instead.`); }
    try { setPerms(await api.getPermissions()); } catch { /* next poll */ }
    setBusyPerm(null);
  }
  async function restart() {
    try { await api.restartApp(); } catch { setNote("Could not restart. Quit and reopen SentFinder."); }
  }
  async function openSettings(p: Permission) {
    try { await api.openPermissionSettings(p.id); } catch { setNote("Could not open System Settings."); }
  }
  function continueWithout() {
    const next = new Set([...skipped, ...missing.map((p) => p.id)]);
    setSkipped(next);
  }
  async function toggleAutostart() {
    const next = !autostart;
    setAutostart(next);
    try { await api.setAutostart(next); } catch { setAutostart(!next); setNote("Could not change launch at login."); }
  }
  async function runAction(check: StartupCheck) {
    const kind = check.action?.kind;
    if (kind === "copy_mcp_command") {
      try { await navigator.clipboard.writeText(mcpCommandFor(check)); setNote("MCP setup command copied."); }
      catch { setNote("Could not copy to the clipboard."); }
    } else if (kind === "take_over" && check.action?.workspace_id && check.action.what) {
      try { await api.takeOver(check.action.workspace_id, check.action.what, check.action.agent); setNote("Taken over — now running inside the app."); start(); }
      catch (e) { setNote(`Could not take over: ${String(e)}`); }
    } else if (kind === "grant_permission" && check.action?.value) {
      try { await api.requestPermission(check.action.value as Parameters<typeof api.requestPermission>[0]); await api.openPermissionSettings(check.action.value as Parameters<typeof api.openPermissionSettings>[0]); }
      catch { setNote("Could not open System Settings."); }
    } else if (kind === "retry") start();
  }

  return (
    <div className="sv-screen" role="region" aria-busy={!ready} aria-label="SentFinder startup" data-phase={status?.phase ?? "checking"}>
      <div className="sv-ambient" aria-hidden><i /><i /><i /></div>
      <motion.section className="sv-card" initial={reduce ? false : { opacity: 0, y: 18, scale: 0.97 }} animate={{ opacity: 1, y: 0, scale: 1 }} transition={{ type: "spring", stiffness: 320, damping: 30 }}>
        <div className="sv-hero">
          <LilFinderMascot size={84} mood={ready && !blocking.length ? "excited" : "working"} />
          <h1 className="sv-title">{title}</h1>
          <p className="sv-sub">{sub}</p>
          <div className="sv-bar" aria-hidden><motion.i animate={{ width: ready ? "100%" : checks.length ? `${Math.max(8, (settled / checks.length) * 100)}%` : "12%" }} transition={{ duration: reduce ? 0 : 0.5, ease: [0.22, 1, 0.36, 1] }} /></div>
        </div>

        {error && <p className="sv-error" role="alert"><CircleAlert size={15} aria-hidden /> {error} <button type="button" className="sv-link" onClick={start}>Retry</button></p>}

        <div className="sv-scroll">
          {!!missing.length && (
            <div className="sv-group" aria-label="Permissions needed">
              <h2 className="sv-group-title">Permissions</h2>
              <ul className="sv-perms">
                <AnimatePresence initial={false}>
                  {missing.map((p) => {
                    const Icon = PERM_ICON[p.id] ?? Settings2;
                    return (
                      <motion.li key={p.id} layout="position" className="sv-perm" data-required={p.required} initial={reduce ? false : { opacity: 0, y: 8 }} animate={{ opacity: 1, y: 0 }} exit={reduce ? undefined : { opacity: 0, scale: 0.96 }}>
                        <span className="sv-perm-icon" aria-hidden><Icon size={18} /></span>
                        <div className="sv-perm-text">
                          <strong>{p.label}{p.required ? <em>Required</em> : <em className="sv-opt">Optional</em>}</strong>
                          <small>{p.why}</small>
                        </div>
                        <div className="sv-perm-actions">
                          <button type="button" className="sv-btn sv-btn-primary" disabled={busyPerm === p.id} onClick={() => void grant(p)}>Grant {p.label}</button>
                          <button type="button" className="sv-btn" onClick={() => void openSettings(p)}>Open System Settings</button>
                        </div>
                      </motion.li>
                    );
                  })}
                </AnimatePresence>
              </ul>
              {!!blocking.length && <button type="button" className="sv-link sv-continue" onClick={continueWithout}>Continue without</button>}
            </div>
          )}

          {restartPending && !blocking.length && (
            <div className="sv-perm-actions sv-restart" aria-label="Restart to apply permissions">
              <button type="button" className="sv-btn sv-btn-primary" onClick={() => void restart()}>Restart SentFinder</button>
              <button type="button" className="sv-btn" onClick={() => setRestartLater(true)}>Later</button>
            </div>
          )}

          {perms?.some((p) => p.granted) && (
            <ul className="sv-granted" aria-label="Granted permissions">
              {perms.filter((p) => p.granted).map((p) => (
                <li key={p.id} data-restart={p.needs_restart ? "true" : undefined}>
                  <Check size={12} strokeWidth={3} aria-hidden /> {p.label} granted
                  {p.needs_restart && <> — restart to apply</>}
                </li>
              ))}
            </ul>
          )}

          {grouped.map((g) => (
            <div className="sv-group" key={g.id}>
              <h2 className="sv-group-title">{g.label}</h2>
              <ul className="sv-checks">
                <AnimatePresence initial={false}>
                  {g.items.map((c, i) => (
                    <motion.li key={c.id} layout="position" className="sv-check" data-status={c.status} initial={reduce ? false : { opacity: 0, x: -8 }} animate={{ opacity: 1, x: 0 }} transition={{ delay: reduce ? 0 : Math.min(i, 8) * 0.03 }}>
                      <StatusIcon status={c.status} />
                      <div className="sv-check-text"><strong>{c.label}</strong>{c.detail && <small>{c.detail}</small>}</div>
                      {c.action && ["copy_mcp_command", "retry", "take_over", "grant_permission"].includes(c.action.kind) && (
                        <button type="button" className="sv-btn sv-btn-sm" onClick={() => void runAction(c)}>
                          {c.action.kind === "copy_mcp_command" ? <Copy size={13} aria-hidden /> : <RefreshCw size={13} aria-hidden />}{c.action.label}
                        </button>
                      )}
                    </motion.li>
                  ))}
                </AnimatePresence>
              </ul>
            </div>
          ))}

          {!grouped.length && !missing.length && <p className="sv-empty">{ready ? "Nothing to start in this view." : "Looking for your services…"}</p>}
        </div>

        <footer className="sv-foot">
          {tauri && (
            <label className="sv-autostart">
              <input type="checkbox" className="sf-switch-input" role="switch" checked={!!autostart} disabled={autostart === null} onChange={() => void toggleAutostart()} aria-label="Launch SentFinder at login" />
              <span>Launch SentFinder at login<small>Keeps sync and autopilot running in the background.</small></span>
            </label>
          )}
          <AnimatePresence>
            {canSkip && blocking.length === 0 && (
              <motion.button type="button" className="sv-btn" initial={{ opacity: 0 }} animate={{ opacity: 1 }} exit={{ opacity: 0 }} onClick={finish}>Open anyway</motion.button>
            )}
          </AnimatePresence>
        </footer>
        <p className="sv-note" role="status" aria-live="polite">{note}</p>
      </motion.section>
    </div>
  );
}
