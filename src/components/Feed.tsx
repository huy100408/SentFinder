import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import Markdown from "react-markdown";
import { AnimatePresence, motion, useReducedMotion } from "motion/react";
import { ArrowDown, CornerDownRight, MessageSquare, Radio, Zap } from "lucide-react";
import * as api from "../lib/api";
import { consecutive, feedAuthor, isLiveAnnouncement, routeReplies } from "../lib/feed";
import { mentionParts } from "../lib/mentions";
import { splitLogBlocks } from "../lib/logdetect";
import type { ApprovalRequest, FeedEvent, PipelineRun, WorkspaceState } from "../lib/types";
import { AgentAvatar } from "./AgentAvatar";
import { EmptyState, Modal } from "./Surfaces";
import { LogBlock } from "./LogBlock";

const clock = new Intl.DateTimeFormat(undefined, { hour: "numeric", minute: "2-digit" });
const day = new Intl.DateTimeFormat(undefined, { month: "short", day: "numeric", year: "numeric" });
function heading(text: string) { return text.slice(0, 1).toUpperCase() + text.slice(1).replaceAll("_", " "); }

export function Feed({ events, state, highlightId, onOpenLive, onError }: {
  events: FeedEvent[]; state: WorkspaceState; highlightId?: string | null; onOpenLive: () => void; onError: (error: string) => void;
}) {
  const [lightbox, setLightbox] = useState<string | null>(null);
  const [thumbs, setThumbs] = useState<Record<string, string>>({});
  const [openReports, setOpenReports] = useState<Record<string, string>>({});
  const [away, setAway] = useState(false);
  const attempted = useRef(new Set<string>());
  const scroller = useRef<HTMLDivElement>(null);
  const reduce = useReducedMotion();
  const autoScroll = useRef(true);
  const lastHighlight = useRef<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    const ids = new Set(events.flatMap((e) => e.attachments));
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

  const runs = useMemo(() => new Map(state.runs.map((r) => [r.id, r])), [state.runs]);
  const replies = useMemo(() => routeReplies(events, state.workspace.agents.map((a) => a.handle)), [events, state.workspace.agents]);
  const devices = new Map([...state.workspace.devices, ...state.peers].map((d) => [d.id, d]));
  const workers = state.workspace.agents.filter((a) => a.status === "working" && devices.get(a.device_id ?? "")?.connection !== "offline");
  function jump(id: string, behavior: ScrollBehavior = "smooth") {
    const target = document.getElementById(`event-${id}`);
    if (!target) return false;
    autoScroll.current = false;
    target.scrollIntoView?.({ block: "center", behavior: reduce ? "auto" : behavior });
    return true;
  }
  useLayoutEffect(() => {
    const node = scroller.current;
    if (!node) return;
    if (!highlightId) lastHighlight.current = null;
    if (highlightId && lastHighlight.current !== highlightId && jump(highlightId, "auto")) { lastHighlight.current = highlightId; return; }
    if (autoScroll.current) node.scrollTop = node.scrollHeight;
  }, [events, highlightId, workers.length]);

  return <motion.div className="sf-feed-region" initial={{ opacity: 0 }} animate={{ opacity: 1 }} exit={{ opacity: 0 }}>
    <div className="sf-feed-scroll" ref={scroller} onScroll={(e) => {
      const { scrollHeight, scrollTop, clientHeight } = e.currentTarget;
      autoScroll.current = scrollHeight - scrollTop - clientHeight < 90;
      setAway(!autoScroll.current);
    }}>
    {!events.length && <div className="sf-feed-empty"><EmptyState icon={<MessageSquare size={24} />} title="The feed is quiet" hint="Send a message, paste a log, or @mention an agent to get things moving." /></div>}
    <div className="sf-feed-list"><AnimatePresence initial={false}>
      {events.map((ev, i) => {
        const previous = events[i - 1];
        const parent = replies.get(ev.id);
        const date = day.format(ev.ts);
        const showDay = !previous || day.format(previous.ts) !== date;
        const grouped = !showDay && consecutive(previous, ev) && replies.get(previous.id)?.id === parent?.id;
        const next = events[i + 1];
        const continues = next && day.format(next.ts) === date && consecutive(ev, next) && replies.get(next.id)?.id === parent?.id;
        const run = ev.pipeline_run_id ? runs.get(ev.pipeline_run_id) : undefined;
        return <motion.div key={ev.id} layout="position" initial={{ opacity: 0, y: 10 }} animate={{ opacity: 1, y: 0 }} exit={{ opacity: 0, y: -6 }}>
          {showDay && <div className="sf-day"><span>{date}</span></div>}
          <article id={`event-${ev.id}`} className={`sf-event ${grouped ? "sf-grouped" : ""} ${continues ? "sf-group-start" : ""} ${parent ? "sf-thread" : ""} ${highlightId === ev.id ? "sf-highlight" : ""}`}>
            <div className="sf-event-marker">{!grouped && <AgentAvatar handle={feedAuthor(ev.author)} />}</div>
            <div className="sf-event-content">
              {parent && !grouped && <button className="sf-reply-link" onClick={() => jump(parent.id)} title="Jump to earlier activity that mentioned this agent"><CornerDownRight size={13} /><span>In reply to <strong>{parent.author}</strong> · {parent.text.split("\n")[0].slice(0, 100)}</span></button>}
              {!grouped && <div className="sf-event-meta"><strong>{ev.author}</strong><time dateTime={new Date(ev.ts).toISOString()}>{clock.format(ev.ts)}</time>{ev.kind !== "message" && <span className="sf-tag">{heading(ev.kind)}</span>}</div>}
              {ev.text && <div className="sf-event-text">{splitLogBlocks(ev.text).map((part, index) => "block" in part ? <LogBlock key={index} block={part.block} /> : <p key={index}>{mentionParts(part.text).map(({ value, mention }, j) => mention ? <mark key={j}>{value}</mark> : value)}</p>)}</div>}
              {!!ev.to_agents.length && <div className="sf-woken" title="Agents notified by this event"><Zap size={13} /> Woke {ev.to_agents.map((a) => `@${a.replace(/^@/, "")}`).join(", ")}</div>}
              {isLiveAnnouncement(ev.text) && <button className="sf-btn sf-event-action" onClick={onOpenLive}><Radio size={14} /> View live screens</button>}
              {!!ev.attachments.length && <div className="sf-event-files">{ev.attachments.map((id) => thumbs[id] ? <button key={id} onClick={() => setLightbox(thumbs[id])} aria-label="Open attachment"><img src={thumbs[id]} alt="Attachment" /></button> : <span key={id} className="sf-tag">Attachment · {id.slice(0, 8)}</span>)}</div>}
              {ev.kind === "report" && ev.report_path && <button className="sf-link" onClick={async () => {
                if (ev.id in openReports) { setOpenReports((old) => { const next = { ...old }; delete next[ev.id]; return next; }); return; }
                try { const md = await api.readReport(state.summary.id, ev.report_path!); setOpenReports((old) => ({ ...old, [ev.id]: md })); }
                catch { onError("Could not open the report."); }
              }}>{ev.id in openReports ? "Hide report" : "Show report"}</button>}
              {ev.id in openReports && <div className="sf-markdown"><Markdown>{openReports[ev.id]}</Markdown></div>}
              {ev.kind === "approval_requested" && ev.approval_id && <ApprovalCard workspaceId={state.summary.id} approval={state.approvals.find((a) => a.id === ev.approval_id) ?? null} onError={onError} />}
              {run && <PipelineTracker run={run} />}
            </div>
          </article>
        </motion.div>;
      })}
    </AnimatePresence>
    {!!workers.length && <div className="sf-working" role="status"><span className="sf-typing"><i /><i /><i /></span>{workers.map((a) => `@${a.handle}`).join(", ")} {workers.length === 1 ? "is" : "are"} working</div>}
    </div></div>
    {away && <button className="sf-btn sf-jump" onClick={() => { autoScroll.current = true; setAway(false); scroller.current?.scrollTo({ top: scroller.current.scrollHeight, behavior: reduce ? "auto" : "smooth" }); }}><ArrowDown size={14} /> Latest activity</button>}
    <AnimatePresence>{lightbox && <Modal title="Attachment" wide onClose={() => setLightbox(null)}><img src={lightbox} className="sf-expanded-frame" alt="Crew attachment" /></Modal>}</AnimatePresence>
  </motion.div>;
}

