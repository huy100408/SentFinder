//! Phone-safe gate commands (review + sign) and owner-side verification.
//!
//! Trust model: a synced request is an untrusted proposal. The phone signs only a request that is
//! addressed to its own device key and whose evidence verifies by hash; the owner accepts a decision
//! only through `gate_store::verify_and_consume` against its own local pending state. Consuming a
//! decision is not permission to execute: the supervisor must still recheck the live action.
use super::{err, App, Res};
use sentfinder_core::orchestration::{
    evidence_manifest_hash, validate_id, EvidenceRef, GateDecision, GateRequest, LocalRecord,
    OrchestrationStore,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use tauri::State;

const MAX_TOTAL: u64 = 10 * 1024 * 1024;
const MAX_LIST: usize = 100;
const MAX_JSON: u64 = 64 * 1024;

/// Runners with a proven fail-closed native pre-tool permission hook (live-probed; autopilot wires
/// the hook in at launch and refuses every other runner while Away is on).
pub const AWAY_PROVEN_RUNNERS: &[&str] = sentfinder_cli::away_hook::PROVEN_RUNNERS;

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvidenceBody {
    pub reference: EvidenceRef,
    pub content: String,
}

/// Superset of the TypeScript `GateView`: the two flags are computed here, never by the UI.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GateViewData {
    pub request: GateRequest,
    pub evidence: Vec<EvidenceBody>,
    pub target_current: bool,
    pub material_complete: bool,
    /// Human-readable reasons when either flag is false.
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AwayStatus {
    pub enabled: bool,
    pub phone_device_id: Option<String>,
    pub supported: bool,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PhonePairingInfo {
    pub device_id: String,
    pub fingerprint: String,
    /// Owner device this phone trusts for gate requests (None until the user confirms it on the phone).
    #[serde(default)]
    pub trusted_owner: Option<String>,
}

/// Fingerprint of a device key. The device id already is the ed25519 public key (hex), so the
/// fingerprint is that key, lowercase, in 8-character groups: no truncation, no weaker preimage.
pub fn fingerprint(device_id: &str) -> String {
    let id = device_id.trim().to_ascii_lowercase();
    id.as_bytes()
        .chunks(8)
        .map(|c| String::from_utf8_lossy(c).into_owned())
        .collect::<Vec<_>>()
        .join("-")
}

/// Normalise user input (spaces, case, separators) for comparison with [`fingerprint`].
pub fn normalize_fingerprint(text: &str) -> String {
    text.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase()
}

fn check_device_id(id: &str) -> anyhow::Result<()> {
    anyhow::ensure!(
        !id.is_empty() && id.len() <= 128 && id.bytes().all(|b| b.is_ascii_alphanumeric()),
        "invalid device id"
    );
    Ok(())
}

fn sf(root: &Path) -> PathBuf {
    root.join(".sentfinder")
}

/// Create (if needed) and verify that no component below `.sentfinder` is a link.
fn safe_dir(root: &Path, rel: &str, create: bool) -> anyhow::Result<PathBuf> {
    let mut dir = sf(root);
    for part in rel.split('/') {
        dir = dir.join(part);
        match std::fs::symlink_metadata(&dir) {
            Ok(m) => anyhow::ensure!(m.is_dir() && !m.file_type().is_symlink(), "unsafe directory"),
            Err(_) if create => {
                std::fs::create_dir(&dir)?;
            }
            Err(e) => return Err(e.into()),
        }
    }
    Ok(dir)
}

fn bounded_read(path: &Path, max: u64) -> anyhow::Result<Vec<u8>> {
    use std::io::Read;
    let meta = std::fs::symlink_metadata(path)?;
    anyhow::ensure!(meta.is_file() && !meta.file_type().is_symlink(), "unsafe file");
    anyhow::ensure!(meta.len() <= max, "file too large");
    let mut out = Vec::new();
    std::fs::File::open(path)?.take(max + 1).read_to_end(&mut out)?;
    anyhow::ensure!(out.len() as u64 <= max, "file too large");
    Ok(out)
}

// ───────────── Phone-side trusted owner ─────────────

fn trusted_owner_file(root: &Path) -> PathBuf {
    sf(root).join("local/orchestration/v1/trusted-owner.json")
}

/// The owner device this phone has explicitly trusted for this workspace (local, never synced).
pub fn trusted_owner(root: &Path, workspace_id: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_slice(&bounded_read(&trusted_owner_file(root), MAX_JSON).ok()?).ok()?;
    (v.get("version")?.as_u64()? == 1 && v.get("workspace_id")?.as_str()? == workspace_id)
        .then(|| v.get("owner_device_id")?.as_str().map(String::from))
        .flatten()
}

/// Phone: record the owner after the user confirmed the desktop's fingerprint on this phone.
/// `typed_fingerprint` is compared with the fingerprint recomputed from `owner_device_id`.
pub fn trust_owner(root: &Path, workspace_id: &str, owner_device_id: &str, typed_fingerprint: &str) -> anyhow::Result<()> {
    check_device_id(owner_device_id)?;
    let local = sentfinder_net::local_device_id(root)?;
    anyhow::ensure!(owner_device_id != local, "this phone cannot be its own owner");
    anyhow::ensure!(
        normalize_fingerprint(typed_fingerprint) == normalize_fingerprint(&fingerprint(owner_device_id)),
        "fingerprint does not match"
    );
    let store = OrchestrationStore::open(root, workspace_id)?;
    let _guard = store.lock_local()?;
    safe_dir(root, "local", true)?;
    safe_dir(root, "local/orchestration", true)?;
    safe_dir(root, "local/orchestration/v1", true)?;
    let path = trusted_owner_file(root);
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_vec(&serde_json::json!({"version":1,"workspace_id":workspace_id,"owner_device_id":owner_device_id}))?)?;
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

fn decision_path(root: &Path, request_id: &str, phone: &str, create: bool) -> anyhow::Result<PathBuf> {
    validate_id(request_id, "gate")?;
    check_device_id(phone)?;
    let dir = if create { safe_dir(root, "gates/v1/decisions", true)? } else { sf(root).join("gates/v1/decisions") };
    Ok(dir.join(format!("{request_id}-{phone}.json")))
}

fn decision_exists(root: &Path, request_id: &str, phone: &str) -> bool {
    decision_path(root, request_id, phone, false)
        .map(|p| std::fs::symlink_metadata(p).is_ok())
        .unwrap_or(false)
}

/// Create the decision file exactly once (hard link fails if it exists); never overwrites.
fn write_decision_once(root: &Path, decision: &GateDecision) -> anyhow::Result<()> {
    use std::io::Write;
    safe_dir(root, "gates", true)?;
    safe_dir(root, "gates/v1", true)?;
    let final_path = decision_path(root, &decision.request_id, &decision.phone_device_id, true)?;
    let tmp = final_path.with_extension(format!("{}.tmp", std::process::id()));
    let bytes = serde_json::to_vec(decision)?;
    {
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        f.write_all(&bytes)?;
        f.sync_all()?;
    }
    let linked = std::fs::hard_link(&tmp, &final_path);
    let _ = std::fs::remove_file(&tmp);
    linked.map_err(|e| anyhow::anyhow!("decision already exists or cannot be written: {e}"))
}

fn read_decision(root: &Path, request_id: &str, phone: &str) -> anyhow::Result<GateDecision> {
    let path = decision_path(root, request_id, phone, false)?;
    Ok(serde_json::from_slice(&bounded_read(&path, MAX_JSON)?)?)
}

/// Read and hash-verify every referenced evidence blob. `complete` is false on any problem.
fn load_evidence(store: &OrchestrationStore, request: &GateRequest, notes: &mut Vec<String>) -> (Vec<EvidenceBody>, bool) {
    let mut complete = true;
    if request.evidence.is_empty() {
        complete = false;
        notes.push("Request has no evidence to review.".into());
    }
    match evidence_manifest_hash(&request.evidence) {
        Ok(h) if h == request.evidence_sha256 => {}
        _ => {
            complete = false;
            notes.push("Evidence manifest hash does not match the request.".into());
        }
    }
    let mut bodies = Vec::new();
    let mut total = 0u64;
    for r in &request.evidence {
        total = total.saturating_add(r.size);
        match store.read_evidence(&r.sha256) {
            Ok(bytes) if bytes.len() as u64 == r.size => match String::from_utf8(bytes) {
                Ok(content) => bodies.push(EvidenceBody { reference: r.clone(), content }),
                Err(_) => {
                    complete = false;
                    notes.push(format!("Evidence “{}” is not displayable text.", r.label));
                }
            },
            _ => {
                complete = false;
                notes.push(format!("Evidence “{}” is missing, late or fails hash verification.", r.label));
            }
        }
    }
    if total > MAX_TOTAL {
        complete = false;
        notes.push("Evidence exceeds the total size limit.".into());
    }
    (bodies, complete)
}

/// Owner-side authority state as plain JSON (the typed struct is private to gate_store).
fn owner_pending_matches(store: &OrchestrationStore, request: &GateRequest) -> anyhow::Result<bool> {
    let guard = store.lock_local()?;
    let state: serde_json::Value = guard.read(LocalRecord::State)?;
    let want = serde_json::to_value(request)?;
    Ok(state.get("pending").and_then(|p| p.as_array()).is_some_and(|p| p.contains(&want))
        && !guard.was_consumed(&request.owner_device_id, &request.id, &request.nonce)?)
}

/// Build the reviewable view. On the owner device `target_current` additionally requires that the
/// request equals the owner's locally pending record and is unconsumed. On the phone it only means the
/// request is addressed to this device key, unexpired and undecided; the owner re-verifies at consume.
pub fn build_view(root: &Path, workspace_id: &str, request_id: &str, now: i64) -> anyhow::Result<GateViewData> {
    let store = OrchestrationStore::open(root, workspace_id)?;
    let request = store.read_request(request_id)?;
    let local = sentfinder_net::local_device_id(root)?;
    let mut notes = Vec::new();
    let (evidence, material_complete) = load_evidence(&store, &request, &mut notes);
    let mut current = true;
    if request.workspace_id != workspace_id {
        current = false;
    }
    if now >= request.expires_ms || now < request.created_ms - 120_000 {
        current = false;
        notes.push("Request is expired or not yet valid on this clock.".into());
    }
    if local == request.owner_device_id {
        match owner_pending_matches(&store, &request) {
            Ok(true) => {}
            _ => {
                current = false;
                notes.push("Request is not this owner's current pending request.".into());
            }
        }
    } else if local == request.phone_device_id {
        anyhow::ensure!(
            trusted_owner(root, workspace_id).as_deref() == Some(request.owner_device_id.as_str()),
            "request is from an owner this phone does not trust"
        );
        if decision_exists(root, &request.id, &local) {
            current = false;
            notes.push("A decision was already issued for this request.".into());
        }
    } else {
        current = false;
        notes.push("Request is not addressed to this device.".into());
    }
    Ok(GateViewData { request, evidence, target_current: current, material_complete, notes })
}

/// Pending request IDs addressed to this phone key from its trusted owner: unexpired and undecided,
/// newest first, capped. Requests from any other owner are ignored so they cannot crowd out real ones.
pub fn list_pending(root: &Path, workspace_id: &str, now: i64) -> anyhow::Result<Vec<String>> {
    let store = OrchestrationStore::open(root, workspace_id)?;
    let local = sentfinder_net::local_device_id(root)?;
    let dir = match safe_dir(root, "gates/v1/requests", false) {
        Ok(d) => d,
        Err(_) => return Ok(vec![]),
    };
    let Some(owner) = trusted_owner(root, workspace_id) else { return Ok(vec![]) };
    let mut found: Vec<(i64, String)> = vec![];
    for entry in std::fs::read_dir(dir)?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(id) = name.strip_suffix(".json") else { continue };
        let Ok(req) = store.read_request(id) else { continue };
        if req.phone_device_id == local && req.owner_device_id == owner && now < req.expires_ms && !decision_exists(root, &req.id, &local) {
            found.push((req.created_ms, req.id));
        }
    }
    found.sort_by(|a, b| b.cmp(a));
    found.truncate(MAX_LIST);
    Ok(found.into_iter().map(|(_, id)| id).collect())
}

/// Phone: sign and publish a decision. Approval requires complete verified evidence and a current
/// request; denial only requires that the request is addressed to this phone.
pub fn phone_decide(root: &Path, workspace_id: &str, request_id: &str, approve: bool, now: i64) -> anyhow::Result<GateDecision> {
    let view = build_view(root, workspace_id, request_id, now)?;
    let local = sentfinder_net::local_device_id(root)?;
    anyhow::ensure!(view.request.phone_device_id == local, "request is not addressed to this phone");
    anyhow::ensure!(
        trusted_owner(root, workspace_id).as_deref() == Some(view.request.owner_device_id.as_str()),
        "request is from an owner this phone does not trust"
    );
    anyhow::ensure!(!decision_exists(root, request_id, &local), "request already decided");
    anyhow::ensure!(now < view.request.expires_ms, "request expired");
    if approve {
        anyhow::ensure!(view.material_complete, "evidence incomplete; cannot approve");
        anyhow::ensure!(view.target_current, "request is not current; cannot approve");
    }
    let issued = now.max(view.request.created_ms);
    let decision = sentfinder_net::gate_decision::sign_decision(root, &view.request, approve, issued, view.request.expires_ms)?;
    write_decision_once(root, &decision)?;
    Ok(decision)
}

/// Owner: verify the phone's synced decision against local pending state and consume it durably.
/// Returns the verdict only; the caller must still revalidate the live action before releasing it.
pub fn owner_apply_decision(root: &Path, workspace_id: &str, request_id: &str, now: i64) -> anyhow::Result<bool> {
    let store = OrchestrationStore::open(root, workspace_id)?;
    let current = store.read_request(request_id)?;
    let mut notes = Vec::new();
    let (_, complete) = load_evidence(&store, &current, &mut notes);
    anyhow::ensure!(complete, "evidence incomplete: {}", notes.join(" "));
    let decision = read_decision(root, request_id, &current.phone_device_id)?;
    let guard = store.lock_local()?;
    let consumed = sentfinder_net::gate_store::verify_and_consume(&guard, &store, &decision, &current, now)?;
    Ok(consumed.approved())
}

// ───────────── Away mode ─────────────

fn away_file(root: &Path) -> PathBuf {
    sf(root).join("local/orchestration/v1/away.json")
}

fn paired_phone(store: &OrchestrationStore) -> Option<String> {
    let guard = store.lock_local().ok()?;
    let trust: serde_json::Value = guard.read(LocalRecord::PhoneTrust).ok()?;
    trust.get("phone_device_id")?.as_str().map(String::from)
}

/// Runner ids (program names) of the agents configured for this workspace on this device.
pub fn runners_of(commands: &[Vec<String>]) -> Vec<String> {
    commands
        .iter()
        .map(|c| c.first().map(|p| sentfinder_core::activity::program_name(p).to_ascii_lowercase()).unwrap_or_default())
        .collect()
}

/// First configured agent runner that has no proven Away hook.
fn unproven_runner(commands: &[Vec<String>], supported_runners: &[&str]) -> Option<String> {
    runners_of(commands).into_iter().find(|r| !supported_runners.contains(&r.as_str()))
}

fn unsupported_reason(supported_runners: &[&str]) -> String {
    if supported_runners.is_empty() {
        "No supported agent runner: no native pre-tool permission hook has been verified, so phone gating cannot be enforced.".into()
    } else {
        String::new()
    }
}

/// `agent_commands`: the command of every autopilot agent configured for the workspace on this
/// device (enabled or not). Away is only supported while all of them use a proven runner.
pub fn away_status_in(root: &Path, workspace_id: &str, supported_runners: &[&str], agent_commands: &[Vec<String>]) -> anyhow::Result<AwayStatus> {
    let store = OrchestrationStore::open(root, workspace_id)?;
    let phone = paired_phone(&store);
    let bad = unproven_runner(agent_commands, supported_runners);
    let supported = !supported_runners.is_empty() && bad.is_none();
    let stored: Option<String> = bounded_read(&away_file(root), MAX_JSON)
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .and_then(|v| (v.get("enabled")?.as_bool()? && v.get("workspace_id")?.as_str()? == workspace_id).then(|| v.get("phone_device_id")?.as_str().map(String::from)).flatten());
    let enabled = supported && phone.is_some() && stored == phone;
    let reason = if supported_runners.is_empty() {
        unsupported_reason(supported_runners)
    } else if let Some(r) = bad {
        format!("Agent runner `{r}` has no verified phone-approval hook. Away works only with: {}.", supported_runners.join(", "))
    } else if phone.is_none() {
        "No paired phone.".into()
    } else if enabled {
        "Away is on.".into()
    } else {
        "Away is off.".into()
    };
    Ok(AwayStatus { enabled, phone_device_id: phone, supported, reason })
}

pub fn away_set_in(root: &Path, workspace_id: &str, enabled: bool, phone_device_id: &str, supported_runners: &[&str], agent_commands: &[Vec<String>]) -> anyhow::Result<AwayStatus> {
    let store = OrchestrationStore::open(root, workspace_id)?;
    if enabled {
        let phone = paired_phone(&store);
        let supported = !supported_runners.is_empty() && unproven_runner(agent_commands, supported_runners).is_none();
        if !supported || phone.as_deref() != Some(phone_device_id) {
            // Fail closed: never record "on" without proven runners and the exact paired phone.
            return away_status_in(root, workspace_id, supported_runners, agent_commands).map(|mut s| {
                s.enabled = false;
                if s.supported {
                    s.reason = if phone.is_none() { "No paired phone.".into() } else { "Phone is not the paired device.".into() };
                }
                s
            });
        }
    }
    let _guard = store.lock_local()?;
    let path = away_file(root);
    safe_dir(root, "local", true)?;
    safe_dir(root, "local/orchestration", true)?;
    safe_dir(root, "local/orchestration/v1", true)?;
    let body = serde_json::json!({"version":1,"workspace_id":workspace_id,"enabled":enabled,"phone_device_id":phone_device_id});
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_vec(&body)?)?;
    std::fs::rename(&tmp, &path)?;
    drop(_guard);
    away_status_in(root, workspace_id, supported_runners, agent_commands)
}

