import { webcrypto } from "node:crypto";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { GateReview } from "./GateReview";
import type { GateView } from "../lib/gates";

const content = "--- a/file.txt\n+++ b/file.txt\n-old\n+new\n";
const hash = "a".repeat(64);
const reference = { id: "ev-1", media_type: "text/x-diff", sha256: hash, size: new TextEncoder().encode(content).length, label: "Actual diff" };
const view: GateView = { request: { version: 1, id: "gate-1", workspace_id: "w1", owner_device_id: "desktop", phone_device_id: "phone", task_id: null, purpose: "merge", action_sha256: hash, evidence: [reference], evidence_sha256: hash, created_ms: 1, expires_ms: Date.now() + 60000, nonce: "nonce" }, evidence: [{ reference, content }] };
const props = () => ({ view, targetCurrent: true, materialComplete: true, onApprove: vi.fn().mockResolvedValue(undefined), onReject: vi.fn().mockResolvedValue(undefined), onCancel: vi.fn() });

afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.unstubAllGlobals(); });

test("shows the actual diff and refuses approval for a hash mismatch", async () => {
  vi.stubGlobal("crypto", webcrypto);
  const p = props();
  const { container } = render(<GateReview {...p} />);
  expect(container.querySelector("pre")?.textContent).toBe(content);
  await screen.findByText(/hash mismatch/i);
  expect((screen.getByRole("button", { name: "Approve" }) as HTMLButtonElement).disabled).toBe(true);
});

test("valid evidence, cancellation, double tap and request replacement", async () => {
  vi.stubGlobal("crypto", webcrypto);
  const ref = { ...reference, sha256: "9a35f356874a1cf4dda4c50a42fda34861feb82c4faa2a5d5e2e28332e478854" };
  const valid = { request: { ...view.request, expires_ms: Date.now() + 60000, evidence: [ref] }, evidence: [{ reference: ref, content }] };
  const p = { ...props(), view: valid };
  let finish!: () => void;
  p.onApprove.mockImplementation(() => new Promise<void>(resolve => { finish = resolve; }));
  const { rerender } = render(<GateReview {...p} />);
  await waitFor(() => expect((screen.getByRole("button", { name: "Approve" }) as HTMLButtonElement).disabled).toBe(false));
  fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
  expect(p.onCancel).toHaveBeenCalledOnce();
  expect(p.onApprove).not.toHaveBeenCalled();
  expect(p.onReject).not.toHaveBeenCalled();
  const button = screen.getByRole("button", { name: "Approve" });
  act(() => { fireEvent.click(button); fireEvent.click(button); });
  expect(p.onApprove).toHaveBeenCalledOnce();
  rerender(<GateReview {...p} view={{ ...valid, request: { ...valid.request, id: "gate-2" } }} />);
  await act(async () => finish());
  expect(screen.queryByRole("status")).toBeNull();
});

test.each(["missing", "omitted", "stale", "expired"])("blocks %s but permits rejection", async problem => {
  vi.stubGlobal("crypto", webcrypto);
  const ref = { ...reference, sha256: "9a35f356874a1cf4dda4c50a42fda34861feb82c4faa2a5d5e2e28332e478854" };
  const valid = { request: { ...view.request, expires_ms: problem === "expired" ? Date.now() - 1 : Date.now() + 60000, evidence: [ref] }, evidence: problem === "missing" ? [] : [{ reference: ref, content }] };
  const p = { ...props(), view: valid, targetCurrent: problem !== "stale", materialComplete: problem !== "omitted" };
  render(<GateReview {...p} />);
  await waitFor(() => expect(screen.queryByText("Checking evidence…")).toBeNull());
  expect((screen.getByRole("button", { name: "Approve" }) as HTMLButtonElement).disabled).toBe(true);
  fireEvent.click(screen.getByRole("button", { name: "Reject" }));
  expect(p.onReject).toHaveBeenCalledOnce();
});

test("displays async failures", async () => {
  const p = props();
  p.onReject.mockRejectedValue(new Error("Native command unavailable"));
  render(<GateReview {...p} />);
  fireEvent.click(screen.getByRole("button", { name: "Reject" }));
  expect(await screen.findByText("Native command unavailable")).toBeTruthy();
});
