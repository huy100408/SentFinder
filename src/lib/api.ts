import type {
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

export function getLlmSettings(): Promise<LlmSettings> {
  return invoke("get_llm_settings");
}
export function saveLlmSettings(baseUrl: string, model: string, apiKey: string | null): Promise<LlmSettings> {
  return invoke("save_llm_settings", { baseUrl, model, apiKey });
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
