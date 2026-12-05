//! Per-task Git worktree isolation, independent test + reviewer gates, delivery creation and
//! locally-approved merge.
//!
//! Boundaries (not an OS sandbox, not an authorization boundary against a malicious local user):
//! - Test commands come from the user-approved plan and run directly as argv (no shell) in the
//!   task worktree. They are NOT run through any native tool-permission hook.
//! - Everything executes from the plan snapshot stored locally at approval; the synced plan must
//!   still hash to the local approved hash or every entry point refuses (peer tamper).
//! - Agent-authored checks are run with a scrubbed environment, and when Away is on only after an
//!   explicit local confirmation of the exact argv list.
//! - The review verdict is recorded by the human operator on the desktop after reading the
//!   reviewer agent's report ("operator-confirmed review by @reviewer"); no caller-asserted
//!   reviewer identity exists.
//! - Merge never forces, pushes or deletes anything. Worktrees are never removed.
use crate::deliveries;
use crate::orchestration as plans;
use crate::{err, App, Res};
use anyhow::{anyhow, bail, ensure, Context, Result};
use sentfinder_core::activity::clean_text;
use sentfinder_core::orchestration::*;
use sentfinder_core::task_worktree::{git_executable, run_test, subject, Worktree};
use sentfinder_core::{now_ms, NewTask, Store};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, LazyLock, Mutex};
use tauri::{AppHandle, Emitter, State};

const OUTPUT_CHARS: usize = 16_000;
const STAT_CHARS: usize = 2_000;

static LOCKS: LazyLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn key_lock(key: String) -> Arc<Mutex<()>> {
    LOCKS.lock().unwrap_or_else(|e| e.into_inner()).entry(key).or_default().clone()
}

/// Local-only record (`.sentfinder/local/orchestration/v1/worktrees/<task-id>.json`, never synced).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TaskLocal {
    version: u32,
    workspace_id: String,
    run: TaskRunV1,
    repo_path: String,
    worktree_path: String,
    branch: String,
    target_branch: String,
    /// Outstanding review request: (subject sha, workspace task id).
    review_requested: Option<(String, String)>,
    review_ms: Option<i64>,
    diff_stat: Option<EvidenceRef>,
    delivery_id: Option<String>,
    blocked_reason: Option<String>,
    merged_commit: Option<String>,
}

impl TaskLocal {
    fn worktree(&self) -> Worktree {
        Worktree { path: PathBuf::from(&self.worktree_path), base_commit: self.run.base_commit.clone(), branch: self.branch.clone() }
    }
}

fn load(os: &OrchestrationStore, task_id: &str) -> Result<Option<TaskLocal>> {
    with_guard(os, |g| match g.read::<TaskLocal>(LocalRecord::Worktree(task_id)) {
        Ok(r) => Ok(Some(r)),
        Err(e) if e.chain().any(|c| c.downcast_ref::<std::io::Error>().is_some_and(|i| i.kind() == std::io::ErrorKind::NotFound)) => Ok(None),
        Err(e) => Err(e),
    })
}

fn save(os: &OrchestrationStore, rec: &TaskLocal) -> Result<()> {
    with_guard(os, |g| g.write(LocalRecord::Worktree(&rec.run.task_id), rec))
}

fn with_guard<T>(os: &OrchestrationStore, f: impl FnOnce(&LocalGuard<'_>) -> Result<T>) -> Result<T> {
    let mut f = Some(f);
    for i in 0..100 {
        match os.lock_local() {
            Ok(g) => return (f.take().unwrap())(&g),
            Err(_) if i < 99 => std::thread::sleep(std::time::Duration::from_millis(20)),
            Err(e) => return Err(e),
        }
    }
    unreachable!()
}

// ───────────────────────── git helpers ─────────────────────────

struct GitOut {
    ok: bool,
    stdout: String,
    stderr: String,
}

fn git_raw(dir: &Path, args: &[&str]) -> Result<GitOut> {
    let out = Command::new(git_executable())
        .args(args)
        .current_dir(dir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .output()
        .context("could not run git")?;
    Ok(GitOut { ok: out.status.success(), stdout: String::from_utf8_lossy(&out.stdout).trim().to_string(), stderr: String::from_utf8_lossy(&out.stderr).trim().to_string() })
}

fn git_ok(dir: &Path, args: &[&str]) -> Result<String> {
    let o = git_raw(dir, args)?;
    ensure!(o.ok, "git {} failed: {}", args.first().unwrap_or(&""), clean_text(&o.stderr, 300, false));
    Ok(o.stdout)
}

fn is_clean(dir: &Path) -> Result<bool> {
    Ok(git_ok(dir, &["status", "--porcelain", "--untracked-files=all"])?.is_empty())
}

fn strip_verbatim(p: PathBuf) -> PathBuf {
    #[cfg(windows)]
    if let Some(s) = p.to_str() {
        if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{rest}"));
        }
        if let Some(rest) = s.strip_prefix(r"\\?\") {
            return PathBuf::from(rest);
        }
    }
    p
}

fn is_sha(s: &str) -> bool {
    s.len() >= 40 && s.len() <= 64 && s.bytes().all(|c| c.is_ascii_hexdigit())
}

/// Split a command line into argv with quote handling. No shell: no expansion, pipes or redirects.
/// Backslashes are literal (Windows paths) except `\"` and `\\` inside double quotes.
pub(crate) fn split_command(line: &str) -> Result<Vec<String>> {
    let mut args = Vec::new();
    let mut cur = String::new();
    let mut started = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            c if c.is_whitespace() => {
                if started {
                    args.push(std::mem::take(&mut cur));
                    started = false;
                }
            }
            '\'' => {
                started = true;
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some(x) => cur.push(x),
                        None => bail!("unterminated single quote in test command"),
                    }
                }
            }
            '"' => {
                started = true;
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('\\') if matches!(chars.peek(), Some('"' | '\\')) => cur.push(chars.next().unwrap()),
                        Some(x) => cur.push(x),
                        None => bail!("unterminated double quote in test command"),
                    }
                }
            }
            x => {
                started = true;
                cur.push(x);
            }
        }
    }
    if started {
        args.push(cur);
    }
    ensure!(!args.is_empty(), "empty test command");
    ensure!(!args[0].contains('\0'), "invalid test command");
    Ok(args)
}

fn plan_task<'a>(plan: &'a PlanV1, task_id: &str) -> Result<&'a PlanTask> {
    plan.tasks.iter().find(|t| t.id == task_id).ok_or_else(|| anyhow!("task is not part of this plan"))
}

