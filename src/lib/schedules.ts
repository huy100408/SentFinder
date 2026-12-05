import { invoke } from "@tauri-apps/api/core";

export interface Schedule {
  id: string;
  name: string;
  cron: string;
  to: string[];
  text: string;
  kind: "message" | "task";
  enabled: boolean;
  created_by: string;
  created_ms: number;
  emitter_device_id: string;
}

export interface ScheduleView extends Schedule {
  description: string;
  valid: boolean;
  next_runs_ms: number[];
  last_run_ms: number | null;
  approved_here: boolean;
  can_approve_here: boolean;
  emitter_name: string;
}

export interface CronPreview {
  ok: boolean;
  error: string | null;
  description: string;
  runs_ms: number[];
}

export const listSchedules = (workspaceId: string) => invoke<ScheduleView[]>("list_schedules", { workspaceId });
export const saveSchedule = (workspaceId: string, schedule: Schedule) => invoke<Schedule>("save_schedule", { workspaceId, schedule });
export const approveSchedule = (workspaceId: string, schedule: Schedule) => invoke<Schedule>("approve_schedule", { workspaceId, schedule });
export const deleteSchedule = (workspaceId: string, scheduleId: string) => invoke<void>("delete_schedule", { workspaceId, scheduleId });
export const runScheduleNow = (workspaceId: string, scheduleId: string) => invoke<string[]>("run_schedule_now", { workspaceId, scheduleId });
export const nextRuns = (cron: string, count: number) => invoke<CronPreview>("next_runs", { cron, count });

export function scheduleConfig({ id, name, cron, to, text, kind, enabled, created_by, created_ms, emitter_device_id }: Schedule): Schedule {
  return { id, name, cron, to, text, kind, enabled, created_by, created_ms, emitter_device_id };
}
