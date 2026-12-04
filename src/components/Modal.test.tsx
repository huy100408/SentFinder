import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { Modal } from "./Modal";

afterEach(cleanup);

it("renders nothing while closed and a labelled dialog while open", () => {
  const { rerender } = render(<Modal open={false} onClose={() => {}} title="Rules">body</Modal>);
  expect(screen.queryByRole("dialog")).toBeNull();
  rerender(<Modal open onClose={() => {}} title="Rules">body</Modal>);
  expect(screen.getByRole("dialog", { name: "Rules" })).toBeTruthy();
});

it("closes on Esc", () => {
  const onClose = vi.fn();
  render(<Modal open onClose={onClose} title="Rules"><button>inside</button></Modal>);
  fireEvent.keyDown(document, { key: "Escape" });
  expect(onClose).toHaveBeenCalledTimes(1);
});

it("closes on backdrop click but not on panel click", () => {
  const onClose = vi.fn();
  render(<Modal open onClose={onClose} title="Rules">body</Modal>);
  fireEvent.mouseDown(screen.getByRole("dialog"));
  expect(onClose).not.toHaveBeenCalled();
  fireEvent.mouseDown(screen.getByTestId("modal-backdrop"));
  expect(onClose).toHaveBeenCalledTimes(1);
});

it("unmounts after open flips to false", async () => {
  const { rerender } = render(<Modal open onClose={() => {}} title="Rules">body</Modal>);
  rerender(<Modal open={false} onClose={() => {}} title="Rules">body</Modal>);
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
});
