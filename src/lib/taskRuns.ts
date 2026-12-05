import { invoke } from "@tauri-apps/api/core";
import type { GateResult } from "./deliveries";

export type TaskRunStatus = "waiting" | "running" | "testing" | "reviewing" | "awaiting_merge" | "merged" | "blocked" | "failed";
export interface TaskRunV1 {
  version: number; plan_id: string; task_id: string; attempt: number; base_commit: string; head_commit: string | null;
  worktree_id: string; status: TaskRunStatus; test: GateResult | null; review: GateResult | null;
}

export const taskRunGet = (workspaceId: string, planId: string, taskId: string) =>
  invoke<TaskRunV1 | null>("task_run_get", { workspaceId, planId, taskId });
export const taskPrepareWorktree = (workspaceId: string, planId: string, taskId: string, repoPath: string) =>
  invoke<TaskRunV1>("task_prepare_worktree", { workspaceId, planId, taskId, repoPath });
/** Exact argv lists (from the locally approved plan) the checks would run. */
export const taskRunPreview = (workspaceId: string, planId: string, taskId: string) =>
  invoke<string[][]>("task_run_preview", { workspaceId, planId, taskId });
/** `confirmRunLocal` must only be true after the user confirmed the exact argv list. */
export const taskRunGates = (workspaceId: string, planId: string, taskId: string, confirmRunLocal: boolean) =>
  invoke<TaskRunV1>("task_run_gates", { workspaceId, planId, taskId, confirmRunLocal });
/** The operator's verdict after reading the reviewer agent's report. */
export const taskRecordReview = (workspaceId: string, planId: string, taskId: string, subjectSha: string, passed: boolean, summary: string) =>
  invoke<TaskRunV1>("task_record_review", { workspaceId, planId, taskId, subjectSha, passed, summary });
export const taskMerge = (workspaceId: string, planId: string, taskId: string) =>
  invoke<TaskRunV1>("task_merge", { workspaceId, planId, taskId });

export const RUN_LABEL: Record<TaskRunStatus, string> = {
  waiting: "Waiting", running: "Worktree ready", testing: "Running checks", reviewing: "Awaiting review",
  awaiting_merge: "Awaiting merge", merged: "Merged", blocked: "Blocked", failed: "Failed",
};

/** Display of one argv entry, quoted only when needed. */
export const showArg = (a: string) => (a === "" || /[\s"']/.test(a) ? JSON.stringify(a) : a);
