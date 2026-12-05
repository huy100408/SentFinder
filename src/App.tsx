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
import { LilFinderDock } from "./components/LilFinderBuddy";
import { UpdateBanner } from "./components/UpdateBanner";
import { StartupScreen } from "./components/StartupScreen";
import { ActivityPanel, ActivityStrip } from "./components/ActivityPanel";
import { AppSettings } from "./components/AppSettings";
import { AutopilotSettings } from "./components/AutopilotSettings";
import { isActive, normalizeHandle, presetFor, useActivity, useAutopilots } from "./lib/services";
import { Composer } from "./components/Composer";

import { RulesEditor } from "./components/RulesEditor";
import { CrewHub } from "./components/CrewHub";
import { Schedules } from "./components/Schedules";
import { PipelineBuilder } from "./components/PipelineBuilder";
import { QuickDrop } from "./components/QuickDrop";
import { DeviceDrop } from "./components/DeviceDrop";
import { NotificationApprovalListener } from "./components/ApprovalNotifications";
import { isMobileUi } from "./mobile/platform";
import { VoiceSummaryPlayer } from "./components/VoiceSummaryPlayer";

const Companion = lazy(() => import("./mobile/Companion").then(mod => ({ default: mod.Companion })));
const Feed = lazy(() => import("./components/Feed").then((mod) => ({ default: mod.Feed })));
const Statistics = lazy(() => import("./components/Statistics").then((mod) => ({ default: mod.Statistics })));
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
  const companion = import.meta.env.VITE_SENTFINDER_IOS === "1" || import.meta.env.TAURI_ENV_PLATFORM === "ios"
    || (!api.isTauri() && isMobileUi());
  return <MotionConfig reducedMotion="user" transition={{ duration: 0.22, ease: [0.22, 1, 0.36, 1] }}>
    {isQuickDropWindow() ? <QuickDrop /> : companion
      ? <Suspense fallback={<p role="status">Loading SentFinder…</p>}><Companion /></Suspense>
      : <><MainApp /><NotificationApprovalListener /></>}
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
  const [finderTab, setFinderTab] = useState<"chat" | "catchup">("catchup");
  const [highlight, setHighlight] = useState<string | null>(null);
  const [toast, setToast] = useState<{ text: string; kind: "ok" | "error" } | null>(null);
  const [thinking, setThinking] = useState(false);
  const [booted, setBooted] = useState(false);
  const [autopilotOpen, setAutopilotOpen] = useState<{ prefill: string | null } | null>(null);
  const workspaceId = state?.summary.id ?? "";
  const activity = useActivity(workspaceId);
  const pilots = useAutopilots(workspaceId);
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

  const toggleAutopilot = async (handle: string, enabled: boolean) => {
    const wid = active.current;
    if (!wid) return;
    const key = normalizeHandle(handle);
    const existing = pilots.autopilots.find((a) => normalizeHandle(a.agent) === key);
    const cli = presetFor(handle, pilots.clis);
    if (existing?.external_pid != null) { setAutopilotOpen({ prefill: handle }); notify(`@${key} is already running outside SentFinder.`); return; }
    const command = existing?.command.length ? existing.command : (cli?.found ? cli.preset : null);
    if (!command) { setAutopilotOpen({ prefill: handle }); notify(`Pick a command for @${key} to turn autopilot on.`); return; }
    try {
      await api.setAutopilot(wid, existing?.agent ?? key, command, enabled);
      await pilots.refresh();
      notify(`@${key} autopilot ${enabled ? "on" : "off"}.`);
    } catch { notify("Could not change autopilot.", "error"); }
  };

  if (!booted) return <StartupScreen onDone={() => setBooted(true)} />;
  if (!state) return <WelcomeScreen onOpened={added} loading={loading} error={error} />;
  const id = state.summary.id;
  const events = byWorkspace[id] ?? [];
  const devices = [...new Map([...state.workspace.devices, ...state.peers].map((d) => [d.id, d])).values()];
  const setWorkspace = (workspace: WorkspaceFile) => setState((s) => s?.summary.id === id ? { ...s, workspace } : s);
  const toggle = (p: Panel) => setPanel((current) => current === p ? null : p);

  return <div className="sf-shell">
    <Sidebar state={state} workspaces={workspaces} unread={unread} onSwitch={switchTo} onAdded={added}
      activity={activity} autopilots={pilots.autopilots} onToggleAutopilot={toggleAutopilot} onOpenAutopilot={() => setAutopilotOpen({ prefill: null })} onOpenActivity={() => setPanel("activity")} />
    <main className="sf-main">
      <Header state={state} theme={theme} setTheme={setTheme} panel={panel} onPanel={toggle} onSecurity={setWorkspace} onError={notify} thinking={thinking} activeAgents={activity.filter(isActive).length} />
      <UpdateBanner notify={notify} />
      <div className="sf-main-content">
        {panel === "statistics" && <Suspense fallback={<div className="sf-feed-loading" role="status">Opening statistics…</div>}>
          <Statistics key={`stats-${id}`} workspaceId={id} />
        </Suspense>}
        <div className="sf-channel" hidden={panel === "statistics"}>
          <div className="sf-ambient" aria-hidden><i /><i /><i /></div>
          <div className="sf-channel-bar">
            <span className="sf-channel-name"><i className="sf-dot sf-dot-ok sf-dot-pulse" aria-hidden /> Crew feed</span>
            {api.isTauri() && <DeviceDrop key={id} workspaceId={id} localDeviceId={state.this_device_id}
              devices={state.workspace.devices} agents={state.workspace.agents.map(a => a.handle)} notify={notify} />}
          </div>
          <Suspense fallback={<div className="sf-feed-loading" role="status">Opening the crew feed…</div>}>
            <Feed key={`feed-${id}`} events={events} state={state} highlightId={highlight} onOpenLive={() => setPanel("live")} onError={(msg) => notify(msg, "error")} />
          </Suspense>
          <div className="sf-composer-dock">
            <ActivityStrip activity={activity} onOpen={() => setPanel("activity")} />
            <Composer key={id} workspaceId={id} agents={state.workspace.agents.map((a) => a.handle)} agentDetails={state.workspace.agents} devices={devices}
              quickRouting={state.workspace.security.quick_routing} onSecurity={setWorkspace} onSent={(e) => { mergeEvents(id, [e]); if (active.current === id) setHighlight(null); }} />
          </div>
          <LilFinderDock key={`dock-${id}`} workspaceId={id} events={events} agents={state.workspace.agents} selfDeviceId={state.this_device_id}
            thinking={thinking} finderOpen={panel === "finder"} onOpenFinder={(tab) => { setFinderTab(tab); setPanel("finder"); }} onScrollToEvent={(eid) => setHighlight(eid)} />
        </div>
        <Suspense fallback={null}><AnimatePresence initial={false} mode="wait">
          {panel === "finder" && <LilFinderPanel key={`finder-${id}`} workspaceId={id} agents={state.workspace.agents.map((agent) => agent.handle)} onClose={() => setPanel(null)} onThinking={setThinking} notify={notify} initialTab={finderTab} />}
          {panel === "settings" && <AppSettings key={`settings-${id}`} workspaceId={id} theme={theme} setTheme={setTheme} onClose={() => setPanel(null)} openAgents={() => setAutopilotOpen({ prefill: null })} notify={notify} />}
          {panel === "activity" && <ActivityPanel key={`activity-${id}`} activity={activity} workspaceId={id} notify={notify} onClose={() => setPanel(null)} onOpenEvent={(eid) => setHighlight(eid)} />}
          {panel === "live" && <LiveScreens key={`live-${id}`} workspaceId={id} deviceId={state.this_device_id} onClose={() => setPanel(null)} notify={notify} />}
        </AnimatePresence></Suspense>
      </div>
    </main>
    <VoiceSummaryPlayer workspaces={workspaces.map((workspace) => workspace.id)} notify={notify} />
    <AutopilotSettings key={`autopilot-${id}`} open={!!autopilotOpen} onClose={() => setAutopilotOpen(null)} workspaceId={id} autopilots={pilots.autopilots} clis={pilots.clis} refresh={pilots.refresh} prefillAgent={autopilotOpen?.prefill} notify={notify} agents={state.workspace.agents} devices={devices} thisDeviceId={state.this_device_id} />
    <RulesEditor key={`rules-${id}`} workspaceId={id} rules={state.rules} open={panel === "rules"} onClose={() => setPanel(null)} />
    <Schedules key={`schedules-${id}`} workspaceId={id} agents={state.workspace.agents.map((agent) => agent.handle)} open={panel === "schedules"} onClose={() => setPanel(null)} />
    <CrewHub key={`crew-${id}`} workspaceId={id} devices={devices} open={panel === "crew"} onClose={() => setPanel(null)} />
    <PipelineBuilder key={`pipes-${id}`} workspaceId={id} pipelines={state.pipelines} open={panel === "pipelines"} onClose={() => setPanel(null)} />
    <AnimatePresence>{toast && <motion.div key="toast" className={`sf-toast ${toast.kind === "error" ? "sf-toast-error" : ""}`} role={toast.kind === "error" ? "alert" : "status"} initial={{ opacity: 0, y: 14, scale: 0.96 }} animate={{ opacity: 1, y: 0, scale: 1 }} exit={{ opacity: 0, y: 8, scale: 0.97 }} transition={{ type: "spring", stiffness: 460, damping: 30 }}>
      {toast.kind === "error" ? <CircleAlert size={16} /> : <Check size={16} />} {toast.text}
    </motion.div>}</AnimatePresence>
  </div>;
}
