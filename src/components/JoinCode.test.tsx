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
