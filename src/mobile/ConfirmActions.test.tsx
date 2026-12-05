import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import type { InvokeArgs } from "@tauri-apps/api/core";
import { emit } from "@tauri-apps/api/event";
import { mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { AgentActivity, ApprovalRequest, WorkspaceState } from "../lib/types";
import { resetCapabilityCache } from "./capabilities";
import { Companion } from "./Companion";

const approval: ApprovalRequest = {
  id: "req-1", requested_by: "operator", requester_device_id: "desk", target_agent: "bot",
  target_device_id: "desk", action: { kind: "shell_command", command: "echo ready", paths: [], description: "Check status" },
  task_id: null, status: "pending", created_at: 100, expires_at: 0, decided_at: null, decided_by: null,
};
const run: AgentActivity = {
  agent: "bot", device_id: "desk", device_name: "Desktop", platform: "windows", state: "running",
  summary: "Index the reports", from: [], task_ids: [], event_ids: [], started_ms: 1000, updated_ms: 2000,
  finished_ms: null, exit_code: null, runs_today: 1, tail: [], command: "hermes",
  messages: 0, tasks_completed: 0, images: 0,
};
function workspace(id: string, name: string): WorkspaceState {
  return {
    summary: { id, name, path: "/test", role: "client", lan_code: "", join_code: "" },
    workspace: {
      version: 1, id, name, created_at: 0, host_device_id: "desk", auth_token: "fixture", lan_code: "", devices: [],
      agents: [{ handle: "bot", display_name: "Bot", device_id: "desk", status: "working", last_active: 2000 }],
      security: { safety_gate: true, approval_timeout_secs: 300, quick_routing: false },
    },
    approvals: [approval], tasks: [], pipelines: [], runs: [], rules: [], this_device_id: "phone", peers: [],
  };
}

const other = workspace("w2", "Beta");
const invoke = vi.fn<(command: string, args?: InvokeArgs) => unknown>();
let current: WorkspaceState;
let activity: AgentActivity[];

beforeEach(() => {
  current = workspace("w1", "Alpha");
  activity = [run];
  vi.stubGlobal("__TAURI_INTERNALS__", {});
  vi.stubGlobal("__TAURI_EVENT_PLUGIN_INTERNALS__", {});
  Object.defineProperty(HTMLElement.prototype, "scrollIntoView", { configurable: true, value: vi.fn() });
  // Model WKWebView without a JS confirmation delegate.
  vi.spyOn(window, "confirm").mockReturnValue(false);
  invoke.mockImplementation((command, args) => {
    const payload = args as Record<string, unknown> | undefined;
    switch (command) {
      case "list_workspaces": return [current.summary, other.summary];
      case "open_workspace":
      case "get_workspace_state": return payload?.workspaceId === "w2" ? other : current;
      case "read_feed": return [];
      case "list_activity": return activity;
      case "steer_agent": throw new Error("Command steer_agent not found");
      case "decide_approval": return { ...approval, status: payload?.approve ? "approved" : "rejected" };
      case "control_agent": return {};
      default: throw new Error(`Unexpected native command: ${command}`);
    }
  });
  mockIPC(invoke, { shouldMockEvents: true });
});

afterEach(() => {
  cleanup();
  resetCapabilityCache();
  Reflect.deleteProperty(HTMLElement.prototype, "scrollIntoView");
  vi.restoreAllMocks();
  invoke.mockReset();
  vi.unstubAllGlobals();
  localStorage.clear();
  document.documentElement.removeAttribute("data-theme");
});

async function openAction(view: string, action: string) {
  render(<Companion />);
  await screen.findByRole("option", { name: "Alpha" });
  fireEvent.click(screen.getByRole("button", { name: view }));
  const trigger = await screen.findByRole("button", { name: action });
  await waitFor(() => expect((trigger as HTMLButtonElement).disabled).toBe(false));
  trigger.focus();
  fireEvent.click(trigger);
  return trigger;
}

async function sync(event: string) {
  await vi.dynamicImportSettled();
  await act(async () => emit(event, { workspace_id: "w1", activity: activity[0] }));
}

const actions = [
  { view: "Approvals", action: "Approve", confirm: "Confirm approval", target: /Check status/, command: "decide_approval",
    args: { workspaceId: "w1", approvalId: "req-1", approve: true }, success: /Check status: approved/ },
  { view: "Activity", action: "Stop run", confirm: "Confirm stop", target: /@bot.*Desktop/, command: "control_agent",
    args: { workspaceId: "w1", agent: "bot", action: "stop_run", reason: "" }, success: /Signed request sent to @bot/ },
];

test.each(actions)("$action waits for explicit confirmation and dispatches only once", async ({ view, action, confirm, target, command, args, success }) => {
  await openAction(view, action);
  const prompt = within(screen.getByRole("group", { name: new RegExp(action, "i") }));
  expect(prompt.getByText(target)).toBeTruthy();
  expect(document.activeElement).toBe(prompt.getByRole("button", { name: "Cancel" }));
  expect(invoke).not.toHaveBeenCalledWith(command, expect.anything());
  const commit = prompt.getByRole("button", { name: confirm });
  act(() => { fireEvent.click(commit); fireEvent.click(commit); });
  expect((await screen.findByRole("status")).textContent).toMatch(success);
  expect(invoke.mock.calls.filter(([name]) => name === command)).toEqual([[command, args]]);
  expect(window.confirm).not.toHaveBeenCalled();
});

test.each(actions)("canceling $action closes the prompt without sending a request", async ({ view, action, command }) => {
  const trigger = await openAction(view, action);
  const prompt = screen.getByRole("group", { name: new RegExp(action, "i") });
  fireEvent.click(within(prompt).getByRole("button", { name: "Cancel" }));
  expect(prompt.isConnected).toBe(false);
  expect(document.activeElement).toBe(trigger);
  expect(invoke).not.toHaveBeenCalledWith(command, expect.anything());
  expect(window.confirm).not.toHaveBeenCalled();
});

test.each(actions)("switching workspace discards a pending $action prompt", async ({ view, action, confirm, command }) => {
  await openAction(view, action);
  const commit = screen.getByRole("button", { name: confirm });
  fireEvent.change(screen.getByRole("combobox", { name: "Workspace" }), { target: { value: "w2" } });
  await waitFor(() => expect((screen.getByRole("combobox", { name: "Workspace" }) as HTMLSelectElement).value).toBe("w2"));
  fireEvent.click(screen.getByRole("button", { name: view }));
  await screen.findByRole("button", { name: action });
  expect(screen.queryByRole("button", { name: confirm })).toBeNull();
  fireEvent.click(commit);
  expect(invoke).not.toHaveBeenCalledWith(command, expect.anything());
});

test("does not allow new confirmation in the old workspace while switching", async () => {
  await openAction("Approvals", "Approve");
  const handle = invoke.getMockImplementation()!;
  let finishOpen!: (value: WorkspaceState) => void;
  const opening = new Promise<WorkspaceState>((resolve) => { finishOpen = resolve; });
  invoke.mockImplementation((cmd, args) => cmd === "open_workspace" ? opening : handle(cmd, args));
  fireEvent.change(screen.getByRole("combobox", { name: "Workspace" }), { target: { value: "w2" } });
  const tab = screen.queryByRole("button", { name: "Approvals" });
  if (tab) fireEvent.click(tab);
  expect(screen.queryByRole("button", { name: "Approve" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Confirm approval" })).toBeNull();
  await act(async () => finishOpen(other));
  expect((screen.getByRole("combobox", { name: "Workspace" }) as HTMLSelectElement).value).toBe("w2");
});

test("discards an approval prompt when another device decides the request", async () => {
  await openAction("Approvals", "Approve");
  const commit = screen.getByRole("button", { name: "Confirm approval" });
  current = { ...current, approvals: [{ ...approval, status: "rejected" }] };
  await sync("sf://state");
  await screen.findByText("No pending approval requests.");
  expect(commit.isConnected).toBe(false);
  fireEvent.click(commit);
  expect(invoke).not.toHaveBeenCalledWith("decide_approval", expect.anything());
});

test("discards a stop prompt when a synced replacement run appears", async () => {
  await openAction("Activity", "Stop run");
  const commit = screen.getByRole("button", { name: "Confirm stop" });
  activity = [{ ...run, started_ms: 2500, summary: "Replacement run" }];
  await sync("sf://activity");
  await screen.findByText(/Replacement run/);
  expect(commit.isConnected).toBe(false);
  fireEvent.click(commit);
  expect(invoke).not.toHaveBeenCalledWith("control_agent", expect.anything());
});

test("checks for a replacement run before dispatch even if the UI has not updated", async () => {
  await openAction("Activity", "Stop run");
  activity = [{ ...run, started_ms: 2500, summary: "Replacement run" }];
  fireEvent.click(screen.getByRole("button", { name: "Confirm stop" }));
  expect((await screen.findByRole("alert")).textContent).toMatch(/run has changed/i);
  expect(invoke).not.toHaveBeenCalledWith("control_agent", expect.anything());
});

test("does not dispatch a stop if the workspace changes during the final run check", async () => {
  await openAction("Activity", "Stop run");
  const handle = invoke.getMockImplementation()!;
  let finishCheck!: (value: AgentActivity[]) => void;
  const check = new Promise<AgentActivity[]>((resolve) => { finishCheck = resolve; });
  invoke.mockImplementation((cmd, args) => cmd === "list_activity" ? check : handle(cmd, args));
  invoke.mockClear();
  fireEvent.click(screen.getByRole("button", { name: "Confirm stop" }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("list_activity", { workspaceId: "w1" }));
  fireEvent.change(screen.getByRole("combobox", { name: "Workspace" }), { target: { value: "w2" } });
  await waitFor(() => expect((screen.getByRole("combobox", { name: "Workspace" }) as HTMLSelectElement).value).toBe("w2"));
  await act(async () => finishCheck([run]));
  expect(invoke).not.toHaveBeenCalledWith("control_agent", expect.anything());
});

test.each(actions)("$action still displays a failed native request", async ({ view, action, confirm }) => {
  await openAction(view, action);
  const handle = invoke.getMockImplementation()!;
  invoke.mockImplementation((cmd, args) =>
    cmd === "decide_approval" || cmd === "control_agent" ? Promise.reject("Request was rejected") : handle(cmd, args));
  fireEvent.click(screen.getByRole("button", { name: confirm }));
  expect((await screen.findByRole("alert")).textContent).toBe("Request was rejected");
});

test("Deny still sends an explicit negative decision without approval confirmation", async () => {
  await openAction("Approvals", "Deny");
  expect((await screen.findByRole("status")).textContent).toMatch(/Check status: rejected/);
  expect(invoke).toHaveBeenCalledWith("decide_approval", { workspaceId: "w1", approvalId: "req-1", approve: false });
  expect(screen.queryByRole("group", { name: /approve/i })).toBeNull();
});
