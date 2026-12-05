import type { FeedEvent } from "./types";

export const feedAuthor = (author: string) => author.replace(/^@/, "").split("@")[0].toLowerCase();
const minute = 60 * 1000;

export function routeReplies(events: FeedEvent[], agents: string[]) {
  const known = new Set(agents.map(feedAuthor));
  const byAgent = new Map<string, FeedEvent>();
  const byTask = new Map<string, FeedEvent>();
  const replies = new Map<string, FeedEvent>();
  for (const event of events) {
    const author = feedAuthor(event.author);
    const conversation = event.kind === "message" || event.kind === "image" || event.kind === "report";
    if (known.has(author) && (conversation || event.kind === "task_completed")) {
      const task = event.task_id ? byTask.get(event.task_id) : undefined;
      const mention = byAgent.get(author);
      const parent = task ?? (mention && event.ts - mention.ts <= 60 * minute ? mention : undefined);
      if (parent && feedAuthor(parent.author) !== author) replies.set(event.id, parent);
    }
    if (event.task_id && (event.kind === "task_created" || event.kind === "message")) byTask.set(event.task_id, event);
    for (const handle of [...event.mentions, ...event.to_agents]) {
      const key = feedAuthor(handle);
      if (key !== author) byAgent.set(key, event);
    }
  }
  return replies;
}

export function consecutive(a: FeedEvent | undefined, b: FeedEvent) {
  return Boolean(a && a.kind === "message" && b.kind === "message" && a.author === b.author && a.device_id === b.device_id && b.ts - a.ts <= 3 * minute);
}

export function isLiveAnnouncement(text: string) {
  return /^(?:🔴\s*)?.{1,100} (?:is sharing (?:its|their|the) screen live|(?:has )?stopped sharing (?:its|their|the) screen)\b/i.test(text.trim());
}

/** True for something typed by a person on this device (not an agent running here). */
export function isOwnEvent(event: FeedEvent | undefined, agents: string[], thisDeviceId: string) {
  if (!event || event.device_id !== thisDeviceId || (event.kind !== "message" && event.kind !== "image")) return false;
  return !agents.some((a) => feedAuthor(a) === feedAuthor(event.author));
}

/** Strips blank edge lines (keeps inner indentation) so pre-wrapped prose has no phantom gaps. */
export const trimBlankEdges = (text: string) => text.replace(/^(?:[ \t]*\r?\n)+/, "").replace(/\s+$/, "");

/** Ids that are new compared with the ones already shown; history batches are never "fresh". */
export function freshIds(known: ReadonlySet<string> | null, events: FeedEvent[], maxBatch = 4) {
  if (!known || known.size === 0) return new Set<string>();
  const added = events.filter((e) => !known.has(e.id));
  return added.length > maxBatch ? new Set<string>() : new Set(added.map((e) => e.id));
}

export type ChipTone = "info" | "go" | "warn" | "stop";
// System lines the autopilot posts as receipts / run status: 📥 received, ▶ started, ⏸ paused, ⏹ stopped, ⚠ stalled/ended, 🚫 ignored.
const CHIP_PREFIXES: ReadonlyArray<readonly [string, ChipTone]> = [["📥", "info"], ["▶", "go"], ["⏸", "warn"], ["⏹", "stop"], ["⚠", "warn"], ["🚫", "stop"]];

/** Tone for a System event that should render as a compact one-line status chip; null for ordinary System cards. */
export function statusChip(event: Pick<FeedEvent, "kind" | "text">): ChipTone | null {
  if (event.kind !== "system") return null;
  const text = event.text.trimStart();
  return CHIP_PREFIXES.find(([prefix]) => text.startsWith(prefix))?.[1] ?? null;
}
