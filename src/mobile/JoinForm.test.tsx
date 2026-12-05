import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { JoinForm } from "./JoinForm";
import { inviteFromQr } from "./invite";

const valid = "sf2-" + "Ab_C.".repeat(12);

describe("companion joining", () => {
  it("passes the pasted code without lowercasing the case-sensitive payload", async () => {
    const join = vi.fn(async () => {});
    render(<JoinForm join={join} />);
    fireEvent.change(screen.getByLabelText("Workspace join code"), { target: { value: `  ${valid}  ` } });
    fireEvent.click(screen.getByRole("button", { name: "Join workspace" }));
    await waitFor(() => expect(join).toHaveBeenCalledWith(valid));
  });

  it("rejects a non-invite QR instead of opening or joining it", () => {
    expect(inviteFromQr("https://example.com/")).toBeNull();
    expect(inviteFromQr("sf2-" + "x".repeat(59))).toBeNull();
    expect(inviteFromQr(` ${valid} `)).toBe(valid);
    expect(inviteFromQr("SF-1234")).toBe("SF-1234");
  });
});
