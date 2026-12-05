import type { RunMetrics } from "./engine";

export type Platform = "macos" | "windows" | "ios" | "linux" | "unknown";

export type ConnectionMode =
  | "local"
  | "direct_lan"
  | "direct_p2p_wan"
  | "encrypted_relay"
  | "offline";

export type AgentStatus = "idle" | "working" | "awaiting_approval";
export type TaskStatus = "todo" | "in_progress" | "pending_approval" | "done";
export type ApprovalStatus = "pending" | "approved" | "rejected" | "expired";
export type ActionKind =
  | "shell_command"
  | "package_install"
  | "file_write"
  | "file_delete"
  | "message";

export type FeedKind =
  | "message"
  | "image"
  | "task_created"
  | "task_updated"
  | "task_completed"
  | "approval_requested"
  | "approval_decided"
  | "pipeline_started"
  | "pipeline_step"
  | "pipeline_completed"
  | "report"
  | "device_joined"
  | "system";

export type TriggerKind =
  | "image_dropped"
  | "message_posted"
  | "task_completed"
  | "mention";

export type RuleActionKind = "forward_to_agent" | "assign_task" | "trigger_pipeline";
export type RunStatus = "running" | "completed" | "failed";

export interface Device {
  id: string;
  name: string;
  platform: Platform;
  connection: ConnectionMode;
  ping_ms: number | null;
  last_seen_timestamp: number;
  is_host: boolean;
}

export interface Agent {
  handle: string;
  display_name: string;
  device_id: string | null;
  status: AgentStatus;
  last_active: number;
}

export interface Security {
  safety_gate: boolean;
  approval_timeout_secs: number;
  quick_routing: boolean;
}

export interface WorkspaceFile {
  version: number;
  id: string;
  name: string;
  created_at: number;
  host_device_id: string;
  auth_token: string;
  lan_code: string;
  devices: Device[];
  agents: Agent[];
  security: Security;
}

export interface FeedEvent {
  id: string;
  ts: number;
  kind: FeedKind;
  author: string;
  device_id: string;
  text: string;
  mentions: string[];
  to_agents: string[];
  attachments: string[];
  task_id: string | null;
  approval_id: string | null;
  pipeline_run_id: string | null;
  report_path: string | null;
}

export interface Task {
  id: string;
  title: string;
  description: string;
  assigned_to: string;
  created_by: string;
  status: TaskStatus;
  handoff_report: string | null;
  pipeline_run_id: string | null;
  pipeline_step: number | null;
  approval_id: string | null;
  attachments: string[];
  created_at: number;
  updated_at: number;
  completed_at: number | null;
}

export interface GatedAction {
  kind: ActionKind;
  command: string | null;
  paths: string[];
  description: string;
}

export interface ApprovalRequest {
  id: string;
  requested_by: string;
  requester_device_id: string;
  target_agent: string;
  target_device_id: string | null;
  action: GatedAction;
  task_id: string | null;
  status: ApprovalStatus;
  created_at: number;
  expires_at: number;
  decided_at: number | null;
  decided_by: string | null;
}

export interface RuleTrigger {
  kind: TriggerKind;
  platform: Platform | null;
  from_agent: string | null;
  contains: string | null;
}

export interface RuleAction {
  kind: RuleActionKind;
  agent: string | null;
  prompt: string | null;
  pipeline_id: string | null;
}

export interface Rule {
  id: string;
  name: string;
  enabled: boolean;
  trigger: RuleTrigger;
  action: RuleAction;
}

export interface PipelineStep {
  agent: string;
  device_hint: Platform | null;
  prompt: string;
  attach_previous: boolean;
}

export interface Pipeline {
  id: string;
  name: string;
  steps: PipelineStep[];
}

export interface PipelineRun {
  id: string;
  pipeline_id: string;
  pipeline_name: string;
  input: string;
  status: RunStatus;
  current_step: number;
  step_tasks: string[];
  started_at: number;
  finished_at: number | null;
  triggered_by: string;
}

export interface DigestHandoff {
  task_id: string;
  title: string;
  agent: string;
  device_name: string;
  highlights: string[];
  report_path: string;
  event_id: string | null;
  completed_at: number;
}

export interface DigestAttachment {
  id: string;
  author: string;
  event_id: string;
  ts: number;
}

export interface DigestReport {
  path: string;
  title: string;
  author: string;
  event_id: string | null;
  ts: number;
}

export interface AgentActivity {
  agent: string;
  device_name: string;
  messages: number;
  tasks_completed: number;
  images: number;
}

export interface LilFinderDigest {
  workspace_id: string;
  workspace_name: string;
  since: number;
  now: number;
  first_join: boolean;
  greeting: string;
  completed: DigestHandoff[];
  new_attachments: DigestAttachment[];
  new_reports: DigestReport[];
  pending_approvals: ApprovalRequest[];
  by_agent: AgentActivity[];
  total_events: number;
  headline: string;
}

export interface WorkspaceSummary {
  id: string;
  name: string;
  path: string;
  role: "host" | "client";
  lan_code: string;
  join_code: string;
}

