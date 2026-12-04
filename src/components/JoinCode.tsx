import { useState } from "react";
import { AnimatePresence, motion } from "motion/react";
import { ChevronDown, QrCode } from "lucide-react";
import { joinQrSvg } from "../lib/api";
import { CopyButton } from "./CopyButton";
import { Modal } from "./Surfaces";

export function JoinCode({ workspaceId, code, lanCode }: { workspaceId: string; code: string; lanCode: string }) {
  const [expanded, setExpanded] = useState(false);
  const [qr, setQr] = useState("");
  const [error, setError] = useState("");
  const preview = code.length > 33 ? `${code.slice(0, 18)}…${code.slice(-8)}` : code;
  return <section className="sf-invite">
    <h2 className="sf-label">Universal join code</h2>
    <button type="button" className="sf-code-preview" aria-label={expanded ? "Hide full code" : "Show full code"} aria-expanded={expanded} disabled={!code} onClick={() => setExpanded(!expanded)}>
      <code>{preview || "Connecting…"}</code><ChevronDown size={14} aria-hidden />
    </button>
    <AnimatePresence initial={false}>{expanded && code && <motion.code className="sf-full-code" initial={{ opacity: 0 }} animate={{ opacity: 1 }} exit={{ opacity: 0 }}>{code}</motion.code>}</AnimatePresence>
    <div className="sf-invite-actions">
      <CopyButton value={code} label="Copy join code" />
      <button className="sf-btn" disabled={!code} onClick={async () => {
        try { setQr(await joinQrSvg(workspaceId)); setError(""); } catch { setError("QR unavailable. Copy the code instead."); }
      }}><QrCode size={14} /> QR</button>
    </div>
    {lanCode && <p className="sf-note">LAN <code>{lanCode}</code></p>}
    {error && <p role="alert" className="sf-error">{error}</p>}
    <AnimatePresence>{qr && <Modal title="Workspace join QR" onClose={() => setQr("")}><img className="sf-qr" alt="Workspace join QR code" src={`data:image/svg+xml;charset=utf-8,${encodeURIComponent(qr)}`} /></Modal>}</AnimatePresence>
  </section>;
}
