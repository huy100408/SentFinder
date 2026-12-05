import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { CrewHub } from "./CrewHub";
import { Header } from "./Header";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const call = vi.mocked(invoke);
afterEach(() => { cleanup(); vi.clearAllMocks(); });
const devices = [{ id: "d1", name: "Laptop" }];

test("opens on Plan with recipes + goal, switches tabs, hidden when closed", async () => {
  call.mockImplementation(async (cmd) => (cmd === "recipe_list" ? [] : cmd === "delivery_inbox" ? [] : []));
  const { rerender } = render(<CrewHub workspaceId="ws" devices={devices} open={false} onClose={() => {}} />);
  expect(screen.queryByRole("tablist")).toBeNull();
  rerender(<CrewHub workspaceId="ws" devices={devices} open onClose={() => {}} />);
  expect(screen.getByRole("tab", { name: "Plan", selected: true })).toBeTruthy();
  expect(screen.getByLabelText("Goal")).toBeTruthy();
  expect(screen.getByLabelText("Crew recipes")).toBeTruthy();
  fireEvent.click(screen.getByRole("tab", { name: "Inbox" }));
  expect(screen.getByLabelText("Delivery inbox")).toBeTruthy();
  await waitFor(() => expect(call.mock.calls.map((c) => c[0])).toContain("delivery_inbox"));
  fireEvent.click(screen.getByRole("tab", { name: "Connect" }));
  expect(screen.queryByLabelText("Delivery inbox")).toBeNull();
});

test("Header exposes a single Crew entry that calls onPanel('crew')", () => {
  const onPanel = vi.fn();
  const state = { workspace: { name: "w", security: { safety_gate: true } }, summary: { id: "ws" } } as never;
  render(<Header state={state} theme="sky" setTheme={() => {}} panel={null} onPanel={onPanel} onSecurity={() => {}} onError={() => {}} thinking={false} />);
  fireEvent.click(screen.getAllByRole("button", { name: "Crew" })[0]);
  expect(onPanel).toHaveBeenCalledWith("crew");
  expect(screen.getAllByRole("button", { name: "Crew" })).toHaveLength(1);
});
