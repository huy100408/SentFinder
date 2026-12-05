//! Owner-local bridge for signed decisions. Synced requests never establish authority.
//! Consuming is not execution permission: the supervisor must recheck the current
//! action, evidence, trust and expiry under its own lock before release. A crash
//! after consume is uncertain and must never automatically retry.
//! Release blockers: deleting all local authority state can permit reprovisioning;
//! path-swap races remain possible; Windows power-loss durability is unproven.
use crate::gate_decision::{DecisionConsumer, PhoneTrust, verify_decision};
use anyhow::{Result, ensure};
use sentfinder_core::orchestration::evidence_manifest_hash;
use sentfinder_core::orchestration::{
    GateDecision, GateRequest, LocalGuard, LocalRecord, OrchestrationStore,
};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LocalTrust {
    version: u32,
    workspace_id: String,
    owner_device_id: String,
    phone_device_id: String,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LocalState {
    version: u32,
    workspace_id: String,
    owner_device_id: String,
    pending: Vec<GateRequest>,
}

fn missing(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<std::io::Error>()
        .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound)
}

/// Explicit first provisioning after an out-of-band fingerprint confirmation.
/// Never call this to recover a missing ledger or local authority state. Partial
/// provisioning deliberately fails closed and requires operator reconciliation.
pub fn provision(guard: &LocalGuard<'_>, workspace: &str, owner: &str, phone: &str) -> Result<()> {
    ensure!(
        !workspace.trim().is_empty() && !owner.trim().is_empty(),
        "missing scope"
    );
    let key: iroh::EndpointId = phone.parse()?;
    ensure!(key.to_string() == phone, "noncanonical phone key");
    match guard.read::<LocalTrust>(LocalRecord::PhoneTrust) {
        Ok(_) => anyhow::bail!("already provisioned"),
        Err(e) if missing(&e) => (),
        Err(e) => return Err(e),
    }
    match guard.read::<LocalState>(LocalRecord::State) {
        Ok(_) => anyhow::bail!("already provisioned"),
        Err(e) if missing(&e) => (),
        Err(e) => return Err(e),
    }
    let trust = LocalTrust {
        version: 1,
        workspace_id: workspace.into(),
        owner_device_id: owner.into(),
        phone_device_id: phone.into(),
    };
    guard.provision_new_authority(owner)?;
    guard.write(LocalRecord::PhoneTrust, &trust)?;
    guard.write(
        LocalRecord::State,
        &LocalState {
            version: 1,
            workspace_id: workspace.into(),
            owner_device_id: owner.into(),
            pending: Vec::new(),
        },
    )
}

/// Replace the paired phone after an out-of-band fingerprint confirmation. Replay state is never
/// reset: the authority marker and consumption ledger are untouched, so every old nonce/id stays
/// consumed. All pending requests (addressed to the old phone) are dropped, so decisions signed by the
/// old phone, for old or new requests, can no longer be consumed. Requires existing provisioning.
pub fn replace_phone(guard: &LocalGuard<'_>, workspace: &str, owner: &str, new_phone: &str) -> Result<()> {
    let key: iroh::EndpointId = new_phone.parse()?;
    ensure!(key.to_string() == new_phone, "noncanonical phone key");
    let old: LocalTrust = guard.read(LocalRecord::PhoneTrust)?;
    let mut state: LocalState = guard.read(LocalRecord::State)?;
    ensure!(
        old.workspace_id == workspace
            && state.workspace_id == workspace
            && old.owner_device_id == owner
            && state.owner_device_id == owner,
        "local authority mismatch"
    );
    ensure!(old.phone_device_id != new_phone, "phone is already paired");
    ensure!(new_phone != owner, "the owner cannot be its own phone");
    // Authority marker and ledger must exist and match; this fails closed if they were deleted.
    guard.was_consumed(owner, &format!("gate_{}", uuid::Uuid::new_v4()), "probe")?;
    state.pending.clear();
    guard.write(LocalRecord::State, &state)?;
    guard.write(
        LocalRecord::PhoneTrust,
        &LocalTrust {
            version: 1,
            workspace_id: workspace.into(),
            owner_device_id: owner.into(),
            phone_device_id: new_phone.into(),
        },
    )
}

