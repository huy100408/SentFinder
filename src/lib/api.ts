import type {
  ActivityEventPayload, AgentActivity, AgentCli, AutopilotStatus, ControlAction, ControlRequest, Permission, PermissionId, RunRecord,
  StartupStatus, TakeOverTarget, TrustedController,
  ApprovalRequest, Assignment, ChatMessage, LilFinderReply, LilFinderSummary, LiveScreen, LlmSettings, Task,
  ClipboardPayload,
  FeedEvent,
  LilFinderDigest,
  Pipeline,
  PipelineRun,
  Rule,
  WorkspaceFile,
  WorkspaceState,
  WorkspaceSummary,
} from "./types";

declare global {
  interface Window {
    __TAURI_INTERNALS__?: unknown;
  }
}

export function isTauri(): boolean {
  return typeof window !== "undefined" && window.__TAURI_INTERNALS__ != null;
}

async function invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  const { invoke: tauriInvoke } = await import("@tauri-apps/api/core");
  return tauriInvoke<T>(cmd, args);
}

export async function listWorkspaces(): Promise<WorkspaceSummary[]> {
  return invoke("list_workspaces");
}

export async function createWorkspace(path: string, name?: string): Promise<WorkspaceSummary> {
  return invoke("create_workspace", { path, name });
}

export async function joinWorkspace(code: string, path: string): Promise<WorkspaceSummary> {
  return invoke("join_workspace", { code, path });
}

export async function openWorkspace(workspaceId: string): Promise<WorkspaceState> {
  return invoke("open_workspace", { workspaceId });
}

export async function getWorkspaceState(workspaceId: string): Promise<WorkspaceState> {
  return invoke("get_workspace_state", { workspaceId });
}

export async function readFeed(
  workspaceId: string,
  since?: number,
  limit?: number,
): Promise<FeedEvent[]> {
  return invoke("read_feed", { workspaceId, since, limit });
}

export async function postMessage(
  workspaceId: string,
  text: string,
  attachments: string[],
): Promise<FeedEvent> {
  return invoke("post_message", { workspaceId, text, attachments });
}

export async function importAttachment(workspaceId: string, path: string): Promise<string> {
  return invoke("import_attachment", { workspaceId, path });
}

export async function saveAttachmentBase64(
  workspaceId: string,
  base64: string,
  ext: string,
): Promise<string> {
  return invoke("save_attachment_base64", { workspaceId, base64, ext });
}

export async function attachmentPath(workspaceId: string, attachmentId: string): Promise<string> {
  return invoke("attachment_path", { workspaceId, attachmentId });
}

export async function readReport(workspaceId: string, relPath: string): Promise<string> {
  return invoke("read_report", { workspaceId, relPath });
}

export async function setSecurity(
  workspaceId: string,
  opts: { safetyGate?: boolean; quickRouting?: boolean },
): Promise<WorkspaceFile> {
  return invoke("set_security", {
    workspaceId,
    safetyGate: opts.safetyGate,
    quickRouting: opts.quickRouting,
  });
}

export async function decideApproval(
  workspaceId: string,
  approvalId: string,
  approve: boolean,
): Promise<ApprovalRequest> {
  return invoke("decide_approval", { workspaceId, approvalId, approve });
}

export async function saveRules(workspaceId: string, rules: Rule[]): Promise<void> {
  return invoke("save_rules", { workspaceId, rules });
}

export async function savePipelines(workspaceId: string, pipelines: Pipeline[]): Promise<void> {
  return invoke("save_pipelines", { workspaceId, pipelines });
}

export async function triggerPipeline(
  workspaceId: string,
  pipelineId: string,
  input: string,
): Promise<PipelineRun> {
  return invoke("trigger_pipeline", { workspaceId, pipelineId, input });
}

export async function getLilFinderDigest(workspaceId: string): Promise<LilFinderDigest> {
  return invoke("get_lil_finder_digest", { workspaceId });
}

export async function markCaughtUp(workspaceId: string): Promise<void> {
  return invoke("mark_caught_up", { workspaceId });
}

export async function joinQrSvg(workspaceId: string): Promise<string> {
  return invoke("join_qr_svg", { workspaceId });
}

export async function readClipboard(): Promise<ClipboardPayload> {
  return invoke("read_clipboard");
}

export async function quickDropSend(args: {
  workspaceId: string;
  agent: string;
  prompt: string;
  pngBase64?: string;
  text?: string;
}): Promise<FeedEvent> {
  return invoke("quick_drop_send", args);
}

export async function hideQuickDrop(): Promise<void> {
  return invoke("hide_quick_drop");
}

export type Unlisten = () => void;

export async function listenFeed(
  cb: (payload: { workspace_id: string; event: FeedEvent }) => void,
): Promise<Unlisten> {
  const { listen } = await import("@tauri-apps/api/event");
  return listen("sf://feed", (e) => cb(e.payload as { workspace_id: string; event: FeedEvent }));
}

