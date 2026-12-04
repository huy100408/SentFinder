import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Sidebar } from "./Sidebar";
import { Header } from "./Header";
import type { Agent, Device, WorkspaceState } from "../lib/types";

afterEach(cleanup);

const mac: Device = { id: "d1", name: "Mac", platform: "macos", connection: "direct_p2p_wan", ping_ms: 103, last_seen_timestamp: 0, is_host: false };
const agent: Agent = { handle: "hermes-mac", display_name: "Hermes", device_id: "d1", status: "working", last_active: 0 };

function makeState(over: Partial<{ peers: Device[]; agents: Agent[]; gate: boolean }> = {}): WorkspaceState {
  return {
    summary: { id: "w1", name: "Crew HQ", path: "/x", role: "host", lan_code: "SF-4269", join_code: `sf1:${"pmrhmir2".repeat(10)}` },
    workspace: {
      version: 1, id: "w1", name: "Crew HQ", created_at: 0, host_device_id: "d0", auth_token: "", lan_code: "SF-4269",
      devices: [], agents: over.agents ?? [], security: { safety_gate: over.gate ?? true, approval_timeout_secs: 60, quick_routing: true },
    },
    tasks: [], approvals: [], pipelines: [], runs: [], rules: [], this_device_id: "d0", peers: over.peers ?? [],
  };
}

describe("Sidebar", () => {
  it("renders the Lil Finder mascot image beside SentFinder and the cozy agent mesh subtitle", () => {
    const { container } = render(<Sidebar state={makeState()} workspaces={[]} unread={new Set()} onSwitch={() => {}} onAdded={async () => {}} />);
    const img = container.querySelector(".sf-brand img") as HTMLImageElement;
    expect(img).toBeTruthy();
    expect(img.getAttribute("src")).toBe("/lil-finder.png");
    expect(screen.getByText("SentFinder")).toBeTruthy();
    expect(screen.getByText("cozy agent mesh")).toBeTruthy();
  });

  it("lists devices with latency and agents with their device, with friendly empty states", () => {
    const { rerender } = render(<Sidebar state={makeState()} workspaces={[]} unread={new Set()} onSwitch={() => {}} onAdded={async () => {}} />);
    expect(screen.getByText("No devices yet")).toBeTruthy();
    expect(screen.getByText("No agents yet")).toBeTruthy();
    rerender(<Sidebar state={makeState({ peers: [mac], agents: [agent] })} workspaces={[]} unread={new Set()} onSwitch={() => {}} onAdded={async () => {}} />);
    expect(screen.getByText("Direct P2P · 103ms")).toBeTruthy();
    expect(screen.getByText("@hermes-mac")).toBeTruthy();
    expect(screen.getByText("Mac · working")).toBeTruthy();
    expect(screen.getByLabelText("Working")).toBeTruthy();
    expect(screen.getAllByLabelText("Online").length).toBeGreaterThan(0);
  });

  it("switches workspaces from the dropdown and shows Ctrl/Cmd+N hints and unread dots", () => {
    const onSwitch = vi.fn();
    const list = [
      { id: "w1", name: "Crew HQ", path: "/x", role: "host" as const, lan_code: "", join_code: "" },
      { id: "w2", name: "Side Quest", path: "/y", role: "client" as const, lan_code: "", join_code: "" },
    ];
    render(<Sidebar state={makeState()} workspaces={list} unread={new Set(["w2"])} onSwitch={onSwitch} onAdded={async () => {}} />);
    fireEvent.click(screen.getByRole("button", { name: /Crew HQ.*Host/ }));
    expect(screen.getByText(/\+2$/)).toBeTruthy();
    expect(screen.getByLabelText("Unread")).toBeTruthy();
    expect(screen.getByRole("button", { name: /Create workspace/ })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /Side Quest/ }));
    expect(onSwitch).toHaveBeenCalledWith("w2");
  });
});

describe("Header", () => {
  const noop = () => {};
  it("shows the workspace title and pill tools with an active highlight", () => {
    const { container } = render(<Header state={makeState()} theme="sky" setTheme={noop} panel="rules" onPanel={noop} onSecurity={noop} onError={noop} thinking={false} />);
    expect(screen.getByRole("heading", { name: "Crew HQ" })).toBeTruthy();
    for (const name of ["Rules", "Pipelines", "Live", "Lil Finder"]) expect(screen.getByRole("button", { name })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Rules" }).getAttribute("aria-pressed")).toBe("true");
    expect(container.querySelectorAll(".sf-pill-highlight").length).toBe(1);
    expect((screen.getByRole("checkbox", { name: "Safety Gate" }) as HTMLInputElement).checked).toBe(true);
    expect(screen.getByText("Sky Cloud")).toBeTruthy();
  });

  it("forwards pill clicks to onPanel", () => {
    const onPanel = vi.fn();
    render(<Header state={makeState()} theme="sky" setTheme={noop} panel={null} onPanel={onPanel} onSecurity={noop} onError={noop} thinking={false} />);
    fireEvent.click(screen.getByRole("button", { name: "Live" }));
    expect(onPanel).toHaveBeenCalledWith("live");
    fireEvent.click(screen.getByRole("button", { name: "Lil Finder" }));
    expect(onPanel).toHaveBeenCalledWith("finder");
  });
});
