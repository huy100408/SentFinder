import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Agent, AgentActivity, AgentCli, AutopilotStatus, Device, WorkspaceState } from "../lib/types";

vi.mock("../lib/api", () => ({
  isTauri: () => true,
  setAutopilot: vi.fn(async () => ({})),
  removeAutopilot: vi.fn(async () => undefined),
  takeOver: vi.fn(async () => undefined),
}));

import * as api from "../lib/api";
import { AutopilotSettings, AutopilotSwitch, autopilotRunState } from "./AutopilotSettings";
import { Sidebar } from "./Sidebar";

beforeEach(() => vi.clearAllMocks());
afterEach(cleanup);

const status = (over: Partial<AutopilotStatus> = {}): AutopilotStatus => ({
  agent: "hermes-win", command: ["hermes", "chat", "-Q", "-q"], enabled: true, running: true, external_pid: null, last_error: null, activity: null, ...over,
});
const clis: AgentCli[] = [
  { id: "hermes", found: true, path: "/bin/hermes", preset: ["hermes", "chat", "-Q", "-q"] },
  { id: "claude", found: true, path: "/bin/claude", preset: ["claude", "--allowedTools", "mcp__sentfinder", "-p"] },
  { id: "codex", found: false, path: null, preset: ["codex", "exec"] },
];

describe("AutopilotSwitch", () => {
  it("is an accessible switch that reports the next value", () => {
    const onChange = vi.fn();
    const { rerender } = render(<AutopilotSwitch checked={false} onChange={onChange} label="Autopilot for @hermes" />);
    const sw = screen.getByRole("switch", { name: "Autopilot for @hermes" });
    expect(sw.getAttribute("aria-checked")).toBe("false");
    fireEvent.click(sw);
    expect(onChange).toHaveBeenCalledWith(true);
    rerender(<AutopilotSwitch checked onChange={onChange} label="Autopilot for @hermes" />);
    expect(sw.getAttribute("aria-checked")).toBe("true");
    fireEvent.click(sw);
    expect(onChange).toHaveBeenLastCalledWith(false);
  });
  it("derives run state: running / external / error / starting / off", () => {
    expect(autopilotRunState(status())).toBe("running");
    expect(autopilotRunState(status({ running: false, external_pid: 42 }))).toBe("external");
    expect(autopilotRunState(status({ running: false, last_error: "boom" }))).toBe("error");
    expect(autopilotRunState(status({ running: false }))).toBe("starting");
    expect(autopilotRunState(status({ running: false, enabled: false }))).toBe("off");
  });
});

const mac: Device = { id: "dm", name: "Mac", platform: "macos", connection: "direct_p2p_wan", ping_ms: 90, last_seen_timestamp: 0, is_host: false };
const local: Agent = { handle: "hermes-win", display_name: "Hermes", device_id: "d0", status: "idle", last_active: 0 };
const remote: Agent = { handle: "hermes-mac", display_name: "Hermes", device_id: "dm", status: "idle", last_active: 0 };
const state: WorkspaceState = {
  summary: { id: "w1", name: "Crew HQ", path: "/x", role: "host", lan_code: "SF-1", join_code: "sf1:abc" },
  workspace: { version: 1, id: "w1", name: "Crew HQ", created_at: 0, host_device_id: "d0", auth_token: "", lan_code: "SF-1", devices: [], agents: [local, remote], security: { safety_gate: true, approval_timeout_secs: 60, quick_routing: true } },
  tasks: [], approvals: [], pipelines: [], runs: [], rules: [], this_device_id: "d0", peers: [mac],
};
const macActivity: AgentActivity = {
  agent: "hermes-mac", device_id: "dm", device_name: "Mac", platform: "macos", state: "running", summary: "Verify UI (t-1)", from: [], task_ids: [], event_ids: [],
  started_ms: 1, updated_ms: 2, finished_ms: null, exit_code: null, runs_today: 1, tail: [], command: "hermes",
};

