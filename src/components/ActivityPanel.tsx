import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { AnimatePresence, motion, useReducedMotion } from "motion/react";
import {
  Activity, ChevronDown, CircleAlert, FileText, Flag, Hourglass, Inbox, MessageSquare, Pause, Play, ShieldCheck, Square, Terminal, Wrench, X,
  type LucideIcon,
} from "lucide-react";
import * as api from "../lib/api";
import { handoffTask, steerAgent, STEER_MAX } from "../lib/engine";
import type { ActivityState, ActivityStep, ActivityStepKind, AgentActivity, ControlAction, Platform } from "../lib/types";
import {
  elapsedFor, endReasonText, formatElapsed, isActive, normalizeHandle, platformLabel, stalledMinutes, STATE_LABEL, useNow,
} from "../lib/services";
import { AgentAvatar, DeviceIcon } from "./AgentAvatar";
import { RunActions } from "./RunActions";

const asPlatform = (p: string): Platform => (["macos", "windows", "ios", "linux"].includes(p) ? (p as Platform) : "unknown");

/** Active agents first, then most recently updated. */
export function sortActivity(items: AgentActivity[]): AgentActivity[] {
  return [...items].sort((a, b) => Number(isActive(b)) - Number(isActive(a)) || b.updated_ms - a.updated_ms);
}

export function StateBadge({ state }: { state: ActivityState }) {
  return (
    <span className="ac-badge" data-state={state} data-testid="activity-state">
      {(state === "running" || state === "waking") && <i className="ac-pulse" aria-hidden />}
      {STATE_LABEL[state]}
    </span>
  );
}

/** Streaming terminal output: wrapped (never scrolls sideways), follows the newest line unless the user scrolled up. */
export function TerminalTail({ lines, label }: { lines: string[]; label: string }) {
  const ref = useRef<HTMLPreElement>(null);
  const stuck = useRef(true);
  const reduce = useReducedMotion();
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el || !stuck.current) return;
    if (typeof el.scrollTo === "function") el.scrollTo({ top: el.scrollHeight, behavior: reduce ? "auto" : "smooth" });
    else el.scrollTop = el.scrollHeight;
  }, [lines, reduce]);
  return (
    <pre ref={ref} className="ac-tail" role="log" aria-label={label} tabIndex={0}
      onScroll={(e) => { const el = e.currentTarget; stuck.current = el.scrollHeight - el.scrollTop - el.clientHeight < 24; }}>
      {lines.map((line, i) => <span key={`${i}-${line.slice(0, 12)}`} className="ac-line">{line || " "}{"\n"}</span>)}
    </pre>
  );
}

const clock = new Intl.DateTimeFormat(undefined, { hour: "numeric", minute: "2-digit", second: "2-digit" });
const STEP_ICON: Record<ActivityStepKind, LucideIcon> = {
  received: Inbox, started: Play, tool: Wrench, command: Terminal, message: MessageSquare, output: FileText, error: CircleAlert, control: ShieldCheck, finished: Flag,
};
const STEP_LABEL: Record<ActivityStepKind, string> = {
  received: "Received", started: "Started", tool: "Tool", command: "Command", message: "Message", output: "Output", error: "Error", control: "Control", finished: "Finished",
};

function StepRow({ step }: { step: ActivityStep }) {
  const Icon = STEP_ICON[step.kind] ?? Wrench;
  const title = step.kind === "command" && !step.title.trimStart().startsWith("$") ? `$ ${step.title}` : step.title;
  let detail = step.detail && step.detail !== step.title ? step.detail : "";
  let main = title;
  // A truncated title that is only the head of the detail: show the full text once.
  if (step.kind === "message" && detail && detail.startsWith(title.replace(/(…|\.\.\.)$/, ""))) { main = detail; detail = ""; }
  return (
    <li className="ac-step" data-kind={step.kind}>
      <span className="ac-step-icon" role="img" aria-label={STEP_LABEL[step.kind] ?? step.kind}><Icon size={12} aria-hidden /></span>
      <div className="ac-step-body">
        {step.kind === "command" ? <code className="ac-step-cmd">{main}</code> : <span className="ac-step-text">{main}</span>}
        {detail && <span className="ac-step-detail">{detail}</span>}
      </div>
      {step.ts > 0 && <time className="ac-step-time" dateTime={new Date(step.ts).toISOString()}>{clock.format(step.ts)}</time>}
    </li>
  );
}

