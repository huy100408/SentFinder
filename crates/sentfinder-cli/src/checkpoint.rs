//! Usage-limit/quota rescue: sanitized local checkpoints and operator reconciliation.
//!
//! When an autopilot run ends on a quota marker, [`persist_quota_checkpoint`] writes a local
//! `CheckpointV1` (under the orchestration lock) from VERIFIED state only (git, feed), marks any
//! possibly in-flight action uncertain, and blocks the task so it is never auto-reassigned or
//! replayed. The block reuses the existing `PendingApproval` task status (no new wire variant
//! that older peers could not parse); the authoritative record is the local checkpoint.
//! A human then calls [`reconcile`]; only an explicit `approve_new_attempt` creates a NEW task
//! (new attempt) whose handoff context is the sanitized checkpoint summary. Nothing here
//! spawns a runner, and no prompts, stream output, tool output or secrets are stored.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{bail, Result};
use sentfinder_core::activity::clean_text;
use sentfinder_core::orchestration::{validate_id, CheckpointV1, LocalRecord, OrchestrationStore};
use sentfinder_core::{atomic_write, now_ms, sha256_hex, NewTask, Store, TaskStatus};
use serde::{Deserialize, Serialize};

#[derive(Debug, PartialEq, Eq)]
pub struct QuotaCapture {
    pub known_completed: Vec<String>,
    pub uncertain_actions: Vec<String>,
}

impl QuotaCapture {
    /// A quota interruption alone never authorizes resumption or replay.
    pub fn resume_allowed(&self) -> bool {
        false
    }
}

/// Only a count of independently verified completed gates is accepted; prompts,
/// command lines, stream output, and arbitrary runner text are not accepted.
/// Absence of an observed in-flight tool is not proof that no side effect occurred.
pub fn capture_quota(observed_in_flight: bool, verified_completed_gates: usize) -> QuotaCapture {
    let known_completed = (1..=verified_completed_gates).map(|n| format!("Verified completed gate {n}")).collect();
    let reason = if observed_in_flight {
        "An action may have been in flight; operator reconciliation required."
    } else {
        "Side effects are unknown after quota interruption; operator reconciliation required."
    };
    QuotaCapture { known_completed, uncertain_actions: vec![reason.to_owned()] }
}

/// Verified facts about the interrupted run. Nothing here is raw runner output.
#[derive(Debug, Clone, Default)]
pub struct RunFacts {
    pub agent: String,
    pub task_id: String,
    pub base_commit: Option<String>,
    pub head_commit: Option<String>,
    /// Number of uncommitted paths (`git status --porcelain`) when the run ended.
    pub dirty_paths: Option<usize>,
    /// The agent posted at least one feed update during the run.
    pub replied: bool,
    pub observed_in_flight: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ReconcileRecord {
    pub version: u32,
    pub task_id: String,
    pub note: String,
    pub reconciled_ms: i64,
    pub new_attempt_approved: bool,
    pub new_task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckpointEntry {
    pub checkpoint: CheckpointV1,
    /// True until an operator reconciles; replay/resume stays forbidden meanwhile.
    pub blocked_on_reconcile: bool,
    pub reconcile: Option<ReconcileRecord>,
}

/// Local-store key for a task id. Orchestration task ids (`task_<uuid4>`) are used as is; legacy
/// ids (`t-1a2b3c4d`) map deterministically to a valid key so nothing else needs to change.
pub fn checkpoint_key(task_id: &str) -> Result<String> {
    if validate_id(task_id, "task").is_ok() {
        return Ok(task_id.to_owned());
    }
    if task_id.is_empty() || task_id.len() > 128 || !task_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        bail!("invalid task id");
    }
    let h = sha256_hex(task_id.as_bytes());
    let mut b = [0u8; 16];
    for (i, byte) in b.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&h[i * 2..i * 2 + 2], 16)?;
    }
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    Ok(format!("task_{}", uuid::Uuid::from_bytes(b)))
}

fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git").arg("-C").arg(dir).args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Current commit if `dir` is inside a git work tree.
pub fn git_head(dir: &Path) -> Option<String> {
    let h = git(dir, &["rev-parse", "HEAD"])?.trim().to_ascii_lowercase();
    ((7..=64).contains(&h.len()) && h.bytes().all(|b| b.is_ascii_hexdigit())).then_some(h)
}

/// Count of uncommitted paths (never their names or contents).
pub fn git_dirty_count(dir: &Path) -> Option<usize> {
    git(dir, &["status", "--porcelain"]).map(|s| s.lines().filter(|l| !l.trim().is_empty()).count())
}

pub fn build_checkpoint(f: &RunFacts) -> CheckpointV1 {
    let cap = capture_quota(f.observed_in_flight, 0);
    let mut known = cap.known_completed;
    let mut uncertain = cap.uncertain_actions;
    let short = |c: &str| c.chars().take(12).collect::<String>();
    match (&f.base_commit, &f.head_commit) {
        (Some(b), Some(h)) if b != h => known.push(format!("Repository HEAD advanced from {} to {} during the run.", short(b), short(h))),
        (Some(_), Some(_)) => known.push("Repository HEAD unchanged during the run.".into()),
        _ => {}
    }
    if f.replied {
        known.push("The agent posted at least one update to the workspace feed.".into());
    }
    if let Some(n) = f.dirty_paths.filter(|n| *n > 0) {
        uncertain.push(format!("{n} uncommitted path(s) in the working tree have unverified origin and may be partial work."));
    }
    let agent = clean_text(&f.agent, 40, false);
    let summary = format!(
        "Run by @{agent} for task {} stopped on a usage-limit/quota marker. Verified state is listed in known_completed; \
         uncertain_actions must be reconciled by a human before any new attempt. Do not replay uncertain actions or resume the old session.",
        clean_text(&f.task_id, 64, false)
    );
    CheckpointV1 {
        version: 1,
        plan_id: String::new(),
        task_id: f.task_id.clone(),
        attempt: 1,
        base_commit: f.base_commit.clone().unwrap_or_default(),
        head_commit: f.head_commit.clone(),
        known_completed: known,
        uncertain_actions: uncertain,
        sanitized_summary: clean_text(&summary, 1000, false),
        created_ms: now_ms(),
    }
}

fn ostore(store: &Store) -> Result<OrchestrationStore> {
    OrchestrationStore::open(store.root(), &store.workspace()?.id)
}

fn lock(os: &OrchestrationStore) -> Result<sentfinder_core::orchestration::LocalGuard<'_>> {
    let mut last = None;
    for _ in 0..20 {
        match os.lock_local() {
            Ok(g) => return Ok(g),
            Err(e) => last = Some(e),
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    Err(last.unwrap_or_else(|| anyhow::anyhow!("local lock busy")))
}

fn dir_of(store: &Store) -> PathBuf {
    store.sf_dir().join("local/orchestration/v1/checkpoints")
}

fn reconcile_path(store: &Store, key: &str) -> PathBuf {
    dir_of(store).join(format!("{key}.reconcile.json"))
}

fn read_reconcile(store: &Store, key: &str) -> Option<ReconcileRecord> {
    let bytes = std::fs::read(reconcile_path(store, key)).ok()?;
    if bytes.len() > 64 * 1024 {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}

/// Write the checkpoint (kept if one already exists) and block the task. Never spawns anything.
pub fn persist_quota_checkpoint(store: &Store, facts: &RunFacts) -> Result<CheckpointV1> {
    let key = checkpoint_key(&facts.task_id)?;
    let os = ostore(store)?;
    let cp = {
        let guard = lock(&os)?;
        match guard.read::<CheckpointV1>(LocalRecord::Checkpoint(&key)) {
            Ok(existing) => existing,
            Err(_) => {
                let cp = build_checkpoint(facts);
                guard.write(LocalRecord::Checkpoint(&key), &cp)?;
                cp
            }
        }
    };
    // Block only after the checkpoint is durable. PendingApproval is excluded from device-task
    // pickup and carries no approval id, so nothing resolves it back to Todo automatically.
    if let Ok(task) = store.get_task(&facts.task_id) {
        if matches!(task.status, TaskStatus::Todo | TaskStatus::InProgress) {
            store.update_task_status(&facts.task_id, TaskStatus::PendingApproval)?;
        }
    }
    Ok(cp)
}

pub fn get(store: &Store, task_id: &str) -> Result<CheckpointV1> {
    let key = checkpoint_key(task_id)?;
    let os = ostore(store)?;
    let guard = lock(&os)?;
    guard.read(LocalRecord::Checkpoint(&key))
}

pub fn list(store: &Store) -> Result<Vec<CheckpointEntry>> {
    let os = ostore(store)?;
    let guard = lock(&os)?;
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir_of(store)) else { return Ok(out) };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Some(key) = name.strip_suffix(".json").filter(|k| !k.ends_with(".reconcile")) else { continue };
        if let Ok(cp) = guard.read::<CheckpointV1>(LocalRecord::Checkpoint(key)) {
            let reconcile = read_reconcile(store, key);
            out.push(CheckpointEntry { checkpoint: cp, blocked_on_reconcile: reconcile.is_none(), reconcile });
        }
    }
    out.sort_by(|a, b| b.checkpoint.created_ms.cmp(&a.checkpoint.created_ms));
    Ok(out)
}

