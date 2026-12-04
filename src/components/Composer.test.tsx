import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async () => ({ id: "e" })),
}));

import { Composer } from "./Composer";

afterEach(cleanup);

describe("Composer autocomplete", () => {
  it("keyboard-selects a mention", () => {
    render(<Composer workspaceId="w1" agents={["hermes", "codex"]} quickRouting />);
    const input = screen.getByTestId("composer-input") as HTMLTextAreaElement;
    fireEvent.change(input, { target: { value: "@c", selectionStart: 2 } });
    expect(screen.getByTestId("mention-menu")).toBeTruthy();
    fireEvent.keyDown(input, { key: "ArrowDown" });
    fireEvent.keyDown(input, { key: "Enter" });
    expect(input.value.includes("@")).toBe(true);
  });
});