/** Live step list: wrapped (never scrolls sideways), follows the newest step unless the user scrolled up. */
export function StepList({ steps, label }: { steps: ActivityStep[]; label: string }) {
  const ref = useRef<HTMLOListElement>(null);
  const stuck = useRef(true);
  const reduce = useReducedMotion();
  const newest = steps.length ? `${steps.length}:${steps[steps.length - 1].ts}` : "";
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el || !stuck.current) return;
    if (typeof el.scrollTo === "function") el.scrollTo({ top: el.scrollHeight, behavior: reduce ? "auto" : "smooth" });
    else el.scrollTop = el.scrollHeight;
  }, [newest, reduce]);
  return (
    <ol ref={ref} className="ac-steps" role="log" aria-label={label} tabIndex={0}
      onScroll={(e) => { const el = e.currentTarget; stuck.current = el.scrollHeight - el.scrollTop - el.clientHeight < 24; }}>
      {steps.map((st, i) => <StepRow key={`${i}-${st.ts}-${st.kind}`} step={st} />)}
    </ol>
  );
}

export const REMOTE_NOTE = "Remote agents only obey if their device trusts you.";
const CONTROL_REASON: Record<ControlAction, string> = {
  pause: "Paused from the SentFinder app", resume: "Resumed from the SentFinder app", stop_run: "Stopped from the SentFinder app",
};
const CONTROL_VERB: Record<ControlAction, string> = { pause: "pause", resume: "resume", stop_run: "stop its current run" };

/** Stop this run / Pause / Resume for any agent, local or remote, via a signed control request. */
export function RunControls({ activity: a, workspaceId, notify }: {
  activity: AgentActivity; workspaceId: string; notify?: (text: string, kind?: "ok" | "error") => void;
}) {
  const [busy, setBusy] = useState<ControlAction | null>(null);
  const [extra, setExtra] = useState<"steer" | "handoff" | null>(null);
  const [text, setText] = useState("");
  const [to, setTo] = useState("");
  const [sending, setSending] = useState(false);
  const handle = normalizeHandle(a.agent);
  async function sendNote() {
    setSending(true);
    try {
      if (extra === "steer") {
        await steerAgent(workspaceId, handle, text.trim());
        notify?.(`Steering note sent to @${handle}.`);
      } else if (extra === "handoff") {
        await handoffTask(workspaceId, handle, normalizeHandle(to), text.trim());
        notify?.(`Handoff requested for @${handle}; the source device checks trust before applying it.`);
      }
      setExtra(null);
      setText("");
      setTo("");
    } catch (e) {
      notify?.(String(e instanceof Error ? e.message : e).slice(0, 160), "error");
    } finally { setSending(false); }
  }
  function show(mode: "steer" | "handoff") {
    setExtra(extra === mode ? null : mode);
    setText("");
    setTo("");
  }
  async function send(action: ControlAction) {
    setBusy(action);
    try {
      await api.controlAgent(workspaceId, handle, action, CONTROL_REASON[action]);
      notify?.(`Asked @${handle} to ${CONTROL_VERB[action]}. ${REMOTE_NOTE}`);
    } catch (e) {
      notify?.(`Could not ask @${handle} to ${CONTROL_VERB[action]}: ${String(e instanceof Error ? e.message : e).slice(0, 120)}`, "error");
    } finally { setBusy(null); }
  }
  return (
    <div className="ac-controls" role="group" aria-label={`Controls for @${handle}`}>
      {isActive(a) && (
        <button type="button" className="sv-btn sv-btn-sm ac-btn-stop" disabled={busy !== null} title={`Stop the current run now. ${REMOTE_NOTE}`} onClick={() => void send("stop_run")}>
          <Square size={12} aria-hidden /> Stop this run
        </button>
      )}
      {a.paused
        ? <button type="button" className="sv-btn sv-btn-sm sv-btn-primary" disabled={busy !== null} title={`Let @${handle} pick up its queue again. ${REMOTE_NOTE}`} onClick={() => void send("resume")}><Play size={12} aria-hidden /> Resume</button>
        : <button type="button" className="sv-btn sv-btn-sm" disabled={busy !== null} title={`Hold new work for @${handle} (also stops a run in progress). ${REMOTE_NOTE}`} onClick={() => void send("pause")}><Pause size={12} aria-hidden /> Pause</button>}
      <button type="button" className="sf-btn" aria-expanded={extra === "steer"} disabled={sending} onClick={() => show("steer")}>Steer</button>
      {isActive(a) && <button type="button" className="sf-btn" aria-expanded={extra === "handoff"} disabled={sending} onClick={() => show("handoff")}>Hand off</button>}
      {extra && (extra === "steer" || isActive(a)) && (
        <form aria-label={extra === "steer" ? "Send steering note" : "Request handoff"} onSubmit={(e) => { e.preventDefault(); void sendNote(); }}>
          {extra === "handoff" && <label>Trusted destination agent <input value={to} onChange={(e) => setTo(e.target.value)} required /></label>}
          <label>{extra === "steer" ? "Steering note" : "Handoff note (optional)"}
            <textarea value={text} maxLength={extra === "steer" ? STEER_MAX : 300} onChange={(e) => setText(e.target.value)} required={extra === "steer"} />
          </label>
          <button type="submit" className="sf-btn sf-primary" disabled={sending || (extra === "steer" ? !text.trim() : !normalizeHandle(to) || normalizeHandle(to) === handle)}>
            {extra === "steer" ? "Send note" : "Request handoff"}
          </button>
        </form>
      )}
    </div>
  );
}

