import { useEffect, useRef, useState } from "react";
import { motion } from "motion/react";
import { ShieldAlert } from "lucide-react";
import type { EvidenceRef, GateView } from "../lib/gates";
import { spring } from "./ui";

export interface GateReviewProps {
  view: GateView;
  /** The parent must refresh this from authoritative backend state. */
  targetCurrent: boolean;
  /** The backend must attest that no material action or evidence was omitted. */
  materialComplete: boolean;
  onApprove: (view: GateView) => Promise<unknown>;
  onReject: (view: GateView) => Promise<unknown>;
  onCancel: () => void;
}

function sameRef(a: EvidenceRef, b: EvidenceRef) {
  return a.id === b.id && a.media_type === b.media_type && a.sha256 === b.sha256 && a.size === b.size && a.label === b.label;
}

async function checkEvidence(view: GateView): Promise<string | null> {
  const { request, evidence } = view;
  if (!request.evidence.length || evidence.length !== request.evidence.length) return "Evidence is missing.";
  if (!/^[a-f0-9]{64}$/.test(request.action_sha256) || !/^[a-f0-9]{64}$/.test(request.evidence_sha256)) return "Invalid request hash.";
  if (!globalThis.crypto?.subtle) return "Evidence hash verification is unavailable.";
  const ids = new Set<string>();
  for (const ref of request.evidence) {
    if (ids.has(ref.id)) return "Duplicate evidence reference.";
    ids.add(ref.id);
    const matches = evidence.filter(body => body.reference.id === ref.id);
    if (matches.length !== 1 || !sameRef(ref, matches[0].reference)) return "Evidence is missing or does not match its reference.";
    const bytes = new TextEncoder().encode(matches[0].content);
    if (bytes.length !== ref.size || !/^[a-f0-9]{64}$/.test(ref.sha256)) return "Evidence size or hash mismatch.";
    const digest = await crypto.subtle.digest("SHA-256", bytes);
    const actual = Array.from(new Uint8Array(digest), value => value.toString(16).padStart(2, "0")).join("");
    if (actual !== ref.sha256) return "Evidence hash mismatch.";
  }
  return null;
}

export function GateReview({ view, targetCurrent, materialComplete, onApprove, onReject, onCancel }: GateReviewProps) {
  const [checked, setChecked] = useState<{ view: GateView; error: string | null } | null>(null);
  const [now, setNow] = useState(Date.now());
  const [error, setError] = useState("");
  const [pending, setPending] = useState(false);
  const [done, setDone] = useState(false);
  const lock = useRef(false);
  const current = useRef(view);
  current.current = view;

  useEffect(() => {
    let active = true;
    setChecked(null);
    setError("");
    setDone(false);
    setNow(Date.now());
    void checkEvidence(view).then(result => { if (active) setChecked({ view, error: result }); }).catch(() => { if (active) setChecked({ view, error: "Evidence hash verification failed." }); });
    return () => { active = false; };
  }, [view]);
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, []);

  const expired = !Number.isFinite(view.request.expires_ms) || now >= view.request.expires_ms;
  const evidenceError = checked?.view === view ? checked.error : "Checking evidence…";
  const blocked = expired || !targetCurrent || !materialComplete || !!evidenceError;
  async function decide(approve: boolean) {
    if (lock.current || done || (approve && (blocked || Date.now() >= view.request.expires_ms))) return;
    lock.current = true;
    setPending(true);
    setError("");
    const submitted = view;
    try {
      await (approve ? onApprove(submitted) : onReject(submitted));
      if (current.current === submitted) setDone(true);
    } catch (err) {
      if (current.current === submitted) setError(err instanceof Error ? err.message : String(err));
    } finally {
      lock.current = false;
      setPending(false);
    }
  }

  return <motion.section className="m-card" aria-label="Gate review" initial={{ opacity: 0, y: 16 }} animate={{ opacity: 1, y: 0 }} transition={spring}>
    <div className="m-card-head">
      <span className="m-icon-chip m-warn" aria-hidden="true"><ShieldAlert size={18} /></span>
      <div><h2>Review {view.request.purpose.replaceAll("_", " ")}</h2>
        <p className="m-meta">Expires {Number.isFinite(view.request.expires_ms) ? new Date(view.request.expires_ms).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" }) : "—"}</p></div>
    </div>
    <p>Keep the phone app open in the foreground. Background alerts and delivery are not guaranteed.</p>
    <p>Review the actual action and all evidence before deciding. Approval applies only to this request.</p>
    <dl className="m-kv">
      <dt>Request</dt><dd>{view.request.id}</dd>
      <dt>Workspace</dt><dd>{view.request.workspace_id}</dd>
      <dt>Owner device</dt><dd>{view.request.owner_device_id}</dd>
      <dt>Phone device</dt><dd>{view.request.phone_device_id}</dd>
      {view.request.task_id && <><dt>Task</dt><dd>{view.request.task_id}</dd></>}
      <dt>Action SHA-256</dt><dd><code>{view.request.action_sha256}</code></dd>
      <dt>Evidence SHA-256</dt><dd><code>{view.request.evidence_sha256}</code></dd>
      <dt>Expires</dt><dd>{Number.isFinite(view.request.expires_ms) ? new Date(view.request.expires_ms).toLocaleString() : "Invalid"}</dd>
    </dl>
    {view.evidence.map((body, index) => <article key={`${body.reference.id}-${index}`} style={{ marginTop: 14 }}>
      <h3>{body.reference.label}</h3><small className="m-meta">{body.reference.media_type} · {body.reference.size} bytes · {body.reference.sha256}</small>
      <pre className="m-code">{body.content}</pre>
    </article>)}
    {evidenceError && <p className="m-notice m-bad" role="alert">{evidenceError}</p>}
    {!materialComplete && <p className="m-notice m-bad" role="alert">Material action details or evidence are omitted or not confirmed complete.</p>}
    {!targetCurrent && <p className="m-notice m-bad" role="alert">Target is stale or has not been verified current.</p>}
    {expired && <p className="m-notice m-bad" role="alert">This request has expired.</p>}
    {error && <p className="m-notice m-bad" role="alert">{error}</p>}
    {done && <p className="m-notice m-ok" role="status">Decision submitted.</p>}
    <div className="m-actions">
      <button className="m-btn m-plain" type="button" onClick={onCancel}>Cancel</button>
      <button className="m-btn m-destructive" type="button" disabled={pending || done} onClick={() => void decide(false)}>Reject</button>
      <button className="m-btn m-primary" type="button" disabled={pending || done || blocked} onClick={() => void decide(true)}>Approve</button>
    </div>
  </motion.section>;
}