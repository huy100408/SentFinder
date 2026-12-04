import { cleanup, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { StartupScreen } from "./StartupScreen";

afterEach(cleanup);

// No Tauri here and no api mock: the real wrappers must degrade so the screen reaches "ready".
describe("StartupScreen in a plain browser", () => {
  it("shows ready and continues without a backend", async () => {
    const onDone = vi.fn();
    render(<StartupScreen onDone={onDone} minMs={50} />);
    expect(screen.getByRole("region", { name: "SentFinder startup" })).toBeTruthy();
    await waitFor(() => expect(onDone).toHaveBeenCalledTimes(1));
    expect(screen.getByText("Everything is running")).toBeTruthy();
    expect(screen.queryByRole("switch", { name: "Launch SentFinder at login" })).toBeNull();
  });
});