fn evidence(os: &OrchestrationStore, label: &str, media: &str, body: &str) -> Result<EvidenceRef> {
    let sha = os.write_evidence(body.as_bytes())?;
    Ok(EvidenceRef { id: format!("ev-{label}-{}", &sha[..12]), media_type: media.into(), sha256: sha, size: body.len() as u64, label: label.into() })
}

fn blocked(os: &OrchestrationStore, mut rec: TaskLocal, reason: &str) -> Result<TaskRunV1> {
    rec.run.status = TaskRunStatus::Blocked;
    rec.blocked_reason = Some(clean_text(reason, 500, false));
    save(os, &rec)?;
    Ok(rec.run)
}

fn require_started(store: &Store, os: &OrchestrationStore, workspace_id: &str, plan_id: &str, task_id: &str) -> Result<(PlanV1, PlanTask)> {
    // Locally approved snapshot; errors if the synced plan no longer matches the approval.
    let plan = plans::approved_plan(store, workspace_id, plan_id)?;
    let synced = os.read_plan(plan_id)?;
    ensure!(matches!(synced.state, PlanState::Running | PlanState::Blocked), "this plan has not been started");
    let pt = plan_task(&plan, task_id)?.clone();
    ensure!(plans::dispatched_task(store, plan_id, task_id)?.is_some(), "this plan task has not been dispatched");
    Ok((plan, pt))
}

// ───────────────────────── prepare ─────────────────────────

/// Create the isolated branch + worktree for a dispatched plan task. The user-selected repo must
/// be a clean Git repository root checked out on a branch; the worktree is a sibling directory
/// `<repo>.sf-worktrees/<plan>-<task>-<attempt>` outside the repository and outside `.sentfinder`.
pub(crate) fn prepare_worktree(store: &Store, workspace_id: &str, plan_id: &str, task_id: &str, repo: &Path) -> Result<TaskRunV1> {
    let m = key_lock(format!("task:{workspace_id}:{task_id}"));
    let _t = m.lock().unwrap_or_else(|e| e.into_inner());
    let os = OrchestrationStore::open(store.root(), workspace_id)?;
    require_started(store, &os, workspace_id, plan_id, task_id)?;
    let attempt = match load(&os, task_id)? {
        None => 1,
        Some(r) if r.run.plan_id != plan_id => bail!("task belongs to a different plan"),
        Some(r) if matches!(r.run.status, TaskRunStatus::Failed | TaskRunStatus::Blocked) => r.run.attempt + 1,
        Some(r) if r.run.status == TaskRunStatus::Merged => bail!("this task is already merged"),
        Some(_) => bail!("a worktree for this task already exists; finish or fail the current attempt first"),
    };
    let repo = strip_verbatim(std::fs::canonicalize(repo).context("repository path not found")?);
    let sf = std::fs::canonicalize(store.sf_dir())?;
    let canon = std::fs::canonicalize(&repo)?;
    ensure!(!canon.starts_with(&sf), "repository must not be inside .sentfinder");
    let name = repo.file_name().and_then(|n| n.to_str()).context("repository path has no name")?;
    let parent = repo.parent().context("repository has no parent directory")?;
    let root = parent.join(format!("{name}.sf-worktrees"));
    ensure!(!std::fs::canonicalize(parent).is_ok_and(|p| p.starts_with(&sf)), "worktree location must not be inside .sentfinder");
    std::fs::create_dir_all(&root)?;
    let target_branch = git_raw(&repo, &["symbolic-ref", "--short", "-q", "HEAD"])?;
    ensure!(target_branch.ok && !target_branch.stdout.is_empty(), "the repository must have a branch checked out (detached HEAD refused)");
    let wt = sentfinder_core::task_worktree::prepare(&repo, &root, plan_id, task_id, attempt)?;
    let rec = TaskLocal {
        version: 1,
        workspace_id: workspace_id.into(),
        run: TaskRunV1 {
            version: 1,
            plan_id: plan_id.into(),
            task_id: task_id.into(),
            attempt,
            base_commit: wt.base_commit.clone(),
            head_commit: None,
            worktree_id: format!("{plan_id}-{task_id}-{attempt}"),
            status: TaskRunStatus::Running,
            test: None,
            review: None,
        },
        repo_path: repo.to_string_lossy().into_owned(),
        worktree_path: wt.path.to_string_lossy().into_owned(),
        branch: wt.branch,
        target_branch: target_branch.stdout,
        review_requested: None,
        review_ms: None,
        diff_stat: None,
        delivery_id: None,
        blocked_reason: None,
        merged_commit: None,
    };
    save(&os, &rec).context("worktree created but its record could not be saved; remove it manually")?;
    Ok(rec.run)
}

// ───────────────────────── gates ─────────────────────────

fn finalize_delivery(store: &Store, os: &OrchestrationStore, rec: &mut TaskLocal, pt: &PlanTask) -> Result<()> {
    let (test, review, head, stat) = match (&rec.run.test, &rec.run.review, &rec.run.head_commit, &rec.diff_stat) {
        (Some(t), Some(r), Some(h), Some(s)) if t.passed && r.passed && t.subject_sha256 == r.subject_sha256 => (t.clone(), r.clone(), h.clone(), s.clone()),
        _ => bail!("test and review have not both passed for the same subject"),
    };
    let id = deliveries::delivery_id_for(&rec.run.plan_id, &rec.run.task_id, &head);
    let d = DeliveryV1 {
        version: 1,
        id: id.clone(),
        plan_id: rec.run.plan_id.clone(),
        task_id: rec.run.task_id.clone(),
        created_ms: rec.review_ms.unwrap_or_else(now_ms),
        summary: clean_text(&pt.title, 200, false),
        commit: Some(head),
        test,
        review,
        evidence: vec![stat],
    };
    let _ = os;
    deliveries::write_delivery(store, &d)?;
    rec.delivery_id = Some(id);
    rec.run.status = TaskRunStatus::AwaitingMerge;
    Ok(())
}

fn request_review(store: &Store, local_device: &str, plan: &PlanV1, pt: &PlanTask, rec: &mut TaskLocal, subject: &str, stat: &str) -> Result<()> {
    let head = rec.run.head_commit.clone().unwrap_or_default();
    let (task, _) = store.create_device_task(
        NewTask {
            title: clean_text(&format!("Review: {}", pt.title), 120, false),
            description: format!(
                "Independent review requested (you must not be the author).\n\nPlan {} step {}\nObjective: {}\nCommit: {head}\nSubject: {subject}\n\nDiff stat:\n{stat}\n\nReport your findings and a clear pass/fail verdict in the feed or a handoff. The operator reads your report and records the verdict on the desktop (SentFinder > Crew > Runs); you do not record it yourself.",
                plan.id, pt.id, pt.objective
            ),
            assigned_to: pt.reviewer_agent.clone(),
            created_by: "plan".into(),
            attachments: vec![],
            action: None,
            requester_device_id: local_device.into(),
        },
        &pt.reviewer_device_id,
    )?;
    rec.review_requested = Some((subject.to_string(), task.id));
    Ok(())
}

