import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { AssignmentCards } from "./AssignmentCards";

afterEach(cleanup);
it("sends only selected assignments and disables repeat dispatch after success", async () => {
  const first = { agent: "hermes", device: "Mac", title: "Review", details: "Read the notes" };
  const second = { agent: "codex", device: "PC", title: "Check", details: "Run tests" };
  const dispatch = vi.fn(async () => {});
  render(<AssignmentCards assignments={[first, second]} onDispatch={dispatch} />);
  expect(screen.getByText("Mac")).toBeTruthy();
  fireEvent.click(screen.getByRole("checkbox", { name: /Check/ }));
  fireEvent.click(screen.getByRole("button", { name: /Send to agents/ }));
  expect(dispatch).toHaveBeenCalledWith([first]);
  expect(await screen.findByText(/Sent 1 assignment/)).toBeTruthy();
  expect(screen.queryByRole("button", { name: /Send to agents/ })).toBeNull();
});
