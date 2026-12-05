import type { GateDecision, GateView } from "./gates";

/** `GateView` plus the two flags the native side computes; the UI never derives them itself. */
export interface GateViewData extends GateView {
  target_current: boolean;
  material_complete: boolean;
  notes: string[];
}
export interface PairingPreview { ticket: string; owner_device_id: string; fingerprint: string }
export interface PhonePairingInfo { device_id: string; fingerprint: string; trusted_owner?: string | null }
export interface CliCapability { id: string; found: boolean; version: string | null; away_supported: boolean; reason: string }
export interface AwayStatus { enabled: boolean; phone_device_id: string | null; supported: boolean; reason: string }

async function call<T>(command: string, args: Record<string, unknown>): Promise<T> {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<T>(command, args);
}

export const gateList = (workspaceId: string) => call<string[]>("gate_list", { workspaceId });
export const gateGet = (workspaceId: string, requestId: string) => call<GateViewData>("gate_get", { workspaceId, requestId });
export const gateDecide = (workspaceId: string, requestId: string, approve: boolean) => call<GateDecision>("gate_decide", { workspaceId, requestId, approve });
export const pairingPhoneInfo = (workspaceId: string) => call<PhonePairingInfo>("pairing_phone_info", { workspaceId });
export const pairingTrustOwner = (workspaceId: string, ownerDeviceId: string, fingerprint: string) =>
  call<boolean>("pairing_trust_owner", { workspaceId, ownerDeviceId, fingerprint });
export const pairingReplacePhone = (workspaceId: string, newPhoneId: string, fingerprint: string) =>
  call<boolean>("pairing_replace_phone", { workspaceId, newPhoneId, fingerprint });
export const pairingPreview = (workspaceId: string) => call<PairingPreview>("pairing_preview", { workspaceId });
export const pairingConfirmPhone = (workspaceId: string, phoneDeviceId: string, fingerprint: string) =>
  call<boolean>("pairing_confirm_phone", { workspaceId, phoneDeviceId, fingerprint });
export const discoverAgentClis = (workspaceId: string) => call<CliCapability[]>("discover_agent_clis", { workspaceId });
export const awayStatus = (workspaceId: string) => call<AwayStatus>("away_status", { workspaceId });
export const awaySet = (workspaceId: string, enabled: boolean, phoneDeviceId: string) =>
  call<AwayStatus>("away_set", { workspaceId, enabled, phoneDeviceId });
