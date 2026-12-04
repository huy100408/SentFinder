import { useEffect, useRef, useState } from "react";
import { motion } from "motion/react";
import { Maximize2, Monitor, Radio, Square, X } from "lucide-react";
import * as api from "../lib/api";
import type { LiveScreen } from "../lib/types";
import { Modal } from "./Modal";

type Frame = LiveScreen & { src?: string };

export function LiveScreens({ workspaceId, deviceId, onClose, notify }: { workspaceId: string; deviceId: string; onClose: () => void; notify: (text: string) => void }) {
  const [frames, setFrames] = useState<Frame[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState("");
  const [shareError, setShareError] = useState("");
  const [brokenFrames, setBrokenFrames] = useState<Record<string, string>>({});
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState("");
  const [expanded, setExpanded] = useState<{ id: string; open: boolean } | null>(null);
  const refresh = useRef<() => void>(() => {});
  useEffect(() => {
    if (!api.isTauri()) return;
    let dead = false, pending = false, queued = false;
    const cleanups: api.Unlisten[] = [];
    const urls = new Map<string, string>();
    async function load() {
      if (dead) return;
      if (pending) { queued = true; return; }
      pending = true;
      try {
        const list = await api.listLiveScreens(workspaceId);
        const next = await Promise.all(list.map(async (screen) => {
          if (!screen.frame_path) return screen;
          try {
            const url = urls.get(screen.frame_path) ?? await api.convertFileSrc(screen.frame_path);
            urls.set(screen.frame_path, url);
            return { ...screen, src: `${url}?v=${screen.seq}` };
          } catch { return screen; }
        }));
        if (!dead) { setFrames(next); setError(""); }
      } catch { if (!dead) setError("Live screens are unavailable. Retrying while this panel is open."); }
      finally { pending = false; if (!dead) setLoading(false); if (queued) { queued = false; void load(); } }
    }
    const run = () => { if (!document.hidden) void load(); };
    refresh.current = run;
    const onEvent = (e: { workspace_id: string }) => { if (e.workspace_id === workspaceId) run(); };
    for (const subscribe of [api.listenLive, api.listenState]) {
      void subscribe(onEvent).then((fn) => { if (dead) fn(); else cleanups.push(fn); }).catch(() => {});
    }
    const timer = setInterval(run, 1500);
    document.addEventListener("visibilitychange", run);
    void load();
    return () => { dead = true; clearInterval(timer); cleanups.forEach((fn) => fn()); document.removeEventListener("visibilitychange", run); };
  }, [workspaceId]);

  const sharing = Boolean(frames.find((f) => f.device_id === deviceId && f.active));
  const current = frames.find((f) => f.device_id === expanded?.id);
  async function toggle() {
    setBusy(true); setShareError("");
    try {
      if (sharing) await api.stopLiveShare(workspaceId);
      else await api.startLiveShare(workspaceId, 1500, note.trim() || undefined);
      const native = await api.listLiveScreens(workspaceId);
      const stillSharing = native.some((frame) => frame.device_id === deviceId && frame.active);
      if (stillSharing === sharing) {
        setShareError(sharing ? "This screen is still shared. If it was started in a terminal or by an agent, stop it there." : "Screen sharing did not start.");
      } else notify(sharing ? "Screen sharing stopped." : "Sharing this device’s screen.");
    } catch (e) { setShareError(String(e)); }
    finally { refresh.current(); setBusy(false); }
  }
  return <><motion.aside className="fd-live" aria-label="Live screens" initial={{ opacity: 0, x: 20 }} animate={{ opacity: 1, x: 0 }} exit={{ opacity: 0, x: 14 }} transition={{ type: "spring", stiffness: 380, damping: 32 }}>
    <header className="fd-live-head">
      <div><h2>Live screens</h2><p>Screen snapshots from the crew</p></div>
      <button type="button" className="fd-icon-btn" aria-label="Close Live screens" onClick={onClose}><X size={17} /></button>
    </header>
    <div className="fd-live-scroll"><div className="fd-live-inner">
      {!api.isTauri() ? <p className="fd-note">Open the desktop app to view live screens.</p> : <>
        {loading && <p role="status" className="fd-note">Checking for live screens…</p>}
        {!loading && !frames.length && <div className="fd-live-empty"><div className="fd-empty-icon" aria-hidden><Monitor size={20} /></div><div><strong>No live screens</strong><p>Share this device or ask a teammate to start sharing.</p></div></div>}
        {frames.map((frame) => {
          const showFrame = frame.src && brokenFrames[frame.device_id] !== frame.src;
          const live = frame.active && !frame.stale;
          return <motion.article layout key={frame.device_id} className="fd-live-tile" data-live={live} data-stale={frame.active && frame.stale} data-ended={!frame.active}>
            <button type="button" className="fd-live-thumb" onClick={() => setExpanded({ id: frame.device_id, open: true })} aria-label={`Enlarge ${frame.device_name} screen`} disabled={!showFrame}>
              {showFrame ? <img src={frame.src} alt={`${frame.device_name} screen`} onError={() => setBrokenFrames((prev) => ({ ...prev, [frame.device_id]: frame.src! }))} /> : <span className="fd-live-unavailable"><Monitor size={24} aria-hidden /> Frame unavailable</span>}
              {showFrame && <span className="fd-live-zoom"><Maximize2 size={15} aria-hidden /></span>}
            </button>
            <div className="fd-live-meta">
              <div><h3>{frame.device_name}</h3>{frame.agent && <p>@{frame.agent.replace(/^@/, "")}</p>}</div>
              <span className="fd-live-badge" data-live={live}>{live ? <><i className="fd-live-dot" aria-hidden /> LIVE</> : frame.active ? "Stale" : "Ended"}</span>
            </div>
            {frame.note && <p className="fd-live-note">{frame.note}</p>}
          </motion.article>;
        })}
      </>}
      {error && <p role="alert" className="fd-error">{error}</p>}
    </div></div>
    <div className="fd-live-controls">
      {shareError && <p role="alert" className="fd-error">{shareError}</p>}
      {!sharing && <input className="fd-input" aria-label="Share note" value={note} onChange={(e) => setNote(e.target.value)} placeholder="Add a note (optional)" />}
      <motion.button type="button" whileTap={{ scale: 0.97 }} className="fd-primary" disabled={!api.isTauri() || loading || busy} onClick={toggle}>{sharing ? <Square size={14} aria-hidden /> : <Radio size={15} aria-hidden />}{busy ? "Working…" : sharing ? "Stop sharing this device" : "Share this device"}</motion.button>
    </div>
  </motion.aside>
  <Modal open={Boolean(expanded?.open)} wide title={current?.device_name ?? "Live screen"} onClose={() => setExpanded((e) => (e ? { ...e, open: false } : e))}>
    {current?.src ? <img className="fd-lightbox-img" src={current.src} alt={`${current.device_name} screen`} /> : <p className="fd-note">Frame no longer available.</p>}
  </Modal></>;
}
