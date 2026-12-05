import { useEffect, useState } from "react";
import { joinQrSvg } from "../lib/api";
import { pairingConfirmPhone, pairingPreview, pairingReplacePhone, type PairingPreview } from "../lib/phoneGates";

export interface PairPhoneProps {
  workspaceId: string;
  /** Workspace devices; the owner is excluded by id. */
  devices: { id: string; name: string }[];
  onPaired?: (phoneDeviceId: string) => void;
}

/**
 * Desktop pairing. Trust is granted only after the user types the fingerprint the phone shows and the
 * native side confirms it equals the chosen device's key. A joined device is never trusted implicitly.
 */
export function PairPhone({ workspaceId, devices, onPaired }: PairPhoneProps) {
  const [preview, setPreview] = useState<PairingPreview | null>(null);
  const [qr, setQr] = useState("");
  const [phone, setPhone] = useState("");
  const [typed, setTyped] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [paired, setPaired] = useState(false);
  const [replace, setReplace] = useState(false);
  const [confirmReplace, setConfirmReplace] = useState(false);

  useEffect(() => {
    let live = true;
    setPreview(null);
    pairingPreview(workspaceId).then(p => { if (live) setPreview(p); }, e => { if (live) setError(String(e)); });
    joinQrSvg(workspaceId).then(svg => { if (live) setQr(svg); }, () => {});
    return () => { live = false; };
  }, [workspaceId]);

  const candidates = devices.filter(d => d.id !== preview?.owner_device_id);

  async function confirm() {
    if (busy || !phone || !typed.trim()) return;
    setBusy(true);
    setError("");
    try {
      if (replace) await pairingReplacePhone(workspaceId, phone, typed);
      else await pairingConfirmPhone(workspaceId, phone, typed);
      setPaired(true);
      setConfirmReplace(false);
      onPaired?.(phone);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  return <section className="sf-pair" aria-label="Pair phone">
    <h3>Pair your phone</h3>
    <ol>
      <li>On the phone, join this workspace with the code or QR below.</li>
      <li>Open the phone's Gates tab and read its device fingerprint.</li>
      <li>Select the phone here and type that fingerprint. It must match exactly.</li>
    </ol>
    {preview && <>
      <p>Join ticket: <code data-testid="ticket">{preview.ticket}</code></p>
      {qr && <img alt="Join QR code" src={`data:image/svg+xml;charset=utf-8,${encodeURIComponent(qr)}`} width={160} height={160} />}
      <p>This desktop's fingerprint: <code data-testid="owner-fingerprint">{preview.fingerprint}</code></p>
    </>}
    <label>Phone device
      <select value={phone} onChange={e => setPhone(e.target.value)} disabled={paired}>
        <option value="">Select the phone…</option>
        {candidates.map(d => <option key={d.id} value={d.id}>{d.name}</option>)}
      </select>
    </label>
    <label>Fingerprint shown on the phone
      <input value={typed} onChange={e => setTyped(e.target.value)} autoComplete="off" spellCheck={false} disabled={paired} />
    </label>
    {error && <p role="alert">{error}</p>}
    {!paired && <label><input type="checkbox" checked={replace} onChange={e => { setReplace(e.target.checked); setConfirmReplace(false); }} />
      Replace the phone that is already paired</label>}
    {paired
      ? <p role="status">Phone paired. It can now approve requests for this workspace.</p>
      : replace
        ? confirmReplace
          ? <div role="alertdialog" aria-label="Confirm replace phone">
              <p>Replace the paired phone? The old phone's pending requests are cancelled and it can no longer approve anything. Used approvals stay used.</p>
              <button type="button" className="sf-btn" disabled={busy} onClick={() => setConfirmReplace(false)}>Cancel</button>
              <button type="button" className="sf-btn sf-primary" disabled={busy} onClick={() => void confirm()}>Confirm replace</button>
            </div>
          : <button type="button" className="sf-btn sf-primary" disabled={busy || !phone || !typed.trim()} onClick={() => setConfirmReplace(true)}>Replace phone…</button>
        : <button type="button" className="sf-btn sf-primary" disabled={busy || !phone || !typed.trim()} onClick={() => void confirm()}>Trust this phone</button>}
  </section>;
}
