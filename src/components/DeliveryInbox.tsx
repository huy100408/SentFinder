import { useCallback, useEffect, useRef, useState } from "react";
import { deliveryApprove, deliveryInbox, deliveryRequestChanges, type DeliveryCard } from "../lib/deliveries";
import { RecapPreview } from "./RecapPreview";

const msg = (e: unknown) => (e instanceof Error ? e.message : String(e));

function Evidence({ card }: { card: DeliveryCard }) {
  const { test, review } = card;
  return (
    <dl className="delivery-evidence">
      <dt>What changed</dt>
      <dd>{card.diff_stat ? <pre>{card.diff_stat}</pre> : <span className="delivery-missing">Diff stat missing</span>}</dd>
      <dt>Tests</dt>
      <dd>
        {test.status === "missing"
          ? <span className="delivery-missing">Test evidence missing</span>
          : <span className={test.status === "passed" ? "delivery-ok" : "delivery-bad"}>{test.status === "passed" ? "Passed" : "Failed"}</span>}
        {test.command && <> <code>{test.command}</code></>}
        {test.exit_code !== null && <> exit {test.exit_code}</>}
        {test.output
          ? <pre>{test.output}{test.output_truncated ? "\n… output truncated" : ""}</pre>
          : test.status !== "missing" && <span className="delivery-missing"> Output missing</span>}
      </dd>
      <dt>Review</dt>
      <dd>
        {review.verdict === "missing"
          ? <span className="delivery-missing">Review verdict missing</span>
          : <span className={review.verdict === "approved" ? "delivery-ok" : "delivery-bad"}>{review.verdict === "approved" ? "Approved" : "Rejected"}</span>}
        {" "}by {review.reviewer_agent}
        {review.note && <pre>{review.note}</pre>}
      </dd>
      <dt>Commit</dt>
      <dd>{card.commit ? <code>{card.commit.slice(0, 12)}</code> : <span className="delivery-missing">Commit missing</span>}</dd>
    </dl>
  );
}

function Card({ card, workspaceId, selected, onSelect, onChange }: {
  card: DeliveryCard; workspaceId: string; selected: boolean; onSelect: (on: boolean) => void; onChange: (c: DeliveryCard) => void;
}) {
  const [asking, setAsking] = useState(false);
  const [note, setNote] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const lock = useRef(false);
  const id = card.delivery.id;
  const act = async (run: () => Promise<DeliveryCard>) => {
    if (lock.current) return;
    lock.current = true; setBusy(true); setError("");
    try { onChange(await run()); setAsking(false); } catch (e) { setError(msg(e)); } finally { lock.current = false; setBusy(false); }
  };
  const pending = card.local_status === "pending";
  return (
    <article className="delivery-card" aria-label={`Delivery ${card.delivery.summary}`}>
      <header>
        <h3>{card.delivery.summary}</h3>
        <span className={`delivery-status delivery-status-${card.local_status}`}>
          {card.local_status === "accepted" ? "Accepted" : card.local_status === "changes_requested" ? "Changes requested" : "Awaiting your review"}
        </span>
      </header>
      {!card.locally_verified && <p className="delivery-bad delivery-unverified"><strong>Unverified (from peer)</strong> — no matching local run on this device. Approve is disabled.</p>}
      <Evidence card={card} />
      {pending && card.blockers.length > 0 && (
        <ul className="delivery-blockers" role="alert">{card.blockers.map(b => <li key={b}>{b}</li>)}</ul>
      )}
      {pending && !asking && (
        <div className="delivery-actions">
          <button type="button" disabled={busy || !card.locally_verified || card.blockers.length > 0} onClick={() => act(() => deliveryApprove(workspaceId, id))}>Approve</button>
          <button type="button" disabled={busy} onClick={() => setAsking(true)}>Request changes</button>
        </div>
      )}
      {pending && asking && (
        <form className="delivery-changes" onSubmit={e => { e.preventDefault(); void act(() => deliveryRequestChanges(workspaceId, id, note)); }}>
          <label>What should change?<textarea value={note} onChange={e => setNote(e.target.value)} maxLength={2000} /></label>
          <button type="submit" disabled={busy || !note.trim()}>Create follow-up task</button>
          <button type="button" disabled={busy} onClick={() => setAsking(false)}>Cancel</button>
        </form>
      )}
      {card.local_status === "changes_requested" && <p>Follow-up task created{card.followup_task_id ? ` (${card.followup_task_id})` : ""}.</p>}
      {card.local_status === "accepted" && (
        <label><input type="checkbox" checked={selected} onChange={e => onSelect(e.target.checked)} /> Include in recap</label>
      )}
      {error && <p role="alert" className="delivery-bad">{error}</p>}
    </article>
  );
}

export function DeliveryInbox({ workspaceId }: { workspaceId: string }) {
  const [cards, setCards] = useState<DeliveryCard[] | null>(null);
  const [error, setError] = useState("");
  const [selected, setSelected] = useState<string[]>([]);
  const [recap, setRecap] = useState(false);
  const refresh = useCallback(async () => {
    try { setCards(await deliveryInbox(workspaceId)); setError(""); } catch (e) { setError(msg(e)); }
  }, [workspaceId]);
  useEffect(() => { void refresh(); }, [refresh]);
  const replace = (c: DeliveryCard) => setCards(cs => cs && cs.map(x => (x.delivery.id === c.delivery.id ? c : x)));
  const chosen = selected.filter(id => cards?.some(c => c.delivery.id === id && c.local_status === "accepted"));
  return (
    <section className="delivery-inbox" aria-label="Delivery inbox">
      <header><h2>Finished work</h2><button type="button" onClick={() => void refresh()}>Refresh</button></header>
      {error && <p role="alert" className="delivery-bad">{error}</p>}
      {cards === null && !error && <p>Loading…</p>}
      {cards?.length === 0 && <p>No finished work yet.</p>}
      {cards?.map(c => (
        <Card key={c.delivery.id} card={c} workspaceId={workspaceId} selected={chosen.includes(c.delivery.id)}
          onSelect={on => setSelected(s => (on ? [...s, c.delivery.id] : s.filter(x => x !== c.delivery.id)))} onChange={replace} />
      ))}
      {chosen.length > 0 && !recap && <button type="button" onClick={() => setRecap(true)}>Create recap ({chosen.length})</button>}
      {recap && chosen.length > 0 && <RecapPreview workspaceId={workspaceId} deliveryIds={chosen} onClose={() => setRecap(false)} />}
    </section>
  );
}