// ───────────── Tauri commands ─────────────

async fn root_of(st: &State<'_, App>, ws: &str) -> Res<PathBuf> {
    st.0.workspace_root(ws).await.map_err(err)
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> anyhow::Result<T> + Send + 'static) -> Res<T> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| e.to_string())?.map_err(err)
}

/// Phone: this device's key fingerprint, to be compared on the desktop during pairing.
#[tauri::command]
pub async fn pairing_phone_info(st: State<'_, App>, workspace_id: String) -> Res<PhonePairingInfo> {
    let device_id = st.0.device_id_of(&workspace_id).await.map_err(err)?;
    let root = root_of(&st, &workspace_id).await?;
    let trusted_owner = trusted_owner(&root, &workspace_id);
    Ok(PhonePairingInfo { fingerprint: fingerprint(&device_id), device_id, trusted_owner })
}

/// Phone: trust the desktop owner after the user compared its fingerprint. Without this the phone
/// lists and signs nothing.
#[tauri::command]
pub async fn pairing_trust_owner(st: State<'_, App>, workspace_id: String, owner_device_id: String, fingerprint: String) -> Res<bool> {
    let root = root_of(&st, &workspace_id).await?;
    let known: Vec<String> = st.0.store_of(&workspace_id).await.map_err(err)?.workspace().map_err(err)?.devices.into_iter().map(|d| d.id).collect();
    blocking(move || {
        anyhow::ensure!(known.iter().any(|d| d == &owner_device_id), "owner is not a device of this workspace");
        trust_owner(&root, &workspace_id, &owner_device_id, &fingerprint)?;
        Ok(true)
    })
    .await
}

