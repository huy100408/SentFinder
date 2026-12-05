import { useEffect, useRef, useState } from "react";
import * as api from "../lib/api";
import { getNotificationSettings, listenOpenApproval, setNotificationSettings, type ApprovalTarget, type NotificationSettings } from "../lib/notify";
import type { ApprovalRequest } from "../lib/types";
import { Modal } from "./Modal";

export function ApprovalNotificationSettings() {
  const [settings, setSettings] = useState<NotificationSettings>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  useEffect(() => {
    if (!api.isTauri()) return;
    let live = true;
    void getNotificationSettings().then((value) => { if (live) setSettings(value); })
      .catch(() => { if (live) setError("Could not read notification settings."); });
    return () => { live = false; };
  }, []);
  async function change(enabled: boolean) {
    setError(""); setBusy(true);
    try { setSettings(await setNotificationSettings(enabled)); }
    catch { setError("Could not save notification settings."); }
    finally { setBusy(false); }
  }
  return <div className="lf-form">
    <p className="lf-label">Approval notifications</p>
    <label><input type="checkbox" role="switch" checked={settings?.approve_from_notifications ?? false} disabled={!settings?.buttons || busy}
      onChange={(e) => void change(e.target.checked)} /> Approve from notifications</label>
    <p className="lf-note">{settings?.buttons ? "Show Approve and Deny buttons on Windows notifications. When off, review the request in the app." :
      settings?.platform === "macos" ? "Decide in SentFinder. Clicking a notification can open the request in the installed app." :
        "Notification action buttons are not available on this platform. Review approvals in SentFinder."}</p>
    {error && <p className="lf-error" role="alert">{error}</p>}
  </div>;
}

/** The desktop shell owns one subscription, independent of the active workspace or drawer. */
export function NotificationApprovalListener() {
  const [target, setTarget] = useState<ApprovalTarget | null>(null);
  useEffect(() => {
    if (!api.isTauri()) return;
    let live = true;
    let unlisten: (() => void) | undefined;
    void listenOpenApproval(next => { if (live) setTarget(next); })
      .then(stop => { if (live) unlisten = stop; else stop(); })
      .catch(() => { /* The normal approval feed is still available. */ });
    return () => { live = false; unlisten?.(); };
  }, []);
  return target ? <NotificationApproval key={JSON.stringify([target.workspace_id, target.approval_id])}
    target={target} close={() => setTarget(null)} /> : null;
}

export function NotificationApproval({ target, close }: { target: ApprovalTarget; close: () => void }) {
  const [approval, setApproval] = useState<ApprovalRequest | null>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const saving = useRef(false);
  useEffect(() => {
    let live = true;
    void api.getWorkspaceState(target.workspace_id).then((state) => {
      if (live) setApproval(state.summary.id === target.workspace_id ? state.approvals.find((a) => a.id === target.approval_id) ?? null : null);
    }).catch(() => { if (live) { setApproval(null); setError("Could not load this approval."); } });
    return () => { live = false; };
  }, [target.workspace_id, target.approval_id]);
  const pending = () => approval?.status === "pending" && approval.expires_at > Date.now();
  async function decide(approve: boolean) {
    if (saving.current || !pending()) return;
    saving.current = true; setBusy(true); setError("");
    try { setApproval(await api.decideApproval(target.workspace_id, target.approval_id, approve)); }
    catch { setError("Could not decide this approval. It may already have been decided in the workspace."); }
    finally { saving.current = false; setBusy(false); }
  }
  return <Modal open title="Review approval" onClose={() => { if (!saving.current) close(); }}>
    <div className="rp-viewer">
      {approval === undefined ? <p role="status">Loading approval…</p> : !approval ? !error && <p>This approval is not available.</p> : <>
        <p>Requested by {approval.requested_by} for @{approval.target_agent.replace(/^@/, "")}</p>
        <p>{approval.action.description}</p>
        {approval.action.command && <pre className="rp-preview">{approval.action.command}</pre>}
        {!!approval.action.paths.length && <ul>{approval.action.paths.map((path, index) => <li key={index}><code>{path}</code></li>)}</ul>}
        {pending() ? <div className="rp-buttons">
          <button type="button" className="sf-btn sf-primary" disabled={busy} onClick={() => void decide(true)}>Approve</button>
          <button type="button" className="sf-btn" disabled={busy} onClick={() => void decide(false)}>Deny</button>
        </div> : <p role="status">{approval.status === "pending" ? "This approval has expired." : `Status: ${approval.status}`}</p>}
      </>}
      {error && <p className="rp-error" role="alert">{error}</p>}
    </div>
  </Modal>;
}