fn check_evidence(store: &OrchestrationStore, request: &GateRequest) -> Result<()> {
    ensure!(
        evidence_manifest_hash(&request.evidence)? == request.evidence_sha256,
        "evidence manifest mismatch"
    );
    let mut total = 0u64;
    for item in &request.evidence {
        let body = store.read_evidence(&item.sha256)?;
        ensure!(body.len() as u64 == item.size, "evidence size mismatch");
        total = total
            .checked_add(item.size)
            .ok_or_else(|| anyhow::anyhow!("evidence size overflow"))?;
    }
    ensure!(total <= 10 * 1024 * 1024, "evidence total too large");
    Ok(())
}

/// Allocate fresh IDs under the caller's guard; keep all historical entries.
pub fn register_request(
    guard: &LocalGuard<'_>,
    store: &OrchestrationStore,
    mut request: GateRequest,
) -> Result<GateRequest> {
    let trust: LocalTrust = guard.read(LocalRecord::PhoneTrust)?;
    let mut state: LocalState = guard.read(LocalRecord::State)?;
    ensure!(
        trust.workspace_id == request.workspace_id
            && state.workspace_id == request.workspace_id
            && trust.owner_device_id == request.owner_device_id
            && state.owner_device_id == request.owner_device_id
            && trust.phone_device_id == request.phone_device_id,
        "request scope mismatch"
    );
    ensure!(
        request.version == 1
            && request
                .expires_ms
                .checked_sub(request.created_ms)
                .is_some_and(|v| v > 0 && v <= 600_000),
        "invalid request"
    );
    check_evidence(store, &request)?;
    request.id = format!("gate_{}", uuid::Uuid::new_v4());
    request.nonce = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    ensure!(
        !state
            .pending
            .iter()
            .any(|r| r.id == request.id || r.nonce == request.nonce),
        "duplicate pending request or nonce"
    );
    ensure!(
        !guard.was_consumed(&request.owner_device_id, &request.id, &request.nonce)?,
        "historical id or nonce collision"
    );
    state.pending.push(request.clone());
    guard.write(LocalRecord::State, &state)?;
    Ok(request)
}

struct Consume<'a, 'b> {
    guard: &'a LocalGuard<'b>,
    request: &'a GateRequest,
    approved: bool,
}
impl DecisionConsumer for Consume<'_, '_> {
    fn consume_once(&mut self, workspace: &str, owner: &str, nonce: &str) -> Result<()> {
        ensure!(
            workspace == self.request.workspace_id
                && owner == self.request.owner_device_id
                && nonce == self.request.nonce,
            "consume scope mismatch"
        );
        self.guard.consume_request(self.request, self.approved)
    }
}

/// A consumed outcome bound to the caller-held guard, not execution permission.
pub struct ConsumedDecision<'g> {
    approved: bool,
    _guard: &'g LocalGuard<'g>,
}
impl ConsumedDecision<'_> {
    pub fn approved(&self) -> bool {
        self.approved
    }
}

/// Check current owner-observed request against local pending state, verify the
/// paired phone, and record consumption under one local guard. `current` must be
/// freshly reconstructed from the actual action and evidence, not synced data.
/// Returns the consumed decision, not an instruction to execute.
pub fn verify_and_consume<'g>(
    guard: &'g LocalGuard<'g>,
    store: &OrchestrationStore,
    decision: &GateDecision,
    current: &GateRequest,
    now_ms: i64,
) -> Result<ConsumedDecision<'g>> {
    let local: LocalTrust = guard.read(LocalRecord::PhoneTrust)?;
    let state: LocalState = guard.read(LocalRecord::State)?;
    ensure!(
        state.workspace_id == local.workspace_id && state.owner_device_id == local.owner_device_id,
        "local authority mismatch"
    );
    let pending = state
        .pending
        .iter()
        .find(|r| r.id == decision.request_id)
        .ok_or_else(|| anyhow::anyhow!("no local pending request"))?;
    ensure!(
        serde_json::to_value(pending)? == serde_json::to_value(current)?,
        "current action or evidence changed"
    );
    check_evidence(store, pending)?;
    let trust = PhoneTrust {
        workspace_id: local.workspace_id,
        owner_device_id: local.owner_device_id,
        phone_device_id: local.phone_device_id,
    };
    let verified = verify_decision(decision, pending, &trust, now_ms)?;
    verified.consume(&mut Consume {
        guard,
        request: pending,
        approved: decision.approved,
    })?;
    Ok(ConsumedDecision {
        approved: decision.approved,
        _guard: guard,
    })
}
