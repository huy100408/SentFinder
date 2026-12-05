import { invoke } from "@tauri-apps/api/core";
import type { EvidenceRef } from "./gates";

export interface GateResult { actor_agent: string; actor_device_id: string; subject_sha256: string; passed: boolean; evidence: EvidenceRef[] }
export interface DeliveryV1 {
  version: number; id: string; plan_id: string; task_id: string; created_ms: number; summary: string;
  commit: string | null; test: GateResult; review: GateResult; evidence: EvidenceRef[];
}
export interface TestView {
  status: "passed" | "failed" | "missing";
  command: string | null; exit_code: number | null; output: string | null; output_truncated: boolean; missing: string[];
}
export interface ReviewView { verdict: "approved" | "rejected" | "missing"; reviewer_agent: string; note: string | null }
export interface DeliveryCard {
  delivery: DeliveryV1; diff_stat: string | null; test: TestView; review: ReviewView; commit: string | null;
  local_status: "pending" | "accepted" | "changes_requested"; followup_task_id: string | null; blockers: string[]; locally_verified: boolean;
}

export const deliveryInbox = (workspaceId: string) => invoke<DeliveryCard[]>("delivery_inbox", { workspaceId });
export const deliveryApprove = (workspaceId: string, deliveryId: string) => invoke<DeliveryCard>("delivery_approve", { workspaceId, deliveryId });
export const deliveryRequestChanges = (workspaceId: string, deliveryId: string, note: string) =>
  invoke<DeliveryCard>("delivery_request_changes", { workspaceId, deliveryId, note });
