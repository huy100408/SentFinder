import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { TaskRuns } from "./TaskRuns";
import { pickFolder } from "../lib/api";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("../lib/api", () => ({ pickFolder: vi.fn() }));
const call = vi.mocked(invoke);
afterEach(() => { cleanup(); vi.clearAllMocks(); });

const plan = {
  version: 1, id: "plan_1", workspace_id: "ws", goal: "Ship it", revision: 1, created_ms: 1, state: "running", budget: { max_tokens: null, max_usd: null },
  tasks: [{ id: "task_1", title: "Build", objective: "o", assigned_agent: "claude", assigned_device_id: "d", depends_on: [], test_commands: ["cargo test"], reviewer_agent: "hermes", reviewer_device_id: "d" }],
};
const gate = { actor_agent: "sentfinder", actor_device_id: "d", subject_sha256: "a".repeat(64), passed: true, evidence: [] };
const run = (status: string) => ({ version: 1, plan_id: "plan_1", task_id: "task_1", attempt: 1, base_commit: "b", head_commit: "c", worktree_id: "w", status, test: gate, review: null });

function backend(status: string | null, extra: Record<string, unknown> = {}) {
  call.mockImplementation(async (cmd: string) => {
    if (cmd === "plan_list") return [plan];
    if (cmd === "task_run_get") return status ? run(status) : null;
    if (cmd in extra) return extra[cmd];
    return null;
  });
}

test("prepare needs a chosen repo folder", async () => {
  backend(null, { task_prepare_worktree: run("running") });
  vi.mocked(pickFolder).mockResolvedValue("C:/repo");
  render(<TaskRuns workspaceId="ws" />);
  const prep = await screen.findByRole("button", { name: "Prepare worktree" });
  expect((prep as HTMLButtonElement).disabled).toBe(true);
  fireEvent.click(screen.getByRole("button", { name: "Choose repo folder" }));
  await waitFor(() => expect((screen.getByRole("button", { name: "Prepare worktree" }) as HTMLButtonElement).disabled).toBe(false));
  fireEvent.click(screen.getByRole("button", { name: "Prepare worktree" }));
  await waitFor(() => expect(call).toHaveBeenCalledWith("task_prepare_worktree", { workspaceId: "ws", planId: "plan_1", taskId: "task_1", repoPath: "C:/repo" }));
});

test("run checks shows the exact argv and only confirms after the user agrees", async () => {
  backend("running", { task_run_preview: [["cargo", "test", "-p", "my crate"]], task_run_gates: run("reviewing") });
  render(<TaskRuns workspaceId="ws" />);
  fireEvent.click(await screen.findByRole("button", { name: "Run checks" }));
  expect(await screen.findByText('cargo test -p "my crate"')).toBeTruthy();
  expect(call.mock.calls.some((c) => c[0] === "task_run_gates")).toBe(false);
  fireEvent.click(screen.getByRole("button", { name: "Run these commands" }));
  await waitFor(() => expect(call).toHaveBeenCalledWith("task_run_gates", { workspaceId: "ws", planId: "plan_1", taskId: "task_1", confirmRunLocal: true }));
});

test("review verdict is operator-confirmed with no reporter identity", async () => {
  backend("reviewing", { task_record_review: run("awaiting_merge") });
  render(<TaskRuns workspaceId="ws" />);
  const pass = await screen.findByRole("button", { name: "Confirm review: pass" });
  expect((pass as HTMLButtonElement).disabled).toBe(true);
  fireEvent.change(screen.getByLabelText("Review summary"), { target: { value: "Reviewer says fine" } });
  fireEvent.click(screen.getByRole("button", { name: "Confirm review: pass" }));
  await waitFor(() => expect(call).toHaveBeenCalledWith("task_record_review", { workspaceId: "ws", planId: "plan_1", taskId: "task_1", subjectSha: "a".repeat(64), passed: true, summary: "Reviewer says fine" }));
  expect(await screen.findByRole("button", { name: "Merge" })).toBeTruthy();
});

test("backend refusals are shown", async () => {
  call.mockImplementation(async (cmd: string) => {
    if (cmd === "plan_list") return [plan];
    if (cmd === "task_run_get") return run("awaiting_merge");
    throw new Error("the delivery has not been accepted locally");
  });
  render(<TaskRuns workspaceId="ws" />);
  fireEvent.click(await screen.findByRole("button", { name: "Merge" }));
  expect((await screen.findByRole("alert")).textContent).toContain("not been accepted");
});
