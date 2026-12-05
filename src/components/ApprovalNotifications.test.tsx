import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import * as api from "../lib/api";
import { listenOpenApproval } from "../lib/notify";
import type { ApprovalRequest, WorkspaceState } from "../lib/types";
import * as notifications from "./ApprovalNotifications";

vi.mock("../lib/api", () => ({ isTauri: () => true, getWorkspaceState: vi.fn(), decideApproval: vi.fn() }));
vi.mock("../lib/notify", () => ({ listenOpenApproval: vi.fn(), getNotificationSettings: vi.fn(), setNotificationSettings: vi.fn() }));

afterEach(() => { cleanup(); vi.resetAllMocks(); });

test("opens the exact notification request and waits for an explicit decision", async () => {
  expect(typeof notifications.NotificationApprovalListener).toBe("function");
  const unlisten = vi.fn();
  const listen = vi.mocked(listenOpenApproval).mockResolvedValue(unlisten);
  const approval = {
    id: "approval-demo", status: "pending", expires_at: Date.now() + 60_000, requested_by: "test", target_agent: "bot",
    action: { kind: "shell_command", description: "Test request", command: null, paths: [] },
  } as ApprovalRequest;
  const read = vi.mocked(api.getWorkspaceState).mockResolvedValue({ summary: { id: "other-workspace" }, approvals: [approval] } as WorkspaceState);
  const decide = vi.mocked(api.decideApproval).mockResolvedValue({ ...approval, status: "denied" });
  const { unmount } = render(<notifications.NotificationApprovalListener />);
  await waitFor(() => expect(listen).toHaveBeenCalledTimes(1));
  act(() => listen.mock.calls[0][0]({ workspace_id: "other-workspace", approval_id: "approval-demo" }));
  expect(await screen.findByText("Test request")).toBeTruthy();
  expect(read).toHaveBeenCalledWith("other-workspace");
  expect(decide).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "Deny" }));
  expect(await screen.findByText("Status: denied")).toBeTruthy();
  expect(decide).toHaveBeenCalledExactlyOnceWith("other-workspace", "approval-demo", false);
  unmount();
  expect(unlisten).toHaveBeenCalledTimes(1);
});
