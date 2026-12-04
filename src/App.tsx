import { useEffect, useState } from "react";
import * as api from "./lib/api";
import { isTauri } from "./lib/api";
import type { FeedEvent, WorkspaceState, WorkspaceSummary } from "./lib/types";
import { applyTheme, loadTheme, type ThemeName } from "./lib/theme";
import { WelcomeScreen } from "./components/WelcomeScreen";
import { Sidebar } from "./components/Sidebar";
import { Header } from "./components/Header";
import { Feed } from "./components/Feed";
import { Composer } from "./components/Composer";
import { LilFinderCatchUp } from "./components/LilFinderCatchUp";
import { LilFinderBuddy } from "./components/LilFinderBuddy";
import { RulesEditor } from "./components/RulesEditor";
import { PipelineBuilder } from "./components/PipelineBuilder";
import { QuickDrop } from "./components/QuickDrop";

const LAST = "sf.lastWorkspace";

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
  return isQuickDropWindow() ? <QuickDrop /> : <MainApp />;
}

function MainApp() {
  const [theme, setTheme] = useState<ThemeName>(() => loadTheme());
  const [workspaces, setWorkspaces] = useState<WorkspaceSummary[]>([]);
  const [state, setState] = useState<WorkspaceState | null>(null);
  const [events, setEvents] = useState<FeedEvent[]>([]);
  const [showCatchUp, setShowCatchUp] = useState(true);
  const [buddyBounce, setBuddyBounce] = useState(false);
  const [rulesOpen, setRulesOpen] = useState(false);
  const [pipesOpen, setPipesOpen] = useState(false);
  const [highlight, setHighlight] = useState<string | null>(null);

  useEffect(() => {
    applyTheme(theme);
  }, [theme]);

  useEffect(() => {
    if (!isTauri()) return;
    let unsubs: Array<() => void> = [];
    (async () => {
      try {
        const list = await api.listWorkspaces();
        setWorkspaces(list);
        const last = localStorage.getItem(LAST);
        const id = last && list.some((w) => w.id === last) ? last : list[0]?.id;
        if (id) await open(id);
      } catch {
        /* empty */
      }
      unsubs.push(
        await api.listenFeed((p) => {
          setEvents((prev) => (prev.some((e) => e.id === p.event.id) ? prev : [...prev, p.event]));
        }),
      );
      unsubs.push(
        await api.listenState(async (p) => {
          const s = await api.getWorkspaceState(p.workspace_id);
          setState(s);
        }),
      );
      unsubs.push(
        await api.listenPeers((p) => {
          setState((cur) => (cur && cur.summary.id === p.workspace_id ? { ...cur, peers: p.devices } : cur));
        }),
      );
      unsubs.push(
        await api.listenApproval(async (p) => {
          await api.notifyApproval("Approval needed", p.approval.action.description);
        }),
      );
    })();
    return () => unsubs.forEach((u) => u());
  }, []);

  async function open(id: string) {
    const s = await api.openWorkspace(id);
    setState(s);
    localStorage.setItem(LAST, id);
    const feed = await api.readFeed(id);
    setEvents(feed);
    setShowCatchUp(true);
  }

  if (!isTauri() && !state) {
    return <WelcomeScreen onOpened={(id) => void open(id)} />;
  }

  if (!state) {
    return <WelcomeScreen onOpened={(id) => void open(id)} />;
  }

  return (
    <div className="flex h-full">
      <Sidebar state={state} workspaces={workspaces} onSwitch={(id) => void open(id)} />
      <div className="flex min-w-0 flex-1 flex-col">
        <Header
          state={state}
          theme={theme}
          setTheme={setTheme}
          onOpenRules={() => setRulesOpen(true)}
          onOpenPipelines={() => setPipesOpen(true)}
        />
        {showCatchUp ? (
          <div className="flex-1 overflow-auto p-6">
            <LilFinderCatchUp
              workspaceId={state.summary.id}
              onDock={() => {
                setShowCatchUp(false);
                setBuddyBounce(true);
                setTimeout(() => setBuddyBounce(false), 700);
              }}
              onScrollToEvent={(id) => {
                setShowCatchUp(false);
                setHighlight(id);
                requestAnimationFrame(() => document.getElementById(`event-${id}`)?.scrollIntoView({ behavior: "smooth" }));
              }}
            />
          </div>
        ) : (
          <Feed events={events} state={state} highlightId={highlight} />
        )}
        <Composer
          workspaceId={state.summary.id}
          agents={state.workspace.agents.map((a) => a.handle)}
          quickRouting={state.workspace.security.quick_routing}
        />
      </div>
      {!showCatchUp && (
        <LilFinderBuddy
          bounce={buddyBounce}
          onClick={() => {
            setShowCatchUp(true);
          }}
        />
      )}
      {rulesOpen && (
        <RulesEditor workspaceId={state.summary.id} rules={state.rules} onClose={() => setRulesOpen(false)} />
      )}
      {pipesOpen && (
        <PipelineBuilder
          workspaceId={state.summary.id}
          pipelines={state.pipelines}
          onClose={() => setPipesOpen(false)}
        />
      )}
    </div>
  );
}
