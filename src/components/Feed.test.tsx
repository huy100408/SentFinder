import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Feed, NewMessagesPill } from "./Feed";
import * as api from "../lib/api";
import type { FeedEvent, WorkspaceState } from "../lib/types";

afterEach(cleanup);

const state = {
  summary: { id: "w1" }, this_device_id: "me", peers: [], runs: [], approvals: [],
  workspace: { agents: [{ handle: "hermes", status: "idle", device_id: "mac" }], devices: [] },
} as unknown as WorkspaceState;
const ev = (id: string, text: string, ts = 1_700_000_000_000, extra: Partial<FeedEvent> = {}): FeedEvent => ({
  id, ts, kind: "message", author: "user@Mac", device_id: "me", text, mentions: [], to_agents: [], attachments: [],
  task_id: null, approval_id: null, pipeline_run_id: null, report_path: null, ...extra,
});
const noop = () => {};
const renderFeed = (events: FeedEvent[]) => <Feed events={events} state={state} onOpenLive={noop} onError={noop} />;

describe("Feed cards", () => {
  it("labels file drops without ever resolving them as image thumbnails", () => {
    const attachmentPath = vi.spyOn(api, "attachmentPath").mockResolvedValue("C:/fixture/huge.png");
    try {
      render(renderFeed([ev("drop", "📎 File drop for @hermes: huge.png", undefined, { kind: "system", attachments: ["12345678.png"] })]));
      expect(screen.getByText("Attachment · 12345678")).toBeTruthy();
      expect(attachmentPath).not.toHaveBeenCalled();
      expect(screen.queryByRole("img", { name: "Attachment" })).toBeNull();
    } finally {
      attachmentPath.mockRestore();
    }
  });

  it("renders author, mention chips and groups consecutive messages", () => {
    const { container } = render(renderFeed([ev("a", "hi @hermes please look"), ev("b", "second", 1_700_000_030_000)]));
    expect(screen.getAllByText("user@Mac")).toHaveLength(1); // grouped: header only on the first
    expect(screen.getByText("@hermes").className).toContain("fd-mention");
    expect(screen.getByText("@hermes").querySelector("img")?.getAttribute("src")).toBe("/agents/hermes.png");
    const cards = container.querySelectorAll("article.fd-card");
    expect(cards).toHaveLength(2);
    expect(cards[1].getAttribute("data-grouped")).toBe("true");
    expect(cards[0].getAttribute("data-own")).toBe("true");
  });

  it("keeps long terminal output inside a wrapped pre inside the card", () => {
    const long = `Last login: Fri Dec 4 21:03:23 on ttys015\nbr1an@Mac ~ % hermes sessions list\n${"─".repeat(400)}\nlocal-${"140c155bfc8246ccebe0f0beeddb9e5fc60302a0f7941125f2a1008ef343fafb".repeat(4)}`;
    const { container } = render(renderFeed([ev("t", long)]));
    const pre = container.querySelector("article.fd-card .fd-log pre") as HTMLPreElement;
    expect(pre).toBeTruthy();
    expect(pre.style.whiteSpace).toBe("pre-wrap");
    expect(pre.style.overflowX).not.toMatch(/auto|scroll/);
    expect(pre.textContent).toContain("─".repeat(400));
    expect(container.querySelector(".fd-scroll")).toBeTruthy();
  });
});

