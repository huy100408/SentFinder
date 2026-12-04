import { expect, it } from "vitest";
import { consecutive, isLiveAnnouncement, routeReplies } from "./feed";
import type { FeedEvent } from "./types";

function message(id: string, author: string, ts: number, mentions: string[] = [], taskId: string | null = null): FeedEvent {
  return { id, author, ts, mentions, task_id: taskId, kind: "message", text: id, device_id: "one", to_agents: [], attachments: [], approval_id: null, pipeline_run_id: null, report_path: null };
}
it("links a registered agent to the latest relevant mention, not merely the last post", () => {
  const first = message("first", "user@PC", 100, ["hermes-mac"]);
  const second = message("second", "user@PC", 101, ["codex"]);
  const reply = message("reply", "@hermes-mac@Mac", 102);
  expect(routeReplies([first, second, reply], ["hermes-mac", "codex"]).get(reply.id)).toBe(first);
  expect(routeReplies([first, second, { ...reply, ts: 4_000_000 }], ["hermes-mac"]).size).toBe(0);
  expect(consecutive(first, second)).toBe(true);
  expect(consecutive(first, { ...second, device_id: "other" })).toBe(false);
});
it("links actual share announcements but not discussion about sharing", () => {
  expect(isLiveAnnouncement("🔴 PC is sharing its screen live")).toBe(true);
  expect(isLiveAnnouncement("Mac stopped sharing its screen")).toBe(true);
  expect(isLiveAnnouncement("Has anyone stopped sharing?" )).toBe(false);
});
