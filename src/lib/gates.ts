export interface EvidenceRef {
  id: string;
  media_type: string;
  sha256: string;
  size: number;
  label: string;
}

export interface GateRequest {
  version: number;
  id: string;
  workspace_id: string;
  owner_device_id: string;
  phone_device_id: string;
  task_id: string | null;
  purpose: "plan" | "tool_action" | "merge" | "recipe";
  action_sha256: string;
  evidence: EvidenceRef[];
  evidence_sha256: string;
  created_ms: number;
  expires_ms: number;
  nonce: string;
}

export interface EvidenceBody { reference: EvidenceRef; content: string }
export interface GateView { request: GateRequest; evidence: EvidenceBody[] }

export interface GateDecision {
  version: number;
  request_id: string;
  workspace_id: string;
  owner_device_id: string;
  phone_device_id: string;
  action_sha256: string;
  evidence_sha256: string;
  nonce: string;
  approved: boolean;
  issued_ms: number;
  expires_ms: number;
  sig: string;
}
