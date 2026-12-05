import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AgentActivity, ActivityStep } from "../lib/types";

const invoke = vi.hoisted(() => vi.fn(async (_cmd: string, _args?: Record<string, unknown>) => ({ id: "c1" })));
vi.mock("@tauri-apps/api/core", () => ({ invoke, convertFileSrc: (p: string) => p }));

import { ActivityPanel, ActivityStrip, sortActivity } from "./ActivityPanel";

const NOW = 1_800_000_000_000;
const mk = (over: Partial<AgentActivity> = {}): AgentActivity => ({
  agent: "hermes-mac", device_id: "d1", device_name: "Huy's MacBook", platform: "macos", state: "running",
  summary: "Verify restored sky-blue UI (t-c66dfa57) from @hermes", from: ["hermes"], task_ids: ["t-c66dfa57"], event_ids: ["ev1"],
  started_ms: NOW - 73_000, updated_ms: NOW - 1000, finished_ms: null, exit_code: null, runs_today: 3,
  tail: ["$ hermes chat -Q -q", "reading inbox…", "x".repeat(400)], command: "hermes", ...over,
});

beforeEach(() => { invoke.mockClear(); vi.useFakeTimers({ toFake: ["Date", "setInterval", "clearInterval"] }); vi.setSystemTime(NOW); });
afterEach(() => { cleanup(); vi.useRealTimers(); });

