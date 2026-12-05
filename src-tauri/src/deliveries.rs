//! Finished-work delivery inbox. Delivery records are untrusted synced proposals
//! (`.sentfinder/deliveries/v1/<id>.json`); acceptance is a LOCAL decision stored under
//! `.sentfinder/local/deliveries/v1/` and bound to the exact record bytes.
//!
//! Evidence conventions (labels on `EvidenceRef`, content read via the hash-verified
//! `OrchestrationStore::read_evidence`):
//!   delivery.evidence:  `diff-stat`    sanitized `git diff --stat` text
//!   test.evidence:      `test-result`  JSON `{"command": "...", "exit_code": 0}`
//!                       `test-output`  bounded sanitized stdout/stderr text
//!   review.evidence:    `review-verdict` sanitized reviewer text
//! Anything absent/unreadable is reported as missing, never as success.

use std::path::PathBuf;
use std::sync::Mutex;

use anyhow::{bail, Result};
use sentfinder_core::activity::clean_text;
use sentfinder_core::orchestration::{DeliveryV1, EvidenceRef, GateResult, OrchestrationStore};
use sentfinder_core::{atomic_write, now_ms, sha256_hex, NewTask, Store};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tauri::{AppHandle, Emitter, State};

use crate::{err, App, Res};

const MAX_RECORD: u64 = 64 * 1024;
const OUTPUT_MAX_CHARS: usize = 4000;
const STAT_MAX_CHARS: usize = 2000;

