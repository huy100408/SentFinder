import { useCallback, useEffect, useRef, useState } from "react";
import * as api from "./api";
import type { ActivityState, AgentActivity, AgentCli, AutopilotStatus, EndReason, RunRecord } from "./types";

export const normalizeHandle = (handle: string): string => handle.replace(/^@/, "").trim().toLowerCase();

/** Agent family from a handle: `hermes-mac` → `hermes`. */
export const handleFamily = (handle: string): string => normalizeHandle(handle).split("-")[0];

export const ACTIVE_STATES: readonly ActivityState[] = ["waking", "running"];
export const isActive = (a: Pick<AgentActivity, "state">): boolean => ACTIVE_STATES.includes(a.state);

export const STATE_LABEL: Record<ActivityState, string> = {
  idle: "Idle", waking: "Waking up", running: "Working", done: "Done", failed: "Failed", paused: "Paused",
};

export function platformLabel(platform: string): string {
  if (platform === "macos") return "Mac";
  if (platform === "windows") return "Windows";
  if (platform === "linux") return "Linux";
  if (platform === "ios") return "iPhone";
  return platform || "device";
}

/** `73` → `1:13`, `3725` → `1:02:05`. Negative / NaN clamp to 0:00. */
export function formatElapsed(ms: number): string {
  const total = Math.max(0, Math.floor((Number.isFinite(ms) ? ms : 0) / 1000));
  const h = Math.floor(total / 3600), m = Math.floor((total % 3600) / 60), s = total % 60;
  const pad = (n: number) => String(n).padStart(2, "0");
  return h ? `${h}:${pad(m)}:${pad(s)}` : `${m}:${pad(s)}`;
}

/** Elapsed ms for display: live while active, frozen at finish otherwise. */
export function elapsedFor(a: AgentActivity, now: number): number {
  const end = isActive(a) ? now : (a.finished_ms ?? a.updated_ms);
  return end - a.started_ms;
}

/** Whole minutes (>= 1) since the last progress of a run that the backend flagged as stalled; null when not stalled. */
export function stalledMinutes(a: Pick<AgentActivity, "stalled_since_ms" | "last_progress_ms" | "state">, now: number): number | null {
  if (!ACTIVE_STATES.includes(a.state) || !a.stalled_since_ms) return null;
  const from = a.last_progress_ms && a.last_progress_ms > 0 ? a.last_progress_ms : a.stalled_since_ms;
  return Math.max(1, Math.floor((now - from) / 60_000));
}

export const END_REASON_LABEL: Record<EndReason, string> = {
  completed: "Completed", failed: "Failed", interrupted: "Interrupted", timed_out: "Timed out", stopped: "Stopped", spawn_error: "Could not start",
};

/** One human line for how a run ended, e.g. `Stopped — by @hermes: too slow`. */
export function endReasonText(reason: EndReason | null | undefined, detail?: string | null): string {
  if (!reason) return "";
  const d = (detail ?? "").trim();
  return d ? `${END_REASON_LABEL[reason]} — ${d}` : END_REASON_LABEL[reason];
}

/** `0:05` for sub-hour runs, `1:02:05` otherwise (same shape as the live elapsed timer). */
export const runDuration = (r: Pick<RunRecord, "started_ms" | "finished_ms">): string => formatElapsed(r.finished_ms - r.started_ms);

/** Split a command line into argv, honouring single and double quotes. */
export function parseCommand(input: string): string[] {
  const out: string[] = [];
  let cur = "", quote: string | null = null, has = false;
  for (const ch of input) {
    if (quote) { if (ch === quote) quote = null; else cur += ch; continue; }
    if (ch === '"' || ch === "'") { quote = ch; has = true; continue; }
    if (/\s/.test(ch)) { if (has || cur) { out.push(cur); cur = ""; has = false; } continue; }
    cur += ch; has = true;
  }
  if (has || cur) out.push(cur);
  return out;
}

