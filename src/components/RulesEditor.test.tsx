import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { RulesEditor } from "./RulesEditor";
import { PipelineBuilder } from "./PipelineBuilder";

afterEach(cleanup);

it("RulesEditor and PipelineBuilder render inside the Modal and honour open/onClose", async () => {
  const onClose = vi.fn();
  const { rerender } = render(<RulesEditor workspaceId="w1" rules={[]} open={false} onClose={onClose} />);
  expect(screen.queryByRole("dialog")).toBeNull();
  rerender(<RulesEditor workspaceId="w1" rules={[]} open onClose={onClose} />);
  expect(screen.getByRole("dialog", { name: "Rules" })).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: /Preset: image/ }));
  expect(screen.getByDisplayValue("Screenshot review")).toBeTruthy();
  fireEvent.keyDown(document, { key: "Escape" });
  expect(onClose).toHaveBeenCalled();
  rerender(<RulesEditor workspaceId="w1" rules={[]} open={false} onClose={onClose} />);
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());

  render(<PipelineBuilder workspaceId="w1" pipelines={[]} onClose={onClose} />);
  expect(screen.getByRole("dialog", { name: "Pipelines" })).toBeTruthy();
});