/// Run the plan task's test commands (argv, no shell) in the worktree, bind the result to the
/// current head + diff subject, request an independent review and, when a passing review for the
/// same subject exists, write the delivery.
pub(crate) fn run_gates(store: &Store, workspace_id: &str, plan_id: &str, task_id: &str, local_device: &str, confirm_run_local: bool) -> Result<TaskRunV1> {
    let m = key_lock(format!("task:{workspace_id}:{task_id}"));
    let _t = m.lock().unwrap_or_else(|e| e.into_inner());
    let os = OrchestrationStore::open(store.root(), workspace_id)?;
    let (plan, pt) = require_started(store, &os, workspace_id, plan_id, task_id)?;
    let mut rec = load(&os, task_id)?.ok_or_else(|| anyhow!("no worktree prepared for this task"))?;
    ensure!(rec.run.plan_id == plan_id, "task belongs to a different plan");
    ensure!(
        matches!(rec.run.status, TaskRunStatus::Running | TaskRunStatus::Testing | TaskRunStatus::Reviewing | TaskRunStatus::Failed | TaskRunStatus::AwaitingMerge),
        "this attempt can no longer run gates; prepare a new attempt"
    );
    ensure!(!pt.test_commands.is_empty(), "this plan task has no test commands");
    let commands = pt.test_commands.iter().map(|c| split_command(c)).collect::<Result<Vec<_>>>()?;
    // Agent-authored commands run on this desktop outside the Away approval hook: while Away is
    // on, only an explicit local confirmation of the exact argv list lets them run.
    ensure!(
        confirm_run_local || !sentfinder_cli::away_hook::away_enabled(store.root(), workspace_id),
        "Away is on: running agent-authored checks on this desktop needs your explicit confirmation of the exact commands"
    );
    let wt = rec.worktree();
    ensure!(wt.path.is_dir(), "worktree directory is missing");
    let branch = git_ok(&wt.path, &["rev-parse", "--abbrev-ref", "HEAD"])?;
    if branch != rec.branch {
        return blocked(&os, rec, "worktree is no longer on its task branch");
    }
    let head = git_ok(&wt.path, &["rev-parse", "HEAD"])?;
    ensure!(head != rec.run.base_commit, "the worktree has no commit yet: commit the work on the task branch first");
    ensure!(is_clean(&wt.path)?, "the worktree has uncommitted changes: commit them so the exact commit is tested and reviewed");

    rec.run.status = TaskRunStatus::Testing;
    save(&os, &rec)?;

    let mut combined = String::new();
    let mut shown = Vec::new();
    let mut exit_code = 0;
    let mut subject_sha = None;
    for argv in &commands {
        let args: Vec<&str> = argv[1..].iter().map(String::as_str).collect();
        let ev = match run_test(&wt, &argv[0], &args) {
            Ok(ev) => ev,
            Err(e) => return blocked(&os, rec, &format!("test could not be recorded: {e}")),
        };
        if subject_sha.get_or_insert_with(|| ev.subject_sha256.clone()) != &ev.subject_sha256 {
            return blocked(&os, rec, "subject changed between test commands");
        }
        let line = argv.join(" ");
        combined.push_str(&format!("$ {line}\n{}\n{}\n", String::from_utf8_lossy(&ev.stdout), String::from_utf8_lossy(&ev.stderr)));
        shown.push(line);
        if !ev.success {
            exit_code = ev.exit_code.unwrap_or(-1);
            break;
        }
    }
    let subject_sha = subject_sha.context("no test was run")?;
    let now_head = git_ok(&wt.path, &["rev-parse", "HEAD"])?;
    if now_head != head || subject(&wt)? != subject_sha {
        return blocked(&os, rec, "subject changed while testing; evidence is stale");
    }
    let passed = exit_code == 0;
    let result = serde_json::json!({ "command": clean_text(&shown.join(" && "), 300, false), "exit_code": exit_code }).to_string();
    let test = GateResult {
        actor_agent: "sentfinder".into(),
        actor_device_id: local_device.into(),
        subject_sha256: subject_sha.clone(),
        passed,
        evidence: vec![
            evidence(&os, "test-result", "application/json", &result)?,
            evidence(&os, "test-output", "text/plain", &clean_text(&combined, OUTPUT_CHARS, true))?,
        ],
    };
    // A changed subject invalidates any earlier review, delivery pointer and review request.
    if rec.run.test.as_ref().is_some_and(|t| t.subject_sha256 != subject_sha) || rec.run.head_commit.as_deref() != Some(head.as_str()) {
        rec.run.review = None;
        rec.review_requested = None;
        rec.review_ms = None;
        rec.delivery_id = None;
        rec.diff_stat = None;
    }
    rec.run.head_commit = Some(head.clone());
    rec.run.test = Some(test);
    if !passed {
        rec.run.status = TaskRunStatus::Failed;
        save(&os, &rec)?;
        return Ok(rec.run);
    }
    let range = format!("{}..{head}", rec.run.base_commit);
    let stat = clean_text(&git_ok(&wt.path, &["diff", "--no-color", "--no-ext-diff", "--stat=100,100,40", &range])?, STAT_CHARS, true);
    rec.diff_stat = Some(evidence(&os, "diff-stat", "text/plain", &stat)?);
    if rec.review_requested.as_ref().is_none_or(|(s, _)| s != &subject_sha) {
        request_review(store, local_device, &plan, &pt, &mut rec, &subject_sha, &stat)?;
    }
    rec.run.status = TaskRunStatus::Reviewing;
    match rec.run.review.clone() {
        Some(r) if r.subject_sha256 == subject_sha && r.passed => finalize_delivery(store, &os, &mut rec, &pt)?,
        Some(r) if r.subject_sha256 == subject_sha => rec.run.status = TaskRunStatus::Failed,
        Some(_) => rec.run.review = None,
        None => {}
    }
    save(&os, &rec)?;
    Ok(rec.run)
}