static DECIDE: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TestView {
    /// "passed" | "failed" | "missing"
    pub status: String,
    pub command: Option<String>,
    pub exit_code: Option<i32>,
    pub output: Option<String>,
    pub output_truncated: bool,
    pub missing: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ReviewView {
    /// "approved" | "rejected" | "missing"
    pub verdict: String,
    pub reviewer_agent: String,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeliveryCard {
    pub delivery: DeliveryV1,
    pub diff_stat: Option<String>,
    pub test: TestView,
    pub review: ReviewView,
    pub commit: Option<String>,
    /// "pending" | "accepted" | "changes_requested"
    pub local_status: String,
    pub followup_task_id: Option<String>,
    /// Reasons approval is disabled (missing/failed/mismatched evidence). Empty = approvable.
    pub blockers: Vec<String>,
    /// True only when a local run on this device (same plan/task/commit/subject/gates) produced
    /// this delivery. Synced records alone are unverified peer proposals.
    pub locally_verified: bool,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LocalDecision {
    version: u32,
    workspace_id: String,
    delivery_id: String,
    delivery_sha256: String,
    status: String,
    followup_task_id: Option<String>,
    decided_ms: i64,
}

pub fn valid_delivery_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 80 && id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}

fn is_sha(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

/// Deterministic ID so writing the same plan/task/commit twice is idempotent.
pub fn delivery_id_for(plan_id: &str, task_id: &str, commit: &str) -> String {
    format!("dlv_{}", &sha256_hex(format!("{plan_id}\n{task_id}\n{commit}").as_bytes())[..32])
}

fn dir(store: &Store) -> PathBuf {
    store.sf_dir().join("deliveries").join("v1")
}

fn local_path(store: &Store, id: &str) -> PathBuf {
    store.sf_dir().join("local").join("deliveries").join("v1").join(format!("{id}.json"))
}

fn read_bounded(path: &std::path::Path) -> Result<Vec<u8>> {
    use std::io::Read;
    let meta = std::fs::symlink_metadata(path)?;
    if !meta.is_file() {
        bail!("not a regular file");
    }
    let mut v = Vec::new();
    std::fs::File::open(path)?.take(MAX_RECORD + 1).read_to_end(&mut v)?;
    if v.len() as u64 > MAX_RECORD {
        bail!("record too large");
    }
    Ok(v)
}

/// Idempotent durable write of a delivery. Differing content for an existing id is refused.
pub fn write_delivery(store: &Store, d: &DeliveryV1) -> Result<()> {
    validate_delivery(d)?;
    let bytes = serde_json::to_vec(d)?;
    if bytes.len() as u64 > MAX_RECORD {
        bail!("delivery too large");
    }
    let path = dir(store).join(format!("{}.json", d.id));
    if path.exists() {
        if read_bounded(&path)? == bytes {
            return Ok(());
        }
        bail!("delivery already exists with different content");
    }
    atomic_write(&path, &bytes)
}

fn validate_delivery(d: &DeliveryV1) -> Result<()> {
    if d.version != 1 || !valid_delivery_id(&d.id) {
        bail!("invalid delivery version or id");
    }
    if d.plan_id.trim().is_empty() || d.task_id.trim().is_empty() {
        bail!("missing plan or task");
    }
    Ok(())
}

fn read_delivery_raw(store: &Store, id: &str) -> Result<(DeliveryV1, Vec<u8>)> {
    if !valid_delivery_id(id) {
        bail!("invalid delivery id");
    }
    let bytes = read_bounded(&dir(store).join(format!("{id}.json")))?;
    let d: DeliveryV1 = serde_json::from_slice(&bytes)?;
    validate_delivery(&d)?;
    if d.id != id {
        bail!("delivery id mismatch");
    }
    Ok((d, bytes))
}

pub fn list_deliveries(store: &Store) -> Result<Vec<DeliveryV1>> {
    let mut out = Vec::new();
    let rd = match std::fs::read_dir(dir(store)) {
        Ok(r) => r,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(out),
        Err(e) => return Err(e.into()),
    };
    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let Some(stem) = name.strip_suffix(".json") else { continue };
        if let Ok((d, _)) = read_delivery_raw(store, stem) {
            out.push(d);
        }
    }
    out.sort_by(|a, b| b.created_ms.cmp(&a.created_ms).then(a.id.cmp(&b.id)));
    Ok(out)
}

fn read_text(os: &Option<OrchestrationStore>, refs: &[EvidenceRef], label: &str) -> Option<String> {
    let r = refs.iter().find(|r| r.label == label)?;
    let bytes = os.as_ref()?.read_evidence(&r.sha256).ok()?;
    String::from_utf8(bytes).ok()
}

fn test_view(os: &Option<OrchestrationStore>, g: &GateResult) -> TestView {
    let mut missing = Vec::new();
    let result = read_text(os, &g.evidence, "test-result")
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok());
    let (command, exit_code) = match &result {
        Some(v) => (
            v.get("command").and_then(|c| c.as_str()).map(|c| clean_text(c, 300, false)),
            v.get("exit_code").and_then(|c| c.as_i64()).map(|c| c as i32),
        ),
        None => {
            missing.push("test result (command, exit status)".to_string());
            (None, None)
        }
    };
    let raw_output = read_text(os, &g.evidence, "test-output");
    let (output, output_truncated) = match raw_output {
        Some(o) => (Some(clean_text(&o, OUTPUT_MAX_CHARS, true)), o.chars().count() > OUTPUT_MAX_CHARS),
        None => {
            missing.push("test output".to_string());
            (None, false)
        }
    };
    let status = if result.is_none() || exit_code.is_none() {
        "missing"
    } else if g.passed && exit_code == Some(0) {
        "passed"
    } else {
        "failed"
    };
    TestView { status: status.into(), command, exit_code, output, output_truncated, missing }
}

fn review_view(os: &Option<OrchestrationStore>, g: &GateResult) -> ReviewView {
    let note = read_text(os, &g.evidence, "review-verdict").map(|t| clean_text(&t, 1000, true));
    let verdict = if !g.passed {
        "rejected"
    } else if note.is_some() {
        "approved"
    } else {
        "missing"
    };
    ReviewView { verdict: verdict.into(), reviewer_agent: clean_text(&g.actor_agent, 80, false), note }
}

fn local_decision(store: &Store, workspace_id: &str, id: &str, sha: &str) -> Option<LocalDecision> {
    let bytes = read_bounded(&local_path(store, id)).ok()?;
    let d: LocalDecision = serde_json::from_slice(&bytes).ok()?;
    // A decision binds the exact record; any change makes the delivery pending again.
    (d.version == 1 && d.workspace_id == workspace_id && d.delivery_id == id && d.delivery_sha256 == sha).then_some(d)
}

pub fn build_card(store: &Store, workspace_id: &str, id: &str) -> Result<DeliveryCard> {
    let (d, bytes) = read_delivery_raw(store, id)?;
    let os = OrchestrationStore::open(store.root(), workspace_id).ok();
    let diff_stat = read_text(&os, &d.evidence, "diff-stat").map(|t| clean_text(&t, STAT_MAX_CHARS, true));
    let test = test_view(&os, &d.test);
    let review = review_view(&os, &d.review);
    let commit = d
        .commit
        .as_deref()
        .filter(|c| (7..=64).contains(&c.len()) && c.bytes().all(|b| b.is_ascii_hexdigit()))
        .map(|c| c.to_ascii_lowercase());
    let mut blockers = Vec::new();
    if diff_stat.is_none() {
        blockers.push("Diff stat evidence is missing.".to_string());
    }
    match test.status.as_str() {
        "passed" => {}
        "failed" => blockers.push("Tests did not pass.".into()),
        _ => blockers.push("Test evidence is missing.".into()),
    }
    match review.verdict.as_str() {
        "approved" => {}
        "rejected" => blockers.push("Reviewer did not approve.".into()),
        _ => blockers.push("Review verdict evidence is missing.".into()),
    }
    if !is_sha(&d.test.subject_sha256) || d.test.subject_sha256 != d.review.subject_sha256 {
        blockers.push("Test and review are not bound to the same subject.".into());
    }
    if commit.is_none() {
        blockers.push("Commit is missing.".into());
    }
    let locally_verified = crate::task_runs::local_run_matches(store, workspace_id, &d);
    if !locally_verified {
        blockers.push("Unverified (from peer): no matching local run on this device produced this delivery.".into());
    }
    let dec = local_decision(store, workspace_id, id, &sha256_hex(&bytes));
    Ok(DeliveryCard {
        locally_verified,
        diff_stat,
        test,
        review,
        commit,
        local_status: dec.as_ref().map(|x| x.status.clone()).unwrap_or_else(|| "pending".into()),
        followup_task_id: dec.and_then(|x| x.followup_task_id),
        blockers,
        delivery: d,
    })
}

pub fn inbox(store: &Store, workspace_id: &str) -> Result<Vec<DeliveryCard>> {
    Ok(list_deliveries(store)?
        .into_iter()
        .filter_map(|d| build_card(store, workspace_id, &d.id).ok())
        .collect())
}

fn save_decision(store: &Store, workspace_id: &str, id: &str, status: &str, task: Option<String>) -> Result<()> {
    let (_, bytes) = read_delivery_raw(store, id)?;
    let rec = LocalDecision {
        version: 1,
        workspace_id: workspace_id.into(),
        delivery_id: id.into(),
        delivery_sha256: sha256_hex(&bytes),
        status: status.into(),
        followup_task_id: task,
        decided_ms: now_ms(),
    };
    atomic_write(&local_path(store, id), &serde_json::to_vec_pretty(&rec)?)
}

/// Local acceptance only. Refused unless all evidence is present and passing.
pub fn approve(store: &Store, workspace_id: &str, id: &str) -> Result<DeliveryCard> {
    let _g = DECIDE.lock().unwrap_or_else(|e| e.into_inner());
    let card = build_card(store, workspace_id, id)?;
    match card.local_status.as_str() {
        "accepted" => return Ok(card),
        "changes_requested" => bail!("changes were already requested for this delivery"),
        _ => {}
    }
    if !card.blockers.is_empty() {
        bail!("cannot approve: {}", card.blockers.join(" "));
    }
    save_decision(store, workspace_id, id, "accepted", None)?;
    build_card(store, workspace_id, id)
}

/// Creates a real follow-up task through the existing store API. Idempotent per delivery.
pub fn request_changes(store: &Store, workspace_id: &str, id: &str, note: &str, author: &str, device_id: &str) -> Result<DeliveryCard> {
    let _g = DECIDE.lock().unwrap_or_else(|e| e.into_inner());
    let card = build_card(store, workspace_id, id)?;
    match card.local_status.as_str() {
        "changes_requested" => return Ok(card),
        "accepted" => bail!("this delivery was already accepted"),
        _ => {}
    }
    let note = clean_text(note, 2000, true);
    if note.is_empty() {
        bail!("describe the changes you want");
    }
    let d = &card.delivery;
    let assignee = store
        .get_task(&d.task_id)
        .map(|t| t.assigned_to)
        .unwrap_or_else(|_| d.test.actor_agent.clone());
    let short = card.commit.as_deref().map(|c| &c[..7.min(c.len())]).unwrap_or("no commit");
    let (task, _) = store.create_task(NewTask {
        title: clean_text(&format!("Changes requested: {}", d.summary), 120, false),
        description: format!("Follow-up to delivery {} (commit {short}).\n\nRequested changes:\n{note}", d.id),
        assigned_to: assignee,
        created_by: author.to_string(),
        attachments: vec![],
        action: None,
        requester_device_id: device_id.to_string(),
    })?;
    save_decision(store, workspace_id, id, "changes_requested", Some(task.id))?;
    build_card(store, workspace_id, id)
}

fn emit(app: &AppHandle, workspace_id: &str, id: &str) {
    let _ = app.emit("sf://delivery", json!({ "workspace_id": workspace_id, "id": id }));
}

#[tauri::command]
pub async fn delivery_list(st: State<'_, App>, workspace_id: String) -> Res<Vec<DeliveryV1>> {
    let store = st.0.store_of(&workspace_id).await.map_err(err)?;
    tokio::task::spawn_blocking(move || list_deliveries(&store)).await.map_err(|e| e.to_string())?.map_err(err)
}

#[tauri::command]
pub async fn delivery_inbox(st: State<'_, App>, workspace_id: String) -> Res<Vec<DeliveryCard>> {
    let store = st.0.store_of(&workspace_id).await.map_err(err)?;
    tokio::task::spawn_blocking(move || inbox(&store, &workspace_id)).await.map_err(|e| e.to_string())?.map_err(err)
}

#[tauri::command]
pub async fn delivery_approve(app: AppHandle, st: State<'_, App>, workspace_id: String, delivery_id: String) -> Res<DeliveryCard> {
    let store = st.0.store_of(&workspace_id).await.map_err(err)?;
    let (ws, id) = (workspace_id.clone(), delivery_id.clone());
    let card = tokio::task::spawn_blocking(move || approve(&store, &ws, &id)).await.map_err(|e| e.to_string())?.map_err(err)?;
    emit(&app, &workspace_id, &delivery_id);
    Ok(card)
}

#[tauri::command]
pub async fn delivery_request_changes(app: AppHandle, st: State<'_, App>, workspace_id: String, delivery_id: String, note: String) -> Res<DeliveryCard> {
    let store = st.0.store_of(&workspace_id).await.map_err(err)?;
    let device_id = st.0.device_id_of(&workspace_id).await.map_err(err)?;
    let author = format!("user@{}", crate::runtime::device_name());
    let (ws, id) = (workspace_id.clone(), delivery_id.clone());
    let card = tokio::task::spawn_blocking(move || request_changes(&store, &ws, &id, &note, &author, &device_id))
        .await
        .map_err(|e| e.to_string())?
        .map_err(err)?;
    emit(&app, &workspace_id, &delivery_id);
    let _ = app.emit("sf://state", json!({ "workspace_id": workspace_id }));
    Ok(card)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use sentfinder_core::{ConnectionMode, Device, Platform};

    /// Valid orchestration ids (local run records are keyed by validated ids).
    pub const PLAN: &str = "plan_00000000-0000-4000-8000-0000000000a1";
    pub const TASK: &str = "task_00000000-0000-4000-8000-0000000000b1";

    pub fn workspace() -> (tempfile::TempDir, Store, String) {
        let dir = tempfile::tempdir().unwrap();
        let host = Device {
            id: "dev-host".into(),
            name: "host".into(),
            platform: Platform::Windows,
            connection: ConnectionMode::Local,
            ping_ms: None,
            last_seen_timestamp: 0,
            is_host: true,
        };
        let store = Store::init(dir.path(), "ws", host).unwrap();
        let id = store.workspace().unwrap().id;
        (dir, store, id)
    }

    fn ev(os: &OrchestrationStore, label: &str, body: &str) -> EvidenceRef {
        let sha = os.write_evidence(body.as_bytes()).unwrap();
        EvidenceRef { id: format!("ev-{label}"), media_type: "text/plain".into(), sha256: sha, size: body.len() as u64, label: label.into() }
    }

    /// Writes a full delivery; `full=false` omits test-result and review-verdict evidence.
    pub fn make(store: &Store, ws: &str, full: bool, exit: i32, passed: bool) -> String {
        let d = build(store, ws, full, exit, passed);
        crate::task_runs::seed_local_for_delivery(store, ws, &d);
        d.id
    }

    /// A complete, valid delivery as a malicious peer could sync it: no local run exists.
    pub fn make_unseeded(store: &Store, ws: &str) -> String {
        build(store, ws, true, 0, true).id
    }

    fn build(store: &Store, ws: &str, full: bool, exit: i32, passed: bool) -> DeliveryV1 {
        let os = OrchestrationStore::open(store.root(), ws).unwrap();
        let subject = "a".repeat(64);
        let mut test_ev = vec![ev(&os, "test-output", "ok 12 tests\nline2")];
        let mut review_ev = vec![];
        if full {
            test_ev.push(ev(&os, "test-result", &format!("{{\"command\":\"cargo test\",\"exit_code\":{exit}}}")));
            review_ev.push(ev(&os, "review-verdict", "Looks good"));
        }
        let d = DeliveryV1 {
            version: 1,
            id: delivery_id_for(PLAN, TASK, "abcdef1234567"),
            plan_id: PLAN.into(),
            task_id: TASK.into(),
            created_ms: 5,
            summary: "Add widget".into(),
            commit: Some("abcdef1234567".into()),
            test: GateResult { actor_agent: "tester".into(), actor_device_id: "d2".into(), subject_sha256: subject.clone(), passed, evidence: test_ev },
            review: GateResult { actor_agent: "reviewer".into(), actor_device_id: "d3".into(), subject_sha256: subject, passed: true, evidence: review_ev },
            evidence: vec![ev(&os, "diff-stat", " src/a.rs | 4 ++--\n 1 file changed")],
        };
        write_delivery(store, &d).unwrap();
        d
    }

    #[test]
    fn card_shows_evidence_and_approval_is_local_and_idempotent() {
        let (_d, store, ws) = workspace();
        let id = make(&store, &ws, true, 0, true);
        // idempotent write
        assert_eq!(make(&store, &ws, true, 0, true), id);
        let card = build_card(&store, &ws, &id).unwrap();
        assert_eq!(card.test.status, "passed");
        assert_eq!(card.test.command.as_deref(), Some("cargo test"));
        assert_eq!(card.review.verdict, "approved");
        assert!(card.blockers.is_empty(), "{:?}", card.blockers);
        assert!(card.diff_stat.unwrap().contains("1 file changed"));
        assert_eq!(approve(&store, &ws, &id).unwrap().local_status, "accepted");
        assert_eq!(approve(&store, &ws, &id).unwrap().local_status, "accepted");
        assert!(request_changes(&store, &ws, &id, "x", "user@a", "dev-host").is_err());
    }

    #[test]
    fn missing_evidence_is_missing_not_success_and_blocks_approval() {
        let (_d, store, ws) = workspace();
        let id = make(&store, &ws, false, 0, true);
        let card = build_card(&store, &ws, &id).unwrap();
        assert_eq!(card.test.status, "missing");
        assert_eq!(card.review.verdict, "missing");
        assert!(!card.blockers.is_empty());
        assert!(approve(&store, &ws, &id).is_err());
        assert_eq!(build_card(&store, &ws, &id).unwrap().local_status, "pending");
    }

    #[test]
    fn failing_exit_code_or_gate_is_failed() {
        let (_d, store, ws) = workspace();
        let id = make(&store, &ws, true, 1, true);
        assert_eq!(build_card(&store, &ws, &id).unwrap().test.status, "failed");
        assert!(approve(&store, &ws, &id).is_err());
    }

    #[test]
    fn tampered_evidence_reads_as_missing() {
        let (_d, store, ws) = workspace();
        let id = make(&store, &ws, true, 0, true);
        let card = build_card(&store, &ws, &id).unwrap();
        let sha = &card.delivery.evidence[0].sha256;
        std::fs::write(store.sf_dir().join("gate-evidence").join("v1").join(sha), b"tampered").unwrap();
        let card = build_card(&store, &ws, &id).unwrap();
        assert!(card.diff_stat.is_none());
        assert!(approve(&store, &ws, &id).is_err());
    }

    #[test]
    fn request_changes_creates_real_task_once() {
        let (_d, store, ws) = workspace();
        let id = make(&store, &ws, true, 0, true);
        let before = store.list_tasks().unwrap().len();
        let card = request_changes(&store, &ws, &id, "Please rename the widget", "user@host", "dev-host").unwrap();
        assert_eq!(card.local_status, "changes_requested");
        let tid = card.followup_task_id.clone().unwrap();
        let task = store.get_task(&tid).unwrap();
        assert!(task.description.contains("Please rename the widget"));
        assert_eq!(task.assigned_to, "tester");
        request_changes(&store, &ws, &id, "again", "user@host", "dev-host").unwrap();
        assert_eq!(store.list_tasks().unwrap().len(), before + 1);
        assert!(approve(&store, &ws, &id).is_err());
        let (_d2, store2, ws2) = workspace();
        let id2 = make(&store2, &ws2, true, 0, true);
        assert!(request_changes(&store2, &ws2, &id2, "  ", "u", "d").is_err());
        assert_eq!(build_card(&store2, &ws2, &id2).unwrap().local_status, "pending");
    }

    #[test]
    fn rewriting_record_invalidates_local_acceptance_and_ids_are_validated() {
        let (_d, store, ws) = workspace();
        let id = make(&store, &ws, true, 0, true);
        approve(&store, &ws, &id).unwrap();
        let path = dir(&store).join(format!("{id}.json"));
        let mut d: DeliveryV1 = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        d.summary = "changed".into();
        std::fs::write(&path, serde_json::to_vec(&d).unwrap()).unwrap();
        assert_eq!(build_card(&store, &ws, &id).unwrap().local_status, "pending");
        assert!(build_card(&store, &ws, "../x").is_err());
        assert_eq!(list_deliveries(&store).unwrap().len(), 1);
    }
}
