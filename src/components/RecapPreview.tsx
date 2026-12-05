import { useState } from "react";
import { DEFAULT_RECAP_OPTIONS, recapExport, recapPreview, recapShare, type RecapOptions, type RecapView } from "../lib/recap";

const OPTIONS: [keyof RecapOptions, string][] = [
  ["include_agent_names", "Agent names"], ["include_summary", "Delivery summary text"], ["include_commit", "Short commit id"],
  ["include_test_command", "Test command"], ["include_diff_stat", "Diff stat line"],
];
const msg = (e: unknown) => (e instanceof Error ? e.message : String(e));

export function RecapPreview({ workspaceId, deliveryIds, onClose }: { workspaceId: string; deliveryIds: string[]; onClose?: () => void }) {
  const [options, setOptions] = useState<RecapOptions>(DEFAULT_RECAP_OPTIONS);
  const [view, setView] = useState<RecapView | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [status, setStatus] = useState("");
  const [ack, setAck] = useState(false);

  const run = async (fn: () => Promise<void>) => {
    if (busy) return;
    setBusy(true); setError(""); setStatus("");
    try { await fn(); } catch (e) { setError(msg(e)); } finally { setBusy(false); }
  };
  const toggle = (key: keyof RecapOptions, on: boolean) => { setOptions(o => ({ ...o, [key]: on })); setView(null); setAck(false); setStatus(""); };

  return (
    <section className="recap-preview" aria-label="Proof-of-work recap">
      <h3>Proof-of-work recap</h3>
      <p>Excluded always: code, prompts, secrets, file paths, hostnames, device IDs. Redaction is best effort, not a guarantee.</p>
      <fieldset>
        <legend>Optional details (off by default)</legend>
        {OPTIONS.map(([key, label]) => (
          <label key={key}><input type="checkbox" checked={options[key]} onChange={e => toggle(key, e.target.checked)} /> {label}</label>
        ))}
      </fieldset>
      <button type="button" disabled={busy} onClick={() => run(async () => setView(await recapPreview(workspaceId, deliveryIds, options)))}>Generate preview</button>
      {onClose && <button type="button" onClick={onClose}>Close</button>}
      {error && <p role="alert">{error}</p>}
      {view && (
        <>
          {view.warnings.map(w => <p key={w} className="recap-warning">{w}</p>)}
          {/* Inert: no scripts, no same-origin access. This is the exact content that is saved or shared. */}
          <iframe title="Recap preview" sandbox="" srcDoc={view.html} className="recap-frame" />
          <p>Preview checksum <code>{view.sha256.slice(0, 12)}</code></p>
          <div className="recap-actions">
            <button type="button" disabled={busy} onClick={() => run(async () => {
              const path = await recapExport(workspaceId, view.preview_id);
              setStatus(path ? `Saved to ${path}` : "Save cancelled");
            })}>Save to file…</button>
          </div>
          <div className="recap-share">
            <p role="note">Sharing posts this recap to the workspace feed. Every device in the workspace can read it, and it cannot be unshared.</p>
            <label><input type="checkbox" checked={ack} onChange={e => setAck(e.target.checked)} /> I understand every workspace member will see this recap</label>
            <button type="button" disabled={busy || !ack} onClick={() => run(async () => {
              await recapShare(workspaceId, view.preview_id, true);
              setStatus("Shared to the workspace feed");
              setAck(false);
            })}>Share to feed</button>
          </div>
        </>
      )}
      {status && <p role="status">{status}</p>}
    </section>
  );
}
