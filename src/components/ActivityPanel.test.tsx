import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AgentActivity } from "../lib/types";
import { ActivityPanel, ActivityStrip, sortActivity } from "./ActivityPanel";

const NOW = 1_800_000_000_000;
const mk = (over: Partial<AgentActivity> = {}): AgentActivity => ({
  agent: "hermes-mac", device_id: "d1", device_name: "Huy's MacBook", platform: "macos", state: "running",
  summary: "Verify restored sky-blue UI (t-c66dfa57) from @hermes", from: ["hermes"], task_ids: ["t-c66dfa57"], event_ids: ["ev1"],
  started_ms: NOW - 73_000, updated_ms: NOW - 1000, finished_ms: null, exit_code: null, runs_today: 3,
  tail: ["$ hermes chat -Q -q", "reading inbox…", "x".repeat(400)], command: "hermes", ...over,
});

beforeEach(() => { vi.useFakeTimers({ toFake: ["Date", "setInterval", "clearInterval"] }); vi.setSystemTime(NOW); });
afterEach(() => { cleanup(); vi.useRealTimers(); });

describe("ActivityPanel", () => {
  it("renders device, platform, state badge, summary, elapsed, links and the streaming tail", () => {
    render(<ActivityPanel activity={[mk()]} onClose={() => {}} />);
    expect(screen.getByText("@hermes-mac")).toBeTruthy();
    expect(screen.getByText(/Huy's MacBook · Mac/)).toBeTruthy();
    expect(screen.getByLabelText("macOS")).toBeTruthy();
    const badge = screen.getByTestId("activity-state");
    expect(badge.textContent).toBe("Working");
    expect(badge.querySelector(".ac-pulse")).toBeTruthy();
    expect(screen.getByText(/Verify restored sky-blue UI/)).toBeTruthy();
    expect(screen.getByTestId("activity-elapsed").textContent).toContain("Working for 1:13");
    expect(screen.getByText("3 runs today")).toBeTruthy();
    expect(screen.getByText("from @hermes")).toBeTruthy();
    const log = screen.getByRole("log", { name: "@hermes-mac output" });
    expect(log.textContent).toContain("reading inbox…");
    // Wrapped, never a sideways scrollbar.
    expect(log.className).toContain("ac-tail");
  });

  it("ticks the elapsed timer while running", () => {
    render(<ActivityPanel activity={[mk()]} onClose={() => {}} />);
    vi.advanceTimersByTime(5000);
    return vi.waitFor(() => expect(screen.getByTestId("activity-elapsed").textContent).toContain("1:18"));
  });

  it("finished runs show a frozen duration and collapse their output behind a toggle", () => {
    render(<ActivityPanel activity={[mk({ state: "failed", finished_ms: NOW - 50_000, exit_code: 2 })]} onClose={() => {}} />);
    expect(screen.getByTestId("activity-state").textContent).toBe("Failed");
    expect(screen.getByTestId("activity-state").querySelector(".ac-pulse")).toBeNull();
    expect(screen.getByTestId("activity-elapsed").textContent).toContain("Failed after 0:23 · exit 2");
    expect(screen.queryByRole("log")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: /Show output/ }));
    expect(screen.getByRole("log")).toBeTruthy();
  });

  it("task chips jump to the related feed event", () => {
    const open = vi.fn();
    render(<ActivityPanel activity={[mk()]} onClose={() => {}} onOpenEvent={open} />);
    fireEvent.click(screen.getByRole("button", { name: "t-c66dfa57" }));
    expect(open).toHaveBeenCalledWith("ev1");
  });

  it("lists active agents first and shows a friendly empty state", () => {
    const sorted = sortActivity([mk({ agent: "codex", state: "done", updated_ms: NOW }), mk({ agent: "claude", state: "waking", updated_ms: 1 })]);
    expect(sorted[0].agent).toBe("claude");
    const { rerender } = render(<ActivityPanel activity={[]} onClose={() => {}} />);
    expect(screen.getByText("No agent activity yet")).toBeTruthy();
    const close = vi.fn();
    rerender(<ActivityPanel activity={[]} onClose={close} />);
    fireEvent.click(screen.getByRole("button", { name: "Close Activity" }));
    expect(close).toHaveBeenCalled();
  });
});

describe("ActivityStrip", () => {
  it("is hidden while every agent is quiet", () => {
    render(<ActivityStrip activity={[mk({ state: "done" }), mk({ agent: "codex", state: "idle" })]} onOpen={() => {}} />);
    expect(screen.queryByTestId("activity-strip")).toBeNull();
  });

  it("shows who is working, where, and opens the panel on click", () => {
    const onOpen = vi.fn();
    render(<ActivityStrip activity={[mk(), mk({ agent: "codex", device_name: "PC", platform: "windows", state: "waking" })]} onOpen={onOpen} />);
    const strip = screen.getByTestId("activity-strip");
    expect(strip.textContent).toContain("@hermes-mac");
    expect(strip.textContent).toContain("is working");
    expect(strip.textContent).toContain("(Mac)");
    expect(strip.textContent).toContain("+1 more");
    fireEvent.click(strip);
    expect(onOpen).toHaveBeenCalled();
  });
});