export async function listenState(
  cb: (payload: { workspace_id: string }) => void,
): Promise<Unlisten> {
  const { listen } = await import("@tauri-apps/api/event");
  return listen("sf://state", (e) => cb(e.payload as { workspace_id: string }));
}

export async function listenPeers(
  cb: (payload: { workspace_id: string; devices: import("./types").Device[] }) => void,
): Promise<Unlisten> {
  const { listen } = await import("@tauri-apps/api/event");
  return listen("sf://peers", (e) =>
    cb(e.payload as { workspace_id: string; devices: import("./types").Device[] }),
  );
}

export async function listenApproval(
  cb: (payload: { workspace_id: string; approval: ApprovalRequest }) => void,
): Promise<Unlisten> {
  const { listen } = await import("@tauri-apps/api/event");
  return listen("sf://approval", (e) =>
    cb(e.payload as { workspace_id: string; approval: ApprovalRequest }),
  );
}

export async function listenQuickDrop(cb: () => void): Promise<Unlisten> {
  const { listen } = await import("@tauri-apps/api/event");
  return listen("sf://quick-drop", () => cb());
}

export async function convertFileSrc(path: string): Promise<string> {
  const { convertFileSrc: conv } = await import("@tauri-apps/api/core");
  return conv(path);
}

export async function pickFolder(): Promise<string | null> {
  const { open } = await import("@tauri-apps/plugin-dialog");
  const result = await open({ directory: true, multiple: false });
  if (typeof result === "string") return result;
  return null;
}

export async function pickFile(): Promise<string | null> {
  const { open } = await import("@tauri-apps/plugin-dialog");
  const result = await open({ directory: false, multiple: false });
  if (typeof result === "string") return result;
  return null;
}

export async function notifyApproval(title: string, body: string): Promise<void> {
  const { sendNotification, isPermissionGranted, requestPermission } = await import(
    "@tauri-apps/plugin-notification"
  );
  let granted = await isPermissionGranted();
  if (!granted) {
    const perm = await requestPermission();
    granted = perm === "granted";
  }
  if (granted) sendNotification({ title, body });
}

export interface VoiceSettings { has_key: boolean; from_environment: boolean; voice_id: string }
export function getVoiceSettings(): Promise<VoiceSettings> { return invoke("get_voice_settings"); }
export function setVoiceKey(key: string | null): Promise<VoiceSettings> { return invoke("set_voice_key", { key }); }
export function speakFinderReply(text: string): Promise<ArrayBuffer> { return invoke("speak_finder_reply", { text }); }

export function getLlmSettings(): Promise<LlmSettings> {
  return invoke("get_llm_settings");
}
export function saveLlmSettings(baseUrl: string, model: string, apiKey: string | null, fallbackModel?: string): Promise<LlmSettings> {
  return invoke("save_llm_settings", { baseUrl, model, apiKey, fallbackModel });
}
export function lilFinderSummarize(workspaceId: string): Promise<LilFinderSummary> {
  return invoke("lil_finder_summarize", { workspaceId });
}
export function lilFinderChat(workspaceId: string, history: ChatMessage[], message: string): Promise<LilFinderReply> {
  return invoke("lil_finder_chat", { workspaceId, history, message });
}
export function lilFinderDispatch(workspaceId: string, assignments: Assignment[]): Promise<Task[]> {
  return invoke("lil_finder_dispatch", { workspaceId, assignments });
}
export function listLiveScreens(workspaceId: string): Promise<LiveScreen[]> {
  return invoke("list_live_screens", { workspaceId });
}
export function startLiveShare(workspaceId: string, intervalMs?: number, note?: string): Promise<void> {
  return invoke("start_live_share", { workspaceId, intervalMs, note });
}
export function stopLiveShare(workspaceId: string): Promise<void> {
  return invoke("stop_live_share", { workspaceId });
}
export async function listenLive(cb: (payload: { workspace_id: string }) => void): Promise<Unlisten> {
  const { listen } = await import("@tauri-apps/api/event");
  return listen<{ workspace_id: string }>("sf://live", (e) => cb(e.payload));
}

// ───────── Services (activity, autopilot, startup, permissions, autostart) ─────────
// Outside Tauri (plain browser / dev server) every wrapper degrades to an empty-but-valid answer
// so the UI renders without a backend.

const READY: StartupStatus = { phase: "ready", checks: [] };

