//! Cryptographic gate decisions, not an execution authorization or a replay store.
//!
//! The caller must load the pending request and phone trust from owner-local trusted
//! state, not from synced proposals. Request IDs/nonces must never be reused, even
//! across purposes. Keep the supervisor lock through verification, durable consume,
//! action revalidation and release; recheck trust and the exact action/evidence.
use anyhow::{Result, bail, ensure};
use sentfinder_core::orchestration::{GateDecision, GateRequest};
use std::path::Path;

const DOMAIN: &[u8] = b"sentfinder-gate-decision-v1\n";
const MAX_VALIDITY: i64 = 600_000;
const MAX_FUTURE_SKEW: i64 = 120_000;

/// Explicitly confirmed local trust, never inferred from a synced device list.
pub struct PhoneTrust {
    pub workspace_id: String,
    pub owner_device_id: String,
    pub phone_device_id: String,
}

fn signing_bytes(decision: &GateDecision) -> Result<Vec<u8>> {
    let mut value = serde_json::to_value(decision)?;
    value.as_object_mut().unwrap().remove("sig");
    fn canonical(value: serde_json::Value) -> Result<serde_json::Value> {
        Ok(match value {
            serde_json::Value::Number(ref n) if n.is_f64() => {
                bail!("floating-point values are forbidden")
            }
            serde_json::Value::Array(items) => {
                serde_json::Value::Array(items.into_iter().map(canonical).collect::<Result<_>>()?)
            }
            serde_json::Value::Object(items) => {
                let sorted = items
                    .into_iter()
                    .map(|(k, v)| Ok((k, canonical(v)?)))
                    .collect::<Result<std::collections::BTreeMap<_, _>>>()?;
                serde_json::Value::Object(sorted.into_iter().collect())
            }
            other => other,
        })
    }
    let mut bytes = DOMAIN.to_vec();
    bytes.extend(serde_json::to_vec(&canonical(value)?)?);
    Ok(bytes)
}

fn valid_hash(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Sign only after the phone has independently reviewed complete verified evidence.
pub fn sign_decision(
    root: &Path,
    request: &GateRequest,
    approved: bool,
    issued_ms: i64,
    expires_ms: i64,
) -> Result<GateDecision> {
    let mut decision = GateDecision {
        version: 1,
        request_id: request.id.clone(),
        workspace_id: request.workspace_id.clone(),
        owner_device_id: request.owner_device_id.clone(),
        phone_device_id: request.phone_device_id.clone(),
        action_sha256: request.action_sha256.clone(),
        evidence_sha256: request.evidence_sha256.clone(),
        nonce: request.nonce.clone(),
        approved,
        issued_ms,
        expires_ms,
        sig: String::new(),
    };
    let (phone, sig) = crate::sign_with_device_key(root, &signing_bytes(&decision)?)?;
    ensure!(phone == request.phone_device_id, "wrong signing phone");
    decision.sig = sig;
    Ok(decision)
}

/// A cryptographically checked decision only. It is not replay-safe by itself.
pub struct VerifiedDecision(GateDecision);

impl VerifiedDecision {
    /// Atomically check and durably record this nonce in owner-local storage before
    /// taking any action. Implementations must serialize concurrent callers across
    /// processes and fail closed on I/O errors; a denial must also be consumed.
    /// A crash after consuming leaves the action uncertain, never auto-retry it.
    pub fn consume(self, store: &mut impl DecisionConsumer) -> Result<GateDecision> {
        store.consume_once(&self.0.workspace_id, &self.0.owner_device_id, &self.0.nonce)?;
        Ok(self.0)
    }
}

/// Owner-local durable replay storage; `consume_once` must fail on an existing
/// nonce and commit durably before returning success, under an exclusive OS lock.
pub trait DecisionConsumer {
    fn consume_once(
        &mut self,
        workspace_id: &str,
        owner_device_id: &str,
        nonce: &str,
    ) -> Result<()>;
}

/// Verify against an exact pending owner-local request and explicitly paired key.
/// Successful verification does not consume the decision or authorize execution.
pub fn verify_decision(
    decision: &GateDecision,
    pending: &GateRequest,
    trust: &PhoneTrust,
    now_ms: i64,
) -> Result<VerifiedDecision> {
    ensure!(
        pending.version == 1 && decision.version == 1,
        "unsupported version"
    );
    ensure!(
        !pending.id.is_empty()
            && !pending.nonce.is_empty()
            && !trust.workspace_id.is_empty()
            && !trust.owner_device_id.is_empty()
            && !trust.phone_device_id.is_empty(),
        "empty identity"
    );
    ensure!(
        valid_hash(&pending.action_sha256) && valid_hash(&pending.evidence_sha256),
        "invalid digest"
    );
    ensure!(
        pending.workspace_id == trust.workspace_id
            && pending.owner_device_id == trust.owner_device_id
            && pending.phone_device_id == trust.phone_device_id,
        "request not bound to trust"
    );
    ensure!(
        decision.request_id == pending.id
            && decision.workspace_id == pending.workspace_id
            && decision.owner_device_id == pending.owner_device_id
            && decision.phone_device_id == pending.phone_device_id
            && decision.action_sha256 == pending.action_sha256
            && decision.evidence_sha256 == pending.evidence_sha256
            && decision.nonce == pending.nonce,
        "decision does not match pending request"
    );
    ensure!(
        pending.created_ms <= decision.issued_ms
            && decision.issued_ms <= decision.expires_ms
            && decision.expires_ms <= pending.expires_ms,
        "invalid decision interval"
    );
    ensure!(
        decision
            .expires_ms
            .checked_sub(decision.issued_ms)
            .is_some_and(|d| d <= MAX_VALIDITY),
        "decision validity too long"
    );
    ensure!(
        pending
            .expires_ms
            .checked_sub(pending.created_ms)
            .is_some_and(|d| d > 0 && d <= MAX_VALIDITY),
        "request validity too long"
    );
    ensure!(
        decision.issued_ms <= now_ms.saturating_add(MAX_FUTURE_SKEW)
            && now_ms >= pending.created_ms.saturating_sub(MAX_FUTURE_SKEW)
            && now_ms < decision.expires_ms
            && now_ms < pending.expires_ms,
        "decision not current"
    );
    ensure!(
        crate::verify_device_sig(
            &trust.phone_device_id,
            &signing_bytes(decision)?,
            &decision.sig
        ),
        "invalid phone signature"
    );
    Ok(VerifiedDecision(decision.clone()))
}
