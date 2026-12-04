import { lazy, Suspense, useCallback, useEffect, useRef, useState } from "react";
import { AnimatePresence, MotionConfig, motion } from "motion/react";
import { Check, CircleAlert } from "lucide-react";
import * as api from "./lib/api";
import type { FeedEvent, WorkspaceFile, WorkspaceState, WorkspaceSummary } from "./lib/types";
import { applyTheme, loadTheme, type ThemeName } from "./lib/theme";
import { initialWorkspace, LAST_WORKSPACE, shortcutWorkspace, workspaceUnread } from "./lib/workspaces";
import { WelcomeScreen } from "./components/WelcomeScreen";
import { Sidebar } from "./components/Sidebar";
import { Header, type Panel } from "./components/Header";
import { LilFinderBuddy } from "./components/LilFinderBuddy";
import { Composer } from "./components/Composer";
import { LilFinderCatchUp } from "./components/LilFinderCatchUp";

import { RulesEditor } from "./components/RulesEditor";
import { PipelineBuilder } from "./components/PipelineBuilder";
import { QuickDrop } from "./components/QuickDrop";

const Feed = lazy(() => import("./components/Feed").then((mod) => ({ default: mod.Feed })));
const LilFinderPanel = lazy(() => import("./components/LilFinderPanel").then((mod) => ({ default: mod.LilFinderPanel })));
const LiveScreens = lazy(() => import("./components/LiveScreens").then((mod) => ({ default: mod.LiveScreens })));

function isQuickDropWindow(): boolean {
  const params = new URLSearchParams(window.location.search);
  if (params.get("window") === "quickdrop") return true;
  // Tauri exposes the window label synchronously; robust even if the query string is dropped.
  const internals = window.__TAURI_INTERNALS__ as
    | { metadata?: { currentWindow?: { label?: string } } }
    | undefined;
  return internals?.metadata?.currentWindow?.label === "quickdrop";
}


export function App() {
  return <MotionConfig reducedMotion="user" transition={{ duration: 0.22, ease: [0.22, 1, 0.36, 1] }}>
    {isQuickDropWindow() ? <QuickDrop /> : <MainApp />}
  </MotionConfig>;
}

