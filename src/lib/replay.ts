import { invoke } from "@tauri-apps/api/core";
import type { ActivityStep, ActivityStepKind, FeedEvent, RunRecord } from "./types";

export interface RunSource { workspaceId: string; agent: string; startedMs: number }
export interface RunLog { record: RunRecord; steps: ActivityStep[] }
export interface ReplayTimeline { agent: string; summary: string; startedMs: number; steps: ActivityStep[] }

export const getRunLog = (source: RunSource) => invoke<RunLog>("get_run_log", { ...source });
export const runMarkdown = (source: RunSource) => invoke<string>("run_markdown", { ...source });
export const saveRunMarkdown = (source: RunSource) => invoke<string | null>("save_run_markdown", { ...source });
export const shareRun = (source: RunSource, expectedMarkdown: string) => invoke<FeedEvent>("share_run", { ...source, expectedMarkdown });
export const readSharedRun = (workspaceId: string, attachmentId: string) => invoke<string>("read_shared_run", { workspaceId, attachmentId });

export const STEP_LABELS: Record<ActivityStepKind, string> = {
  received: "Received", started: "Started", command: "Command", tool: "Tool", message: "Message",
  output: "Output", error: "Error", control: "Control", finished: "Finished",
};
const kindByLabel = new Map(Object.entries(STEP_LABELS).map(([kind, label]) => [label, kind as ActivityStepKind]));
const attachmentPattern = /^[a-f0-9]{16}\.txt$/;

export function replayAttachment(event: Pick<FeedEvent, "kind" | "text" | "attachments">): string | undefined {
  if (event.kind === "message" && event.text.startsWith("📼 Run replay: @") && event.attachments.length === 1 && attachmentPattern.test(event.attachments[0])) {
    return event.attachments[0];
  }
}

/** Parse the export format as inert text, never HTML or arbitrary links/images. */
export function parseSharedRun(markdown: string): ReplayTimeline {
  const lines = markdown.replaceAll("\r\n", "\n").split("\n");
  const heading = /^# 📼 Run replay — @([a-z\d_-]+)$/.exec(lines[0]);
  const meta = /^<!-- sentfinder-replay v1 started_ms=(-?\d+) finished_ms=(-?\d+) -->$/.exec(lines[1]);
  const timeline = lines.indexOf("## Timeline");
  const startedMs = Number(meta?.[1]);
  if (!heading || !Number.isSafeInteger(startedMs) || timeline < 2) throw new Error("This attachment is not a SentFinder run replay.");
  const steps: ActivityStep[] = [];
  for (const line of lines.slice(timeline + 1)) {
    if (line === "---") break;
    if (!line || line === "_No step log was recorded for this run._") continue;
    const entry = /^(\d+)\. `\+(?:(\d+):)?(\d+):(\d{2})` \*\*([A-Za-z]+)\*\*(?: — output omitted)?$/.exec(line);
    const kind = entry && kindByLabel.get(entry[5]);
    const ts = entry && startedMs + (Number(entry[2] ?? 0) * 3600 + Number(entry[3]) * 60 + Number(entry[4])) * 1000;
    if (!entry || !kind || typeof ts !== "number" || !Number.isSafeInteger(ts) || Number(entry[1]) !== steps.length + 1 || steps.length >= 2000) {
      throw new Error("The replay timeline is unreadable.");
    }
    steps.push({ ts, kind, title: kind === "output" ? "Output omitted" : "", detail: "" });
  }
  return { agent: heading[1], startedMs, summary: lines.slice(2, timeline).filter(Boolean).join("\n"), steps };
}
