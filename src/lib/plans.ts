import { invoke } from '@tauri-apps/api/core';

export type PlanState = 'draft' | 'awaiting_approval' | 'approved' | 'running' | 'blocked' | 'completed' | 'cancelled';
export interface BudgetLimit { max_tokens: number | null; max_usd: number | null }
export interface PlanTask {
  id: string; title: string; objective: string;
  assigned_agent: string; assigned_device_id: string;
  depends_on: string[]; test_commands: string[];
  reviewer_agent: string; reviewer_device_id: string;
}
export interface PlanV1 {
  version: number; id: string; workspace_id: string; goal: string; revision: number; created_ms: number;
  tasks: PlanTask[]; budget: BudgetLimit; state: PlanState;
}
export interface GateRequest { id: string; action_sha256: string; expires_ms: number; purpose: string }

export const planCreate = (workspaceId: string, goal: string) => invoke<PlanV1>('plan_create', { workspaceId, goal });
export const planSave = (workspaceId: string, plan: PlanV1) => invoke<PlanV1>('plan_save', { workspaceId, plan });
export const planValidate = (plan: PlanV1) => invoke<string[]>('plan_validate', { plan });
export const planGet = (workspaceId: string, planId: string) => invoke<PlanV1>('plan_get', { workspaceId, planId });
export const planList = (workspaceId: string) => invoke<PlanV1[]>('plan_list', { workspaceId });
export const planHash = (plan: PlanV1) => invoke<string>('plan_hash', { plan });
export const planRequestApproval = (workspaceId: string, planId: string) => invoke<GateRequest>('plan_request_approval', { workspaceId, planId });
export const planApprove = (workspaceId: string, planId: string, planHashValue: string) => invoke<PlanV1>('plan_approve', { workspaceId, planId, planHash: planHashValue });
export const planStart = (workspaceId: string, planId: string) => invoke<PlanV1>('plan_start', { workspaceId, planId });

export const STATE_LABEL: Record<PlanState, string> = {
  draft: 'Draft', awaiting_approval: 'Awaiting your approval', approved: 'Approved', running: 'Running',
  blocked: 'Blocked', completed: 'Completed', cancelled: 'Cancelled',
};

/** True once the plan has started: edits are refused by the backend. */
export const isLocked = (s: PlanState) => s === 'running' || s === 'completed' || s === 'cancelled';
