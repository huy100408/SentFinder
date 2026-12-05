import { useEffect, useState } from "react";
import { AnimatePresence, motion, useReducedMotion } from "motion/react";
import { Download, Sparkles, X } from "lucide-react";
import * as api from "../lib/api";
import { Modal } from "./Modal";

const CHECK_EVERY_MS = 6 * 60 * 60 * 1000;
const DISMISS_KEY = "sf.update.dismissed";

/** Very small markdown → JSX for release notes: headings, bullets, **bold**, paragraphs. */
export function NotesView({ notes }: { notes: string }) {
  const lines = notes.split(/\r?\n/);
  const bold = (t: string) => t.split(/(\*\*[^*]+\*\*)/g).map((part, i) =>
    part.startsWith("**") && part.endsWith("**") ? <strong key={i}>{part.slice(2, -2)}</strong> : part);
  const out: React.ReactNode[] = [];
  let bullets: string[] = [];
  const flush = () => { if (bullets.length) { out.push(<ul key={`u${out.length}`}>{bullets.map((b, i) => <li key={i}>{bold(b)}</li>)}</ul>); bullets = []; } };
  for (const raw of lines) {
    const l = raw.trim();
    if (/^[-*] /.test(l)) { bullets.push(l.slice(2)); continue; }
    flush();
    if (!l) continue;
    if (l.startsWith("#")) out.push(<h4 key={`h${out.length}`}>{l.replace(/^#+\s*/, "")}</h4>);
    else out.push(<p key={`p${out.length}`}>{bold(l)}</p>);
  }
  flush();
  return <div className="sf-update-notes">{out.length ? out : <p>Bug fixes and improvements.</p>}</div>;
}

export function UpdateBanner({ notify }: { notify?: (text: string, kind?: "ok" | "error") => void }) {
  const reduce = useReducedMotion();
  const [info, setInfo] = useState<api.UpdateInfo | null>(null);
  const [dismissed, setDismissed] = useState<string | null>(() => localStorage.getItem(DISMISS_KEY));
  const [showNotes, setShowNotes] = useState(false);
  const [progress, setProgress] = useState<api.UpdateProgress | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let dead = false;
    const check = () => api.checkUpdate().then((u) => { if (!dead) setInfo(u); }).catch(() => {});
    const first = setTimeout(check, 4000);
    const t = setInterval(check, CHECK_EVERY_MS);
    let unlisten: api.Unlisten | null = null;
    api.listenUpdateProgress((p) => { if (!dead) setProgress(p); }).then((fn) => { if (dead) fn(); else unlisten = fn; }).catch(() => {});
    return () => { dead = true; clearTimeout(first); clearInterval(t); unlisten?.(); };
  }, []);

  if (!info || (dismissed === info.version && !busy)) return null;

  async function update() {
    setBusy(true);
    setShowNotes(false);
    try {
      await api.installUpdate();
    } catch (e) {
      setBusy(false);
      setProgress(null);
      notify?.(`Update failed: ${String(e)}`, "error");
    }
  }
  function later() {
    localStorage.setItem(DISMISS_KEY, info!.version);
    setDismissed(info!.version);
  }
  const pct = progress?.total ? Math.min(100, Math.round((progress.downloaded / progress.total) * 100)) : null;
  const status = !busy ? null
    : progress?.phase === "restarting" ? "Restarting SentFinder…"
    : progress?.phase === "installing" ? "Installing…"
    : pct !== null ? `Downloading… ${pct}%` : "Downloading…";

  return (
    <>
      <AnimatePresence>
        <motion.div className="sf-update" role="status" aria-live="polite" data-busy={busy || undefined}
          initial={reduce ? false : { opacity: 0, y: -8 }} animate={{ opacity: 1, y: 0 }} exit={reduce ? undefined : { opacity: 0, y: -8 }}>
          <Sparkles size={15} aria-hidden className="sf-update-icon" />
          <span className="sf-update-text">
            {status ?? <>SentFinder <strong>{info.version}</strong> is available <small>(you have {info.current_version})</small></>}
          </span>
          {busy ? (
            <span className="sf-update-bar" aria-hidden><i style={{ width: `${pct ?? (progress?.phase === "downloading" || !progress ? 15 : 100)}%` }} /></span>
          ) : (
            <span className="sf-update-actions">
              <button type="button" className="sf-btn sf-update-small" onClick={() => setShowNotes(true)}>What&apos;s new</button>
              <button type="button" className="sf-btn sf-primary sf-update-small" onClick={() => void update()}><Download size={13} aria-hidden /> Update &amp; restart</button>
              <button type="button" className="sf-btn sf-icon sf-update-small" aria-label="Remind me later" title="Remind me later" onClick={later}><X size={14} aria-hidden /></button>
            </span>
          )}
        </motion.div>
      </AnimatePresence>
      <Modal open={showNotes} onClose={() => setShowNotes(false)} title={`What's new in SentFinder ${info.version}`}>
        <NotesView notes={info.notes} />
        <div className="sf-update-modal-actions">
          <button type="button" className="sf-btn" onClick={() => setShowNotes(false)}>Not now</button>
          <button type="button" className="sf-btn sf-primary" onClick={() => void update()}><Download size={14} aria-hidden /> Update &amp; restart</button>
        </div>
        <p className="sf-update-fine">Downloads, verifies the signature, installs and reopens SentFinder. Agents and sync stop for a few seconds and resume after the restart.</p>
      </Modal>
    </>
  );
}
