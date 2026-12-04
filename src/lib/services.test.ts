import { describe, expect, it } from "vitest";
import * as api from "./api";
import { elapsedFor, formatCommand, formatElapsed, isActive, mergeActivity, normalizeHandle, parseCommand, platformLabel, presetFor } from "./services";
import type { AgentActivity, AgentCli } from "./types";

const act = (over: Partial<AgentActivity> = {}): AgentActivity => ({
  agent: "hermes-mac", device_id: "d1", device_name: "Mac", platform: "macos", state: "running", summary: "Verify UI", from: ["hermes"], task_ids: ["t-1"], event_ids: ["e1"],
  started_ms: 1000, updated_ms: 2000, finished_ms: null, exit_code: null, runs_today: 1, tail: [], command: "hermes", ...over,
});

describe("services helpers", () => {
  it("formats elapsed time", () => {
    expect(formatElapsed(0)).toBe("0:00");
    expect(formatElapsed(73_000)).toBe("1:13");
    expect(formatElapsed(3_725_000)).toBe("1:02:05");
    expect(formatElapsed(-5)).toBe("0:00");
  });
  it("freezes elapsed once an activity finished", () => {
    expect(elapsedFor(act(), 11_000)).toBe(10_000);
    expect(elapsedFor(act({ state: "done", finished_ms: 6000 }), 99_000)).toBe(5000);
  });
  it("parses and formats commands with quotes", () => {
    expect(parseCommand("claude --allowedTools mcp__sentfinder -p")).toEqual(["claude", "--allowedTools", "mcp__sentfinder", "-p"]);
    expect(parseCommand(`my-agent --prompt "hello world" 'x y'`)).toEqual(["my-agent", "--prompt", "hello world", "x y"]);
    expect(parseCommand("   ")).toEqual([]);
    expect(formatCommand(["a", "b c"])).toBe('a "b c"');
  });
  it("normalizes handles, labels platforms, finds presets", () => {
    expect(normalizeHandle("@Hermes-Mac ")).toBe("hermes-mac");
    expect(platformLabel("macos")).toBe("Mac");
    const clis: AgentCli[] = [{ id: "hermes", found: true, path: "/x", preset: ["hermes", "chat"] }];
    expect(presetFor("@hermes-mac", clis)?.id).toBe("hermes");
    expect(presetFor("codex", clis)).toBeUndefined();
  });
  it("tracks active states and merges activity by agent", () => {
    expect(isActive(act({ state: "waking" }))).toBe(true);
    expect(isActive(act({ state: "done" }))).toBe(false);
    const merged = mergeActivity([act(), act({ agent: "codex", updated_ms: 1 })], act({ state: "done", updated_ms: 5000 }));
    expect(merged).toHaveLength(2);
    expect(merged[0].state).toBe("done");
  });
});

describe("api wrappers outside Tauri", () => {
  it("degrade to ready/empty answers instead of throwing", async () => {
    expect(api.isTauri()).toBe(false);
    expect(await api.startupStatus()).toEqual({ phase: "ready", checks: [] });
    expect((await api.runStartup()).phase).toBe("ready");
    expect(await api.getPermissions()).toEqual([]);
    expect(await api.getAutostart()).toBe(false);
    expect(await api.listActivity("w")).toEqual([]);
    expect(await api.detectAgentClis()).toEqual([]);
    expect(await api.listAutopilots("w")).toEqual([]);
    const off = await api.listenStartup(() => {});
    expect(typeof off).toBe("function");
  });
});
