import { useEffect, useRef, useState } from "react";
import { AnimatePresence, motion } from "motion/react";
import { Maximize2, Monitor, Radio, Square } from "lucide-react";
import * as api from "../lib/api";
import type { LiveScreen } from "../lib/types";
import { EmptyState, Modal, SurfaceHeader } from "./Surfaces";

type Frame = LiveScreen & { src?: string };

export function LiveScreens({ workspaceId, deviceId, onClose, notify }: { workspaceId: string; deviceId: string; onClose: () => void; notify: (text: string) => void }) {
  const [frames, setFrames] = useState<Frame[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState("");
  const [shareError, setShareError] = useState("");
  const [brokenFrames, setBrokenFrames] = useState<Record<string, string>>({});
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState("");
  const [expanded, setExpanded] = useState<string | null>(null);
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
  const current = frames.find((f) => f.device_id === expanded);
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
  return <motion.aside className="sf-drawer" aria-label="Live screens" initial={{ opacity: 0, x: 20 }} animate={{ opacity: 1, x: 0 }} exit={{ opacity: 0, x: 14 }}>
    <SurfaceHeader title="Live screens" subtitle="Screen snapshots from the crew" onClose={onClose} />
    <div className="sf-drawer-scroll"><div className="sf-drawer-inner">
      {!api.isTauri() ? <p className="sf-note">Open the desktop app to view live screens.</p> : <>
        {loading && <p role="status" className="sf-note">Checking for live screens…</p>}
        {!loading && !frames.length && <EmptyState icon={<Monitor size={17} />} title="No live screens" hint="Share this device or ask a teammate to start sharing." />}
        {frames.map((frame) => {
          const showFrame = frame.src && brokenFrames[frame.device_id] !== frame.src;
          return <motion.article layout key={frame.device_id} className="sf-live-tile">
          <button className="sf-live-thumb" onClick={() => setExpanded(frame.device_id)} aria-label={`Enlarge ${frame.device_name} screen`} disabled={!showFrame}>
            {showFrame ? <img src={frame.src} alt={`${frame.device_name} screen`} onError={() => setBrokenFrames((prev) => ({ ...prev, [frame.device_id]: frame.src! }))} /> : <span className="sf-frame-unavailable"><Monitor size={24} /> Frame unavailable</span>}{showFrame && <span><Maximize2 size={15} /></span>}
          </button>
          <div className="sf-live-meta"><div><h3>{frame.device_name}</h3>{frame.agent && <p>@{frame.agent.replace(/^@/, "")}</p>}</div>
            <span className="sf-live-badge" data-live={frame.active && !frame.stale}>{frame.active && !frame.stale ? <><i className="sf-presence" /> LIVE</> : frame.active ? "Stale" : "Ended"}</span>
          </div>
          {frame.note && <p className="sf-live-note">{frame.note}</p>}
        </motion.article>; })}
      </>}
      {error && <p role="alert" className="sf-error">{error}</p>}
    </div></div>
    <div className="sf-live-controls">
      {shareError && <p role="alert" className="sf-error">{shareError}</p>}
      {!sharing && <input className="sf-input" aria-label="Share note" value={note} onChange={(e) => setNote(e.target.value)} placeholder="Add a note (optional)" />}
      <button className="sf-btn sf-primary" disabled={!api.isTauri() || loading || busy} onClick={toggle}>{sharing ? <Square size={14} /> : <Radio size={15} />}{busy ? "Working…" : sharing ? "Stop sharing this device" : "Share this device"}</button>
    </div>
    <AnimatePresence>{expanded && <Modal wide title={current?.device_name ?? "Live screen"} onClose={() => setExpanded(null)}>{current?.src ? <img className="sf-expanded-frame" src={current.src} alt={`${current.device_name} screen`} /> : <p className="sf-note">Frame no longer available.</p>}</Modal>}</AnimatePresence>
  </motion.aside>;
}
