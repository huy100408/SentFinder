import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Permission, StartupStatus } from "../lib/types";

let startupCb: ((s: StartupStatus) => void) | null = null;
const state = { status: { phase: "starting", checks: [] } as StartupStatus, perms: [] as Permission[] };

vi.mock("../lib/api", () => ({
  isTauri: () => true,
  startupStatus: vi.fn(async () => state.status),
  runStartup: vi.fn(async () => state.status),
  getPermissions: vi.fn(async () => state.perms),
  requestPermission: vi.fn(async () => undefined),
  openPermissionSettings: vi.fn(async () => undefined),
  restartApp: vi.fn(async () => undefined),
  getAutostart: vi.fn(async () => false),
  setAutostart: vi.fn(async () => undefined),
  listenStartup: vi.fn(async (cb: (s: StartupStatus) => void) => { startupCb = cb; return () => { startupCb = null; }; }),
}));

import * as api from "../lib/api";
import { mcpCommandFor, StartupScreen } from "./StartupScreen";

const checks: StartupStatus["checks"] = [
  { id: "cli", group: "system", label: "SentFinder CLI", status: "ok", detail: "Found on PATH", action: null },
  { id: "node-w1", group: "workspace", label: "Crew HQ sync", status: "starting", detail: "Starting node…", action: null },
  { id: "ap-hermes", group: "agents", label: "@hermes autopilot", status: "error", detail: "hermes exited 1", action: null },
  { id: "mcp-claude", group: "agents", label: "Claude MCP", status: "warn", detail: "claude mcp add sentfinder -- sentfinder mcp /w --agent claude", action: { kind: "copy_mcp_command", label: "Copy setup command" } },
];
const screenPerm: Permission = { id: "screen_recording", label: "Screen Recording", granted: false, required: true, why: "Lets live share capture your screen." };

beforeEach(() => { startupCb = null; state.status = { phase: "starting", checks }; state.perms = []; vi.clearAllMocks(); });
afterEach(() => { cleanup(); localStorage.clear(); });

