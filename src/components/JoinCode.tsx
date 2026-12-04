import { useState } from "react";
import { AnimatePresence, motion } from "motion/react";
import { ChevronDown, QrCode } from "lucide-react";
import { joinQrSvg } from "../lib/api";
import { CopyGlyph, useCopy } from "./CopyButton";
import { Modal } from "./Modal";

export function JoinCode({ workspaceId, code, lanCode }: { workspaceId: string; code: string; lanCode: string }) {
  const [expanded, setExpanded] = useState(false);
  const [qr, setQr] = useState("");
  const [qrOpen, setQrOpen] = useState(false);
  const [error, setError] = useState("");
  const { state, copy } = useCopy(code);
  const long = code.length > 33;
  const preview = long ? `${code.slice(0, 18)}…${code.slice(-8)}` : code;
  return (
    <section className="sf-invite">
      <h2 className="sf-label">Universal Join Code</h2>
      <div className="sf-code-pill" data-state={state} data-expanded={expanded}>
        <button type="button" className="sf-code-copy" aria-label="Copy join code" disabled={!code} title={code ? "Click to copy the full code" : "Connecting to the P2P network…"} onClick={() => void copy()}>
          <span className="sf-code-text" aria-live="polite">
            <AnimatePresence mode="wait" initial={false}>
              <motion.span key={state} className="sf-code-face" initial={{ opacity: 0, y: 5 }} animate={{ opacity: 1, y: 0 }} exit={{ opacity: 0, y: -5 }} transition={{ duration: 0.14 }}>
                {state === "copied" ? "Copied ✓" : state === "failed" ? "Copy failed" : <code>{preview || "Connecting…"}</code>}
              </motion.span>
            </AnimatePresence>
          </span>
          <CopyGlyph state={state} />
        </button>
        {long && (
          <button type="button" className="sf-code-expand" aria-label={expanded ? "Hide full code" : "Show full code"} aria-expanded={expanded} onClick={() => setExpanded(!expanded)}>
            <motion.span animate={{ rotate: expanded ? 180 : 0 }} transition={{ type: "spring", stiffness: 420, damping: 26 }} style={{ display: "inline-flex" }}>
              <ChevronDown size={14} aria-hidden />
            </motion.span>
          </button>
        )}
      </div>
      <AnimatePresence initial={false}>
        {expanded && code && (
          <motion.div className="sf-full-code-wrap" initial={{ height: 0, opacity: 0 }} animate={{ height: "auto", opacity: 1 }} exit={{ height: 0, opacity: 0 }}>
            <code className="sf-full-code">{code}</code>
          </motion.div>
        )}
      </AnimatePresence>
      <div className="sf-invite-meta">
        <button type="button" className="sf-link" disabled={!code} onClick={async () => {
          try { setQr(await joinQrSvg(workspaceId)); setError(""); setQrOpen(true); } catch { setError("QR unavailable. Copy the code instead."); }
        }}><QrCode size={13} aria-hidden /> Show QR</button>
        {lanCode && <span className="sf-lan">LAN {lanCode}</span>}
      </div>
      {error && <p role="alert" className="sf-error">{error}</p>}
      <Modal open={qrOpen} onClose={() => setQrOpen(false)} title="Workspace join QR">
        <div className="sf-qr-body">
          <div className="sf-qr-tile">{qr && <img className="sf-qr" alt="Workspace join QR code" src={`data:image/svg+xml;charset=utf-8,${encodeURIComponent(qr)}`} />}</div>
          <p className="sf-note">Scan from another device, or paste the join code.{lanCode ? ` On the same network use ${lanCode}.` : ""}</p>
        </div>
      </Modal>
    </section>
  );
}