describe("Sidebar autopilot toggles", () => {
  const props = { state, workspaces: [], unread: new Set<string>(), onSwitch: () => {}, onAdded: async () => {} };

  it("agents on this device get a switch; agents on other devices are read-only with their live summary", async () => {
    const toggle = vi.fn(async () => {});
    render(<Sidebar {...props} activity={[macActivity]} autopilots={[status({ enabled: false, running: false })]} onToggleAutopilot={toggle} onOpenAutopilot={() => {}} onOpenActivity={() => {}} />);
    const switches = screen.getAllByRole("switch");
    expect(switches).toHaveLength(1);
    expect(switches[0].getAttribute("aria-label")).toBe("Autopilot for @hermes-win");
    expect(switches[0].getAttribute("aria-checked")).toBe("false");
    expect(screen.getByText("Verify UI (t-1)")).toBeTruthy(); // remote agent's running summary
    fireEvent.click(switches[0]);
    await waitFor(() => expect(toggle).toHaveBeenCalledWith("hermes-win", true));
  });

  it("opens the Autopilot popup from the gear and keeps plain rows without handlers", () => {
    const open = vi.fn();
    const { rerender } = render(<Sidebar {...props} />);
    expect(screen.queryAllByRole("switch")).toHaveLength(0);
    expect(screen.getByText("Mac · idle")).toBeTruthy();
    rerender(<Sidebar {...props} onOpenAutopilot={open} />);
    fireEvent.click(screen.getByRole("button", { name: "Autopilot settings" }));
    expect(open).toHaveBeenCalled();
  });
});

describe("AutopilotSettings popup", () => {
  const base = { open: true, onClose: () => {}, workspaceId: "w1", clis, notify: vi.fn(), refresh: vi.fn(async () => {}) };

  it("shows running / external (with Take over) / error states", async () => {
    render(<AutopilotSettings {...base} autopilots={[status(), status({ agent: "claude", running: false, external_pid: 777 }), status({ agent: "codex", running: false, last_error: "codex: command not found" })]} />);
    const dialog = screen.getByRole("dialog");
    expect(within(dialog).getByText("Running")).toBeTruthy();
    expect(within(dialog).getByText("Running elsewhere")).toBeTruthy();
    expect(within(dialog).getByText(/pid 777/)).toBeTruthy();
    expect(within(dialog).getByText("codex: command not found")).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", { name: "Take over" }));
    await waitFor(() => expect(api.takeOver).toHaveBeenCalledWith("w1", "autopilot", "claude"));
    expect(base.refresh).toHaveBeenCalled();
  });

  it("toggles and removes a configured autopilot", async () => {
    render(<AutopilotSettings {...base} autopilots={[status()]} />);
    fireEvent.click(screen.getByRole("switch", { name: "Autopilot for @hermes-win" }));
    await waitFor(() => expect(api.setAutopilot).toHaveBeenCalledWith("w1", "hermes-win", ["hermes", "chat", "-Q", "-q"], false));
    fireEvent.click(screen.getByRole("button", { name: "Remove @hermes-win autopilot" }));
    await waitFor(() => expect(api.removeAutopilot).toHaveBeenCalledWith("w1", "hermes-win"));
  });

  it("adds an agent from a detected CLI preset", async () => {
    render(<AutopilotSettings {...base} autopilots={[]} />);
    // First detected-and-unconfigured CLI is preselected.
    expect((screen.getByLabelText("Command") as HTMLInputElement).value).toBe("hermes chat -Q -q");
    fireEvent.click(screen.getByRole("radio", { name: /claude/ }));
    expect((screen.getByLabelText("Command") as HTMLInputElement).value).toBe("claude --allowedTools mcp__sentfinder -p");
    fireEvent.change(screen.getByLabelText("Agent handle"), { target: { value: "@Claude-Mac" } });
    fireEvent.click(screen.getByRole("button", { name: "Save autopilot" }));
    await waitFor(() => expect(api.setAutopilot).toHaveBeenCalledWith("w1", "claude-mac", ["claude", "--allowedTools", "mcp__sentfinder", "-p"], true));
  });

  it("supports a custom command and validates input", async () => {
    render(<AutopilotSettings {...base} autopilots={[]} />);
    fireEvent.click(screen.getByRole("radio", { name: "Custom" }));
    fireEvent.change(screen.getByLabelText("Agent handle"), { target: { value: "my agent" } });
    fireEvent.change(screen.getByLabelText("Command"), { target: { value: 'my-cli --flag "two words"' } });
    fireEvent.click(screen.getByRole("button", { name: "Save autopilot" }));
    expect((await screen.findByRole("alert")).textContent).toContain("Agent handle");
    expect(api.setAutopilot).not.toHaveBeenCalled();
    fireEvent.change(screen.getByLabelText("Agent handle"), { target: { value: "my-agent" } });
    fireEvent.click(screen.getByRole("button", { name: "Save autopilot" }));
    await waitFor(() => expect(api.setAutopilot).toHaveBeenCalledWith("w1", "my-agent", ["my-cli", "--flag", "two words"], true));
  });

  it("prefills the handle and preset when opened from an agent row", () => {
    render(<AutopilotSettings {...base} autopilots={[]} prefillAgent="codex-pc" />);
    expect((screen.getByLabelText("Agent handle") as HTMLInputElement).value).toBe("codex-pc");
    expect((screen.getByLabelText("Command") as HTMLInputElement).value).toBe("codex exec");
  });
});