/// The human operator records the review verdict after reading the reviewer agent's report.
/// Refused unless the run is Reviewing, the subject (head + diff) is the tested one and no
/// verdict exists yet. The plan's reviewer must differ from the author. The record is labelled
/// "operator-confirmed review by @reviewer"; the reviewer's identity is not authenticated.
pub(crate) fn record_review(store: &Store, workspace_id: &str, plan_id: &str, task_id: &str, subject_sha: &str, passed: bool, summary: &str) -> Result<TaskRunV1> {
    let m = key_lock(format!("task:{workspace_id}:{task_id}"));
    let _t = m.lock().unwrap_or_else(|e| e.into_inner());
    let os = OrchestrationStore::open(store.root(), workspace_id)?;
    let (_plan, pt) = require_started(store, &os, workspace_id, plan_id, task_id)?;
    let mut rec = load(&os, task_id)?.ok_or_else(|| anyhow!("no worktree prepared for this task"))?;
    ensure!(rec.run.plan_id == plan_id, "task belongs to a different plan");
    let reviewer = pt.reviewer_agent.trim().trim_start_matches('@').to_string();
    ensure!(!reviewer.is_empty() && !pt.reviewer_device_id.trim().is_empty(), "the plan has no reviewer");
    ensure!(!reviewer.eq_ignore_ascii_case(pt.assigned_agent.trim_start_matches('@')), "the author cannot review their own work");
    ensure!(rec.run.status == TaskRunStatus::Reviewing, "no review is outstanding for this task");
    ensure!(rec.run.review.is_none(), "a review verdict already exists for this task");
    ensure!(is_sha(subject_sha), "invalid subject");
    let test = rec.run.test.clone().filter(|t| t.passed).ok_or_else(|| anyhow!("tests have not passed"))?;
    ensure!(
        subject_sha == test.subject_sha256 && rec.review_requested.as_ref().is_some_and(|(s, _)| s == subject_sha),
        "stale review: the reviewed subject is not the one that was tested"
    );
    let wt = rec.worktree();
    let head = git_ok(&wt.path, &["rev-parse", "HEAD"])?;
    ensure!(
        rec.run.head_commit.as_deref() == Some(head.as_str()) && subject(&wt)? == subject_sha,
        "stale review: the worktree changed since the subject was tested"
    );
    let note = clean_text(summary, 2000, true);
    ensure!(!note.is_empty(), "a review summary is required");
    let labelled = format!("Operator-confirmed review by @{reviewer} ({}).\n{note}", if passed { "pass" } else { "fail" });
    rec.run.review = Some(GateResult {
        actor_agent: reviewer,
        actor_device_id: pt.reviewer_device_id.clone(),
        subject_sha256: subject_sha.to_string(),
        passed,
        evidence: vec![evidence(&os, "review-verdict", "text/plain", &labelled)?],
    });
    rec.review_ms = Some(now_ms());
    if passed {
        finalize_delivery(store, &os, &mut rec, &pt)?;
    } else {
        rec.run.status = TaskRunStatus::Failed;
    }
    save(&os, &rec)?;
    Ok(rec.run)
}

/// True only when THIS device ran the task: a local record for the same plan/task whose commit,
/// subject and gate results equal the delivery's. Synced deliveries are untrusted proposals.
pub(crate) fn local_run_matches(store: &Store, workspace_id: &str, d: &DeliveryV1) -> bool {
    let Ok(os) = OrchestrationStore::open(store.root(), workspace_id) else { return false };
    let Ok(Some(rec)) = load(&os, &d.task_id) else { return false };
    let (Some(t), Some(r)) = (&rec.run.test, &rec.run.review) else { return false };
    let same = |a: &GateResult, b: &GateResult| serde_json::to_value(a).ok() == serde_json::to_value(b).ok();
    rec.workspace_id == workspace_id
        && rec.run.plan_id == d.plan_id
        && matches!(rec.run.status, TaskRunStatus::AwaitingMerge | TaskRunStatus::Merged)
        && d.commit.is_some()
        && rec.run.head_commit == d.commit
        && t.subject_sha256 == d.test.subject_sha256
        && r.subject_sha256 == d.review.subject_sha256
        && same(t, &d.test)
        && same(r, &d.review)
}

/// Test seam: a local run record that matches `d`, as if this device had produced it.
#[cfg(test)]
pub(crate) fn seed_local_for_delivery(store: &Store, workspace_id: &str, d: &DeliveryV1) {
    let os = OrchestrationStore::open(store.root(), workspace_id).unwrap();
    let rec = TaskLocal {
        version: 1,
        workspace_id: workspace_id.into(),
        run: TaskRunV1 {
            version: 1,
            plan_id: d.plan_id.clone(),
            task_id: d.task_id.clone(),
            attempt: 1,
            base_commit: "0".repeat(40),
            head_commit: d.commit.clone(),
            worktree_id: "seed".into(),
            status: TaskRunStatus::AwaitingMerge,
            test: Some(d.test.clone()),
            review: Some(d.review.clone()),
        },
        repo_path: String::new(),
        worktree_path: String::new(),
        branch: String::new(),
        target_branch: String::new(),
        review_requested: None,
        review_ms: None,
        diff_stat: None,
        delivery_id: Some(d.id.clone()),
        blocked_reason: None,
        merged_commit: None,
    };
    save(&os, &rec).unwrap();
}

// ───────────────────────── merge ─────────────────────────