function elapsedText(a: AgentActivity, now: number): string {
  const t = formatElapsed(elapsedFor(a, now));
  if (a.state === "waking") return `Waking up · ${t}`;
  if (a.state === "running") return `Working for ${t}`;
  if (a.state === "done") return `Finished in ${t}`;
  if (a.state === "failed") return `Failed after ${t}${a.exit_code != null ? ` · exit ${a.exit_code}` : ""}`;
  if (a.state === "paused") return "Paused — waiting for approval";
  if (a.paused) return "Paused";
  return "Idle";
}

const whoText = (by: string) => (by === "user" ? "you" : by.startsWith("@") ? by : `@${by}`);

export function ActivityCard({ activity: a, now, onOpenEvent, workspaceId, notify }: {
  activity: AgentActivity; now: number; onOpenEvent?: (eventId: string) => void;
  workspaceId?: string; notify?: (text: string, kind?: "ok" | "error") => void;
}) {
  const live = isActive(a);
  const [open, setOpen] = useState(false);
  const steps = a.steps ?? [];
  const queue = a.queue ?? [];
  const stalled = stalledMinutes(a, now);
  const ended = !live && a.end_reason ? endReasonText(a.end_reason, a.end_detail) : "";
  // With a step list the raw tail is secondary: collapsed behind a toggle even while live.
  const showTail = a.tail.length > 0 && (open || (live && steps.length === 0));
  const tailToggle = a.tail.length > 0 && (!live || steps.length > 0);
  const badge: ActivityState = a.paused && !live ? "paused" : a.state;
  return (
    <motion.article layout="position" className="ac-card" data-state={a.state} data-paused={!!a.paused} aria-label={`@${normalizeHandle(a.agent)} activity`}
      initial={{ opacity: 0, y: 10 }} animate={{ opacity: 1, y: 0 }} exit={{ opacity: 0, scale: 0.97 }}>
      <header className="ac-card-head">
        <AgentAvatar handle={a.agent} size={30} />
        <div className="ac-who">
          <strong>@{normalizeHandle(a.agent)}</strong>
          <small><span className="ac-device-icon"><DeviceIcon platform={asPlatform(a.platform)} /></span>{a.device_name || "Unknown device"} · {platformLabel(a.platform)}</small>
        </div>
        <StateBadge state={badge} />
      </header>
      {a.paused && (
        <div className="ac-banner ac-banner-paused" role="status" data-testid="activity-paused">
          <Pause size={13} aria-hidden />
          <span>
            Paused{a.paused_by ? <> by <strong>{whoText(a.paused_by)}</strong></> : null}{a.pause_reason ? <> — {a.pause_reason}</> : null}
            {queue.length > 0 && <> · queue on hold</>}
          </span>
        </div>
      )}
      {stalled !== null && (
        <span className="ac-stalled" data-testid="activity-stalled" role="status"><Hourglass size={12} aria-hidden /> No progress for {stalled}m</span>
      )}
      {a.summary && <p className="ac-summary">{a.summary}</p>}
      <p className="ac-meta" data-testid="activity-elapsed">
        <span>{elapsedText(a, now)}</span>
        {a.runs_today > 0 && <span>{a.runs_today} {a.runs_today === 1 ? "run" : "runs"} today</span>}
        {a.command && <code>{a.command}</code>}
      </p>
      {ended && <p className="ac-end" data-reason={a.end_reason} data-testid="activity-end">{ended}</p>}
      {(a.from.length > 0 || a.task_ids.length > 0 || a.model) && (
        <div className="ac-links">
          {a.model && <span className="ac-chip" title="Model">{a.model}</span>}
          {a.from.map((f) => <span key={`f-${f}`} className="ac-chip">from {f.startsWith("@") ? f : `@${f}`}</span>)}
          {a.task_ids.map((t, i) => {
            const eventId = a.event_ids[i] ?? a.event_ids[0];
            return eventId && onOpenEvent
              ? <button key={`t-${t}`} type="button" className="ac-chip ac-chip-link" onClick={() => onOpenEvent(eventId)}>{t}</button>
              : <span key={`t-${t}`} className="ac-chip">{t}</span>;
          })}
        </div>
      )}
      {queue.length > 0 && (
        <div className="ac-queue" data-testid="activity-queue">
          <strong>Queued: {queue.length}</strong>
          <ul>
            {queue.slice(0, 4).map((q) => <li key={q.event_id}>{q.summary}{q.from ? <small> · from {q.from.startsWith("@") ? q.from : `@${q.from}`}</small> : null}</li>)}
            {queue.length > 4 && <li className="ac-queue-more">+{queue.length - 4} more</li>}
          </ul>
        </div>
      )}
      {steps.length > 0 && <StepList steps={steps} label={`@${normalizeHandle(a.agent)} steps`} />}
      {workspaceId && <RunControls activity={a} workspaceId={workspaceId} notify={notify} />}
      {workspaceId && !live && a.started_ms > 0 && a.finished_ms != null && <RunActions key={a.started_ms} workspaceId={workspaceId} agent={a.agent} startedMs={a.started_ms} />}
      {tailToggle && (
        <button type="button" className="ac-toggle" aria-expanded={open} onClick={() => setOpen(!open)}>
          <Terminal size={13} aria-hidden /> {open ? "Hide output" : "Show output"} <ChevronDown size={13} aria-hidden className="ac-chev" />
        </button>
      )}
      <AnimatePresence initial={false}>
        {showTail && (
          <motion.div key="tail" className="ac-tail-wrap" initial={{ opacity: 0, height: 0 }} animate={{ opacity: 1, height: "auto" }} exit={{ opacity: 0, height: 0 }}>
            <TerminalTail lines={a.tail} label={`@${normalizeHandle(a.agent)} output`} />
          </motion.div>
        )}
      </AnimatePresence>
    </motion.article>
  );
}

