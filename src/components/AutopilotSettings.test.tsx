import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Agent, AgentActivity, AgentCli, AutopilotStatus, Device, RunRecord, TrustedController, WorkspaceState } from "../lib/types";

vi.mock("../lib/api", () => ({
  isTauri: () => true,
  setAutopilot: vi.fn(async () => ({})),
  removeAutopilot: vi.fn(async () => undefined),
  takeOver: vi.fn(async () => undefined),
  setAutopilotOptions: vi.fn(async (..._a: unknown[]) => undefined),
  listTrusted: vi.fn(async (_w: string): Promise<TrustedController[]> => []),
  setTrusted: vi.fn(async (..._a: unknown[]) => undefined),
  listRuns: vi.fn(async (_w: string, _a: string): Promise<RunRecord[]> => []),
  localDeviceId: vi.fn(async (_w: string) => "d0"),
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

describe("AutopilotSettings: options, trust and history", () => {
  const base = { open: true, onClose: () => {}, workspaceId: "w1", clis, notify: vi.fn(), refresh: vi.fn(async () => {}) };
  beforeEach(() => {
    vi.mocked(api.listTrusted).mockResolvedValue([]);
    vi.mocked(api.listRuns).mockResolvedValue([]);
  });

  it("saves per-agent Model and Timeout (minutes → seconds) via set_autopilot_options", async () => {
    render(<AutopilotSettings {...base} autopilots={[status({ model: null, timeout_secs: null })]} />);
    const model = screen.getByLabelText("Model for @hermes-win") as HTMLInputElement;
    const timeout = screen.getByLabelText("Timeout for @hermes-win (minutes)") as HTMLInputElement;
    expect(model.placeholder).toBe("default");
    expect(model.value).toBe("");
    expect(timeout.value).toBe("30");
    fireEvent.change(model, { target: { value: "  gpt-5.1  " } });
    fireEvent.change(timeout, { target: { value: "45" } });
    fireEvent.click(screen.getByRole("button", { name: "Save options for @hermes-win" }));
    await waitFor(() => expect(api.setAutopilotOptions).toHaveBeenCalledWith("w1", "hermes-win", "gpt-5.1", 2700));
    await waitFor(() => expect(base.refresh).toHaveBeenCalled());
    fireEvent.change(model, { target: { value: "" } });
    fireEvent.click(screen.getByRole("button", { name: "Save options for @hermes-win" }));
    await waitFor(() => expect(api.setAutopilotOptions).toHaveBeenLastCalledWith("w1", "hermes-win", null, 2700));
  });

  it("shows saved values, defaults an untouched timeout to 30 minutes and rejects an invalid one", async () => {
    render(<AutopilotSettings {...base} autopilots={[status({ model: "opus", timeout_secs: 600 }), status({ agent: "codex", model: null })]} />);
    expect((screen.getByLabelText("Model for @hermes-win") as HTMLInputElement).value).toBe("opus");
    expect((screen.getByLabelText("Timeout for @hermes-win (minutes)") as HTMLInputElement).value).toBe("10");
    fireEvent.click(screen.getByRole("button", { name: "Save options for @codex" }));
    await waitFor(() => expect(api.setAutopilotOptions).toHaveBeenCalledWith("w1", "codex", null, 1800));
    fireEvent.change(screen.getByLabelText("Timeout for @codex (minutes)"), { target: { value: "0" } });
    vi.mocked(api.setAutopilotOptions).mockClear();
    fireEvent.click(screen.getByRole("button", { name: "Save options for @codex" }));
    expect((await screen.findByRole("alert")).textContent).toContain("Timeout");
    expect(api.setAutopilotOptions).not.toHaveBeenCalled();
  });

  it("lists workspace agents on other devices as a trust checklist; This device is always allowed; toggling calls set_trusted", async () => {
    vi.mocked(api.listTrusted).mockResolvedValue([{ agent: "hermes-mac", device_id: "dm", added_ms: 1 }, { agent: "*", device_id: "dx", added_ms: 2 }]);
    render(<AutopilotSettings {...base} autopilots={[status()]} agents={[local, remote]} devices={[mac]} thisDeviceId="d0" />);
    const always = screen.getByRole("checkbox", { name: "This device (always)" }) as HTMLInputElement;
    expect(always.checked).toBe(true);
    expect(always.disabled).toBe(true);
    const macBox = await screen.findByRole("checkbox", { name: "@hermes-mac on Mac" }) as HTMLInputElement;
    await waitFor(() => expect(macBox.checked).toBe(true));
    expect(screen.queryByRole("checkbox", { name: /@hermes-win on/ })).toBeNull(); // local agent is covered by "This device"
    expect(screen.getByRole("checkbox", { name: /Any agent on dx/ })).toBeTruthy(); // trusted entry for a device not in the roster
    vi.mocked(api.listTrusted).mockResolvedValue([{ agent: "*", device_id: "dx", added_ms: 2 }]);
    fireEvent.click(macBox);
    await waitFor(() => expect(api.setTrusted).toHaveBeenCalledWith("w1", "hermes-mac", "dm", false));
    await waitFor(() => expect((screen.getByRole("checkbox", { name: "@hermes-mac on Mac" }) as HTMLInputElement).checked).toBe(false));
    fireEvent.click(screen.getByRole("checkbox", { name: "@hermes-mac on Mac" }));
    await waitFor(() => expect(api.setTrusted).toHaveBeenLastCalledWith("w1", "hermes-mac", "dm", true));
  });

  it("shows run history: end reason, duration, summary", async () => {
    vi.mocked(api.listRuns).mockImplementation(async (_w: string, agent: string) => agent === "hermes-win" ? [
      { started_ms: 1_800_000_000_000, finished_ms: 1_800_000_125_000, summary: "Verify the sky-blue UI", end_reason: "completed", end_detail: "", exit_code: 0, steps: 7 },
      { started_ms: 1_700_000_000_000, finished_ms: 1_700_001_800_000, summary: "Long build", end_reason: "timed_out", end_detail: "exceeded 30 min", exit_code: null, steps: 1 },
    ] : []);
    render(<AutopilotSettings {...base} autopilots={[status()]} />);
    const history = await screen.findByRole("region", { name: "Run history" });
    await waitFor(() => expect(within(history).getAllByRole("listitem")).toHaveLength(2));
    const [first, second] = within(history).getAllByRole("listitem");
    expect(first.textContent).toContain("Completed");
    expect(first.textContent).toContain("2:05");
    expect(first.textContent).toContain("7 steps");
    expect(first.textContent).toContain("Verify the sky-blue UI");
    expect(second.textContent).toContain("Timed out");
    expect(second.textContent).toContain("30:00");
    expect(second.textContent).toContain("exceeded 30 min");
    expect(api.listRuns).toHaveBeenCalledWith("w1", "hermes-win");
  });

  it("shows an empty history", async () => {
    render(<AutopilotSettings {...base} autopilots={[status()]} />);
    expect(await screen.findByText("No finished runs yet.")).toBeTruthy();
  });
});