describe("StartupScreen", () => {
  it("shows a grouped checklist with a status per check and per-check actions", async () => {
    render(<StartupScreen onDone={() => {}} />);
    expect(await screen.findByText("SentFinder CLI")).toBeTruthy();
    for (const label of ["System", "Workspaces", "Agents"]) expect(screen.getByText(label)).toBeTruthy();
    expect(screen.getByTestId("status-starting")).toBeTruthy();
    expect(screen.getByTestId("status-error")).toBeTruthy();
    expect(screen.getByTestId("status-warn")).toBeTruthy();
    expect(screen.getByText("hermes exited 1")).toBeTruthy();
    expect(screen.getByText("Getting SentFinder ready")).toBeTruthy();
    expect(document.querySelector(".sv-hero img")?.getAttribute("src")).toBe("/lil-finder.png");
    expect(api.runStartup).toHaveBeenCalledTimes(1);
  });

  it("copies the MCP setup command from the warn action", async () => {
    const writeText = vi.fn(async () => undefined);
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
    render(<StartupScreen onDone={() => {}} />);
    fireEvent.click(await screen.findByRole("button", { name: /Copy setup command/ }));
    await waitFor(() => expect(writeText).toHaveBeenCalledWith("claude mcp add sentfinder -- sentfinder mcp /w --agent claude"));
    expect(mcpCommandFor({ id: "mcp-codex", label: "Codex MCP", detail: "" })).toBe("sentfinder mcp /path/to/workspace --agent codex");
  });

  it("reacts to sf://startup events and finishes only after ready + the minimum time", async () => {
    const onDone = vi.fn();
    render(<StartupScreen onDone={onDone} minMs={150} />);
    await screen.findByText("Crew HQ sync");
    await new Promise((r) => setTimeout(r, 200));
    expect(onDone).not.toHaveBeenCalled(); // min time passed but still starting
    act(() => startupCb?.({ phase: "ready", checks: checks.map((c) => ({ ...c, status: "ok" as const })) }));
    await waitFor(() => expect(onDone).toHaveBeenCalledTimes(1));
    expect(screen.getByText("Everything is running")).toBeTruthy();
  });

  it("does not flash: stays up until minMs even if already ready", async () => {
    state.status = { phase: "ready", checks: [] };
    const onDone = vi.fn();
    render(<StartupScreen onDone={onDone} minMs={300} />);
    await new Promise((r) => setTimeout(r, 100));
    expect(onDone).not.toHaveBeenCalled();
    await waitFor(() => expect(onDone).toHaveBeenCalledTimes(1));
  });

  it("offers Open anyway after the skip delay", async () => {
    const onDone = vi.fn();
    render(<StartupScreen onDone={onDone} minMs={10} skipAfterMs={120} />);
    expect(screen.queryByRole("button", { name: "Open anyway" })).toBeNull();
    fireEvent.click(await screen.findByRole("button", { name: "Open anyway" }));
    expect(onDone).toHaveBeenCalledTimes(1);
  });

  it("asks for missing required permissions, blocks until granted, and re-polls on focus", async () => {
    state.status = { phase: "ready", checks };
    state.perms = [screenPerm, { id: "notifications", label: "Notifications", granted: true, required: false, why: "Alerts" }];
    const onDone = vi.fn();
    render(<StartupScreen onDone={onDone} minMs={10} />);
    expect(await screen.findByText("Lets live share capture your screen.")).toBeTruthy();
    expect(screen.getByText("Notifications granted")).toBeTruthy();
    await new Promise((r) => setTimeout(r, 80));
    expect(onDone).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: "Grant Screen Recording" }));
    await waitFor(() => expect(api.requestPermission).toHaveBeenCalledWith("screen_recording"));
    fireEvent.click(screen.getByRole("button", { name: "Open System Settings" }));
    await waitFor(() => expect(api.openPermissionSettings).toHaveBeenCalledWith("screen_recording"));

    state.perms = [{ ...screenPerm, granted: true }];
    act(() => { window.dispatchEvent(new Event("focus")); });
    await waitFor(() => expect(onDone).toHaveBeenCalledTimes(1));
  });

  it("detects a grant made in System Settings and offers a restart when macOS needs one", async () => {
    state.status = { phase: "ready", checks };
    state.perms = [screenPerm];
    const onDone = vi.fn();
    render(<StartupScreen onDone={onDone} minMs={10} />);
    expect(await screen.findByRole("button", { name: "Grant Screen Recording" })).toBeTruthy();

    state.perms = [{ ...screenPerm, granted: true, needs_restart: true }];
    act(() => { window.dispatchEvent(new Event("focus")); });
    expect(await screen.findByText("Permission granted — restart to finish")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Grant Screen Recording" })).toBeNull();
    await new Promise((r) => setTimeout(r, 60));
    expect(onDone).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: "Restart SentFinder" }));
    await waitFor(() => expect(api.restartApp).toHaveBeenCalledTimes(1));
    fireEvent.click(screen.getByRole("button", { name: "Later" }));
    await waitFor(() => expect(onDone).toHaveBeenCalledTimes(1));
  });

  it("waits for the first permission result even if startup is already ready", async () => {
    state.status = { phase: "ready", checks: [] };
    let report!: (permissions: Permission[]) => void;
    vi.mocked(api.getPermissions).mockImplementationOnce(() => new Promise((resolve) => { report = resolve; }));
    const onDone = vi.fn();
    render(<StartupScreen onDone={onDone} minMs={0} />);
    await act(async () => { await new Promise((resolve) => setTimeout(resolve, 30)); });
    expect(onDone).not.toHaveBeenCalled();
    await act(async () => report([screenPerm]));
    expect(screen.getByRole("button", { name: "Grant Screen Recording" })).toBeTruthy();
    expect(onDone).not.toHaveBeenCalled();
  });

  it("requires a fresh choice to continue without missing permissions", async () => {
    state.status = { phase: "ready", checks: [] };
    state.perms = [screenPerm];
    localStorage.setItem("sf.skippedPermissions", "screen_recording");
    const onDone = vi.fn();
    render(<StartupScreen onDone={onDone} minMs={10} />);
    fireEvent.click(await screen.findByRole("button", { name: "Continue without" }));
    await waitFor(() => expect(onDone).toHaveBeenCalledTimes(1));
  });

  it("toggles launch at login", async () => {
    render(<StartupScreen onDone={() => {}} />);
    const toggle = await screen.findByRole("switch", { name: "Launch SentFinder at login" });
    await waitFor(() => expect((toggle as HTMLInputElement).disabled).toBe(false));
    fireEvent.click(toggle);
    await waitFor(() => expect(api.setAutostart).toHaveBeenCalledWith(true));
    expect((toggle as HTMLInputElement).checked).toBe(true);
  });
});
