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
  if (sent) {
    return (
      <motion.p className="lf-sent" role="status" initial={{ opacity: 0, scale: 0.92 }} animate={{ opacity: 1, scale: 1 }} transition={{ type: "spring", stiffness: 380, damping: 24 }}>
        <Check size={15} /> Sent {sent} {sent === 1 ? "assignment" : "assignments"}
      </motion.p>
    );
  }
  const selected = assignments.filter((_, i) => !excluded.has(i));
  return (
    <div className="lf-assignments">
      <h3 className="lf-label">Proposed assignments</h3>
      {assignments.map((a, i) => (
        <motion.label
          key={i}
          className={`lf-assignment ${excluded.has(i) ? "lf-assignment-off" : ""}`}
          initial={{ opacity: 0, y: 8 }}
          animate={{ opacity: 1, y: 0 }}
          transition={{ type: "spring", stiffness: 380, damping: 28, delay: i * 0.05 }}
        >
          <AgentAvatar handle={a.agent} />
          <span className="lf-assignment-body">
            <strong>{a.title}</strong>
            <span className="lf-assignment-meta"><span>@{a.agent.replace(/^@/, "")}</span><span>{a.device}</span></span>
            <span className="lf-assignment-details">{a.details}</span>
          </span>
          <input
            type="checkbox"
            className="lf-check"
            disabled={busy}
            checked={!excluded.has(i)}
            onChange={(e) => {
              const checked = e.target.checked;
              setExcluded((prev) => { const next = new Set(prev); if (checked) next.delete(i); else next.add(i); return next; });
            }}
          />
        </motion.label>
      ))}
      <button
        type="button"
        className="lf-btn lf-btn-primary"
        disabled={!selected.length || busy}
        onClick={async () => {
          setBusy(true); setError("");
          try { await onDispatch(selected); setSent(selected.length); } catch (e) { setError(String(e)); }
          finally { setBusy(false); }
        }}
      >
        <Send size={14} /> {busy ? "Sending…" : `Send to agents (${selected.length})`}
      </button>
      {error && <p className="lf-error" role="alert">{error}</p>}
    </div>
  );
}