export function formatCommand(argv: string[]): string {
  return argv.map((a) => (a === "" || /\s|"/.test(a) ? `"${a.replace(/"/g, "'")}"` : a)).join(" ");
}

/** Preset argv for an agent handle from the detected CLIs (by handle family), if any. */
export function presetFor(handle: string, clis: AgentCli[]): AgentCli | undefined {
  const family = handleFamily(handle);
  return clis.find((c) => c.id === family);
}

/** Most recent activity per agent handle (normalized). */
export function mergeActivity(prev: AgentActivity[], next: AgentActivity): AgentActivity[] {
  const key = normalizeHandle(next.agent);
  const rest = prev.filter((a) => normalizeHandle(a.agent) !== key);
  return [...rest, next].sort((a, b) => b.updated_ms - a.updated_ms);
}

/** Ticks `Date.now()` every `ms` while `enabled`. */
export function useNow(enabled: boolean, ms = 1000): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!enabled) return;
    setNow(Date.now());
    const t = setInterval(() => setNow(Date.now()), ms);
    return () => clearInterval(t);
  }, [enabled, ms]);
  return now;
}

/** Live agent activity for a workspace: initial list, `sf://activity` pushes, slow poll as a safety net. */
export function useActivity(workspaceId: string): AgentActivity[] {
  const [items, setItems] = useState<AgentActivity[]>([]);
  useEffect(() => {
    let dead = false;
    setItems([]);
    if (!workspaceId) return;
    const cleanups: api.Unlisten[] = [];
    const load = () => api.listActivity(workspaceId).then((list) => {
      if (!dead) setItems([...list].sort((a, b) => b.updated_ms - a.updated_ms));
    }).catch(() => {});
    void load();
    api.listenActivity(({ workspace_id, activity }) => {
      if (!dead && workspace_id === workspaceId) setItems((prev) => mergeActivity(prev, activity));
    }).then((fn) => { if (dead) fn(); else cleanups.push(fn); }).catch(() => {});
    const timer = api.isTauri() ? setInterval(() => { if (!document.hidden) void load(); }, 5000) : undefined;
    return () => { dead = true; if (timer) clearInterval(timer); cleanups.forEach((fn) => fn()); };
  }, [workspaceId]);
  return items;
}

export interface AutopilotsApi {
  autopilots: AutopilotStatus[];
  clis: AgentCli[];
  refresh: () => Promise<void>;
}

/** In-app autopilot configs/status for a workspace; refreshes on `sf://services`. */
export function useAutopilots(workspaceId: string): AutopilotsApi {
  const [autopilots, setAutopilots] = useState<AutopilotStatus[]>([]);
  const [clis, setClis] = useState<AgentCli[]>([]);
  const dead = useRef(false);
  const ws = useRef(workspaceId);
  ws.current = workspaceId;
  const refresh = useCallback(async () => {
    const id = ws.current;
    try {
      const list = await api.listAutopilots(id);
      if (!dead.current && ws.current === id) setAutopilots(list);
    } catch { /* keep the last known list */ }
  }, []);
  useEffect(() => {
    dead.current = false;
    const cleanups: api.Unlisten[] = [];
    setAutopilots([]);
    if (!workspaceId) return;
    void refresh();
    api.listenServices(() => { void refresh(); }).then((fn) => { if (dead.current) fn(); else cleanups.push(fn); }).catch(() => {});
    const timer = api.isTauri() ? setInterval(() => { if (!document.hidden) void refresh(); }, 6000) : undefined;
    return () => { dead.current = true; if (timer) clearInterval(timer); cleanups.forEach((fn) => fn()); };
  }, [workspaceId, refresh]);
  useEffect(() => {
    let cancelled = false;
    api.detectAgentClis().then((list) => { if (!cancelled) setClis(list); }).catch(() => {});
    return () => { cancelled = true; };
  }, []);
  return { autopilots, clis, refresh };
}
