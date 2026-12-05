import { memo, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import Markdown from "react-markdown";
import { AnimatePresence, motion, useReducedMotion } from "motion/react";
import {
  ArrowDown, Check, CircleCheck, CornerDownRight, FileText, GitBranch, Image as ImageIcon, Info, ListTodo,
  MessageSquare, Plug, Radio, ShieldCheck, Zap, type LucideIcon,
} from "lucide-react";
import * as api from "../lib/api";
import { consecutive, feedAuthor, freshIds, isLiveAnnouncement, isOwnEvent, routeReplies, statusChip, trimBlankEdges } from "../lib/feed";
import { mentionParts } from "../lib/mentions";
import { splitLogBlocks } from "../lib/logdetect";
import { replayAttachment } from "../lib/replay";
import { isFileDropNotice } from "../lib/drop";
import { useStickToBottom } from "../lib/useStickToBottom";
import type { ApprovalRequest, FeedEvent, FeedKind, PipelineRun, WorkspaceState } from "../lib/types";
import { AgentAvatar } from "./AgentAvatar";
import { LogBlock } from "./LogBlock";
import { Modal } from "./Modal";
import { SharedRunReplay } from "./RunActions";

const clock = new Intl.DateTimeFormat(undefined, { hour: "numeric", minute: "2-digit" });
const day = new Intl.DateTimeFormat(undefined, { month: "short", day: "numeric", year: "numeric" });
const heading = (text: string) => text.slice(0, 1).toUpperCase() + text.slice(1).replaceAll("_", " ");

const KIND_ICON: Partial<Record<FeedKind, LucideIcon>> = {
  image: ImageIcon, task_created: ListTodo, task_updated: ListTodo, task_completed: CircleCheck,
  approval_requested: ShieldCheck, approval_decided: ShieldCheck, pipeline_started: GitBranch, pipeline_step: GitBranch,
  pipeline_completed: GitBranch, report: FileText, device_joined: Plug, system: Info,
};
const SPRING = { type: "spring", stiffness: 420, damping: 32, mass: 0.8 } as const;

/** Floating "↓ New messages" pill: springs in while the user is scrolled up and new activity arrives. */
export function NewMessagesPill({ count, onClick, reduce = false }: { count: number; onClick: () => void; reduce?: boolean }) {
  return <motion.button type="button" className="fd-pill" data-count={count} onClick={onClick}
    aria-label={count > 0 ? `Jump to ${count} new ${count === 1 ? "message" : "messages"}` : "Jump to latest activity"}
    initial={reduce ? { opacity: 0 } : { opacity: 0, y: 18, scale: 0.8 }} animate={reduce ? { opacity: 1 } : { opacity: 1, y: 0, scale: 1 }}
    exit={reduce ? { opacity: 0 } : { opacity: 0, y: 12, scale: 0.9 }} transition={reduce ? { duration: 0 } : { type: "spring", stiffness: 460, damping: 24 }}
    whileHover={reduce ? undefined : { y: -2 }} whileTap={reduce ? undefined : { scale: 0.95 }}>
    <ArrowDown size={14} aria-hidden />
    <span>{count > 0 ? "New messages" : "Latest activity"}</span>
    {count > 0 && <motion.b key={count} className="fd-pill-count" initial={reduce ? false : { scale: 1.5 }} animate={{ scale: 1 }} transition={{ type: "spring", stiffness: 500, damping: 14 }}>{count > 99 ? "99+" : count}</motion.b>}
  </motion.button>;
}

/** Message text: prose with @mention chips, fenced / detected logs as wrapped blocks. Memoised per text. */
const EventBody = memo(function EventBody({ text }: { text: string }) {
  const parts = useMemo(() => splitLogBlocks(text), [text]);
  return <div className="fd-text">{parts.map((part, index) => {
    if ("block" in part) return <LogBlock key={index} block={part.block} />;
    const prose = trimBlankEdges(part.text);
    return prose ? <p key={index}>{mentionParts(prose).map(({ value, mention }, j) => mention ? <mark key={j} className="fd-mention"><AgentAvatar handle={value} size={15} inline />{value}</mark> : value)}</p> : null;
  })}</div>;
});

export function Feed({ events, state, highlightId, onOpenLive, onError }: {
  events: FeedEvent[]; state: WorkspaceState; highlightId?: string | null; onOpenLive: () => void; onError: (error: string) => void;
}) {
  const [lightbox, setLightbox] = useState<{ src: string; open: boolean } | null>(null);
  const [thumbs, setThumbs] = useState<Record<string, string>>({});
  const [openReports, setOpenReports] = useState<Record<string, string>>({});
  const [openReplay, setOpenReplay] = useState<string | null>(null);
  const attempted = useRef(new Set<string>());
  const known = useRef<Set<string> | null>(null);
  const lastHighlight = useRef<string | null>(null);
  const reduce = useReducedMotion() ?? false;

  const agentHandles = useMemo(() => state.workspace.agents.map((a) => a.handle), [state.workspace.agents]);
  const last = events.at(-1);
  const stick = useStickToBottom<HTMLDivElement>({
    count: events.length, lastKey: last?.id ?? null, smooth: !reduce,
    forceOnNew: isOwnEvent(last, agentHandles, state.this_device_id),
  });

  useEffect(() => {
    let cancelled = false;
    const ids = new Set(events.flatMap((e) => replayAttachment(e) || isFileDropNotice(e) ? [] : e.attachments));
    void (async () => {
      const results = await Promise.all([...ids].filter((id) => !attempted.current.has(id)).map(async (id) => {
        try { return [id, await api.convertFileSrc(await api.attachmentPath(state.summary.id, id))] as const; }
        catch { return null; }
      }));
      if (cancelled) return;
      const ready = results.filter((r) => r !== null);
      if (ready.length) { ready.forEach(([id]) => attempted.current.add(id)); setThumbs((prev) => ({ ...prev, ...Object.fromEntries(ready) })); }
    })();
    return () => { cancelled = true; };
  }, [events, state.summary.id]);

  // Only genuinely new cards spring in; the history that was there at first paint never re-animates.
  const fresh = useMemo(() => freshIds(known.current, events), [events]);
  useEffect(() => { known.current = new Set(events.map((e) => e.id)); }, [events]);

  const runs = useMemo(() => new Map(state.runs.map((r) => [r.id, r])), [state.runs]);
  const replies = useMemo(() => routeReplies(events, agentHandles), [events, agentHandles]);
  const devices = new Map([...state.workspace.devices, ...state.peers].map((d) => [d.id, d]));
  const workers = state.workspace.agents.filter((a) => a.status === "working" && devices.get(a.device_id ?? "")?.connection !== "offline");

  function jump(id: string, behavior: ScrollBehavior = "smooth") {
    const target = document.getElementById(`event-${id}`);
    if (!target) return false;
    stick.detach();
    target.scrollIntoView?.({ block: "center", behavior: reduce ? "auto" : behavior });
    return true;
  }
  useLayoutEffect(() => {
    if (!highlightId) lastHighlight.current = null;
    if (highlightId && lastHighlight.current !== highlightId && jump(highlightId, "auto")) lastHighlight.current = highlightId;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [events, highlightId]);

  return <motion.div className="fd-region" initial={{ opacity: 0 }} animate={{ opacity: 1 }} exit={{ opacity: 0 }}>
    <div className="fd-scroll" ref={stick.ref} onScroll={stick.onScroll}>
      <div className="fd-list">
        {!events.length && <div className="fd-empty"><div className="fd-empty-icon" aria-hidden><MessageSquare size={24} /></div><strong>The feed is quiet</strong><p>Send a message, paste a log, or @mention an agent to get things moving.</p></div>}
        {events.map((ev, i) => {
          const previous = events[i - 1];
          const parent = replies.get(ev.id);
          const date = day.format(ev.ts);
          const showDay = !previous || day.format(previous.ts) !== date;
          const grouped = !showDay && consecutive(previous, ev) && replies.get(previous.id)?.id === parent?.id;
          const next = events[i + 1];
          const continues = Boolean(next && day.format(next.ts) === date && consecutive(ev, next) && replies.get(next.id)?.id === parent?.id);
          const chip = statusChip(ev);
          if (chip) return <motion.div key={ev.id} className="fd-item fd-item-chip" initial={fresh.has(ev.id) && !reduce ? { opacity: 0, y: 6 } : false} animate={{ opacity: 1, y: 0 }} transition={SPRING}>
            {showDay && <div className="fd-day"><span>{date}</span></div>}
            <div id={`event-${ev.id}`} className={`fd-status-chip ${highlightId === ev.id ? "fd-highlight" : ""}`} data-kind={ev.kind} data-tone={chip} title={ev.text}>
              <span className="fd-status-text">{ev.text.trim()}</span>
              <time dateTime={new Date(ev.ts).toISOString()}>{clock.format(ev.ts)}</time>
            </div>
          </motion.div>;
          const run = ev.pipeline_run_id ? runs.get(ev.pipeline_run_id) : undefined;
          const replay = replayAttachment(ev);
          const own = isOwnEvent(ev, agentHandles, state.this_device_id);
          const KindIcon = KIND_ICON[ev.kind];
          const animate = fresh.has(ev.id) && !reduce;
          return <motion.div key={ev.id} className="fd-item" data-grouped={grouped} initial={animate ? { opacity: 0, y: 12 } : false} animate={{ opacity: 1, y: 0 }} transition={SPRING}>
            {showDay && <div className="fd-day"><span>{date}</span></div>}
            <article id={`event-${ev.id}`} className={`fd-card ${highlightId === ev.id ? "fd-highlight" : ""}`} data-kind={ev.kind} data-own={own} data-grouped={grouped} data-continues={continues} data-thread={Boolean(parent)} title={grouped ? clock.format(ev.ts) : undefined}>
              {parent && !grouped && <button type="button" className="fd-reply" onClick={() => jump(parent.id)} title="Jump to earlier activity that mentioned this agent"><CornerDownRight size={13} aria-hidden /><span>In reply to <strong>{parent.author}</strong> · {parent.text.split("\n")[0].slice(0, 100)}</span></button>}
              {!grouped && <header className="fd-meta">
                <AgentAvatar handle={feedAuthor(ev.author)} />
                <strong className="fd-author">{ev.author}</strong>
                <time dateTime={new Date(ev.ts).toISOString()}>{clock.format(ev.ts)}</time>
                {ev.kind !== "message" && <span className="fd-tag" data-kind={ev.kind}>{KindIcon && <KindIcon size={12} aria-hidden />}{heading(ev.kind)}</span>}
              </header>}
              {ev.text && <EventBody text={ev.text} />}
              {!!ev.to_agents.length && <div className="fd-woken" title="Agents notified by this event"><Zap size={13} aria-hidden /> Woke {ev.to_agents.map((a) => `@${a.replace(/^@/, "")}`).join(", ")}</div>}
              {isLiveAnnouncement(ev.text) && <button type="button" className="fd-action" onClick={onOpenLive}><Radio size={14} aria-hidden /> View live screens</button>}
              {replay && <button type="button" className="fd-action" onClick={() => setOpenReplay(replay)}><FileText size={14} aria-hidden /> Open replay</button>}
              {!replay && !!ev.attachments.length && <div className="fd-files">{ev.attachments.map((id) => !isFileDropNotice(ev) && thumbs[id]
                ? <button type="button" key={id} className="fd-thumb" onClick={() => setLightbox({ src: thumbs[id], open: true })} aria-label="Open attachment"><img src={thumbs[id]} alt="Attachment" loading="lazy" /></button>
                : <span key={id} className="fd-tag">Attachment · {id.slice(0, 8)}</span>)}</div>}
              {ev.kind === "report" && ev.report_path && <button type="button" className="fd-link" onClick={async () => {
                if (ev.id in openReports) { setOpenReports((old) => { const rest = { ...old }; delete rest[ev.id]; return rest; }); return; }
                try { const md = await api.readReport(state.summary.id, ev.report_path!); setOpenReports((old) => ({ ...old, [ev.id]: md })); }
                catch { onError("Could not open the report."); }
              }}>{ev.id in openReports ? "Hide report" : "Show report"}</button>}
              {ev.id in openReports && <div className="fd-markdown"><Markdown>{openReports[ev.id]}</Markdown></div>}
              {ev.kind === "approval_requested" && ev.approval_id && <ApprovalCard workspaceId={state.summary.id} approval={state.approvals.find((a) => a.id === ev.approval_id) ?? null} onError={onError} />}
              {run && <PipelineTracker run={run} />}
            </article>
          </motion.div>;
        })}
        {!!workers.length && <div className="fd-working" role="status"><span className="fd-typing" aria-hidden><i /><i /><i /></span>{workers.map((a) => `@${a.handle}`).join(", ")} {workers.length === 1 ? "is" : "are"} working</div>}
      </div>
    </div>
    <div className="fd-pill-wrap"><AnimatePresence>
      {!stick.atBottom && <NewMessagesPill key="pill" count={stick.unseen} reduce={reduce} onClick={() => stick.scrollToBottom()} />}
    </AnimatePresence></div>
    <Modal open={Boolean(lightbox?.open)} wide title="Attachment" onClose={() => setLightbox((l) => (l ? { ...l, open: false } : l))}>
      {lightbox && <img src={lightbox.src} className="fd-lightbox-img" alt="Crew attachment" />}
    </Modal>
    {openReplay && <SharedRunReplay key={openReplay} workspaceId={state.summary.id} attachmentId={openReplay} close={() => setOpenReplay(null)} />}
  </motion.div>;
}

function ApprovalCard({ workspaceId, approval, onError }: { workspaceId: string; approval: ApprovalRequest | null; onError: (message: string) => void }) {
  if (!approval) return null;
  const pending = approval.status === "pending";
  return <motion.div className="fd-approval" data-status={approval.status} initial={{ opacity: 0, y: 8 }} animate={{ opacity: 1, y: 0 }} transition={SPRING}>
    <div className="fd-approval-head"><ShieldCheck size={15} aria-hidden /><strong>Approval needed</strong><span className="fd-chip" data-status={approval.status}>{approval.status}</span></div>
    <p>{approval.action.description}</p>
    {approval.action.command && <code className="fd-approval-cmd">{approval.action.command}</code>}
    {pending && <div className="fd-approval-actions">
      <motion.button type="button" whileTap={{ scale: 0.95 }} whileHover={{ y: -1 }} className="fd-approve" onClick={() => api.decideApproval(workspaceId, approval.id, true).catch(() => onError("Could not approve the action."))}><Check size={14} aria-hidden /> Approve</motion.button>
      <motion.button type="button" whileTap={{ scale: 0.95 }} whileHover={{ y: -1 }} className="fd-reject" onClick={() => api.decideApproval(workspaceId, approval.id, false).catch(() => onError("Could not reject the action."))}>Reject</motion.button>
    </div>}
  </motion.div>;
}

function PipelineTracker({ run }: { run: PipelineRun }) {
  return <div className="fd-pipeline">
    <div className="fd-pipeline-name"><GitBranch size={13} aria-hidden /> {run.pipeline_name}</div>
    <ol>{run.step_tasks.map((t, i) => <li key={t} data-state={i < run.current_step ? "done" : i === run.current_step ? "current" : "todo"}>{i < run.current_step ? <Check size={11} aria-hidden /> : i + 1}</li>)}</ol>
  </div>;
}
