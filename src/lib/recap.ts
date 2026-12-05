import { invoke } from "@tauri-apps/api/core";
import type { FeedEvent } from "./types";

export interface RecapOptions {
  include_agent_names: boolean; include_summary: boolean; include_commit: boolean;
  include_test_command: boolean; include_diff_stat: boolean;
}
export const DEFAULT_RECAP_OPTIONS: RecapOptions = {
  include_agent_names: false, include_summary: false, include_commit: false, include_test_command: false, include_diff_stat: false,
};
export interface RecapView {
  preview_id: string; sha256: string; html: string;
  recap: { version: number; title: string; summary: string; delivery_ids: string[]; generated_ms: number };
  warnings: string[];
}

export const recapPreview = (workspaceId: string, deliveryIds: string[], options: RecapOptions) =>
  invoke<RecapView>("recap_preview", { workspaceId, deliveryIds, options });
/** Opens a save dialog; resolves to the chosen path or null if cancelled. */
export const recapExport = (workspaceId: string, previewId: string) => invoke<string | null>("recap_export", { workspaceId, previewId });
export const recapShare = (workspaceId: string, previewId: string, acknowledged: boolean) =>
  invoke<FeedEvent>("recap_share", { workspaceId, previewId, acknowledged });