/// Merge the exact accepted commit into the user's checked-out target branch with `--no-ff`.
/// Never forces, pushes, resets or deletes. A conflict aborts the merge and blocks the task.
pub(crate) fn merge(store: &Store, workspace_id: &str, plan_id: &str, task_id: &str) -> Result<TaskRunV1> {
    let m = key_lock(format!("task:{workspace_id}:{task_id}"));
    let _t = m.lock().unwrap_or_else(|e| e.into_inner());
    let os = OrchestrationStore::open(store.root(), workspace_id)?;
    let (_plan, pt) = require_started(store, &os, workspace_id, plan_id, task_id)?;
    let mut rec = load(&os, task_id)?.ok_or_else(|| anyhow!("no worktree prepared for this task"))?;
    ensure!(rec.run.plan_id == plan_id, "task belongs to a different plan");
    if rec.run.status == TaskRunStatus::Merged {
        return Ok(rec.run);
    }
    ensure!(rec.run.status == TaskRunStatus::AwaitingMerge, "this task is not awaiting merge");
    let repo = PathBuf::from(&rec.repo_path);
    let rm = key_lock(format!("repo:{}", rec.repo_path.to_lowercase()));
    let _r = rm.lock().unwrap_or_else(|e| e.into_inner());

    // The exact commit and its gates must still be what was tested, reviewed and accepted.
    let wt = rec.worktree();
    let head = git_ok(&wt.path, &["rev-parse", "HEAD"])?;
    let (test, review) = match (&rec.run.test, &rec.run.review) {
        (Some(t), Some(r)) if t.passed && r.passed && t.subject_sha256 == r.subject_sha256 => (t.clone(), r.clone()),
        _ => bail!("current passing test and review evidence is required"),
    };
    ensure!(rec.run.head_commit.as_deref() == Some(head.as_str()), "the task branch moved since it was accepted");
    ensure!(is_clean(&wt.path)? && subject(&wt)? == test.subject_sha256, "the worktree changed since it was tested and reviewed");
    let _ = review;
    let id = deliveries::delivery_id_for(plan_id, task_id, &head);
    let card = deliveries::build_card(store, workspace_id, &id).context("delivery record not found")?;
    ensure!(card.local_status == "accepted", "the delivery has not been accepted locally");
    ensure!(card.blockers.is_empty(), "delivery evidence is incomplete");
    ensure!(card.commit.as_deref() == Some(head.as_str()), "accepted delivery is for a different commit");
    ensure!(card.delivery.test.subject_sha256 == test.subject_sha256, "accepted delivery is for a different subject");

    // Target repository: same branch, clean, and HEAD still equal to the base the work started from.
    ensure!(repo.is_dir(), "target repository is missing");
    let branch = git_raw(&repo, &["symbolic-ref", "--short", "-q", "HEAD"])?;
    ensure!(branch.ok && branch.stdout == rec.target_branch, "the target repository is no longer on branch {}", rec.target_branch);
    ensure!(is_clean(&repo)?, "the target repository has uncommitted changes");
    let target_head = git_ok(&repo, &["rev-parse", "HEAD"])?;
    if target_head != rec.run.base_commit {
        return blocked(&os, rec, "target HEAD moved since the task started; prepare a new attempt from the current base");
    }
    if !git_raw(&repo, &["merge-base", "--is-ancestor", &rec.run.base_commit, &head])?.ok {
        return blocked(&os, rec, "task commit does not descend from the recorded base");
    }
    let message = format!("Merge task {} of plan {}", pt.id, plan_id);
    let out = git_raw(&repo, &["merge", "--no-ff", "--no-edit", "-m", &message, &head])?;
    if !out.ok {
        let abort = git_raw(&repo, &["merge", "--abort"])?;
        let restored = abort.ok || git_ok(&repo, &["rev-parse", "HEAD"]).is_ok_and(|h| h == target_head);
        let reason = format!(
            "merge failed ({}){}",
            clean_text(&format!("{} {}", out.stdout, out.stderr), 300, false),
            if restored { "" } else { "; could not abort cleanly, inspect the repository manually" }
        );
        return blocked(&os, rec, &reason);
    }
    rec.merged_commit = Some(git_ok(&repo, &["rev-parse", "HEAD"])?);
    rec.run.status = TaskRunStatus::Merged;
    save(&os, &rec)?;
    Ok(rec.run)
}

// ───────────────────────── Tauri commands ─────────────────────────