/// Record an operator note. With `approve_new_attempt` (explicit human action) also create ONE new
/// task whose description is the sanitized checkpoint summary; repeated calls never duplicate it.
/// The interrupted task itself stays blocked: its uncertain actions are never replayed.
pub fn reconcile(store: &Store, task_id: &str, note: &str, approve_new_attempt: bool) -> Result<CheckpointV1> {
    let key = checkpoint_key(task_id)?;
    let os = ostore(store)?;
    let guard = lock(&os)?;
    let cp: CheckpointV1 = guard.read(LocalRecord::Checkpoint(&key))?;
    let note = clean_text(note, 1000, true);
    if note.trim().is_empty() {
        bail!("an operator note is required to reconcile");
    }
    let prior = read_reconcile(store, &key);
    let mut new_task_id = prior.as_ref().and_then(|p| p.new_task_id.clone());
    let approved = approve_new_attempt || prior.as_ref().is_some_and(|p| p.new_attempt_approved);
    if approve_new_attempt && new_task_id.is_none() {
        let old = store.get_task(&cp.task_id)?;
        let list = |v: &[String]| if v.is_empty() { "- none".to_string() } else { v.iter().map(|s| format!("- {s}")).collect::<Vec<_>>().join("\n") };
        let description = clean_text(
            &format!(
                "Attempt {} after a usage-limit interruption of task {}.\n{}\nVerified state:\n{}\nUncertain (verify first, never blindly replay):\n{}\nOperator note: {note}\nBase commit: {}\nHead commit: {}",
                cp.attempt + 1,
                cp.task_id,
                cp.sanitized_summary,
                list(&cp.known_completed),
                list(&cp.uncertain_actions),
                if cp.base_commit.is_empty() { "n/a" } else { &cp.base_commit },
                cp.head_commit.as_deref().unwrap_or("n/a"),
            ),
            4000,
            true,
        );
        let new = NewTask {
            title: clean_text(&format!("Attempt {} (operator-approved) of {}", cp.attempt + 1, old.title), 160, false),
            description,
            assigned_to: old.assigned_to.clone(),
            created_by: "user".into(),
            attachments: vec![],
            action: None,
            requester_device_id: String::new(),
        };
        let (task, _) = match old.assigned_device_id.as_deref() {
            Some(device) => store.create_device_task(new, device)?,
            None => store.create_task(new)?,
        };
        new_task_id = Some(task.id);
    }
    let rec = ReconcileRecord { version: 1, task_id: cp.task_id.clone(), note, reconciled_ms: now_ms(), new_attempt_approved: approved, new_task_id };
    atomic_write(&reconcile_path(store, &key), &serde_json::to_vec_pretty(&rec)?)?;
    Ok(cp)
}
