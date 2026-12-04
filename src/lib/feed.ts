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