describe("Feed status chips", () => {
  const sys = (id: string, text: string, ts = 1_700_000_000_000) => ev(id, text, ts, { kind: "system", author: "hermes-mac" });

  it("renders autopilot receipts and run status as one-line chips, not cards", () => {
    const lines = [
      "📥 Task received — working on it now: Verify UI", "▶️ Now working on: Verify UI", "⏸ @hermes asked @hermes-mac to pause: too slow", "▶ @hermes asked @hermes-mac to resume",
      "⏹ @hermes asked @hermes-mac to stop the run", "⚠️ @hermes-mac has shown no progress for 4 min", "🚫 Ignored pause of @x from @y: not trusted on this device",
    ];
    const { container } = render(renderFeed(lines.map((t, i) => sys(`s${i}`, t, 1_700_000_000_000 + i * 1000))));
    const chips = container.querySelectorAll(".fd-status-chip");
    expect(chips).toHaveLength(lines.length);
    expect(container.querySelectorAll("article.fd-card")).toHaveLength(0);
    expect([...chips].map((c) => c.getAttribute("data-tone"))).toEqual(["info", "go", "warn", "go", "stop", "warn", "stop"]);
    expect(chips[0].textContent).toContain("Task received — working on it now: Verify UI");
    expect(chips[0].getAttribute("title")).toContain("📥");
    expect(chips[0].id).toBe("event-s0"); // still a jump target
  });

  it("keeps other System lines and non-System lines as normal cards", () => {
    const { container } = render(renderFeed([sys("a", "Device Mac joined the workspace"), ev("b", "📥 typed by a person", 1_700_000_100_000), sys("c", "📥 Task received — queued (#2) behind: X", 1_700_000_200_000)]));
    expect(container.querySelectorAll("article.fd-card")).toHaveLength(2);
    expect(container.querySelectorAll(".fd-status-chip")).toHaveLength(1);
    expect(screen.getByText("Device Mac joined the workspace")).toBeTruthy();
  });
});

describe("Feed scrolling", () => {
  function scroller(container: HTMLElement) {
    const el = container.querySelector(".fd-scroll") as HTMLDivElement;
    const m = { scrollTop: 100 };
    Object.defineProperties(el, {
      scrollHeight: { configurable: true, get: () => 2000 },
      clientHeight: { configurable: true, get: () => 500 },
      scrollTop: { configurable: true, get: () => m.scrollTop, set: (v: number) => { m.scrollTop = v; } },
    });
    const scrollTo = vi.fn((o: ScrollToOptions) => { m.scrollTop = Number(o.top) - 500; });
    el.scrollTo = scrollTo as unknown as typeof el.scrollTo;
    return { el, m, scrollTo };
  }

  it("shows a New messages pill with a count when scrolled up, scrolls down on click and then hides", async () => {
    const base = [ev("a", "one"), ev("b", "two", 1_700_000_900_000)];
    const { container, rerender } = render(renderFeed(base));
    const { el, scrollTo } = scroller(container);
    expect(screen.queryByRole("button", { name: /new message/i })).toBeNull();
    fireEvent.scroll(el); // 1400px from the bottom
    await act(async () => { rerender(renderFeed([...base, ev("c", "three", 1_700_001_000_000, { author: "@hermes@Mac", device_id: "mac" })])); });
    const pill = await screen.findByRole("button", { name: "Jump to 1 new message" });
    expect(pill.textContent).toContain("New messages");
    await act(async () => { rerender(renderFeed([...base, ev("c", "three", 1_700_001_000_000, { author: "@hermes@Mac", device_id: "mac" }), ev("d", "four", 1_700_001_100_000, { author: "@hermes@Mac", device_id: "mac" })])); });
    expect(await screen.findByRole("button", { name: "Jump to 2 new messages" })).toBeTruthy();
    scrollTo.mockClear();
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: /Jump to 2 new/ })); });
    expect(scrollTo).toHaveBeenCalledWith(expect.objectContaining({ top: 2000, behavior: "smooth" }));
    await vi.waitFor(() => expect(screen.queryByRole("button", { name: /new message/i })).toBeNull());
  });

  it("follows new messages without a pill while at the bottom", async () => {
    const base = [ev("a", "one")];
    const { container, rerender } = render(renderFeed(base));
    const { el, m, scrollTo } = scroller(container);
    m.scrollTop = 1450; // 50px from the bottom
    fireEvent.scroll(el);
    await act(async () => { rerender(renderFeed([...base, ev("b", "two", 1_700_000_900_000)])); });
    expect(scrollTo).toHaveBeenCalledWith(expect.objectContaining({ behavior: "smooth" }));
    expect(screen.queryByRole("button", { name: /new message/i })).toBeNull();
  });

  it("NewMessagesPill reports its count", () => {
    const onClick = vi.fn();
    render(<NewMessagesPill count={120} onClick={onClick} reduce />);
    expect(screen.getByText("99+")).toBeTruthy();
    fireEvent.click(screen.getByRole("button"));
    expect(onClick).toHaveBeenCalled();
  });
});
