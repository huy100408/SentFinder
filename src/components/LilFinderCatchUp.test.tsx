import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { LilFinderDigest } from "../lib/types";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (cmd: string) => {
    if (cmd === "get_lil_finder_digest") return digest;
    if (cmd === "mark_caught_up") return undefined;
    if (cmd === "attachment_path") return "/tmp/x.png";
    return null;
  }),
  convertFileSrc: (p: string) => p,
}));

import { LilFinderCatchUp } from "./LilFinderCatchUp";
import { invoke } from "@tauri-apps/api/core";

const digest: LilFinderDigest = {
  workspace_id: "w1",
  workspace_name: "Demo",
  since: 0,
  now: 1,
  first_join: true,
  greeting: "Hey! Welcome to Demo!",
  completed: [
    {
      task_id: "t-1",
      title: "Build",
      agent: "codex",
      device_name: "Win",
      highlights: ["ok"],
      report_path: "reports/handoff-t-1.md",
      event_id: "e1",
      completed_at: 1,
    },
  ],
  new_attachments: [],
  new_reports: [],
  pending_approvals: [],
  by_agent: [],
  total_events: 1,
  headline: "Crew was busy",
};

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("LilFinderCatchUp", () => {
  it("renders digest and calls mark_caught_up", async () => {
    const onDock = vi.fn();
    render(<LilFinderCatchUp workspaceId="w1" onDock={onDock} onScrollToEvent={() => {}} />);
    await screen.findByText("Hey! Welcome to Demo!");
    expect(screen.getByText("Build · @codex")).toBeTruthy();
    fireEvent.click(screen.getByText("Got it, thanks Lil Finder!"));
    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith("mark_caught_up", { workspaceId: "w1" });
    });
    expect(onDock).toHaveBeenCalled();
  });

  it("offers buttons to open the AI panel", async () => {
    const onOpenFinder = vi.fn();
    render(<LilFinderCatchUp workspaceId="w1" onDock={() => {}} onScrollToEvent={() => {}} onOpenFinder={onOpenFinder} />);
    await screen.findByText("Hey! Welcome to Demo!");
    fireEvent.click(screen.getByRole("button", { name: /Chat with Lil Finder/ }));
    fireEvent.click(screen.getByRole("button", { name: /Catch me up/ }));
    expect(onOpenFinder.mock.calls).toEqual([["chat"], ["catchup"]]);
  });

  it("says all quiet when nothing happened", async () => {
    Object.assign(digest, { first_join: false, completed: [], total_events: 0 });
    render(<LilFinderCatchUp workspaceId="w1" onDock={() => {}} onScrollToEvent={() => {}} />);
    expect(await screen.findByText("Welcome back — all quiet")).toBeTruthy();
  });
});