function MainApp() {
  const [theme, setTheme] = useState<ThemeName>(loadTheme);
  const [workspaces, setWorkspaces] = useState<WorkspaceSummary[]>([]);
  const [state, setState] = useState<WorkspaceState | null>(null);
  const [byWorkspace, setByWorkspace] = useState<Record<string, FeedEvent[]>>({});
  const [unread, setUnread] = useState<ReadonlySet<string>>(new Set());
  const [loading, setLoading] = useState(api.isTauri());
  const [error, setError] = useState("");
  const [panel, setPanel] = useState<Panel>(null);
  const [digest, setDigest] = useState(true);
  const [highlight, setHighlight] = useState<string | null>(null);
  const [toast, setToast] = useState<{ text: string; kind: "ok" | "error" } | null>(null);
  const [thinking, setThinking] = useState(false);
  const active = useRef<string | null>(null);
  const request = useRef(0);
  const refreshRequest = useRef(0);
  const toastTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const notify = useCallback((text: string, kind: "ok" | "error" = "ok") => {
    clearTimeout(toastTimer.current);
    setToast({ text, kind });
    toastTimer.current = setTimeout(() => setToast(null), 3600);
  }, []);

  useEffect(() => { applyTheme(theme); }, [theme]);
  useEffect(() => () => clearTimeout(toastTimer.current), []);

  const mergeEvents = useCallback((id: string, entries: FeedEvent[]) => {
    setByWorkspace((prev) => {
      const next = new Map((prev[id] ?? []).map((e) => [e.id, e]));
      let changed = !prev[id];
      for (const e of entries) if (!next.has(e.id)) { next.set(e.id, e); changed = true; }
      return changed ? { ...prev, [id]: [...next.values()].sort((a, b) => a.ts - b.ts) } : prev;
    });
  }, []);

  const open = useCallback(async (id: string) => {
    if (active.current === id) return;
    const ticket = ++request.current;
    const next = await api.openWorkspace(id);
    if (ticket !== request.current) return;
    ++refreshRequest.current;
    active.current = id;
    setState(next);
    setUnread((prev) => workspaceUnread(prev, id, id, "open"));
    try { localStorage.setItem(LAST_WORKSPACE, id); } catch { /* Storage is optional. */ }
    setDigest(true);
    setHighlight(null);
    setPanel(null);
    setThinking(false);
    void api.readFeed(id).then((feed) => mergeEvents(id, feed)).catch(() => notify("Could not load the crew feed.", "error"));
  }, [mergeEvents, notify]);

  const switchTo = useCallback((id: string) => { void open(id).catch(() => notify("Could not open that workspace.", "error")); }, [open, notify]);
  const added = async (summary: WorkspaceSummary) => {
    setWorkspaces((prev) => [...prev.filter((w) => w.id !== summary.id), summary]);
    void api.listWorkspaces().then(setWorkspaces).catch(() => {});
    await open(summary.id);
    setError("");
  };

  useEffect(() => {
    if (!api.isTauri()) return;
    let dead = false;
    const cleanups: api.Unlisten[] = [];
    function subscribe(promise: Promise<api.Unlisten>) {
      return promise.then((fn) => { if (dead) fn(); else cleanups.push(fn); });
    }
    const events = Promise.allSettled([
      subscribe(api.listenFeed(({ workspace_id: id, event }) => {
        if (dead) return;
        mergeEvents(id, [event]);
        const current = active.current;
        setUnread((prev) => workspaceUnread(prev, current, id, "feed"));
      })),
      subscribe(api.listenState(({ workspace_id: id }) => {
        if (dead || active.current !== id) return;
        const ticket = ++refreshRequest.current;
        void api.getWorkspaceState(id).then((s) => {
          if (!dead && ticket === refreshRequest.current && active.current === id) setState(s);
        }).catch(() => {});
      })),
      subscribe(api.listenPeers(({ workspace_id, devices }) => {
        if (!dead) setState((s) => s?.summary.id === workspace_id ? { ...s, peers: devices } : s);
      })),
      subscribe(api.listenApproval(({ approval }) => {
        if (!dead) void api.notifyApproval("Approval needed", approval.action.description).catch(() => {});
      })),
    ]);
    void (async () => {
      try {
        const [list] = await Promise.all([api.listWorkspaces(), events]);
        if (dead) return;
        setWorkspaces(list);
        let last: string | null = null;
        try { last = localStorage.getItem(LAST_WORKSPACE); } catch { /* Storage is optional. */ }
        const first = initialWorkspace(list, last);
        // The native runtime starts registered workspaces; only select the foreground one.
        if (first) await open(first);
      } catch { if (!dead) setError("Could not restore the workspace. You can still create or join one."); }
      finally { if (!dead) setLoading(false); }
    })();
    return () => { dead = true; ++request.current; cleanups.forEach((fn) => fn()); };
  }, [open, mergeEvents]);

  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      if (e.defaultPrevented || e.repeat || !active.current) return;
      const next = shortcutWorkspace(e, workspaces);
      if (next) { e.preventDefault(); switchTo(next); return; }
      if ((e.ctrlKey || e.metaKey) && !e.altKey && !e.shiftKey && e.key.toLowerCase() === "k") {
        e.preventDefault(); setPanel((p) => p === "finder" ? null : "finder");
      } else if (e.key === "Escape") setPanel(null);
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [workspaces, switchTo]);

  if (!state) return <WelcomeScreen onOpened={added} loading={loading} error={error} />;
  const id = state.summary.id;
  const events = byWorkspace[id] ?? [];
  const devices = [...new Map([...state.workspace.devices, ...state.peers].map((d) => [d.id, d])).values()];
  const setWorkspace = (workspace: WorkspaceFile) => setState((s) => s?.summary.id === id ? { ...s, workspace } : s);
  const toggle = (p: Panel) => setPanel((current) => current === p ? null : p);

  return <div className="sf-shell">
    <Sidebar state={state} workspaces={workspaces} unread={unread} onSwitch={switchTo} onAdded={added} />
    <main className="sf-main sf-ambient">
      <Header state={state} theme={theme} setTheme={setTheme} panel={panel} onPanel={toggle} onSecurity={setWorkspace} onError={notify} thinking={thinking} />
      <div className="sf-main-content">
        <div className="sf-channel">
          <div className="sf-channel-bar"><span><i className="sf-presence" /> Crew feed</span><div className="sf-channel-actions"><button className="sf-btn" aria-pressed={digest} onClick={() => { setHighlight(null); setDigest(!digest); }}>Activity digest</button><LilFinderBuddy active={panel === "finder"} thinking={thinking} onClick={() => toggle("finder")} /></div></div>
          <Suspense fallback={<div className="sf-feed-loading" role="status">Opening the crew feed…</div>}><AnimatePresence initial={false} mode="wait">
            {digest ? <motion.div key={`digest-${id}`} className="sf-digest-stage" initial={{ opacity: 0 }} animate={{ opacity: 1 }} exit={{ opacity: 0 }}>
              <LilFinderCatchUp workspaceId={id} onDock={() => setDigest(false)} onScrollToEvent={(eventId) => { setHighlight(eventId); setDigest(false); }} />
            </motion.div> : <Feed key={`feed-${id}`} events={events} state={state} highlightId={highlight} onOpenLive={() => setPanel("live")} onError={(msg) => notify(msg, "error")} />}
          </AnimatePresence></Suspense>
          <Composer key={id} workspaceId={id} agents={state.workspace.agents.map((a) => a.handle)} agentDetails={state.workspace.agents} devices={devices}
            quickRouting={state.workspace.security.quick_routing} onSecurity={setWorkspace} onSent={(e) => { mergeEvents(id, [e]); if (active.current === id) { setHighlight(null); setDigest(false); } }} />
        </div>
        <Suspense fallback={null}><AnimatePresence initial={false} mode="wait">
          {panel === "finder" && <LilFinderPanel key={`finder-${id}`} workspaceId={id} onClose={() => setPanel(null)} onThinking={setThinking} notify={notify} />}
          {panel === "live" && <LiveScreens key={`live-${id}`} workspaceId={id} deviceId={state.this_device_id} onClose={() => setPanel(null)} notify={notify} />}
        </AnimatePresence></Suspense>
      </div>
    </main>
    <AnimatePresence>
      {panel === "rules" && <RulesEditor key={id} workspaceId={id} rules={state.rules} onClose={() => setPanel(null)} />}
      {panel === "pipelines" && <PipelineBuilder key={id} workspaceId={id} pipelines={state.pipelines} onClose={() => setPanel(null)} />}
    </AnimatePresence>
    <AnimatePresence>{toast && <motion.div className={`sf-toast ${toast.kind === "error" ? "sf-error" : ""}`} role={toast.kind === "error" ? "alert" : "status"} initial={{ opacity: 0, y: 10 }} animate={{ opacity: 1, y: 0 }} exit={{ opacity: 0, y: 8 }}>
      {toast.kind === "error" ? <CircleAlert size={16} /> : <Check size={16} />} {toast.text}
    </motion.div>}</AnimatePresence>
  </div>;
}
