import { useEffect, useState } from "react";
import { ArrowRight, Compass } from "lucide-react";
import { motion } from "motion/react";
import { EmptyState } from "./Surfaces";
import { attachmentPath, convertFileSrc, decideApproval, getLilFinderDigest, markCaughtUp } from "../lib/api";
import type { LilFinderDigest } from "../lib/types";
import { LilFinderMascot } from "./LilFinderMascot";

type Props = {
  workspaceId: string;
  onDock: () => void;
  onScrollToEvent: (id: string) => void;
};

export function LilFinderCatchUp({ workspaceId, onDock, onScrollToEvent }: Props) {
  const [digest, setDigest] = useState<LilFinderDigest | null>(null);
  const [thumbs, setThumbs] = useState<Record<string, string>>({});
  const [error, setError] = useState("");
  const [decided, setDecided] = useState<Record<string, string>>({});

  useEffect(() => {
    let cancelled = false;
    getLilFinderDigest(workspaceId).then(async (d) => {
      if (cancelled) return;
      setDigest(d);
      const map: Record<string, string> = {};
      for (const a of d.new_attachments) {
        try {
          const p = await attachmentPath(workspaceId, a.id);
          map[a.id] = await convertFileSrc(p);
        } catch {
          /* ignore */
        }
      }
      if (!cancelled) setThumbs(map);
    }).catch(() => { if (!cancelled) setError("Could not load the activity digest."); });
    return () => {
      cancelled = true;
    };
  }, [workspaceId]);

  if (!digest) return <div className="sf-digest-card"><EmptyState icon={<Compass size={20} />} title={error || "Reading the workspace…"} hint={error ? "You can still browse the crew feed." : "Lil Finder is looking for recent activity."} />{error && <button className="sf-btn" onClick={onDock}>Open crew feed</button>}</div>;
  const quiet = !digest.completed.length && !digest.new_attachments.length && !digest.new_reports.length && !digest.pending_approvals.length;
  const headline = quiet
    ? digest.total_events ? `${digest.total_events} ${digest.total_events === 1 ? "feed update" : "feed updates"}; no handoffs or approvals to review.` : "Nothing new since you last checked."
    : digest.headline;
  async function decide(id: string, approve: boolean) {
    try { const result = await decideApproval(workspaceId, id, approve); setDecided((prev) => ({ ...prev, [id]: result.status })); }
    catch { setError("Could not update the approval."); }
  }

  return (
    <motion.div className="sf-digest-card" initial={{ opacity: 0, y: 8 }} animate={{ opacity: 1, y: 0 }}>
      <div className="sf-digest-art" aria-hidden><Compass size={204} strokeWidth={0.55} /></div>
      <p className="sf-kicker">Lil Finder / Activity digest</p>
      <div className="flex items-start gap-4">
        <LilFinderMascot className="h-20 w-20" />
        <div className="min-w-0 flex-1">
          <h2>{quiet ? (digest.first_join ? `Welcome to ${digest.workspace_name}.` : "Welcome back — all quiet") : digest.greeting}</h2>
          <p className="mt-1 text-sm text-[var(--muted)]">{headline}</p>
        </div>
      </div>

      {digest.completed.length > 0 && (
        <section className="mt-4">
          <h3 className="text-sm font-semibold">Completed tasks & handoffs</h3>
          <ul className="mt-2 list-disc space-y-1 pl-5 text-sm">
            {digest.completed.map((h) => (
              <li key={h.task_id}>
                <button
                  className="text-left text-[var(--accent)]"
                  onClick={() => h.event_id && onScrollToEvent(h.event_id)}
                >
                  {h.title} · @{h.agent}
                </button>
                {h.highlights.map((x, i) => (
                  <p key={i} className="text-[var(--muted)]">
                    {x}
                  </p>
                ))}
              </li>
            ))}
          </ul>
        </section>
      )}

      {digest.new_attachments.length > 0 && (
        <section className="mt-4">
          <h3 className="text-sm font-semibold">New screenshots</h3>
          <div className="mt-2 flex flex-wrap gap-2">
            {digest.new_attachments.map((a) => (
              <button key={a.id} onClick={() => onScrollToEvent(a.event_id)}>
                {thumbs[a.id] ? (
                  <img src={thumbs[a.id]} alt="" className="h-16 w-16 rounded-xl object-cover" />
                ) : (
                  <div className="h-16 w-16 rounded-xl bg-[var(--bubble)]" />
                )}
              </button>
            ))}
          </div>
        </section>
      )}

      {digest.new_reports.length > 0 && (
        <section className="mt-4 flex flex-wrap gap-2">
          {digest.new_reports.map((r) => (
            <button
              key={r.path}
              className="rounded-full bg-[var(--bubble)] px-3 py-1 text-xs"
              onClick={() => r.event_id && onScrollToEvent(r.event_id)}
            >
              {r.title}
            </button>
          ))}
        </section>
      )}

      {digest.pending_approvals.length > 0 && (
        <section className="mt-4">
          <h3 className="text-sm font-semibold">
            Needs your attention · {digest.pending_approvals.length}
          </h3>
          <ul className="mt-2 space-y-2">
            {digest.pending_approvals.map((a) => (
              <li key={a.id} className="flex items-center justify-between rounded-xl bg-[var(--bubble)] px-3 py-2 text-sm">
                <span>{a.action.description}</span>
                <span className="flex gap-2">
                  {decided[a.id] ? decided[a.id] : <>
                  <button
                    className="rounded-full bg-emerald-500 px-3 py-1 text-white"
                    onClick={() => void decide(a.id, true)}
                  >
                    Approve
                  </button>
                  <button
                    className="rounded-full bg-rose-500 px-3 py-1 text-white"
                    onClick={() => void decide(a.id, false)}
                  >
                    Reject
                  </button></>}
                </span>
              </li>
            ))}
          </ul>
        </section>
      )}

      {error && <p className="sf-error" role="alert">{error}</p>}
      <button
        className="sf-btn sf-primary sf-digest-open"
        onClick={async () => {
          try { await markCaughtUp(workspaceId); onDock(); }
          catch { setError("Could not mark the digest as read."); }
        }}
      >
        Open crew feed <ArrowRight size={16} />
      </button>
    </motion.div>
  );
}
