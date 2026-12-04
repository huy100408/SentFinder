import { useEffect, useMemo, useState } from "react";
import Markdown from "react-markdown";
import * as api from "../lib/api";
import type { ApprovalRequest, FeedEvent, PipelineRun, WorkspaceState } from "../lib/types";
import { AgentAvatar } from "./AgentAvatar";

export function Feed({
  events,
  state,
  highlightId,
}: {
  events: FeedEvent[];
  state: WorkspaceState;
  highlightId?: string | null;
}) {
  const [lightbox, setLightbox] = useState<string | null>(null);
  const [thumbs, setThumbs] = useState<Record<string, string>>({});
  const [openReports, setOpenReports] = useState<Record<string, string>>({});

  useEffect(() => {
    let cancelled = false;
    (async () => {
      const next: Record<string, string> = {};
      for (const ev of events) {
        for (const id of ev.attachments) {
          if (next[id]) continue;
          try {
            const p = await api.attachmentPath(state.summary.id, id);
            next[id] = await api.convertFileSrc(p);
          } catch {
            /* ignore */
          }
        }
      }
      if (!cancelled) setThumbs(next);
    })();
    return () => {
      cancelled = true;
    };
  }, [events, state.summary.id]);

  const runsById = useMemo(() => {
    const m = new Map<string, PipelineRun>();
    for (const r of state.runs) m.set(r.id, r);
    return m;
  }, [state.runs]);

  if (events.length === 0) {
    return <p className="p-8 text-center text-sm text-[var(--muted)]">Nothing in the feed yet.</p>;
  }

  return (
    <div className="flex flex-1 flex-col gap-3 overflow-y-auto p-6">
      {events.map((ev) => (
        <article
          key={ev.id}
          id={`event-${ev.id}`}
          className={`rounded-2xl bg-[var(--bubble)] p-4 ${highlightId === ev.id ? "ring-2 ring-[var(--accent)]" : ""}`}
        >
          <div className="mb-2 flex items-center gap-2 text-xs text-[var(--muted)]">
            <AgentAvatar handle={ev.author.split("@")[0] || ev.author} />
            <span>{ev.author}</span>
            <span>{ev.kind}</span>
          </div>
          {ev.text && <p className="whitespace-pre-wrap text-sm">{ev.text}</p>}
          {ev.attachments.length > 0 && (
            <div className="mt-2 flex flex-wrap gap-2">
              {ev.attachments.map((id) =>
                thumbs[id] ? (
                  <button key={id} onClick={() => setLightbox(thumbs[id])}>
                    <img src={thumbs[id]} alt="" className="h-20 w-20 rounded-xl object-cover" />
                  </button>
                ) : (
                  <div key={id} className="h-20 w-20 rounded-xl bg-[var(--bg-elev)]" />
                ),
              )}
            </div>
          )}
          {ev.kind === "report" && ev.report_path && (
            <button
              className="mt-2 text-xs text-[var(--accent)]"
              onClick={async () => {
                if (openReports[ev.id]) {
                  const rest = { ...openReports };
                  delete rest[ev.id];
                  setOpenReports(rest);
                  return;
                }
                const md = await api.readReport(state.summary.id, ev.report_path!);
                setOpenReports({ ...openReports, [ev.id]: md });
              }}
            >
              {openReports[ev.id] ? "Hide report" : "Show report"}
            </button>
          )}
          {openReports[ev.id] && (
            <div className="prose prose-sm mt-2 max-w-none">
              <Markdown>{openReports[ev.id]}</Markdown>
            </div>
          )}
          {ev.kind === "approval_requested" && ev.approval_id && (
            <ApprovalCard
              workspaceId={state.summary.id}
              approval={state.approvals.find((a) => a.id === ev.approval_id) ?? null}
            />
          )}
          {ev.pipeline_run_id && runsById.get(ev.pipeline_run_id) && (
            <PipelineTracker run={runsById.get(ev.pipeline_run_id)!} />
          )}
        </article>
      ))}
      {lightbox && (
        <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/70" onClick={() => setLightbox(null)}>
          <img src={lightbox} alt="" className="max-h-[90vh] max-w-[90vw] rounded-2xl" />
        </div>
      )}
    </div>
  );
}

function ApprovalCard({
  workspaceId,
  approval,
}: {
  workspaceId: string;
  approval: ApprovalRequest | null;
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
            onClick={() => api.decideApproval(workspaceId, approval.id, true)}
          >
            Approve
          </button>
          <button
            className="rounded-full bg-rose-500 px-3 py-1 text-white"
            onClick={() => api.decideApproval(workspaceId, approval.id, false)}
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
