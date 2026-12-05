import type { FeedEvent } from "./types";

export interface DropSettings {
  inbox_dir: string;
  accept_clipboard: boolean;
  accept_files: boolean;
  accept_from: string[] | null;
}

export interface DropPlan {
  items: { path: string; name: string; is_dir: boolean; size: number; files: number; error: string | null }[];
  total_bytes: number;
  warn: string | null;
  refuse: string | null;
}

export interface DropProgress {
  workspace_id: string;
  request_id: string | null;
  progress: { name: string; phase: string; done: number; total: number };
}

async function invoke<T>(cmd: string, args: Record<string, unknown>): Promise<T> {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<T>(cmd, args);
}

export const getDropSettings = (workspaceId: string) => invoke<DropSettings>("get_drop_settings", { workspaceId });
export const setDropSettings = (workspaceId: string, settings: DropSettings) => invoke<DropSettings>("set_drop_settings", { workspaceId, settings });
export const sendClipboard = (workspaceId: string, toDevice: string) => invoke<void>("send_clipboard", { workspaceId, toDevice });
export const planDrop = (paths: string[]) => invoke<DropPlan>("plan_drop", { paths });
export const sendFiles = (workspaceId: string, agent: string, paths: string[], confirmed: boolean, requestId: string) =>
  invoke<FeedEvent>("send_files", { workspaceId, agent, paths, confirmed, requestId });

export async function listenDropProgress(onProgress: (value: DropProgress) => void) {
  const { listen } = await import("@tauri-apps/api/event");
  return listen<DropProgress>("sf://drop-progress", ({ payload }) => onProgress(payload));
}
export async function listenClipboardPicker(open: () => void) {
  const { listen } = await import("@tauri-apps/api/event");
  return listen("sf://clipboard-picker", open);
}

export async function listenClipboardReceived(onReceive: (value: { workspace_id: string; from_device: string; name: string }) => void) {
  const { listen } = await import("@tauri-apps/api/event");
  return listen<Parameters<typeof onReceive>[0]>("sf://clipboard-received", ({ payload }) => onReceive(payload));
}

/** File drops can be multi-GiB and aren't inline images. Never auto-load them into the WebView. */
export function isFileDropNotice(event: Pick<FeedEvent, "kind" | "text">): boolean {
  return event.kind === "system" && event.text.startsWith("📎 File drop for @");
}

export async function chooseDropPaths(directory: boolean): Promise<string[]> {
  const { open } = await import("@tauri-apps/plugin-dialog");
  const value = await open({ directory, multiple: !directory, title: directory ? "Choose a folder to zip" : "Choose files to send" });
  return Array.isArray(value) ? value : value ? [value] : [];
}

export interface NativeDrop { paths: string[]; agent?: string }

// Tauri/Wry reports physical pixels; the webview DOM takes CSS pixels.
export function dropTarget(x: number, y: number, scale: number): HTMLElement | null {
  const hit = document.elementFromPoint(x / scale, y / scale);
  return hit?.closest<HTMLElement>("[data-drop-agent], .fd-region") ?? null;
}

export async function listenNativeDrop(onDrop: (value: NativeDrop) => void) {
  const { getCurrentWebview } = await import("@tauri-apps/api/webview");
  let highlighted: HTMLElement | null = null;
  const setHighlight = (next: HTMLElement | null) => {
    if (highlighted === next) return;
    highlighted?.removeAttribute("data-drop-hover");
    highlighted = next;
    highlighted?.setAttribute("data-drop-hover", "true");
  };
  const unlisten = await getCurrentWebview().onDragDropEvent(({ payload }) => {
    if (payload.type === "leave") { setHighlight(null); return; }
    const target = dropTarget(payload.position.x, payload.position.y, window.devicePixelRatio || 1);
    if (payload.type !== "drop") { setHighlight(target); return; }
    setHighlight(null);
    if (target && payload.paths.length) onDrop({ paths: payload.paths, agent: target.dataset.dropAgent });
  });
  return () => { setHighlight(null); unlisten(); };
}

export function formatDropSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KiB", "MiB", "GiB", "TiB"];
  const index = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)) - 1, units.length - 1);
  return `${(bytes / 1024 ** (index + 1)).toFixed(1)} ${units[index]}`;
}