function ApprovalCard({
  workspaceId,
  approval,
  onError,
}: {
  workspaceId: string;
  approval: ApprovalRequest | null;
  onError: (message: string) => void;
}) {
  if (!approval) return null;
  const pending = approval.status === "pending";
  return (
    <div className="mt-3 rounded-xl bg-[var(--bg-elev)] p-3 text-sm">
      <p>{approval.action.description}</p>
      {pending && (
        <div className="mt-2 flex gap-2">
          <button
            className="rounded-full bg-emerald-500 px-3 py-1 text-white"
            onClick={() => api.decideApproval(workspaceId, approval.id, true).catch(() => onError("Could not approve the action."))}
          >
            Approve
          </button>
          <button
            className="rounded-full bg-rose-500 px-3 py-1 text-white"
            onClick={() => api.decideApproval(workspaceId, approval.id, false).catch(() => onError("Could not reject the action."))}
          >
            Reject
          </button>
        </div>
      )}
      {!pending && <p className="text-xs text-[var(--muted)]">{approval.status}</p>}
    </div>
  );
}

function PipelineTracker({ run }: { run: PipelineRun }) {
  return (
    <div className="mt-3 text-xs">
      <div className="font-medium">{run.pipeline_name}</div>
      <ol className="mt-1 flex gap-2">
        {run.step_tasks.map((t, i) => (
          <li
            key={t}
            className={`rounded-full px-2 py-0.5 ${i === run.current_step ? "bg-[var(--accent)] text-white" : "bg-[var(--bg-elev)]"}`}
          >
            {i + 1}
          </li>
        ))}
      </ol>
    </div>
  );
}
