import { expect, it } from "vitest";
import { consecutive, freshIds, isLiveAnnouncement, isOwnEvent, routeReplies, trimBlankEdges } from "./feed";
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
it("recognises own messages, trims blank edges and limits fresh animation to small batches", () => {
  const mine = message("m", "user@PC", 1);
  expect(isOwnEvent(mine, ["hermes"], "one")).toBe(true);
  expect(isOwnEvent({ ...mine, author: "@hermes@PC" }, ["hermes"], "one")).toBe(false);
  expect(isOwnEvent({ ...mine, device_id: "x" }, [], "one")).toBe(false);
  expect(trimBlankEdges("\n\n  keep\n  indent\n\n")).toBe("  keep\n  indent");
  const a = message("a", "x", 1), b = message("b", "x", 2);
  expect(freshIds(null, [a, b]).size).toBe(0);
  expect(freshIds(new Set(), [a, b]).size).toBe(0);
  expect([...freshIds(new Set(["a"]), [a, b])]).toEqual(["b"]);
  expect(freshIds(new Set(["a"]), [a, ...Array.from({ length: 6 }, (_, i) => message(`n${i}`, "x", 3 + i))]).size).toBe(0);
});
