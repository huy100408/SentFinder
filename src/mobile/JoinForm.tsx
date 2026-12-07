import { useRef, useState } from "react";
import { motion } from "motion/react";
import { QrCode } from "lucide-react";
import { decodeInvitePhoto } from "./invite";
import { spring } from "./ui";

export function JoinForm({ join, cancel }: { join: (code: string) => Promise<void>; cancel?: () => void }) {
  const [code, setCode] = useState("");
  const [pending, setPending] = useState(false);
  const [error, setError] = useState("");
  const photo = useRef<HTMLInputElement>(null);

  async function scan(file?: File) {
    if (!file) return;
    setError("");
    setPending(true);
    try {
      const result = await decodeInvitePhoto(file);
      if (result) setCode(result);
      else setError("No SentFinder invite found. Try another photo or paste the join code.");
    } catch {
      setError("Could not read that photo. You can still paste the join code.");
    } finally {
      setPending(false);
    }
  }

  return <motion.form initial={{ opacity: 0, y: 18 }} animate={{ opacity: 1, y: 0 }} transition={spring}
    onSubmit={async (event) => {
      event.preventDefault();
      const invite = code.trim();
      if (!invite || pending) return;
      setPending(true);
      setError("");
      try { await join(invite); }
      catch (e) {
        // Joining errors may include the input. Don't echo the private invite.
        const message = String(e instanceof Error ? e.message : e);
        setError(message.replaceAll(invite, "[invite]"));
      } finally { setPending(false); }
    }}>
    <div className="m-welcome">
      <motion.img className="m-mascot" src="/lil-finder.png" alt="" initial={{ scale: 0.6, rotate: -8, opacity: 0 }}
        animate={{ scale: 1, rotate: 0, opacity: 1 }} transition={{ type: "spring", stiffness: 260, damping: 14 }} />
      <h2>Join your crew</h2>
      <p>Follow your coding agents and answer their approvals from your iPhone.</p>
    </div>

    <ol className="m-steps-list m-card" aria-label="How to join">
      <li><b>1</b><span>Open SentFinder on your Mac or PC.</span></li>
      <li><b>2</b><span>Find the <strong>Universal Join Code</strong> in the workspace sidebar.</span></li>
      <li><b>3</b><span>Scan its QR code or paste the code below.</span></li>
    </ol>

    <div className="m-card" style={{ marginTop: 12 }}>
      <button className="m-btn m-primary m-block m-lg" type="button" onClick={() => photo.current?.click()} disabled={pending}>
        <QrCode size={20} aria-hidden="true" />Scan invite QR
      </button>
      <div className="m-or">or paste the code</div>
      <label className="m-field">Workspace join code
        <textarea className="m-input m-mono" value={code} onChange={(e) => setCode(e.target.value)} rows={2}
          autoCapitalize="none" autoCorrect="off" spellCheck={false} placeholder="sf2-…" disabled={pending} />
      </label>
      <input type="file" accept="image/*" capture="environment" hidden ref={photo} onChange={(e) => {
        const file = e.currentTarget.files?.[0];
        e.currentTarget.value = "";
        void scan(file);
      }} />
      <div className="m-actions">
        {cancel && <button className="m-btn" type="button" onClick={cancel} disabled={pending}>Cancel</button>}
        <button className="m-btn m-primary" type="submit" disabled={pending || !code.trim()}>{pending ? "Working…" : "Join workspace"}</button>
      </div>
      {error && <p className="m-notice m-bad" role="alert">{error}</p>}
    </div>
  </motion.form>;
}
