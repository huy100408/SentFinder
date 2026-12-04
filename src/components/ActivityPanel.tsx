import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { AnimatePresence, motion, useReducedMotion } from "motion/react";
import { Activity, ChevronDown, Terminal, X } from "lucide-react";
import type { ActivityState, AgentActivity, Platform } from "../lib/types";
import { elapsedFor, formatElapsed, isActive, normalizeHandle, platformLabel, STATE_LABEL, useNow } from "../lib/services";
import { AgentAvatar, DeviceIcon } from "./AgentAvatar";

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

function elapsedText(a: AgentActivity, now: number): string {
  const t = formatElapsed(elapsedFor(a, now));
  if (a.state === "waking") return `Waking up · ${t}`;
  if (a.state === "running") return `Working for ${t}`;
  if (a.state === "done") return `Finished in ${t}`;
  if (a.state === "failed") return `Failed after ${t}${a.exit_code != null ? ` · exit ${a.exit_code}` : ""}`;
  if (a.state === "paused") return "Paused — waiting for approval";
  return "Idle";
}

export function ActivityCard({ activity: a, now, onOpenEvent }: { activity: AgentActivity; now: number; onOpenEvent?: (eventId: string) => void }) {
  const live = isActive(a);
  const [open, setOpen] = useState(false);
  const showTail = a.tail.length > 0 && (live || open);
  return (
    <motion.article layout="position" className="ac-card" data-state={a.state} aria-label={`@${normalizeHandle(a.agent)} activity`}
      initial={{ opacity: 0, y: 10 }} animate={{ opacity: 1, y: 0 }} exit={{ opacity: 0, scale: 0.97 }}>
      <header className="ac-card-head">
        <AgentAvatar handle={a.agent} size={30} />
        <div className="ac-who">
          <strong>@{normalizeHandle(a.agent)}</strong>
          <small><span className="ac-device-icon"><DeviceIcon platform={asPlatform(a.platform)} /></span>{a.device_name || "Unknown device"} · {platformLabel(a.platform)}</small>
        </div>
        <StateBadge state={a.state} />
      </header>
      {a.summary && <p className="ac-summary">{a.summary}</p>}
      <p className="ac-meta" data-testid="activity-elapsed">
        <span>{elapsedText(a, now)}</span>
        {a.runs_today > 0 && <span>{a.runs_today} {a.runs_today === 1 ? "run" : "runs"} today</span>}
        {a.command && <code>{a.command}</code>}
      </p>
      {(a.from.length > 0 || a.task_ids.length > 0) && (
        <div className="ac-links">
          {a.from.map((f) => <span key={`f-${f}`} className="ac-chip">from {f.startsWith("@") ? f : `@${f}`}</span>)}
          {a.task_ids.map((t, i) => {
            const eventId = a.event_ids[i] ?? a.event_ids[0];
            return eventId && onOpenEvent
              ? <button key={`t-${t}`} type="button" className="ac-chip ac-chip-link" onClick={() => onOpenEvent(eventId)}>{t}</button>
              : <span key={`t-${t}`} className="ac-chip">{t}</span>;
          })}
        </div>
      )}
      {a.tail.length > 0 && !live && (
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

export function ActivityPanel({ activity, onClose, onOpenEvent }: { activity: AgentActivity[]; onClose: () => void; onOpenEvent?: (eventId: string) => void }) {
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
            {items.map((a) => <ActivityCard key={normalizeHandle(a.agent)} activity={a} now={now} onOpenEvent={onOpenEvent} />)}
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
