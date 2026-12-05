import { useCallback, useEffect, useRef, useState } from "react";
import * as api from "../lib/api";
import { initialWorkspace, LAST_WORKSPACE } from "../lib/workspaces";
import type { FeedEvent, WorkspaceState, WorkspaceSummary } from "../lib/types";

/** Merge new feed events into a list: unique by id, oldest first. */
export function mergeFeed(prev: FeedEvent[], entries: FeedEvent[]): FeedEvent[] {
  const next = new Map(prev.map((e) => [e.id, e]));
  let changed = false;
  for (const e of entries) if (!next.has(e.id)) { next.set(e.id, e); changed = true; }
  return changed ? [...next.values()].sort((a, b) => a.ts - b.ts) : prev;
}

export interface MobileWorkspace {
  loading: boolean;
  error: string;
  workspaces: WorkspaceSummary[];
  state: WorkspaceState | null;
  events: FeedEvent[];
  addEvent: (event: FeedEvent) => void;
  /** Re-read workspace state and the feed from the native sync node. */
  refresh: () => Promise<void>;
  /** Make a (just joined) workspace the open one. */
  adopt: (summary: WorkspaceSummary) => Promise<void>;
  switchTo: (id: string) => Promise<void>;
}

/** The phone's single data source: workspace list, open workspace state, feed — kept live by native events. */
export function useMobileWorkspace(): MobileWorkspace {
  const [workspaces, setWorkspaces] = useState<WorkspaceSummary[]>([]);
  const [state, setState] = useState<WorkspaceState | null>(null);
  const [events, setEvents] = useState<FeedEvent[]>([]);
  const [loading, setLoading] = useState(api.isTauri());
  const [error, setError] = useState("");
  const active = useRef<string | null>(null);
  const ticket = useRef(0);
  const notified = useRef(new Set<string>());

  const loadFeed = useCallback(async (id: string) => {
    const feed = await api.readFeed(id);
    if (active.current === id) setEvents((prev) => mergeFeed(prev, feed));
  }, []);

  const open = useCallback(async (id: string) => {
    const mine = ++ticket.current;
    const next = await api.openWorkspace(id);
    if (mine !== ticket.current) return;
    active.current = id;
    setEvents([]);
    setState(next);
    try { localStorage.setItem(LAST_WORKSPACE, id); } catch { /* Storage is optional. */ }
    await loadFeed(id).catch(() => setError("Could not load the crew feed."));
  }, [loadFeed]);

  const refresh = useCallback(async () => {
    const id = active.current;
    if (!id) return;
    try {
      const [s] = await Promise.all([api.getWorkspaceState(id), loadFeed(id)]);
      if (active.current === id) setState(s);
    } catch { /* keep what we have; the next event or refresh retries */ }
  }, [loadFeed]);

  const adopt = useCallback(async (summary: WorkspaceSummary) => {
    setWorkspaces((prev) => [...prev.filter((w) => w.id !== summary.id), summary]);
    void api.listWorkspaces().then(setWorkspaces).catch(() => {});
    setError("");
    await open(summary.id);
  }, [open]);

  const switchTo = useCallback(async (id: string) => {
    if (active.current === id) { ++ticket.current; return; }
    setError("");
    try { await open(id); } catch { setError("Could not open that workspace."); }
  }, [open]);

  useEffect(() => {
    if (!api.isTauri()) return;
    let dead = false;
    const cleanups: api.Unlisten[] = [];
    const keep = (p: Promise<api.Unlisten>) => p.then((fn) => { if (dead) fn(); else cleanups.push(fn); }).catch(() => {});
    keep(api.listenFeed(({ workspace_id, event }) => {
      if (!dead && workspace_id === active.current) setEvents((prev) => mergeFeed(prev, [event]));
    }));
    keep(api.listenState(({ workspace_id }) => {
      if (dead || workspace_id !== active.current) return;
      void api.getWorkspaceState(workspace_id).then((s) => { if (!dead && active.current === workspace_id) setState(s); }).catch(() => {});
    }));
    keep(api.listenPeers(({ workspace_id, devices }) => {
      if (!dead) setState((s) => (s?.summary.id === workspace_id ? { ...s, peers: devices } : s));
    }));
    keep(api.listenApproval(({ workspace_id, approval }) => {
      if (dead) return;
      const key = `${workspace_id}/${approval.id}`;
      if (approval.status === "pending" && !notified.current.has(key)) {
        notified.current.add(key);
        // Do not put command arguments or other request details on the lock screen.
        void api.notifyApproval("SentFinder approval needed", "Open SentFinder to review the request.").catch(() => {});
      }
      if (workspace_id === active.current) void api.getWorkspaceState(workspace_id).then((s) => {
        if (!dead && workspace_id === active.current) setState(s);
      }).catch(() => {});
    }));
    void (async () => {
      try {
        const list = await api.listWorkspaces();
        if (dead) return;
        setWorkspaces(list);
        let last: string | null = null;
        try { last = localStorage.getItem(LAST_WORKSPACE); } catch { /* Storage is optional. */ }
        const first = initialWorkspace(list, last);
        if (first) await open(first);
      } catch { if (!dead) setError("Could not restore your workspace. You can join one again."); }
      finally { if (!dead) setLoading(false); }
    })();
    return () => { dead = true; ++ticket.current; cleanups.forEach((fn) => fn()); };
  }, [open]);

  // iOS freezes the web view in the background; catch up when the app comes back, and keep a slow safety poll.
  useEffect(() => {
    if (!api.isTauri()) return;
    const onVisible = () => { if (!document.hidden) void refresh(); };
    document.addEventListener("visibilitychange", onVisible);
    window.addEventListener("focus", onVisible);
    const timer = setInterval(() => { if (!document.hidden) void refresh(); }, 10_000);
    return () => { document.removeEventListener("visibilitychange", onVisible); window.removeEventListener("focus", onVisible); clearInterval(timer); };
  }, [refresh]);

  const addEvent = useCallback((event: FeedEvent) => setEvents((prev) => mergeFeed(prev, [event])), []);
  return { loading, error, workspaces, state, events, addEvent, refresh, adopt, switchTo };
}
