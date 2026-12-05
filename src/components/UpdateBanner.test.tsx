import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

let progressCb: ((p: { phase: string; downloaded: number; total: number | null }) => void) | null = null;
vi.mock("../lib/api", () => ({
  checkUpdate: vi.fn(async () => ({ current_version: "0.3.0", version: "0.4.0", notes: "## 0.4.0\n**Statistics tab.** Everything.\n- Self-update", date: null })),
  installUpdate: vi.fn(() => new Promise(() => {})),
  listenUpdateProgress: vi.fn(async (cb: typeof progressCb) => { progressCb = cb; return () => {}; }),
}));

import * as api from "../lib/api";
import { UpdateBanner } from "./UpdateBanner";

beforeEach(() => { vi.useFakeTimers({ shouldAdvanceTime: true }); localStorage.clear(); vi.clearAllMocks(); });
afterEach(() => { cleanup(); vi.useRealTimers(); });

describe("UpdateBanner", () => {
  it("shows a found update, its notes, and installs with progress", async () => {
    render(<UpdateBanner />);
    await act(async () => { vi.advanceTimersByTime(4100); });
    expect(await screen.findByText("0.4.0")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "What's new" }));
    expect(await screen.findByText("Statistics tab.")).toBeTruthy();
    expect(screen.getByText("Self-update")).toBeTruthy();
    fireEvent.click(screen.getAllByRole("button", { name: /Update & restart/ })[0]);
    await waitFor(() => expect(api.installUpdate).toHaveBeenCalledTimes(1));
    act(() => progressCb?.({ phase: "downloading", downloaded: 50, total: 100 }));
    expect(await screen.findByText("Downloading… 50%")).toBeTruthy();
    act(() => progressCb?.({ phase: "restarting", downloaded: 100, total: 100 }));
    expect(await screen.findByText("Restarting SentFinder…")).toBeTruthy();
  });

  it("can be dismissed for that version", async () => {
    render(<UpdateBanner />);
    await act(async () => { vi.advanceTimersByTime(4100); });
    fireEvent.click(await screen.findByRole("button", { name: "Remind me later" }));
    expect(screen.queryByText("0.4.0")).toBeNull();
    expect(localStorage.getItem("sf.update.dismissed")).toBe("0.4.0");
  });

  it("shows nothing when up to date", async () => {
    vi.mocked(api.checkUpdate).mockResolvedValueOnce(null);
    const { container } = render(<UpdateBanner />);
    await act(async () => { vi.advanceTimersByTime(4100); });
    expect(container.textContent).toBe("");
  });
});
