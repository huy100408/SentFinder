import { useState } from "react";
import { Check, Send } from "lucide-react";
import { motion } from "motion/react";
import type { Assignment } from "../lib/types";
import { AgentAvatar } from "./AgentAvatar";

export function AssignmentCards({ assignments, onDispatch, dispatched = 0 }: { assignments: Assignment[]; onDispatch: (items: Assignment[]) => Promise<void>; dispatched?: number }) {
  const [excluded, setExcluded] = useState<Set<number>>(new Set());
  const [sent, setSent] = useState(dispatched);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  if (!assignments.length) return null;
  if (sent) return <motion.p className="sf-success" role="status" initial={{ opacity: 0 }} animate={{ opacity: 1 }}><Check size={15} /> Sent {sent} {sent === 1 ? "assignment" : "assignments"}</motion.p>;
  const selected = assignments.filter((_, i) => !excluded.has(i));
  return <div className="sf-assignment-list">
    <h3 className="sf-label">Proposed assignments</h3>
    {assignments.map((a, i) => <label key={i} className="sf-assignment">
      <AgentAvatar handle={a.agent} /><span><strong>{a.title}</strong><span className="sf-assignment-meta"><span>@{a.agent.replace(/^@/, "")}</span><span>{a.device}</span></span><span>{a.details}</span></span>
      <input type="checkbox" disabled={busy} checked={!excluded.has(i)} onChange={(e) => { const checked = e.target.checked; setExcluded((prev) => { const next = new Set(prev); if (checked) next.delete(i); else next.add(i); return next; }); }} />
    </label>)}
    <button className="sf-btn sf-primary" disabled={!selected.length || busy} onClick={async () => {
      setBusy(true); setError("");
      try { await onDispatch(selected); setSent(selected.length); } catch (e) { setError(String(e)); }
      finally { setBusy(false); }
    }}><Send size={14} /> {busy ? "Sending…" : `Send to agents (${selected.length})`}</button>
    {error && <p className="sf-error" role="alert">{error}</p>}
  </div>;
}