export async function startupStatus(): Promise<StartupStatus> {
  return isTauri() ? invoke("startup_status") : READY;
}
export async function runStartup(): Promise<StartupStatus> {
  if (!isTauri()) return READY;
  const result = await invoke<StartupStatus | null | undefined>("run_startup");
  return result && typeof result === "object" && "phase" in result ? result : invoke("startup_status");
}
export async function getPermissions(): Promise<Permission[]> {
  return isTauri() ? invoke("get_permissions") : [];
}
export async function requestPermission(id: PermissionId): Promise<void> {
  if (isTauri()) await invoke("request_permission", { id });
}
/** Quit and relaunch SentFinder (applies permissions macOS only grants to a fresh process). */
export async function restartApp(): Promise<void> {
  await invoke("restart_app");
}

export async function openPermissionSettings(id: PermissionId): Promise<void> {
  if (isTauri()) await invoke("open_permission_settings", { id });
}
export async function getAutostart(): Promise<boolean> {
  return isTauri() ? invoke("get_autostart") : false;
}
export async function setAutostart(enabled: boolean): Promise<void> {
  if (isTauri()) await invoke("set_autostart", { enabled });
}
export async function listActivity(workspaceId: string): Promise<AgentActivity[]> {
  return isTauri() ? invoke("list_activity", { workspaceId }) : [];
}
export async function detectAgentClis(): Promise<AgentCli[]> {
  return isTauri() ? invoke("detect_agent_clis") : [];
}
export async function listAutopilots(workspaceId: string): Promise<AutopilotStatus[]> {
  return isTauri() ? invoke("list_autopilots", { workspaceId }) : [];
}
export async function setAutopilot(
  workspaceId: string,
  agent: string,
  command: string[],
  enabled: boolean,
): Promise<AutopilotStatus> {
  return invoke("set_autopilot", { workspaceId, agent, command, enabled });
}
export async function removeAutopilot(workspaceId: string, agent: string): Promise<void> {
  return invoke("remove_autopilot", { workspaceId, agent });
}
export async function setAutopilotOptions(
  workspaceId: string,
  agent: string,
  model: string | null,
  timeoutSecs: number | null,
): Promise<void> {
  await invoke("set_autopilot_options", { workspaceId, agent, model, timeoutSecs });
}
export async function controlAgent(
  workspaceId: string,
  agent: string,
  action: ControlAction,
  reason: string,
): Promise<ControlRequest> {
  return invoke("control_agent", { workspaceId, agent, action, reason });
}
export async function listTrusted(workspaceId: string): Promise<TrustedController[]> {
  return isTauri() ? invoke("list_trusted", { workspaceId }) : [];
}
export async function setTrusted(workspaceId: string, agent: string, deviceId: string, trusted: boolean): Promise<void> {
  await invoke("set_trusted", { workspaceId, agent, deviceId, trusted });
}
export async function listRuns(workspaceId: string, agent: string): Promise<RunRecord[]> {
  return isTauri() ? invoke("list_runs", { workspaceId, agent }) : [];
}
export async function localDeviceId(workspaceId: string): Promise<string> {
  return isTauri() ? invoke("local_device_id", { workspaceId }) : "";
}
export async function takeOver(workspaceId: string, what: TakeOverTarget, agent?: string): Promise<void> {
  return invoke("take_over", { workspaceId, what, agent });
}

const NOOP: Unlisten = () => {};

export async function listenActivity(cb: (payload: ActivityEventPayload) => void): Promise<Unlisten> {
  if (!isTauri()) return NOOP;
  const { listen } = await import("@tauri-apps/api/event");
  return listen("sf://activity", (e) => cb(e.payload as ActivityEventPayload));
}
export async function listenServices(cb: () => void): Promise<Unlisten> {
  if (!isTauri()) return NOOP;
  const { listen } = await import("@tauri-apps/api/event");
  return listen("sf://services", () => cb());
}
export async function listenStartup(cb: (status: StartupStatus) => void): Promise<Unlisten> {
  if (!isTauri()) return NOOP;
  const { listen } = await import("@tauri-apps/api/event");
  return listen("sf://startup", (e) => cb(e.payload as StartupStatus));
}

/** A newer SentFinder release: version and its release notes ("what this update does"). */
export interface UpdateInfo { current_version: string; version: string; notes: string; date: string | null }
export interface UpdateProgress { phase: "downloading" | "installing" | "restarting"; downloaded: number; total: number | null }

export async function checkUpdate(): Promise<UpdateInfo | null> {
  if (!isTauri()) return null;
  return invoke<UpdateInfo | null>("check_update");
}
/** Downloads, verifies, installs and relaunches SentFinder (resolves only if it fails to restart). */
export async function installUpdate(): Promise<void> {
  await invoke("install_update");
}
export async function listenUpdateProgress(cb: (p: UpdateProgress) => void): Promise<Unlisten> {
  if (!isTauri()) return NOOP;
  const { listen } = await import("@tauri-apps/api/event");
  return listen("sf://update-progress", (e) => cb(e.payload as UpdateProgress));
}