export function ActivityPanel({ activity, onClose, onOpenEvent, workspaceId, notify }: {
  activity: AgentActivity[]; onClose: () => void; onOpenEvent?: (eventId: string) => void;
  workspaceId?: string; notify?: (text: string, kind?: "ok" | "error") => void;
}) {
  const items = sortActivity(activity);
  const anyLive = items.some(isActive);
  const now = useNow(anyLive);
  return (
    <motion.aside className="ac-panel" aria-label="Agent activity" initial={{ opacity: 0, x: 20 }} animate={{ opacity: 1, x: 0 }} exit={{ opacity: 0, x: 14 }} transition={{ type: "spring", stiffness: 380, damping: 32 }}>
      <header className="ac-panel-head">
        <div><h2>Agent activity</h2><p>{anyLive ? "Live — updating as agents work" : "What your agents are doing"}</p></div>
        <button type="button" className="fd-icon-btn" aria-label="Close Activity" onClick={onClose}><X size={17} /></button>
      </header>
      <div className="ac-scroll">
        <div className="ac-inner">
          {!items.length && (
            <div className="ac-empty">
              <div className="ac-empty-icon" aria-hidden><Activity size={20} /></div>
              <div><strong>No agent activity yet</strong><p>When work is sent to an agent — on this device or another — you will see it here live.</p></div>
            </div>
          )}
          <AnimatePresence initial={false}>
            {items.map((a) => <ActivityCard key={normalizeHandle(a.agent)} activity={a} now={now} onOpenEvent={onOpenEvent} workspaceId={workspaceId} notify={notify} />)}
          </AnimatePresence>
        </div>
      </div>
    </motion.aside>
  );
}

/** Compact "@hermes-mac is working on … (Mac)" strip; renders nothing while every agent is quiet. */
export function ActivityStrip({ activity, onOpen }: { activity: AgentActivity[]; onOpen: () => void }) {
  const live = sortActivity(activity).filter(isActive);
  const [idx, setIdx] = useState(0);
  useEffect(() => {
    if (live.length < 2) { setIdx(0); return; }
    const t = setInterval(() => setIdx((i) => i + 1), 4000);
    return () => clearInterval(t);
  }, [live.length]);
  const shown = live.length ? live[idx % live.length] : undefined;
  return (
    <AnimatePresence initial={false}>
      {shown && (
        <motion.button key="strip" type="button" className="ac-strip" data-testid="activity-strip" aria-label="Open agent activity"
          initial={{ opacity: 0, y: 8, height: 0 }} animate={{ opacity: 1, y: 0, height: "auto" }} exit={{ opacity: 0, y: 6, height: 0 }} transition={{ type: "spring", stiffness: 420, damping: 32 }} onClick={onOpen}>
          <i className="ac-pulse" aria-hidden />
          <span className="ac-strip-text">
            <strong>@{normalizeHandle(shown.agent)}</strong> {shown.state === "waking" ? "is waking up" : "is working"}{shown.summary ? <> on <span>{shown.summary}</span></> : null} ({platformLabel(shown.platform)})
          </span>
          {live.length > 1 && <span className="ac-strip-more">+{live.length - 1} more</span>}
          <span className="ac-strip-open">View</span>
        </motion.button>
      )}
    </AnimatePresence>
  );
}
