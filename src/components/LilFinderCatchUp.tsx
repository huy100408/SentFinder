import { useEffect, useState } from "react";
import { convertFileSrc, decideApproval, getLilFinderDigest, markCaughtUp } from "../lib/api";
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
  const [bounce, setBounce] = useState(false);

  useEffect(() => {
    let cancelled = false;
    getLilFinderDigest(workspaceId).then(async (d) => {
      if (cancelled) return;
      setDigest(d);
      const map: Record<string, string> = {};
      for (const a of d.new_attachments) {
        try {
          const { attachmentPath } = await import("../lib/api");
          const p = await attachmentPath(workspaceId, a.id);
          map[a.id] = await convertFileSrc(p);
        } catch {
          /* ignore */
        }
      }
      if (!cancelled) setThumbs(map);
    });
    return () => {
      cancelled = true;
    };
  }, [workspaceId]);

  if (!digest) return null;

  return (
    <div className="anim-bounce mx-auto max-w-2xl rounded-2xl border border-[var(--border)] bg-[var(--bg-elev)] p-6 shadow-lg">
      <div className="flex items-start gap-4">
        <LilFinderMascot className="h-20 w-20" bouncing={bounce} />
        <div className="min-w-0 flex-1">
          <p className="text-lg font-semibold">{digest.greeting}</p>
          <p className="mt-1 text-sm text-[var(--muted)]">{digest.headline}</p>
        </div>
      </div>

      {digest.completed.length > 0 && (
        <section className="mt-4">
          <h3 className="text-sm font-semibold">Completed Tasks & Handoffs</h3>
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
          <h3 className="text-sm font-semibold">New Screenshots</h3>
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
            Needs Your Attention · {digest.pending_approvals.length}
          </h3>
          <ul className="mt-2 space-y-2">
            {digest.pending_approvals.map((a) => (
              <li key={a.id} className="flex items-center justify-between rounded-xl bg-[var(--bubble)] px-3 py-2 text-sm">
                <span>{a.action.description}</span>
                <span className="flex gap-2">
                  <button
                    className="rounded-full bg-emerald-500 px-3 py-1 text-white"
                    onClick={() => decideApproval(workspaceId, a.id, true)}
                  >
                    Approve
                  </button>
                  <button
                    className="rounded-full bg-rose-500 px-3 py-1 text-white"
                    onClick={() => decideApproval(workspaceId, a.id, false)}
                  >
                    Reject
                  </button>
                </span>
              </li>
            ))}
          </ul>
        </section>
      )}

      <button
        className="mt-6 w-full rounded-2xl bg-[var(--accent)] py-3 font-medium text-white"
        onClick={async () => {
          await markCaughtUp(workspaceId);
          setBounce(true);
          onDock();
        }}
      >
        Got it, thanks Lil Finder!
      </button>
    </div>
  );
}
