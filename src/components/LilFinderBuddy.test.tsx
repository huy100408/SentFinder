import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Agent, FeedEvent, LilFinderDigest } from "../lib/types";

const digest: LilFinderDigest = {
  workspace_id: "w1", workspace_name: "Demo", since: 0, now: 1, first_join: false, greeting: "Hi!", completed: [],
  new_attachments: [], new_reports: [], pending_approvals: [], by_agent: [], total_events: 0, headline: "Quiet",
};

vi.mock("../lib/api", () => ({
  getLilFinderDigest: vi.fn(async () => digest),
  markCaughtUp: vi.fn(async () => undefined),
  decideApproval: vi.fn(async () => ({ status: "approved" })),
  attachmentPath: vi.fn(async () => "/tmp/x.png"),
  convertFileSrc: (p: string) => p,
}));

import { LilFinderBuddy, LilFinderDock } from "./LilFinderBuddy";

afterEach(() => { cleanup(); Object.assign(digest, { first_join: false, completed: [] }); });

const ev = (id: string, device = "other"): FeedEvent => ({ id, ts: 1, kind: "message", author: "a", device_id: device, text: "x", mentions: [], to_agents: [], attachments: [], task_id: null, approval_id: null, pipeline_run_id: null, report_path: null });
const agent = (status: Agent["status"]): Agent => ({ handle: "hermes", display_name: "Hermes", device_id: null, status, last_active: 0 });

describe("LilFinderBuddy", () => {
  it("shows the mascot inside a button and shows sparkles when working", () => {
    const onClick = vi.fn();
    const { rerender } = render(<LilFinderBuddy onClick={onClick} />);
    expect(screen.getByRole("button", { name: "Lil Finder" }).querySelector("img")?.getAttribute("src")).toBe("/lil-finder.png");
    expect(screen.queryAllByTestId("lf-spark")).toHaveLength(0);
    rerender(<LilFinderBuddy onClick={onClick} working />);
    expect(screen.getAllByTestId("lf-spark").length).toBeGreaterThan(0);
    fireEvent.click(screen.getByRole("button", { name: "Lil Finder" }));
    expect(onClick).toHaveBeenCalled();
  });
});

describe("LilFinderDock", () => {
  it("badge click toggles the digest card", async () => {
    render(<LilFinderDock workspaceId="w1" onScrollToEvent={() => {}} />);
    const badge = screen.getByRole("button", { name: "Lil Finder catch-up" });
    expect(screen.queryByTestId("lf-digest")).toBeNull();
    fireEvent.click(badge);
    expect(await screen.findByText("Welcome back — all quiet")).toBeTruthy();
    expect(badge.getAttribute("aria-pressed")).toBe("true");
    fireEvent.click(badge);
    await waitFor(() => expect(screen.queryByTestId("lf-digest")).toBeNull());
    expect(badge.getAttribute("aria-pressed")).toBe("false");
  });

  it("auto-opens the digest when something is new", async () => {
    Object.assign(digest, { first_join: true });
    render(<LilFinderDock workspaceId="w1" onScrollToEvent={() => {}} />);
    expect(await screen.findByTestId("lf-digest")).toBeTruthy();
  });

  it("sparkles while an agent is working and excited on new activity from others", async () => {
    const { rerender } = render(<LilFinderDock workspaceId="w1" agents={[agent("idle")]} events={[ev("1")]} selfDeviceId="me" onScrollToEvent={() => {}} />);
    expect(screen.queryAllByTestId("lf-spark")).toHaveLength(0);
    rerender(<LilFinderDock workspaceId="w1" agents={[agent("working")]} events={[ev("1")]} selfDeviceId="me" onScrollToEvent={() => {}} />);
    expect(screen.getAllByTestId("lf-spark").length).toBeGreaterThan(0);
    await new Promise((r) => setTimeout(r, 1600)); // past the initial-load window
    rerender(<LilFinderDock workspaceId="w1" agents={[agent("working")]} events={[ev("1"), ev("2", "other")]} selfDeviceId="me" onScrollToEvent={() => {}} />);
    await waitFor(() => expect(document.querySelector('.lf-mascot[data-mood="excited"]')).toBeTruthy());
    expect(screen.getByLabelText("1 new")).toBeTruthy();
  });
});
