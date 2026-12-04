import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async () => ({ id: "e" })),
}));

import { Composer } from "./Composer";
import { invoke } from "@tauri-apps/api/core";

afterEach(() => { cleanup(); vi.clearAllMocks(); });

it("converts pasted logs to removable chips and sends sanitized fenced text", async () => {
  render(<Composer workspaceId="w1" agents={[]} quickRouting />);
  const input = screen.getByTestId("composer-input");
  const paste = (text: string) => fireEvent.paste(input, { clipboardData: { items: [], getData: () => text } });
  paste("Ordinary prose about an error");
  expect(screen.queryByRole("button", { name: "Remove log block" })).toBeNull();
  paste("\u001b[31mERROR failed\u001b[0m\nINFO: finishing");
  fireEvent.click(screen.getByRole("button", { name: "Remove log block" }));
  expect((screen.getByRole("button", { name: "Send" }) as HTMLButtonElement).disabled).toBe(true);
  paste("\u001b[31mERROR failed\u001b[0m\nINFO: finishing");
  fireEvent.click(screen.getByRole("button", { name: "Send" }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("post_message", { workspaceId: "w1", text: "```log\nERROR failed\nINFO: finishing\n```", attachments: [] }));
});

describe("Composer autocomplete", () => {
  it("keyboard-selects a mention", () => {
    render(<Composer workspaceId="w1" agents={["hermes", "codex"]} quickRouting />);
    const input = screen.getByTestId("composer-input") as HTMLTextAreaElement;
    fireEvent.change(input, { target: { value: "@c", selectionStart: 2 } });
    expect(screen.getByTestId("mention-menu")).toBeTruthy();
    fireEvent.keyDown(input, { key: "ArrowDown" });
    fireEvent.keyDown(input, { key: "Enter" });
    expect(input.value).toBe("@claude ");
  });
});

describe("Composer pill", () => {
  it("renders the floating pill with + attach, Quick-Routing and a Send pill", () => {
    render(<Composer workspaceId="w1" agents={[]} quickRouting />);
    expect(screen.getByPlaceholderText("Message the crew… @mention an agent")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Attach file" })).toBeTruthy();
    expect(screen.getByText("Quick-Routing")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Send" }).className).toContain("lf-send");
  });

  it("shows agent device and status in the mention popover", () => {
    const agent = { handle: "hermes", display_name: "Hermes", device_id: "d1", status: "working" as const, last_active: 0 };
    const device = { id: "d1", name: "Mac", platform: "macos" as const, connection: "direct_lan" as const, ping_ms: 1, last_seen_timestamp: 0, is_host: false };
    render(<Composer workspaceId="w1" agents={["hermes"]} agentDetails={[agent]} devices={[device]} quickRouting />);
    const input = screen.getByTestId("composer-input");
    fireEvent.change(input, { target: { value: "@her", selectionStart: 4 } });
    const menu = screen.getByTestId("mention-menu");
    expect(menu.textContent).toContain("@hermes");
    expect(menu.textContent).toContain("Mac · working");
  });
});
