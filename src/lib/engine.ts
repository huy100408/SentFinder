import { invoke } from "@tauri-apps/api/core";
import type { ControlRequest } from "./types";

export const STEER_MAX = 2000;
export type SteerRequest = Omit<ControlRequest, "action"> & { action: "steer"; text: string };
export interface HandoffRule { agent: string; to: string; after_secs: number }
export interface RunUsage {
  input: number; output: number; cache_read: number; cache_write: number; reported_cost_usd: number | null;
}
export interface RunMetrics {
  model?: string | null;
  usage?: RunUsage | null;
  cost_usd?: number | null;
  cost_estimated?: boolean;
  session_id?: string | null;
  first_reply_ms?: number | null;
  steered?: number;
  handed_off_to?: string | null;
  quota_switches?: number;
}

export function steerAgent(workspaceId: string, agent: string, text: string): Promise<SteerRequest> {
  return invoke("steer_agent", { workspaceId, agent, text });
}

export function handoffTask(workspaceId: string, agent: string, to: string, note?: string): Promise<void> {
  return invoke("handoff_task", { workspaceId, agent, to, note: note || null });
}

export function getHandoff(workspaceId: string): Promise<HandoffRule[]> {
  return invoke("get_handoff", { workspaceId });
}

export function setHandoff(workspaceId: string, rules: HandoffRule[], localAgent?: string): Promise<void> {
  return invoke("set_handoff", { workspaceId, rules, localAgent: localAgent ?? null });
}
