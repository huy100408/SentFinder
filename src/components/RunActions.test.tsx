import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { afterEach, expect, it, vi } from "vitest";
import { RunActions } from "./RunActions";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
afterEach(() => { cleanup(); vi.resetAllMocks(); vi.useRealTimers(); });

const source = { workspaceId: "w1", agent: "hermes", startedMs: 1000 };
const log = {
  record: { started_ms: 1000, finished_ms: 5000, summary: "Local summary", end_reason: "completed", end_detail: "", exit_code: 0, steps: 2 },
  steps: [{ ts: 1000, kind: "received", title: "Request received", detail: "" }, { ts: 5000, kind: "finished", title: "Run finished", detail: "" }],
};

it("replays recorded steps, with pause, speed and manual stepping", async () => {
  vi.mocked(invoke).mockResolvedValueOnce(log);
  render(<RunActions {...source} />);
  fireEvent.click(screen.getByRole("button", { name: "Replay" }));
  await screen.findByText("Request received");
  expect(screen.queryByText("Run finished")).toBeNull();
  vi.useFakeTimers();
  fireEvent.change(screen.getByLabelText("Playback speed"), { target: { value: "2" } });
  fireEvent.click(screen.getByRole("button", { name: "Play" }));
  act(() => vi.advanceTimersByTime(1000));
  fireEvent.click(screen.getByRole("button", { name: "Pause" }));
  act(() => vi.advanceTimersByTime(5000));
  expect(screen.queryByText("Run finished")).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Play" }));
  act(() => vi.advanceTimersByTime(2000));
  expect(screen.getByText("Run finished")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "Previous step" }));
  expect(screen.queryByText("Run finished")).toBeNull();
});

it("does not publish until the user reviews and confirms the redacted Markdown", async () => {
  vi.mocked(invoke).mockImplementation(async (cmd) => {
    if (cmd === "run_markdown") return "# Shareable timeline";
    if (cmd === "share_run") return { id: "published" };
    throw new Error(`Unexpected command: ${cmd}`);
  });
  render(<RunActions {...source} />);
  fireEvent.click(screen.getByRole("button", { name: "Share to workspace" }));
  await screen.findByText("# Shareable timeline");
  expect(invoke).not.toHaveBeenCalledWith("share_run", expect.anything());
  fireEvent.click(screen.getByRole("button", { name: "Confirm share" }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("share_run", expect.objectContaining(source)));
});
