import { useEffect, useRef, useState } from "react";
import { AnimatePresence, motion, useReducedMotion } from "motion/react";
import { BookOpen, MessageCircle, X } from "lucide-react";
import { attachmentPath, convertFileSrc, decideApproval, getLilFinderDigest, markCaughtUp } from "../lib/api";
import type { LilFinderDigest } from "../lib/types";
import { LilFinderMascot } from "./LilFinderMascot";

export interface CatchUpInfo {
  quiet: boolean;
  /** True when there is anything worth surfacing (handoffs, screenshots, reports, approvals, first join). */
  hasNew: boolean;
}

type Props = {
  workspaceId: string;
  onDock: () => void;
  onScrollToEvent: (id: string) => void;
  /** Show the floating card (default true). The digest still loads once while closed. */
  open?: boolean;
  /** Called after each digest load; the Dock uses it to auto-open when something is new. */
  onLoaded?: (info: CatchUpInfo) => void;
  /** When given, the card shows "Chat with Lil Finder" / "Catch me up" buttons. */
  onOpenFinder?: (tab: "chat" | "catchup") => void;
};

function isQuiet(d: LilFinderDigest) {
  return !d.completed.length && !d.new_attachments.length && !d.new_reports.length && !d.pending_approvals.length;
}

/** Floating Catch-Up Digest card. Springs out of the bottom-right badge. */
export function LilFinderCatchUp({ workspaceId, onDock, onScrollToEvent, open = true, onLoaded, onOpenFinder }: Props) {
  const reduce = useReducedMotion();
  const [digest, setDigest] = useState<LilFinderDigest | null>(null);
  const [thumbs, setThumbs] = useState<Record<string, string>>({});
  const [error, setError] = useState("");
  const [decided, setDecided] = useState<Record<string, string>>({});
  const loaded = useRef(false);
  const loadedCb = useRef(onLoaded);
  loadedCb.current = onLoaded;

  useEffect(() => {
    if (!open && loaded.current) return;
    loaded.current = true;
    let cancelled = false;
    setError("");
    getLilFinderDigest(workspaceId).then(async (d) => {
      if (cancelled) return;
      setDigest(d);
      const quiet = isQuiet(d);
      loadedCb.current?.({ quiet, hasNew: !quiet || d.first_join });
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
  }, [workspaceId, open]);

  async function decide(id: string, approve: boolean) {
    try { const result = await decideApproval(workspaceId, id, approve); setDecided((prev) => ({ ...prev, [id]: result.status })); }
    catch { setError("Could not update the approval."); }
  }

  const quiet = digest ? isQuiet(digest) : true;
  const headline = !digest ? "" : quiet
    ? digest.total_events ? `${digest.total_events} ${digest.total_events === 1 ? "feed update" : "feed updates"}; no handoffs or approvals to review.` : "Nothing new since you last checked."
    : digest.headline;

  return (
    <AnimatePresence>
      {open && (
        <motion.section
          className="lf-digest"
          aria-label="Lil Finder catch-up digest"
          data-testid="lf-digest"
          style={{ transformOrigin: "bottom right" }}
          initial={reduce ? { opacity: 0 } : { opacity: 0, scale: 0.5, y: 24 }}
          animate={reduce ? { opacity: 1 } : { opacity: 1, scale: 1, y: 0 }}
          exit={reduce ? { opacity: 0 } : { opacity: 0, scale: 0.6, y: 18 }}
          transition={reduce ? { duration: 0 } : { type: "spring", stiffness: 340, damping: 24 }}
        >
          <button type="button" className="lf-digest-x" aria-label="Close digest" onClick={onDock}><X size={15} /></button>
          {!digest ? (
            <div className="lf-digest-head">
              <LilFinderMascot size={64} mood={error ? "idle" : "working"} />
              <div className="min-w-0 flex-1">
                <h2>{error || "Reading the workspace…"}</h2>
                <p>{error ? "You can still browse the crew feed." : "Lil Finder is looking for recent activity."}</p>
              </div>
            </div>
          ) : (
            <>
              <div className="lf-digest-head">
                <LilFinderMascot size={72} />
                <div className="min-w-0 flex-1">
                  <h2>{quiet ? (digest.first_join ? `Welcome to ${digest.workspace_name}.` : "Welcome back — all quiet") : digest.greeting}</h2>
                  <p>{headline}</p>
                </div>
              </div>

              <div className="lf-digest-scroll">
                {digest.completed.length > 0 && (
                  <section className="lf-digest-sec">
                    <h3>Completed tasks &amp; handoffs</h3>
                    <ul className="lf-digest-list">
                      {digest.completed.map((h) => (
                        <li key={h.task_id}>
                          <button type="button" className="lf-link" onClick={() => h.event_id && onScrollToEvent(h.event_id)}>
                            {h.title} · @{h.agent}
                          </button>
                          {h.highlights.map((x, i) => <p key={i}>{x}</p>)}
                        </li>
                      ))}
                    </ul>
                  </section>
                )}

                {digest.new_attachments.length > 0 && (
                  <section className="lf-digest-sec">
                    <h3>New screenshots</h3>
                    <div className="lf-thumbs">
                      {digest.new_attachments.map((a) => (
                        <button type="button" key={a.id} aria-label="Show screenshot in feed" onClick={() => onScrollToEvent(a.event_id)}>
                          {thumbs[a.id] ? <img src={thumbs[a.id]} alt="" /> : <span className="lf-thumb-ph" />}
                        </button>
                      ))}
                    </div>
                  </section>
                )}

                {digest.new_reports.length > 0 && (
                  <section className="lf-digest-sec lf-chips">
                    {digest.new_reports.map((r) => (
                      <button type="button" key={r.path} className="lf-chip" onClick={() => r.event_id && onScrollToEvent(r.event_id)}>
                        {r.title}
                      </button>
                    ))}
                  </section>
                )}

                {digest.pending_approvals.length > 0 && (
                  <section className="lf-digest-sec">
                    <h3>Needs your attention · {digest.pending_approvals.length}</h3>
                    <ul className="lf-approvals">
                      {digest.pending_approvals.map((a) => (
                        <li key={a.id}>
                          <span>{a.action.description}</span>
                          <span className="lf-approval-actions">
                            {decided[a.id] ? <em>{decided[a.id]}</em> : <>
                              <button type="button" className="lf-btn lf-btn-ok" onClick={() => void decide(a.id, true)}>Approve</button>
                              <button type="button" className="lf-btn lf-btn-no" onClick={() => void decide(a.id, false)}>Reject</button>
                            </>}
                          </span>
                        </li>
                      ))}
                    </ul>
                  </section>
                )}
              </div>
            </>
          )}

          {error && digest && <p className="lf-error" role="alert">{error}</p>}
          {onOpenFinder && (
            <div className="lf-digest-ai">
              <button type="button" className="lf-btn lf-btn-soft" onClick={() => onOpenFinder("chat")}><MessageCircle size={14} /> Chat with Lil Finder</button>
              <button type="button" className="lf-btn lf-btn-soft" onClick={() => onOpenFinder("catchup")}><BookOpen size={14} /> Catch me up</button>
            </div>
          )}
          <button
            type="button"
            className="lf-btn lf-btn-primary lf-digest-got"
            onClick={async () => {
              try { await markCaughtUp(workspaceId); onDock(); }
              catch { setError("Could not mark the digest as read."); }
            }}
          >
            Got it, thanks Lil Finder!
          </button>
        </motion.section>
      )}
    </AnimatePresence>
  );
}