describe("ActivityPanel", () => {
  it("sends a steering note and a separate handoff request", async () => {
    const notify = vi.fn();
    render(<ActivityPanel activity={[mk()]} onClose={() => {}} workspaceId="w1" notify={notify} />);
    fireEvent.click(screen.getByRole("button", { name: "Steer" }));
    fireEvent.change(screen.getByLabelText("Steering note"), { target: { value: "  Use blue  " } });
    fireEvent.click(screen.getByRole("button", { name: "Send note" }));
    await waitFor(() => expect(notify).toHaveBeenCalledWith("Steering note sent to @hermes-mac."));
    expect(invoke).toHaveBeenCalledWith("steer_agent", { workspaceId: "w1", agent: "hermes-mac", text: "Use blue" });
    fireEvent.click(screen.getByRole("button", { name: "Hand off" }));
    fireEvent.change(screen.getByLabelText("Trusted destination agent"), { target: { value: "@helper" } });
    fireEvent.click(screen.getByRole("button", { name: "Request handoff" }));
    await waitFor(() => expect(notify).toHaveBeenCalledWith(expect.stringContaining("checks trust")));
    expect(invoke).toHaveBeenCalledWith("handoff_task", { workspaceId: "w1", agent: "hermes-mac", to: "helper", note: null });
  });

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

const step = (kind: ActivityStep["kind"], title: string, detail = "", ago = 10_000): ActivityStep => ({ ts: NOW - ago, kind, title, detail });

describe("ActivityPanel live coordination", () => {
  it("renders steps (command mono, message plain, error flagged), the queue and the raw output behind a toggle", () => {
    render(<ActivityPanel activity={[mk({
      steps: [
        step("received", "Task received", "", 60_000), step("command", "$ git status --short", "", 30_000), step("command", "npm test", "", 25_000),
        step("message", "Reading the inbox now…", "Reading the inbox now… then the repo", 20_000), step("tool", "get_inbox", "limit=5", 15_000), step("error", "npm ERR! exit 1", "x".repeat(300), 5_000),
      ],
      queue: [{ event_id: "q1", summary: "Check the build", from: "hermes", received_ms: NOW - 5000 }, { event_id: "q2", summary: "Then deploy", from: "@user", received_ms: NOW - 4000 }],
    })]} onClose={() => {}} />);
    const steps = screen.getByRole("log", { name: "@hermes-mac steps" });
    expect(steps.tagName).toBe("OL");
    expect(steps.querySelectorAll("li")).toHaveLength(6);
    const cmds = [...steps.querySelectorAll("code.ac-step-cmd")].map((c) => c.textContent);
    expect(cmds).toEqual(["$ git status --short", "$ npm test"]); // `$ ` is added when missing
    expect(steps.querySelector('li[data-kind="message"] .ac-step-text')?.textContent).toBe("Reading the inbox now… then the repo");
    expect(steps.querySelector('li[data-kind="message"] code')).toBeNull();
    expect(steps.querySelector('li[data-kind="error"]')?.textContent).toContain("npm ERR! exit 1");
    expect(steps.querySelector('li[data-kind="tool"] .ac-step-detail')?.textContent).toBe("limit=5");
    const queue = screen.getByTestId("activity-queue");
    expect(queue.textContent).toContain("Queued: 2");
    expect(queue.textContent).toContain("Check the build");
    expect(queue.textContent).toContain("from @hermes");
    // The raw tail is secondary once steps exist: hidden until asked for.
    expect(screen.queryByRole("log", { name: "@hermes-mac output" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: /Show output/ }));
    expect(screen.getByRole("log", { name: "@hermes-mac output" })).toBeTruthy();
  });

  it("shows who paused the agent and why, the stalled badge, and the end reason of a finished run", () => {
    const { rerender } = render(<ActivityPanel activity={[mk({ paused: true, paused_by: "@hermes", pause_reason: "waiting for the Mac to cool down", paused_ms: NOW - 1000, queue: [{ event_id: "q1", summary: "Next", from: "hermes", received_ms: NOW }], state: "idle" })]} onClose={() => {}} />);
    const banner = screen.getByTestId("activity-paused");
    expect(banner.textContent).toContain("Paused by @hermes");
    expect(banner.textContent).toContain("waiting for the Mac to cool down");
    expect(banner.textContent).toContain("queue on hold");
    expect(screen.getByTestId("activity-state").textContent).toBe("Paused");

    rerender(<ActivityPanel activity={[mk({ stalled_since_ms: NOW - 60_000, last_progress_ms: NOW - 6.4 * 60_000 })]} onClose={() => {}} />);
    expect(screen.getByTestId("activity-stalled").textContent).toContain("No progress for 6m");
    expect(screen.queryByTestId("activity-paused")).toBeNull();

    rerender(<ActivityPanel activity={[mk({ state: "failed", finished_ms: NOW - 50_000, exit_code: 2, end_reason: "timed_out", end_detail: "no result after 30 min", stalled_since_ms: NOW - 1000 })]} onClose={() => {}} />);
    expect(screen.getByTestId("activity-end").textContent).toBe("Timed out — no result after 30 min");
    expect(screen.queryByTestId("activity-stalled")).toBeNull(); // only while running

    rerender(<ActivityPanel activity={[mk({ state: "done", finished_ms: NOW - 50_000, end_reason: "stopped", end_detail: "by @hermes: too slow" })]} onClose={() => {}} />);
    expect(screen.getByTestId("activity-end").textContent).toBe("Stopped — by @hermes: too slow");
  });

  it("older peers without the new fields still render without extras", () => {
    render(<ActivityPanel activity={[mk()]} onClose={() => {}} workspaceId="w1" />);
    expect(screen.queryByTestId("activity-queue")).toBeNull();
    expect(screen.queryByTestId("activity-paused")).toBeNull();
    expect(screen.queryByTestId("activity-stalled")).toBeNull();
    expect(screen.queryByTestId("activity-end")).toBeNull();
    expect(screen.queryByRole("log", { name: /steps/ })).toBeNull();
  });

  it("Stop this run / Pause call control_agent with the right args and toast; remote note in the tooltip", async () => {
    const notify = vi.fn();
    render(<ActivityPanel activity={[mk()]} onClose={() => {}} workspaceId="w1" notify={notify} />);
    const stop = screen.getByRole("button", { name: /Stop this run/ });
    expect(stop.getAttribute("title")).toContain("Remote agents only obey if their device trusts you");
    fireEvent.click(stop);
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("control_agent", { workspaceId: "w1", agent: "hermes-mac", action: "stop_run", reason: expect.stringMatching(/\S/) }));
    await waitFor(() => expect(notify).toHaveBeenCalledWith(expect.stringContaining("stop its current run")));
    expect(notify.mock.calls[0][0]).toContain("trusts you");
    fireEvent.click(screen.getByRole("button", { name: /^Pause/ }));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("control_agent", { workspaceId: "w1", agent: "hermes-mac", action: "pause", reason: expect.any(String) }));
    expect(screen.queryByRole("button", { name: "Resume" })).toBeNull();
  });

  it("a paused agent offers Resume (not Pause) and a quiet agent has no Stop button", async () => {
    const notify = vi.fn();
    render(<ActivityPanel activity={[mk({ state: "idle", paused: true, paused_by: "user" })]} onClose={() => {}} workspaceId="w1" notify={notify} />);
    expect(screen.queryByRole("button", { name: /Stop this run/ })).toBeNull();
    expect(screen.queryByRole("button", { name: /^Pause/ })).toBeNull();
    expect(screen.getByTestId("activity-paused").textContent).toContain("Paused by you");
    fireEvent.click(screen.getByRole("button", { name: /Resume/ }));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("control_agent", { workspaceId: "w1", agent: "hermes-mac", action: "resume", reason: expect.any(String) }));
    await waitFor(() => expect(notify).toHaveBeenCalledWith(expect.stringContaining("resume")));
  });

  it("reports a failed control request as an error toast", async () => {
    invoke.mockRejectedValueOnce(new Error("no such agent"));
    const notify = vi.fn();
    render(<ActivityPanel activity={[mk()]} onClose={() => {}} workspaceId="w1" notify={notify} />);
    fireEvent.click(screen.getByRole("button", { name: /Stop this run/ }));
    await waitFor(() => expect(notify).toHaveBeenCalledWith(expect.stringContaining("no such agent"), "error"));
  });

  it("follows the newest step unless the user scrolled up", () => {
    const base = [step("command", "$ one", "", 3000), step("command", "$ two", "", 2000)];
    const { rerender } = render(<ActivityPanel activity={[mk({ steps: base })]} onClose={() => {}} />);
    const el = screen.getByRole("log", { name: "@hermes-mac steps" }) as HTMLOListElement;
    const pos = { top: 700 };
    Object.defineProperties(el, {
      scrollHeight: { configurable: true, get: () => 1000 }, clientHeight: { configurable: true, get: () => 300 },
      scrollTop: { configurable: true, get: () => pos.top, set: (v: number) => { pos.top = v; } },
    });
    const scrollTo = vi.fn((o: ScrollToOptions) => { pos.top = Number(o.top) - 300; });
    el.scrollTo = scrollTo as unknown as typeof el.scrollTo;
    fireEvent.scroll(el); // at the bottom: 0px away
    const more = [...base, step("command", "$ three", "", 1000)];
    rerender(<ActivityPanel activity={[mk({ steps: more })]} onClose={() => {}} />);
    expect(scrollTo).toHaveBeenCalledWith(expect.objectContaining({ top: 1000 }));
    scrollTo.mockClear();
    pos.top = 100; fireEvent.scroll(el); // user scrolled up
    rerender(<ActivityPanel activity={[mk({ steps: [...more, step("command", "$ four", "", 500)] })]} onClose={() => {}} />);
    expect(scrollTo).not.toHaveBeenCalled();
    expect(pos.top).toBe(100);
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