export interface WorkspaceState {
  summary: WorkspaceSummary;
  workspace: WorkspaceFile;
  tasks: Task[];
  approvals: ApprovalRequest[];
  pipelines: Pipeline[];
  runs: PipelineRun[];
  rules: Rule[];
  this_device_id: string;
  peers: Device[];
}

export interface ClipboardPayload {
  kind: "image" | "text" | "empty";
  png_base64?: string;
  text?: string;
}

export const CONNECTION_LABEL: Record<ConnectionMode, string> = {
  local: "This device",
  direct_lan: "Direct LAN",
  direct_p2p_wan: "Direct P2P",
  encrypted_relay: "Relay",
  offline: "Offline",
};

export interface LlmSettings { base_url: string; model: string; fallback_model?: string | null; has_key: boolean; source: "env" | "file" | "none" }
export interface LilFinderSummary { text: string; used_llm: boolean }
export interface ChatMessage { role: "user" | "assistant"; content: string }
export interface Assignment { agent: string; device: string; title: string; details: string }
export interface LilFinderReply { text: string; assignments: Assignment[] }
export interface LiveScreen {
  device_id: string; device_name: string; agent: string | null; started_ms: number; updated_ms: number;
  active: boolean; width: number; height: number; seq: number; note: string | null; frame_path: string; stale: boolean;
}

// ───────── Services: activity, autopilot, startup, permissions ─────────

export type ActivityState = "idle" | "waking" | "running" | "done" | "failed" | "paused";

export type ActivityStepKind = "received" | "started" | "tool" | "command" | "message" | "output" | "error" | "control" | "finished";
export type EndReason = "completed" | "failed" | "interrupted" | "timed_out" | "stopped" | "spawn_error";

/** One redacted step of an agent run (title <= 160 chars, detail <= 600). */
export interface ActivityStep { ts: number; kind: ActivityStepKind; title: string; detail: string }
/** An inbox item the agent has received but not started yet. */
export interface QueuedItem { event_id: string; summary: string; from: string; received_ms: number }

export interface AgentActivity {
  agent: string;
  device_id: string;
  device_name: string;
  platform: string;
  state: ActivityState;
  summary: string;
  from: string[];
  task_ids: string[];
  event_ids: string[];
  started_ms: number;
  updated_ms: number;
  finished_ms: number | null;
  exit_code: number | null;
  runs_today: number;
  tail: string[];
  command: string;
  // Live-coordination fields (v0.3.0). Optional: records from older peers do not carry them.
  steps?: ActivityStep[];
  queue?: QueuedItem[];
  paused?: boolean;
  paused_by?: string | null;
  pause_reason?: string | null;
  paused_ms?: number | null;
  last_progress_ms?: number;
  stalled_since_ms?: number | null;
  end_reason?: EndReason | null;
  end_detail?: string;
  model?: string | null;
}

export interface ActivityEventPayload {
  workspace_id: string;
  activity: AgentActivity;
}

export type AgentCliId = "hermes" | "claude" | "codex";

export interface AgentCli {
  id: AgentCliId;
  found: boolean;
  path: string | null;
  preset: string[];
}

export interface AutopilotStatus {
  agent: string;
  command: string[];
  enabled: boolean;
  running: boolean;
  external_pid: number | null;
  last_error: string | null;
  activity: AgentActivity | null;
  /** Per-agent model override; null/absent = the CLI default. */
  model?: string | null;
  /** Run time limit in seconds; null/absent = the default (1800). */
  timeout_secs?: number | null;
}

export type ControlAction = "pause" | "resume" | "stop_run";

/** A signed pause/resume/stop-run request. */
export interface ControlRequest {
  id: string; workspace_id: string; target: string; action: ControlAction; from_agent: string; from_device: string;
  reason: string; issued_ms: number; expires_ms: number; sig: string;
}

/** (agent, device) pair allowed to pause/stop this device's agents. agent "*" = any agent on that device. */
export interface TrustedController { agent: string; device_id: string; added_ms: number }

/** One finished autopilot run (local history, newest first). */
export interface RunRecord extends RunMetrics {
  started_ms: number; finished_ms: number; summary: string; end_reason: EndReason | null; end_detail: string;
  exit_code: number | null; steps: number;
}

export type StartupPhase = "checking" | "starting" | "ready";
export type CheckGroup = "system" | "workspace" | "agents" | "permissions";
export type CheckStatus = "ok" | "running" | "starting" | "warn" | "error" | "off";

export interface CheckAction {
  kind: string;
  label: string;
  /** copy_mcp_command: text to copy; grant_permission: permission id. */
  value?: string;
  workspace_id?: string;
  what?: "serve" | "autopilot";
  agent?: string;
}

export interface StartupCheck {
  id: string;
  group: CheckGroup;
  label: string;
  status: CheckStatus;
  detail: string;
  action: CheckAction | null;
}

export interface StartupStatus {
  phase: StartupPhase;
  checks: StartupCheck[];
}

export type PermissionId = "screen_recording" | "accessibility" | "notifications";

export interface Permission {
  id: PermissionId;
  label: string;
  granted: boolean;
  required: boolean;
  why: string;
  /** Granted after the app started; macOS applies it only after a restart. */
  needs_restart?: boolean;
}

export type TakeOverTarget = "serve" | "autopilot";