/// Phone: request IDs awaiting this device (foreground polling only; no push).
#[tauri::command]
pub async fn gate_list(st: State<'_, App>, workspace_id: String) -> Res<Vec<String>> {
    let root = root_of(&st, &workspace_id).await?;
    blocking(move || list_pending(&root, &workspace_id, now_ms())).await
}

#[tauri::command]
pub async fn gate_get(st: State<'_, App>, workspace_id: String, request_id: String) -> Res<GateViewData> {
    let root = root_of(&st, &workspace_id).await?;
    blocking(move || build_view(&root, &workspace_id, &request_id, now_ms())).await
}

#[tauri::command]
pub async fn gate_decide(st: State<'_, App>, workspace_id: String, request_id: String, approve: bool) -> Res<GateDecision> {
    let root = root_of(&st, &workspace_id).await?;
    blocking(move || phone_decide(&root, &workspace_id, &request_id, approve, now_ms())).await
}

/// Owner (desktop): verify and consume the phone's decision. Returns the verdict, not permission to run.
#[cfg(desktop)]
#[tauri::command]
pub async fn gate_apply_decision(st: State<'_, App>, workspace_id: String, request_id: String) -> Res<bool> {
    let root = root_of(&st, &workspace_id).await?;
    blocking(move || owner_apply_decision(&root, &workspace_id, &request_id, now_ms())).await
}