fn emit(app: &AppHandle, ws: &str, plan_id: &str, run: &TaskRunV1) {
    let _ = app.emit("sf://plan", serde_json::json!({ "workspace_id": ws, "id": plan_id }));
    if matches!(run.status, TaskRunStatus::AwaitingMerge | TaskRunStatus::Merged)
        && let Some(c) = &run.head_commit
    {
        let id = deliveries::delivery_id_for(plan_id, &run.task_id, c);
        let _ = app.emit("sf://delivery", serde_json::json!({ "workspace_id": ws, "id": id }));
    }
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Res<T> {
    tokio::task::spawn_blocking(f).await.map_err(|e| e.to_string())?.map_err(err)
}

async fn ctx(st: &App, ws: &str) -> Res<(Arc<Store>, String)> {
    let store = st.0.store_of(ws).await.map_err(err)?;
    let dev = st.0.device_id_of(ws).await.map_err(err)?;
    Ok((store, dev))
}

#[tauri::command]
pub(crate) async fn task_prepare_worktree(app: AppHandle, st: State<'_, App>, workspace_id: String, plan_id: String, task_id: String, repo_path: String) -> Res<TaskRunV1> {
    let (store, _) = ctx(&st, &workspace_id).await?;
    let ws = workspace_id.clone();
    let (p, t) = (plan_id.clone(), task_id);
    let run = blocking(move || prepare_worktree(&store, &ws, &p, &t, Path::new(&repo_path))).await?;
    emit(&app, &workspace_id, &plan_id, &run);
    Ok(run)
}

/// Exact argv lists (from the locally approved plan) that `task_run_gates` would run, for the
/// confirmation dialog. Refuses when the synced plan no longer matches the approval.
#[tauri::command]
pub(crate) async fn task_run_preview(st: State<'_, App>, workspace_id: String, plan_id: String, task_id: String) -> Res<Vec<Vec<String>>> {
    let (store, _) = ctx(&st, &workspace_id).await?;
    blocking(move || preview(&store, &workspace_id, &plan_id, &task_id)).await
}

pub(crate) fn preview(store: &Store, workspace_id: &str, plan_id: &str, task_id: &str) -> Result<Vec<Vec<String>>> {
    let os = OrchestrationStore::open(store.root(), workspace_id)?;
    let (_, pt) = require_started(store, &os, workspace_id, plan_id, task_id)?;
    pt.test_commands.iter().map(|c| split_command(c)).collect()
}

/// `confirm_run_local` must be set by the UI only after the user confirmed the exact argv list
/// (required while Away is on).
#[tauri::command]
pub(crate) async fn task_run_gates(app: AppHandle, st: State<'_, App>, workspace_id: String, plan_id: String, task_id: String, confirm_run_local: bool) -> Res<TaskRunV1> {
    let (store, dev) = ctx(&st, &workspace_id).await?;
    let ws = workspace_id.clone();
    let (p, t) = (plan_id.clone(), task_id);
    let run = blocking(move || run_gates(&store, &ws, &p, &t, &dev, confirm_run_local)).await?;
    emit(&app, &workspace_id, &plan_id, &run);
    Ok(run)
}

/// The operator's verdict after reading the reviewer agent's report.
#[tauri::command]
pub(crate) async fn task_record_review(app: AppHandle, st: State<'_, App>, workspace_id: String, plan_id: String, task_id: String, subject_sha: String, passed: bool, summary: String) -> Res<TaskRunV1> {
    let (store, _) = ctx(&st, &workspace_id).await?;
    let ws = workspace_id.clone();
    let (p, t) = (plan_id.clone(), task_id);
    let run = blocking(move || record_review(&store, &ws, &p, &t, &subject_sha, passed, &summary)).await?;
    emit(&app, &workspace_id, &plan_id, &run);
    Ok(run)
}

#[tauri::command]
pub(crate) async fn task_merge(app: AppHandle, st: State<'_, App>, workspace_id: String, plan_id: String, task_id: String) -> Res<TaskRunV1> {
    let (store, _) = ctx(&st, &workspace_id).await?;
    let ws = workspace_id.clone();
    let (p, t) = (plan_id.clone(), task_id);
    let run = blocking(move || merge(&store, &ws, &p, &t)).await?;
    emit(&app, &workspace_id, &plan_id, &run);
    Ok(run)
}

/// Read-only: current run record for a task (None until a worktree was prepared).
#[tauri::command]
pub(crate) async fn task_run_get(st: State<'_, App>, workspace_id: String, plan_id: String, task_id: String) -> Res<Option<TaskRunV1>> {
    let (store, _) = ctx(&st, &workspace_id).await?;
    blocking(move || {
        let os = OrchestrationStore::open(store.root(), &workspace_id)?;
        Ok(load(&os, &task_id)?.filter(|r| r.run.plan_id == plan_id).map(|r| r.run))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deliveries;
    use sentfinder_core::{ConnectionMode, Device, Platform};

    fn g(dir: &Path, args: &[&str]) -> String {
        let o = Command::new(git_executable()).args(args).current_dir(dir).output().unwrap();
        assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    }

    fn init_repo(dir: &Path) {
        std::fs::create_dir_all(dir).unwrap();
        g(dir, &["init", "-q"]);
        g(dir, &["symbolic-ref", "HEAD", "refs/heads/main"]);
        for (k, v) in [("user.name", "Test"), ("user.email", "t@example.invalid"), ("commit.gpgsign", "false"), ("core.autocrlf", "false")] {
            g(dir, &["config", k, v]);
        }
        std::fs::write(dir.join("a.txt"), "one\n").unwrap();
        g(dir, &["add", "a.txt"]);
        g(dir, &["commit", "-q", "-m", "init"]);
    }

    struct Fx {
        _ws_dir: tempfile::TempDir,
        store: Store,
        ws: String,
        _repo_dir: tempfile::TempDir,
        repo: PathBuf,
        plan: PlanV1,
    }

    fn fixture(test_commands: &[&str]) -> Fx {
        let ws_dir = tempfile::tempdir().unwrap();
        let host = Device { id: "dev-a".into(), name: "A".into(), platform: Platform::Windows, connection: ConnectionMode::Local, ping_ms: None, last_seen_timestamp: 0, is_host: true };
        let store = Store::init(ws_dir.path(), "ws", host).unwrap();
        for h in ["claude", "hermes"] {
            store.ensure_agent(h, None, Some("dev-a".into())).ok();
        }
        let ws = store.workspace().unwrap().id;
        let agents: Vec<plans::KnownAgent> = ["claude", "hermes"].iter().map(|h| plans::KnownAgent { handle: h.to_string(), device_id: "dev-a".into() }).collect();
        let mut plan = plans::create(&store, &ws, "do the thing", &agents).unwrap();
        plan.tasks[0].test_commands = test_commands.iter().map(|s| s.to_string()).collect();
        plans::save(&store, &ws, plan.clone()).unwrap();
        plans::request_approval(&store, &ws, &plan.id, "dev-a", 1).unwrap();
        let h = plan_approval_hash(&plans::get(&store, &ws, &plan.id).unwrap()).unwrap();
        plans::approve(&store, &ws, &plan.id, &h).unwrap();
        plans::start(&store, &ws, &plan.id, "dev-a").unwrap();
        let repo_dir = tempfile::tempdir().unwrap();
        let repo = repo_dir.path().join("repo");
        init_repo(&repo);
        let plan = plans::get(&store, &ws, &plan.id).unwrap();
        Fx { _ws_dir: ws_dir, store, ws, _repo_dir: repo_dir, repo, plan }
    }

    impl Fx {
        fn tid(&self) -> String {
            self.plan.tasks[0].id.clone()
        }
        fn prepare(&self) -> Result<TaskRunV1> {
            prepare_worktree(&self.store, &self.ws, &self.plan.id, &self.tid(), &self.repo)
        }
        fn wt(&self) -> PathBuf {
            let os = OrchestrationStore::open(self.store.root(), &self.ws).unwrap();
            PathBuf::from(load(&os, &self.tid()).unwrap().unwrap().worktree_path)
        }
        fn commit(&self, name: &str, body: &str) {
            let w = self.wt();
            std::fs::write(w.join(name), body).unwrap();
            g(&w, &["add", name]);
            g(&w, &["commit", "-q", "-m", "work"]);
        }
        fn gates(&self) -> Result<TaskRunV1> {
            run_gates(&self.store, &self.ws, &self.plan.id, &self.tid(), "dev-a", false)
        }
        fn review(&self, subject: &str, passed: bool) -> Result<TaskRunV1> {
            record_review(&self.store, &self.ws, &self.plan.id, &self.tid(), subject, passed, "Looks right")
        }
        fn merge(&self) -> Result<TaskRunV1> {
            merge(&self.store, &self.ws, &self.plan.id, &self.tid())
        }
    }

    #[test]
    fn split_command_is_argv_not_shell() {
        assert_eq!(split_command("cargo test -p x").unwrap(), ["cargo", "test", "-p", "x"]);
        assert_eq!(split_command(r#"node -e "console.log('a b')" 'c d'"#).unwrap(), ["node", "-e", "console.log('a b')", "c d"]);
        assert_eq!(split_command(r"C:\Tools\x.exe a\b").unwrap(), [r"C:\Tools\x.exe", r"a\b"]);
        assert_eq!(split_command("echo a && rm -rf x").unwrap().len(), 6);
        assert_eq!(split_command(r#"x "" y"#).unwrap(), ["x", "", "y"]);
        assert!(split_command("  ").is_err());
        assert!(split_command("a \"b").is_err());
    }

    #[test]
    fn full_flow_prepares_gates_reviews_delivers_and_merges() {
        let fx = fixture(&["git --version"]);
        let run = fx.prepare().unwrap();
        assert_eq!(run.status, TaskRunStatus::Running);
        assert_eq!(run.attempt, 1);
        let wt = fx.wt();
        assert!(wt.is_dir() && wt.parent().unwrap().ends_with("repo.sf-worktrees"));
        assert!(!wt.starts_with(&fx.repo));
        assert_eq!(g(&wt, &["rev-parse", "--abbrev-ref", "HEAD"]), format!("sf/{}/{}/1", fx.plan.id, fx.tid()));
        // second prepare while attempt is live is refused
        assert!(fx.prepare().is_err());
        // no commit yet -> gates refuse without touching state
        assert!(fx.gates().unwrap_err().to_string().contains("no commit"));

        fx.commit("b.txt", "two\n");
        let run = fx.gates().unwrap();
        assert_eq!(run.status, TaskRunStatus::Reviewing);
        let test = run.test.clone().unwrap();
        assert!(test.passed);
        let subject_sha = test.subject_sha256.clone();
        // a real review task exists for the reviewer
        let tasks = fx.store.list_tasks().unwrap();
        let review_task = tasks.iter().find(|t| t.title.starts_with("Review:")).expect("review task");
        assert_eq!(review_task.assigned_to, "hermes");
        assert!(review_task.description.contains(&subject_sha) && review_task.description.contains("b.txt"));
        // rerunning gates for the same subject does not create a second review task
        fx.gates().unwrap();
        assert_eq!(fx.store.list_tasks().unwrap().iter().filter(|t| t.title.starts_with("Review:")).count(), 1);

        // author and strangers cannot review
        assert!(fx.review(&"0".repeat(64), true).unwrap_err().to_string().contains("stale"));
        // no delivery before a verdict
        let did = deliveries::delivery_id_for(&fx.plan.id, &fx.tid(), run.head_commit.as_ref().unwrap());
        assert!(deliveries::build_card(&fx.store, &fx.ws, &did).is_err());
        // merge refused before review
        assert!(fx.merge().is_err());

        let run = fx.review(&subject_sha, true).unwrap();
        assert_eq!(run.status, TaskRunStatus::AwaitingMerge);
        let card = deliveries::build_card(&fx.store, &fx.ws, &did).unwrap();
        assert!(card.blockers.is_empty(), "{:?}", card.blockers);
        assert_eq!(card.test.status, "passed");
        assert!(card.diff_stat.unwrap().contains("b.txt"));
        // review cannot be re-recorded
        assert!(fx.review(&subject_sha, false).is_err());
        assert!(deliveries::build_card(&fx.store, &fx.ws, &did).unwrap().review.note.unwrap().contains("Operator-confirmed review by @hermes"));

        // not merged until the delivery is accepted locally
        assert!(fx.merge().unwrap_err().to_string().contains("accepted"));
        assert!(!fx.repo.join("b.txt").exists());
        deliveries::approve(&fx.store, &fx.ws, &did).unwrap();
        let run = fx.merge().unwrap();
        assert_eq!(run.status, TaskRunStatus::Merged);
        assert_eq!(std::fs::read_to_string(fx.repo.join("b.txt")).unwrap(), "two\n");
        assert_eq!(g(&fx.repo, &["rev-list", "--parents", "-n", "1", "HEAD"]).split(' ').count(), 3, "no-ff merge commit");
        // worktree is kept; merge is idempotent
        assert!(wt.is_dir());
        assert_eq!(fx.merge().unwrap().status, TaskRunStatus::Merged);
    }

    #[test]
    fn failing_tests_fail_the_gate_and_request_no_review() {
        let fx = fixture(&["git definitely-not-a-subcommand"]);
        fx.prepare().unwrap();
        fx.commit("b.txt", "x\n");
        let run = fx.gates().unwrap();
        assert_eq!(run.status, TaskRunStatus::Failed);
        assert!(!run.test.unwrap().passed);
        assert!(fx.store.list_tasks().unwrap().iter().all(|t| !t.title.starts_with("Review:")));
        // a failed attempt allows a fresh attempt on a new branch
        let run = fx.prepare().unwrap();
        assert_eq!(run.attempt, 2);
    }

    #[test]
    fn dirty_or_non_git_repo_is_refused() {
        let fx = fixture(&["git --version"]);
        std::fs::write(fx.repo.join("dirty.txt"), "x").unwrap();
        assert!(fx.prepare().is_err());
        std::fs::remove_file(fx.repo.join("dirty.txt")).unwrap();
        std::fs::write(fx.repo.join("a.txt"), "changed\n").unwrap();
        assert!(fx.prepare().unwrap_err().to_string().contains("dirty"));
        g(&fx.repo, &["checkout", "--", "a.txt"]);
        let plain = tempfile::tempdir().unwrap();
        assert!(prepare_worktree(&fx.store, &fx.ws, &fx.plan.id, &fx.tid(), plain.path()).is_err());
        assert!(OrchestrationStore::open(fx.store.root(), &fx.ws).unwrap().lock_local().is_ok());
    }

    #[test]
    fn prepare_requires_started_plan() {
        let fx = fixture(&["git --version"]);
        let other = "task_00000000-0000-4000-8000-000000000000";
        assert!(prepare_worktree(&fx.store, &fx.ws, &fx.plan.id, other, &fx.repo).is_err());
    }

    #[test]
    fn changed_subject_invalidates_review_and_new_gates_are_required() {
        let fx = fixture(&["git --version"]);
        fx.prepare().unwrap();
        fx.commit("b.txt", "x\n");
        let first = fx.gates().unwrap().test.unwrap().subject_sha256;
        // author keeps working after the review request
        fx.commit("c.txt", "y\n");
        assert!(fx.review(&first, true).unwrap_err().to_string().contains("stale"));
        // uncommitted change also blocks gates
        std::fs::write(fx.wt().join("c.txt"), "z\n").unwrap();
        assert!(fx.gates().unwrap_err().to_string().contains("uncommitted"));
        g(&fx.wt(), &["checkout", "--", "c.txt"]);
        let second = fx.gates().unwrap().test.unwrap().subject_sha256;
        assert_ne!(first, second);
        assert_eq!(fx.store.list_tasks().unwrap().iter().filter(|t| t.title.starts_with("Review:")).count(), 2);
        assert!(fx.review(&first, true).is_err());
        assert_eq!(fx.review(&second, true).unwrap().status, TaskRunStatus::AwaitingMerge);
    }

    #[test]
    fn rejected_review_fails_and_does_not_deliver() {
        let fx = fixture(&["git --version"]);
        fx.prepare().unwrap();
        fx.commit("b.txt", "x\n");
        let run = fx.gates().unwrap();
        let sub = run.test.unwrap().subject_sha256;
        let run = fx.review(&sub, false).unwrap();
        assert_eq!(run.status, TaskRunStatus::Failed);
        let did = deliveries::delivery_id_for(&fx.plan.id, &fx.tid(), run.head_commit.as_ref().unwrap());
        assert!(deliveries::build_card(&fx.store, &fx.ws, &did).is_err());
        // rerunning gates on the same rejected subject stays failed
        assert_eq!(fx.gates().unwrap().status, TaskRunStatus::Failed);
    }

    #[test]
    fn moved_target_blocks_merge_and_changes_nothing() {
        let fx = fixture(&["git --version"]);
        fx.prepare().unwrap();
        fx.commit("b.txt", "x\n");
        let sub = fx.gates().unwrap().test.unwrap().subject_sha256;
        let run = fx.review(&sub, true).unwrap();
        let did = deliveries::delivery_id_for(&fx.plan.id, &fx.tid(), run.head_commit.as_ref().unwrap());
        deliveries::approve(&fx.store, &fx.ws, &did).unwrap();
        std::fs::write(fx.repo.join("other.txt"), "o\n").unwrap();
        g(&fx.repo, &["add", "other.txt"]);
        g(&fx.repo, &["commit", "-q", "-m", "moved"]);
        let moved = g(&fx.repo, &["rev-parse", "HEAD"]);
        assert_eq!(fx.merge().unwrap().status, TaskRunStatus::Blocked);
        assert_eq!(g(&fx.repo, &["rev-parse", "HEAD"]), moved);
        assert!(!fx.repo.join("b.txt").exists());
        // blocked stays blocked; no further merge
        assert!(fx.merge().is_err());
    }

    #[test]
    fn dirty_target_refuses_merge_without_state_change() {
        let fx = fixture(&["git --version"]);
        fx.prepare().unwrap();
        fx.commit("b.txt", "x\n");
        let sub = fx.gates().unwrap().test.unwrap().subject_sha256;
        let run = fx.review(&sub, true).unwrap();
        let did = deliveries::delivery_id_for(&fx.plan.id, &fx.tid(), run.head_commit.as_ref().unwrap());
        deliveries::approve(&fx.store, &fx.ws, &did).unwrap();
        std::fs::write(fx.repo.join("a.txt"), "dirty\n").unwrap();
        assert!(fx.merge().unwrap_err().to_string().contains("uncommitted"));
        g(&fx.repo, &["checkout", "--", "a.txt"]);
        assert_eq!(fx.merge().unwrap().status, TaskRunStatus::Merged);
    }

    fn tamper_synced_plan(fx: &Fx, f: impl FnOnce(&mut PlanV1)) {
        let os = OrchestrationStore::open(fx.store.root(), &fx.ws).unwrap();
        let mut p = os.read_plan(&fx.plan.id).unwrap();
        f(&mut p);
        os.write_plan(&p).unwrap();
    }

    #[test]
    fn synced_plan_tamper_after_start_is_refused_everywhere() {
        let fx = fixture(&["git --version"]);
        fx.prepare().unwrap();
        fx.commit("b.txt", "x\n");
        let sub = fx.gates().unwrap().test.unwrap().subject_sha256;
        tamper_synced_plan(&fx, |p| {
            p.tasks[0].test_commands = vec!["git definitely-evil".into()];
            p.tasks[0].objective = "something else".into();
        });
        for e in [
            fx.prepare().unwrap_err(),
            fx.gates().unwrap_err(),
            fx.review(&sub, true).unwrap_err(),
            fx.merge().unwrap_err(),
            preview(&fx.store, &fx.ws, &fx.plan.id, &fx.tid()).unwrap_err(),
        ] {
            assert!(e.to_string().contains("changed since you approved"), "{e}");
        }
        let os = OrchestrationStore::open(fx.store.root(), &fx.ws).unwrap();
        assert!(load(&os, &fx.tid()).unwrap().unwrap().run.review.is_none());
        assert!(plans::start(&fx.store, &fx.ws, &fx.plan.id, "dev-a").is_err());
    }

    #[test]
    fn execution_uses_the_local_snapshot() {
        let fx = fixture(&["git --version"]);
        let argv = preview(&fx.store, &fx.ws, &fx.plan.id, &fx.tid()).unwrap();
        assert_eq!(argv, vec![vec!["git".to_string(), "--version".to_string()]]);
    }

    #[test]
    fn test_children_get_a_scrubbed_environment() {
        let mut c = Command::new(if cfg!(windows) { "cmd" } else { "env" });
        if cfg!(windows) {
            c.args(["/c", "set"]);
        }
        c.env("SECRET_TOKEN", "hunter2").env("AWS_SECRET_ACCESS_KEY", "k");
        sentfinder_core::task_worktree::scrub_env(&mut c);
        let out = String::from_utf8_lossy(&c.output().unwrap().stdout).to_string();
        assert!(!out.contains("SECRET_TOKEN") && !out.contains("hunter2") && !out.contains("AWS_SECRET"), "{out}");
        assert!(out.to_ascii_uppercase().contains("PATH="), "PATH must survive: {out}");
    }

    #[test]
    fn away_on_refuses_gates_without_local_confirmation() {
        let fx = fixture(&["git --version"]);
        fx.prepare().unwrap();
        fx.commit("b.txt", "x\n");
        let away = fx.store.root().join(".sentfinder/local/orchestration/v1/away.json");
        std::fs::create_dir_all(away.parent().unwrap()).unwrap();
        std::fs::write(&away, format!(r#"{{"enabled":true,"workspace_id":"{}"}}"#, fx.ws)).unwrap();
        let e = fx.gates().unwrap_err().to_string();
        assert!(e.contains("Away is on") && e.contains("confirmation"), "{e}");
        let os = OrchestrationStore::open(fx.store.root(), &fx.ws).unwrap();
        assert_eq!(load(&os, &fx.tid()).unwrap().unwrap().run.status, TaskRunStatus::Running);
        let run = run_gates(&fx.store, &fx.ws, &fx.plan.id, &fx.tid(), "dev-a", true).unwrap();
        assert_eq!(run.status, TaskRunStatus::Reviewing);
    }

    #[test]
    fn review_without_reviewing_state_is_refused() {
        let fx = fixture(&["git --version"]);
        fx.prepare().unwrap();
        fx.commit("b.txt", "x\n");
        let e = fx.review(&"a".repeat(64), true).unwrap_err().to_string();
        assert!(e.contains("no review is outstanding"), "{e}");
    }

    #[test]
    fn peer_forged_delivery_is_unverified_and_not_approvable() {
        let (_d, store, ws) = crate::deliveries::tests::workspace();
        let id = crate::deliveries::tests::make_unseeded(&store, &ws);
        let card = deliveries::build_card(&store, &ws, &id).unwrap();
        assert!(!card.locally_verified);
        assert!(card.blockers.iter().any(|b| b.contains("Unverified (from peer)")), "{:?}", card.blockers);
        assert!(deliveries::approve(&store, &ws, &id).is_err());
    }
}
