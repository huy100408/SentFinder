import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { JoinCode } from "./JoinCode";

afterEach(() => { cleanup(); Reflect.deleteProperty(navigator, "clipboard"); });

it("copies a mixed-case sf2 payload without normalization", async () => {
  const code = `sf2-${"AbZ_0-".repeat(10)}`;
  const writeText = vi.fn(async () => {});
  Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
  render(<JoinCode code={code} workspaceId="w2" lanCode="" />);
  fireEvent.click(screen.getByRole("button", { name: "Copy join code" }));
  expect(await screen.findByText("Copied ✓")).toBeTruthy();
  expect(writeText).toHaveBeenCalledWith(code);
});
it("expands and copies the full legacy code, not the visible preview", async () => {
  const code = `sf1:${"ABCDEF".repeat(100)}`;
  const writeText = vi.fn(async () => {});
  Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
  render(<JoinCode code={code} workspaceId="w1" lanCode="SF-4321" />);
  expect(screen.queryByText(code)).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Show full code" }));
  expect(screen.getByText(code)).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "Copy join code" }));
  expect(await screen.findByText("Copied ✓")).toBeTruthy();
  expect(writeText).toHaveBeenCalledWith(code);
});
it("shows the section label, LAN code and a Show QR link", () => {
  render(<JoinCode code={`sf1:${"A".repeat(60)}`} workspaceId="w1" lanCode="SF-4269" />);
  expect(screen.getByText("Universal Join Code")).toBeTruthy();
  expect(screen.getByText("LAN SF-4269")).toBeTruthy();
  expect(screen.getByRole("button", { name: /Show QR/ })).toBeTruthy();
});
it("shows a failed state instead of throwing when the clipboard rejects", async () => {
  const writeText = vi.fn(async () => { throw new Error("denied"); });
  Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
  render(<JoinCode code="sf1:short" workspaceId="w1" lanCode="" />);
  fireEvent.click(screen.getByRole("button", { name: "Copy join code" }));
  expect(await screen.findByText("Copy failed")).toBeTruthy();
});