#[cfg(desktop)]
#[tauri::command]
pub async fn away_status(st: State<'_, App>, svc: State<'_, super::Svc>, workspace_id: String) -> Res<AwayStatus> {
    let root = root_of(&st, &workspace_id).await?;
    let cmds = agent_commands(&svc, &workspace_id).await?;
    blocking(move || away_status_in(&root, &workspace_id, AWAY_PROVEN_RUNNERS, &cmds)).await
}

#[cfg(desktop)]
#[tauri::command]
pub async fn away_set(st: State<'_, App>, svc: State<'_, super::Svc>, workspace_id: String, enabled: bool, phone_device_id: String) -> Res<AwayStatus> {
    let root = root_of(&st, &workspace_id).await?;
    let cmds = agent_commands(&svc, &workspace_id).await?;
    blocking(move || away_set_in(&root, &workspace_id, enabled, &phone_device_id, AWAY_PROVEN_RUNNERS, &cmds)).await
}

/// Commands of all autopilot agents of the workspace on this device (incl. disabled and hand-started).
#[cfg(desktop)]
async fn agent_commands(svc: &State<'_, super::Svc>, workspace_id: &str) -> Res<Vec<Vec<String>>> {
    Ok(svc.0.list_autopilots(workspace_id).await.map_err(err)?.into_iter().map(|a| a.command).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sentfinder_core::orchestration::GatePurpose;
    use sentfinder_net::gate_store::{provision, register_request};

    fn ws_dir(id: &str) -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join(".sentfinder")).unwrap();
        std::fs::write(d.path().join(".sentfinder/workspace.json"), format!(r#"{{"id":"{id}"}}"#)).unwrap();
        d
    }

    /// Owner and phone share synced files; here the phone dir gets a copy of `.sentfinder/{gates,gate-evidence}`.
    fn sync(from: &Path, to: &Path, rel: &str) {
        let src = sf(from).join(rel);
        if !src.exists() {
            return;
        }
        std::fs::create_dir_all(sf(to).join(rel)).unwrap();
        for e in std::fs::read_dir(&src).unwrap().flatten() {
            if e.path().is_file() {
                std::fs::copy(e.path(), sf(to).join(rel).join(e.file_name())).unwrap();
            }
        }
    }

    struct Fixture { owner: tempfile::TempDir, phone: tempfile::TempDir, request: GateRequest }

    fn fixture(content: &[u8], now: i64) -> Fixture {
        let owner = ws_dir("ws");
        let phone = ws_dir("ws");
        let owner_id = sentfinder_net::local_device_id(owner.path()).unwrap();
        let phone_id = sentfinder_net::local_device_id(phone.path()).unwrap();
        let store = OrchestrationStore::open(owner.path(), "ws").unwrap();
        let hash = store.write_evidence(content).unwrap();
        let evidence = vec![EvidenceRef { id: "e1".into(), media_type: "text/plain".into(), sha256: hash, size: content.len() as u64, label: "diff".into() }];
        let request = GateRequest {
            version: 1, id: "gate_placeholder".into(), workspace_id: "ws".into(), owner_device_id: owner_id.clone(),
            phone_device_id: phone_id.clone(), task_id: None, purpose: GatePurpose::ToolAction,
            action_sha256: "a".repeat(64), evidence_sha256: evidence_manifest_hash(&evidence).unwrap(), evidence,
            created_ms: now, expires_ms: now + 300_000, nonce: "n".into(),
        };
        let guard = store.lock_local().unwrap();
        provision(&guard, "ws", &owner_id, &phone_id).unwrap();
        let request = register_request(&guard, &store, request).unwrap();
        drop(guard);
        store.write_request(&request).unwrap();
        sync(owner.path(), phone.path(), "gates/v1/requests");
        sync(owner.path(), phone.path(), "gate-evidence/v1");
        trust_owner(phone.path(), "ws", &owner_id, &fingerprint(&owner_id)).unwrap();
        Fixture { owner, phone, request }
    }

    #[test]
    fn fingerprint_is_full_key_and_normalizes() {
        let id = "ab".repeat(32);
        let fp = fingerprint(&id);
        assert_eq!(fp.split('-').count(), 8);
        assert_eq!(normalize_fingerprint(&fp.to_uppercase().replace('-', " ")), id);
    }

    #[test]
    fn phone_signs_and_owner_consumes_once() {
        let now = 1_000_000;
        let f = fixture(b"edit src/a.rs", now);
        let id = f.request.id.clone();
        assert_eq!(list_pending(f.phone.path(), "ws", now + 1000).unwrap(), vec![id.clone()]);
        let view = build_view(f.phone.path(), "ws", &id, now + 1000).unwrap();
        assert!(view.target_current && view.material_complete, "{:?}", view.notes);
        assert_eq!(view.evidence[0].content, "edit src/a.rs");
        let owner_view = build_view(f.owner.path(), "ws", &id, now + 1000).unwrap();
        assert!(owner_view.target_current && owner_view.material_complete, "{:?}", owner_view.notes);

        let d = phone_decide(f.phone.path(), "ws", &id, true, now + 2000).unwrap();
        assert!(d.approved);
        assert!(phone_decide(f.phone.path(), "ws", &id, false, now + 2500).is_err(), "no second decision");
        assert!(list_pending(f.phone.path(), "ws", now + 3000).unwrap().is_empty());

        sync(f.phone.path(), f.owner.path(), "gates/v1/decisions");
        assert!(owner_apply_decision(f.owner.path(), "ws", &id, now + 4000).unwrap());
        assert!(owner_apply_decision(f.owner.path(), "ws", &id, now + 4100).is_err(), "replay rejected");
        assert!(!build_view(f.owner.path(), "ws", &id, now + 4200).unwrap().target_current, "consumed request is no longer current");
    }

    #[test]
    fn denial_is_consumed_and_reported() {
        let now = 1_000_000;
        let f = fixture(b"rm -rf build", now);
        let id = f.request.id.clone();
        phone_decide(f.phone.path(), "ws", &id, false, now + 10).unwrap();
        sync(f.phone.path(), f.owner.path(), "gates/v1/decisions");
        assert!(!owner_apply_decision(f.owner.path(), "ws", &id, now + 20).unwrap());
    }

    #[test]
    fn missing_or_tampered_evidence_blocks_approval_but_not_denial() {
        let now = 1_000_000;
        let f = fixture(b"payload", now);
        let id = f.request.id.clone();
        let blob = sf(f.phone.path()).join("gate-evidence/v1").join(&f.request.evidence[0].sha256);
        std::fs::write(&blob, b"tampered").unwrap();
        let view = build_view(f.phone.path(), "ws", &id, now + 1).unwrap();
        assert!(!view.material_complete);
        assert!(phone_decide(f.phone.path(), "ws", &id, true, now + 2).is_err());
        std::fs::remove_file(&blob).unwrap();
        assert!(!build_view(f.phone.path(), "ws", &id, now + 3).unwrap().material_complete);
        assert!(phone_decide(f.phone.path(), "ws", &id, false, now + 4).is_ok());
    }

    #[test]
    fn expired_request_and_wrong_device_cannot_be_approved() {
        let now = 1_000_000;
        let f = fixture(b"x", now);
        let id = f.request.id.clone();
        assert!(phone_decide(f.phone.path(), "ws", &id, true, now + 400_000).is_err());
        assert!(list_pending(f.phone.path(), "ws", now + 400_000).unwrap().is_empty());
        // A third device (own key) must not be able to sign for the phone.
        let stranger = ws_dir("ws");
        sync(f.phone.path(), stranger.path(), "gates/v1/requests");
        sync(f.phone.path(), stranger.path(), "gate-evidence/v1");
        assert!(phone_decide(stranger.path(), "ws", &id, true, now + 5).is_err());
        assert!(!build_view(stranger.path(), "ws", &id, now + 5).unwrap().target_current);
    }

    #[test]
    fn forged_decision_from_other_key_is_rejected_by_owner() {
        let now = 1_000_000;
        let f = fixture(b"x", now);
        let id = f.request.id.clone();
        let mallory = ws_dir("ws");
        // Mallory signs a decision claiming the phone's id: signature cannot verify.
        let mut d = sentfinder_net::gate_decision::sign_decision(mallory.path(), &GateRequest { phone_device_id: sentfinder_net::local_device_id(mallory.path()).unwrap(), ..f.request.clone() }, true, now + 1, f.request.expires_ms).unwrap();
        d.phone_device_id = f.request.phone_device_id.clone();
        write_decision_once(f.owner.path(), &d).unwrap();
        assert!(owner_apply_decision(f.owner.path(), "ws", &id, now + 2).is_err());
    }

    fn forged_request(f: &Fixture, owner: &str, i: usize, created: i64) -> GateRequest {
        let mut r = f.request.clone();
        r.id = format!("gate_{}", uuid::Uuid::new_v4());
        r.nonce = format!("forged{i}");
        r.owner_device_id = owner.to_string();
        r.created_ms = created;
        r.expires_ms = created + 300_000;
        r
    }

    #[test]
    fn untrusted_owner_request_is_not_listed_or_signable() {
        let now = 1_000_000;
        let f = fixture(b"x", now);
        let phone_store = OrchestrationStore::open(f.phone.path(), "ws").unwrap();
        let mallory = ws_dir("ws");
        let mal_id = sentfinder_net::local_device_id(mallory.path()).unwrap();
        let forged = forged_request(&f, &mal_id, 0, now + 10);
        phone_store.write_request(&forged).unwrap();
        let listed = list_pending(f.phone.path(), "ws", now + 1000).unwrap();
        assert_eq!(listed, vec![f.request.id.clone()]);
        assert!(build_view(f.phone.path(), "ws", &forged.id, now + 1000).is_err());
        assert!(phone_decide(f.phone.path(), "ws", &forged.id, true, now + 1000).is_err());
        assert!(phone_decide(f.phone.path(), "ws", &forged.id, false, now + 1000).is_err());
        assert!(!decision_exists(f.phone.path(), &forged.id, &f.request.phone_device_id));
        // A phone that never confirmed any owner lists and signs nothing.
        std::fs::remove_file(trusted_owner_file(f.phone.path())).unwrap();
        assert!(list_pending(f.phone.path(), "ws", now + 1).unwrap().is_empty());
        assert!(phone_decide(f.phone.path(), "ws", &f.request.id, true, now + 2).is_err());
    }

    #[test]
    fn trust_owner_requires_matching_fingerprint() {
        let f = fixture(b"x", 1_000_000);
        let other = ws_dir("ws");
        let other_id = sentfinder_net::local_device_id(other.path()).unwrap();
        let owner = f.request.owner_device_id.clone();
        assert!(trust_owner(f.phone.path(), "ws", &owner, &fingerprint(&other_id)).is_err());
        assert!(trust_owner(f.phone.path(), "ws", &f.request.phone_device_id, &fingerprint(&f.request.phone_device_id)).is_err(), "self");
        assert_eq!(trusted_owner(f.phone.path(), "ws").as_deref(), Some(owner.as_str()));
    }

    #[test]
    fn flood_of_forged_requests_does_not_hide_the_real_one() {
        let now = 1_000_000;
        let f = fixture(b"x", now);
        let phone_store = OrchestrationStore::open(f.phone.path(), "ws").unwrap();
        let mallory = ws_dir("ws");
        let mal_id = sentfinder_net::local_device_id(mallory.path()).unwrap();
        for i in 0..200 {
            // Both older and newer than the real request.
            phone_store.write_request(&forged_request(&f, &mal_id, i, now + 10 + (i as i64 - 100) * 5)).unwrap();
        }
        let listed = list_pending(f.phone.path(), "ws", now + 1000).unwrap();
        assert_eq!(listed, vec![f.request.id.clone()]);
        assert!(phone_decide(f.phone.path(), "ws", &f.request.id, true, now + 1001).unwrap().approved);
    }

    #[test]
    fn list_is_newest_first_and_capped_per_owner() {
        let now = 1_000_000;
        let f = fixture(b"x", now);
        let phone_store = OrchestrationStore::open(f.phone.path(), "ws").unwrap();
        let owner = f.request.owner_device_id.clone();
        let mut newest = String::new();
        for i in 0..(MAX_LIST + 20) {
            let r = forged_request(&f, &owner, i, now + 1 + i as i64);
            phone_store.write_request(&r).unwrap();
            newest = r.id;
        }
        let listed = list_pending(f.phone.path(), "ws", now + 1000).unwrap();
        assert_eq!(listed.len(), MAX_LIST);
        assert_eq!(listed[0], newest);
    }

    fn cmd(s: &[&str]) -> Vec<String> {
        s.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn away_proven_runners_mirror_the_cli_constant() {
        assert_eq!(AWAY_PROVEN_RUNNERS, sentfinder_cli::away_hook::PROVEN_RUNNERS);
        assert_eq!(AWAY_PROVEN_RUNNERS, &["claude"]);
    }

    #[test]
    fn away_is_never_enabled_without_proven_runner_and_paired_phone() {
        let now = 1_000_000;
        let f = fixture(b"x", now);
        let phone_id = f.request.phone_device_id.clone();
        let claude = [cmd(&["claude", "-p"])];
        // No proven runner at all (empty list): never.
        let s = away_set_in(f.owner.path(), "ws", true, &phone_id, &[], &claude).unwrap();
        assert!(!s.enabled && !s.supported && s.reason.contains("No supported agent runner"));
        // A codex agent is configured: refused although the phone is paired.
        let s = away_set_in(f.owner.path(), "ws", true, &phone_id, AWAY_PROVEN_RUNNERS, &[cmd(&["claude", "-p"]), cmd(&["codex", "exec"])]).unwrap();
        assert!(!s.enabled && !s.supported && s.reason.contains("codex"), "{s:?}");
        assert!(!away_status_in(f.owner.path(), "ws", AWAY_PROVEN_RUNNERS, &[cmd(&["hermes", "chat"])]).unwrap().enabled);
        // Claude only: exact paired phone required.
        let s = away_set_in(f.owner.path(), "ws", true, "someoneelse", AWAY_PROVEN_RUNNERS, &claude).unwrap();
        assert!(!s.enabled && s.supported);
        let s = away_set_in(f.owner.path(), "ws", true, &phone_id, AWAY_PROVEN_RUNNERS, &claude).unwrap();
        assert!(s.enabled && s.phone_device_id.as_deref() == Some(&phone_id), "{s:?}");
        // Windows shims / paths still resolve to the runner id.
        assert!(away_status_in(f.owner.path(), "ws", AWAY_PROVEN_RUNNERS, &[cmd(&["C:/x/claude.cmd", "-p"])]).unwrap().enabled);
        // Later adding a non-proven agent turns the recorded Away off; so does no runner support.
        assert!(!away_status_in(f.owner.path(), "ws", AWAY_PROVEN_RUNNERS, &[cmd(&["codex", "exec"])]).unwrap().enabled);
        assert!(!away_status_in(f.owner.path(), "ws", &[], &claude).unwrap().enabled);
        assert!(!away_set_in(f.owner.path(), "ws", false, &phone_id, AWAY_PROVEN_RUNNERS, &claude).unwrap().enabled);
    }

    #[test]
    fn away_without_pairing_is_off() {
        let d = ws_dir("ws");
        let s = away_set_in(d.path(), "ws", true, "x", AWAY_PROVEN_RUNNERS, &[cmd(&["claude", "-p"])]).unwrap();
        assert!(!s.enabled && s.phone_device_id.is_none());
    }
}
