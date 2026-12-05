import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { Schedules } from "./Schedules";
import type { ScheduleView } from "../lib/schedules";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const ipc = vi.mocked(invoke);
const morning: ScheduleView = {
  id: "s-morning", name: "Morning check", cron: "0 9 * * *", to: ["bot"],
  text: "Check the build", kind: "message", enabled: true, created_by: "claude", created_ms: 1,
  emitter_device_id: "pc", emitter_name: "Work PC", can_approve_here: true, approved_here: false,
  valid: true, next_runs_ms: [], last_run_ms: null, description: "Every day at 09:00",
};
const props = { open: true, workspaceId: "ws1", agents: ["bot"], onClose: () => {} };

beforeEach(() => { ipc.mockReset(); });
afterEach(cleanup);

it("requires review of the exact draft before enabling or running it", async () => {
  let approved = false;
  ipc.mockImplementation(async (command) => {
    if (command === "list_schedules") return [{ ...morning, approved_here: approved }];
    if (command === "approve_schedule") { approved = true; return morning; }
    if (command === "run_schedule_now") return ["sched-message"];
    throw new Error(command);
  });
  render(<Schedules {...props} />);
  expect(await screen.findByText("Morning check")).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Run now" })).toBeNull();
  expect(screen.getByText("Check the build")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "Approve recurring runs" }));
  await waitFor(() => expect(ipc).toHaveBeenCalledWith("approve_schedule", {
    workspaceId: "ws1", schedule: {
      id: "s-morning", name: "Morning check", cron: "0 9 * * *", to: ["bot"],
      text: "Check the build", kind: "message", enabled: true, created_by: "claude", created_ms: 1,
      emitter_device_id: "pc",
    },
  }));
  fireEvent.click(await screen.findByRole("button", { name: "Run now" }));
  expect(await screen.findByText("Schedule posted.")).toBeTruthy();
});

it("previews the Monday preset and saves it as an unapproved draft", async () => {
  ipc.mockImplementation(async (command) => {
    if (command === "list_schedules") return [];
    if (command === "next_runs") return { ok: true, error: null, description: "Every Monday at 10:00", runs_ms: [1796634000000] };
    if (command === "save_schedule") return morning;
    throw new Error(command);
  });
  render(<Schedules {...props} />);
  fireEvent.click(await screen.findByRole("button", { name: "New schedule" }));
  fireEvent.click(screen.getByRole("button", { name: "Monday at 10:00" }));
  fireEvent.change(screen.getByRole("textbox", { name: "Name" }), { target: { value: "Monday review" } });
  fireEvent.click(screen.getByRole("checkbox", { name: "@bot" }));
  fireEvent.change(screen.getByRole("textbox", { name: "Message or task instructions" }), { target: { value: "Review the build" } });
  expect(await screen.findByText(/Every Monday at 10:00/)).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "Save draft" }));
  await waitFor(() => expect(ipc).toHaveBeenCalledWith("save_schedule", {
    workspaceId: "ws1", schedule: expect.objectContaining({ name: "Monday review", cron: "0 10 * * MON", to: ["bot"], text: "Review the build" }),
  }));
  expect(ipc.mock.calls.some(([command]) => command === "approve_schedule")).toBe(false);
});
