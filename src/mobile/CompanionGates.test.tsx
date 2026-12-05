import { createHash, webcrypto } from "node:crypto";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { InvokeArgs } from "@tauri-apps/api/core";
import { mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { WorkspaceState } from "../lib/types";
import { resetCapabilityCache } from "./capabilities";
import { Companion } from "./Companion";

const content = "--- a/x\n+++ b/x\n-old\n+new\n";
const sha = createHash("sha256").update(content).digest("hex");
const ref = { id: "e1", media_type: "text/x-diff", sha256: sha, size: new TextEncoder().encode(content).length, label: "Actual diff" };
const request = {
  version: 1, id: "gate_1", workspace_id: "w1", owner_device_id: "desk", phone_device_id: "phone", task_id: null,
  purpose: "tool_action", action_sha256: "a".repeat(64), evidence: [ref], evidence_sha256: "b".repeat(64),
  created_ms: 1, expires_ms: Date.now() + 600_000, nonce: "n",
};
const state = {
  summary: { id: "w1", name: "Alpha", path: "/t", role: "client", lan_code: "", join_code: "" },
  workspace: { version: 1, id: "w1", name: "Alpha", created_at: 0, host_device_id: "desk", auth_token: "x", lan_code: "", devices: [], agents: [], security: { safety_gate: true, approval_timeout_secs: 300, quick_routing: false } },
  approvals: [], tasks: [], pipelines: [], runs: [], rules: [], this_device_id: "phone", peers: [],
} as unknown as WorkspaceState;

const invoke = vi.fn<(command: string, args?: InvokeArgs) => unknown>();
let flags = { target_current: true, material_complete: true };
let trustedOwner: string | null | undefined;

beforeEach(() => {
  flags = { target_current: true, material_complete: true };
  trustedOwner = undefined;
  vi.stubGlobal("__TAURI_INTERNALS__", {});
  vi.stubGlobal("__TAURI_EVENT_PLUGIN_INTERNALS__", {});
  vi.stubGlobal("crypto", webcrypto);
  Object.defineProperty(HTMLElement.prototype, "scrollIntoView", { configurable: true, value: vi.fn() });
  invoke.mockImplementation((command) => {
    switch (command) {
      case "list_workspaces": return [state.summary];
      case "open_workspace": case "get_workspace_state": return trustedOwner === null
        ? { ...state, workspace: { ...state.workspace, devices: [{ id: "desk", name: "Desktop" }, { id: "phone", name: "iPhone" }] } } : state;
      case "read_feed": return [];
      case "list_activity": return [];
      case "gate_list": return ["gate_1"];
      case "gate_get": return { request, evidence: [{ reference: ref, content }], ...flags, notes: [] };
      case "gate_decide": return { request_id: "gate_1" };
      case "pairing_phone_info": return { device_id: "phone", fingerprint: "aaaaaaaa-bbbbbbbb", trusted_owner: trustedOwner };
      case "pairing_trust_owner": return true;
      default: throw new Error(`Unexpected native command: ${command}`);
    }
  });
  mockIPC(invoke, { shouldMockEvents: true });
});
afterEach(() => {
  cleanup(); resetCapabilityCache(); Reflect.deleteProperty(HTMLElement.prototype, "scrollIntoView");
  vi.restoreAllMocks(); invoke.mockReset(); vi.unstubAllGlobals(); localStorage.clear();
});

async function openGates() {
  render(<Companion />);
  await screen.findByRole("option", { name: "Alpha" });
  fireEvent.click(await screen.findByRole("button", { name: /Gates/ }));
  return screen.findByRole("region", { name: "Gate review" });
}

test("renders a polled gate request and signs approval once the backend says it is current", async () => {
  await openGates();
  expect(screen.getByText(/aaaaaaaa-bbbbbbbb/)).toBeTruthy();
  const approve = screen.getByRole("button", { name: "Approve" }) as HTMLButtonElement;
  await waitFor(() => expect(approve.disabled).toBe(false));
  fireEvent.click(approve);
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("gate_decide", { workspaceId: "w1", requestId: "gate_1", approve: true }));
  expect(invoke).not.toHaveBeenCalledWith("decide_approval", expect.anything());
});

test("cannot approve when the backend reports a stale target or incomplete material", async () => {
  flags = { target_current: false, material_complete: false };
  await openGates();
  await screen.findByText(/Target is stale/);
  expect((screen.getByRole("button", { name: "Approve" }) as HTMLButtonElement).disabled).toBe(true);
  fireEvent.click(screen.getByRole("button", { name: "Reject" }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("gate_decide", { workspaceId: "w1", requestId: "gate_1", approve: false }));
});

test("an untrusted-owner phone asks for the desktop fingerprint and trusts only via the native check", async () => {
  trustedOwner = null;
  render(<Companion />);
  await screen.findByRole("option", { name: "Alpha" });
  fireEvent.click(await screen.findByRole("button", { name: /Gates/ }));
  const trust = (await screen.findByRole("button", { name: "Trust this desktop" })) as HTMLButtonElement;
  expect(trust.disabled).toBe(true);
  expect(screen.queryByRole("option", { name: "iPhone" })).toBeNull();
  fireEvent.change(screen.getByLabelText("Desktop"), { target: { value: "desk" } });
  fireEvent.change(screen.getByLabelText(/Fingerprint shown on the desktop/), { target: { value: "dddd-1111" } });
  fireEvent.click(trust);
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("pairing_trust_owner", { workspaceId: "w1", ownerDeviceId: "desk", fingerprint: "dddd-1111" }));
});
