import { useRef, useState } from "react";
import { decodeInvitePhoto } from "./invite";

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

  return <form className="sf-phone-card" onSubmit={async (event) => {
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
    <h2>Join your crew</h2>
    <p>On your desktop, open the workspace invite. Paste its universal join code or photograph the invite QR.</p>
    <label>Workspace join code
      <textarea value={code} onChange={(e) => setCode(e.target.value)} rows={2}
        autoCapitalize="none" autoCorrect="off" spellCheck={false} placeholder="sf2-…" disabled={pending} />
    </label>
    <input type="file" accept="image/*" capture="environment" hidden ref={photo} onChange={(e) => {
      const file = e.currentTarget.files?.[0];
      e.currentTarget.value = "";
      void scan(file);
    }} />
    <div className="sf-phone-actions">
      <button className="sf-btn sf-primary" type="submit" disabled={pending || !code.trim()}>{pending ? "Working…" : "Join workspace"}</button>
      <button className="sf-btn" type="button" onClick={() => photo.current?.click()} disabled={pending}>Scan invite QR</button>
      {cancel && <button className="sf-btn" type="button" onClick={cancel} disabled={pending}>Cancel</button>}
    </div>
    {error && <p role="alert">{error}</p>}
  </form>;
}
