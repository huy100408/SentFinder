//! "One goal -> crew plan": deterministic editable drafts, local desktop approval and gated dispatch.
//! Nothing here invents work: tasks come from lines the user typed. Approval is a local desktop
//! action bound to `plan_approval_hash`; any edit returns the plan to Draft and clears it.
use crate::{App, Res, err};
use anyhow::{Result, anyhow, bail};
use sentfinder_core::{
    NewTask, Store, now_ms,
    orchestration::*,
    usage::{local_date, spent_on},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, State};

/// Serialises every plan read-modify-write inside this process (one owner device).
static PLAN_LOCK: Mutex<()> = Mutex::new(());
const MAX_GOAL_LINES: usize = 50;
const GATE_TTL_MS: i64 = 10 * 60 * 1000;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct KnownAgent {
    pub handle: String,
    pub device_id: String,
}

/// Local-only record (`.sentfinder/local/...` is never synced).
#[derive(Debug, Default, Serialize, Deserialize)]
struct PlanLocal {
    #[serde(default)]
    approved_hash: Option<String>,
    /// Exact plan the user approved. Execution (worktree, tests, review, merge) reads this local
    /// snapshot, never the synced plan file, which a peer can overwrite.
    #[serde(default)]
    approved_plan: Option<PlanV1>,
    /// plan task id -> workspace task id created for it
    #[serde(default)]
    dispatched: BTreeMap<String, String>,
}

fn local_path(store: &Store, plan_id: &str) -> Result<PathBuf> {
    validate_id(plan_id, "plan")?;
    Ok(store.root().join(".sentfinder/local/orchestration/v1/plan-app").join(format!("{plan_id}.json")))
}

fn read_local(store: &Store, plan_id: &str) -> Result<PlanLocal> {
    let p = local_path(store, plan_id)?;
    if !p.exists() {
        return Ok(PlanLocal::default());
    }
    Ok(serde_json::from_slice(&std::fs::read(p)?)?)
}

fn write_local(store: &Store, plan_id: &str, local: &PlanLocal) -> Result<()> {
    let p = local_path(store, plan_id)?;
    std::fs::create_dir_all(p.parent().ok_or_else(|| anyhow!("no parent"))?)?;
    sentfinder_core::atomic_write(&p, &serde_json::to_vec(local)?)
}

/// UUID v4 text from OS-seeded hashers (no extra dependency).
pub(crate) fn new_id(prefix: &str) -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut b = [0u8; 16];
    for half in 0..2 {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u128(now_ms() as u128 ^ ((half as u128) << 64));
        b[half * 8..half * 8 + 8].copy_from_slice(&h.finish().to_le_bytes());
    }
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let x: String = b.iter().map(|v| format!("{v:02x}")).collect();
    format!("{prefix}_{}-{}-{}-{}-{}", &x[0..8], &x[8..12], &x[12..16], &x[16..20], &x[20..32])
}

/// One task per line the user typed; list markers (`-`, `*`, `1.`, `2)`) are stripped.
pub(crate) fn goal_steps(goal: &str) -> Vec<String> {
    goal.lines()
        .map(|l| {
            let t = l.trim();
            let t = t.trim_start_matches(['-', '*', '\u{2022}']).trim_start();
            let digits = t.chars().take_while(|c| c.is_ascii_digit()).count();
            let t = if digits > 0 && matches!(t[digits..].chars().next(), Some('.' | ')')) { t[digits + 1..].trim_start() } else { t };
            t.to_string()
        })
        .filter(|l| !l.is_empty())
        .take(MAX_GOAL_LINES)
        .collect()
}

fn short_title(s: &str) -> String {
    let t: String = s.chars().take(80).collect();
    t
}

/// Deterministic draft: the agent for step i is `agents[i % n]`, reviewer the next different agent.
/// With fewer than two known agents the reviewer stays empty, so validation reports it.
pub(crate) fn draft_plan(workspace_id: &str, goal: &str, agents: &[KnownAgent], now: i64) -> Result<PlanV1> {
    let goal = goal.trim();
    let steps = goal_steps(goal);
    if steps.is_empty() {
        bail!("Enter at least one goal line.");
    }
    let n = agents.len();
    let tasks = steps
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let (a, r) = if n == 0 { (None, None) } else { (Some(&agents[i % n]), if n > 1 { Some(&agents[(i + 1) % n]) } else { None }) };
            PlanTask {
                id: new_id("task"),
                title: short_title(s),
                objective: s.clone(),
                assigned_agent: a.map(|a| a.handle.clone()).unwrap_or_default(),
                assigned_device_id: a.map(|a| a.device_id.clone()).unwrap_or_default(),
                depends_on: vec![],
                test_commands: vec![],
                reviewer_agent: r.map(|a| a.handle.clone()).unwrap_or_default(),
                reviewer_device_id: r.map(|a| a.device_id.clone()).unwrap_or_default(),
            }
        })
        .collect();
    Ok(PlanV1 {
        version: 1,
        id: new_id("plan"),
        workspace_id: workspace_id.into(),
        goal: goal.into(),
        revision: 1,
        created_ms: now,
        tasks,
        budget: BudgetLimit { max_tokens: None, max_usd: None },
        state: PlanState::Draft,
    })
}

pub(crate) fn known_agents(store: &Store, local_device: &str) -> Result<Vec<KnownAgent>> {
    Ok(store
        .workspace()?
        .agents
        .into_iter()
        .map(|a| KnownAgent { handle: a.handle, device_id: a.device_id.unwrap_or_else(|| local_device.to_string()) })
        .collect())
}

/// Workspace task id created for a plan task by `start` (None = not dispatched yet).
pub(crate) fn dispatched_task(store: &Store, plan_id: &str, plan_task_id: &str) -> Result<Option<String>> {
    Ok(read_local(store, plan_id)?.dispatched.get(plan_task_id).cloned())
}

/// The plan the user approved on this device, for executing anything. Fails closed unless the
/// local snapshot matches the local approved hash AND the synced plan still hashes to it (a peer
/// rewrote it otherwise).
pub(crate) fn approved_plan(store: &Store, workspace_id: &str, plan_id: &str) -> Result<PlanV1> {
    let local = read_local(store, plan_id)?;
    let approved = local.approved_hash.ok_or_else(|| anyhow!("this plan has no local approval"))?;
    let snap = local.approved_plan.ok_or_else(|| anyhow!("this plan has no local approval snapshot; approve it again"))?;
    if plan_approval_hash(&snap)? != approved {
        bail!("the local approval record does not match its plan; approve the plan again");
    }
    let synced = ostore(store, workspace_id)?.read_plan(plan_id)?;
    if plan_approval_hash(&synced)? != approved {
        bail!("the synced plan changed since you approved it; refusing to run it. Review and approve the plan again");
    }
    Ok(snap)
}

fn ostore(store: &Store, workspace_id: &str) -> Result<OrchestrationStore> {
    OrchestrationStore::open(store.root(), workspace_id)
}

/// Create (persist when valid) a draft. An invalid draft is returned unsaved so the UI can fix it.
pub(crate) fn create(store: &Store, workspace_id: &str, goal: &str, agents: &[KnownAgent]) -> Result<PlanV1> {
    let _g = PLAN_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let plan = draft_plan(workspace_id, goal, agents, now_ms())?;
    if validate_plan(&plan).is_ok() {
        ostore(store, workspace_id)?.write_plan(&plan)?;
    }
    Ok(plan)
}

/// Persist a draft built elsewhere (recipes). Validates; never starts anything.
pub(crate) fn persist_draft(store: &Store, workspace_id: &str, plan: &PlanV1) -> Result<()> {
    let _g = PLAN_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if plan.state != PlanState::Draft {
        bail!("Only a draft plan can be created here.");
    }
    ostore(store, workspace_id)?.write_plan(plan)
}

pub(crate) fn validation_errors(plan: &PlanV1) -> Vec<String> {
    validate_plan(plan).err().map(|e| vec![e.to_string()]).unwrap_or_default()
}

/// Save a user edit. Identity, creation time and workspace come from disk; state and revision are
/// server-controlled: a real change bumps the revision, returns to Draft and drops any approval.
pub(crate) fn save(store: &Store, workspace_id: &str, mut incoming: PlanV1) -> Result<PlanV1> {
    let _g = PLAN_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let os = ostore(store, workspace_id)?;
    let existing = os.read_plan(&incoming.id).ok();
    for t in &mut incoming.tasks {
        if t.id.trim().is_empty() {
            t.id = new_id("task");
        }
    }
    incoming.version = 1;
    incoming.workspace_id = workspace_id.into();
    incoming.goal = incoming.goal.trim().to_string();
    if let Some(old) = &existing {
        if matches!(old.state, PlanState::Running | PlanState::Completed | PlanState::Cancelled) {
            bail!("This plan has already started and can no longer be edited.");
        }
        incoming.created_ms = old.created_ms;
        incoming.revision = old.revision;
        incoming.state = old.state;
        let same = serde_json::to_value(&incoming)? == serde_json::to_value(old)?;
        if same {
            return Ok(old.clone());
        }
        incoming.revision = old.revision + 1;
    } else {
        incoming.created_ms = now_ms();
        incoming.revision = 1;
    }
    incoming.state = PlanState::Draft;
    validate_plan(&incoming)?;
    os.write_plan(&incoming)?;
    let mut local = read_local(store, &incoming.id)?;
    local.approved_hash = None;
    local.approved_plan = None;
    write_local(store, &incoming.id, &local)?;
    Ok(incoming)
}

pub(crate) fn get(store: &Store, workspace_id: &str, plan_id: &str) -> Result<PlanV1> {
    ostore(store, workspace_id)?.read_plan(plan_id)
}

pub(crate) fn list(store: &Store, workspace_id: &str) -> Result<Vec<PlanV1>> {
    let os = ostore(store, workspace_id)?;
    let dir = store.root().join(".sentfinder/plans/v1");
    let mut out = vec![];
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            if let Some(id) = e.file_name().to_str().and_then(|n| n.strip_suffix(".json")).map(str::to_string)
                && let Ok(p) = os.read_plan(&id)
            {
                out.push(p);
            }
        }
    }
    out.sort_by(|a, b| b.created_ms.cmp(&a.created_ms));
    Ok(out)
}

/// Move Draft -> AwaitingApproval and publish a hash-only gate request. The approval itself is
/// a separate local desktop action (`approve`), so a request alone never allows dispatch.
pub(crate) fn request_approval(store: &Store, workspace_id: &str, plan_id: &str, owner_device: &str, now: i64) -> Result<GateRequest> {
    let _g = PLAN_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let os = ostore(store, workspace_id)?;
    let mut plan = os.read_plan(plan_id)?;
    if !matches!(plan.state, PlanState::Draft | PlanState::AwaitingApproval) {
        bail!("Only a draft plan can be sent for approval.");
    }
    let hash = plan_approval_hash(&plan)?;
    let request = GateRequest {
        version: 1,
        id: new_id("gate"),
        workspace_id: workspace_id.into(),
        owner_device_id: owner_device.into(),
        phone_device_id: owner_device.into(),
        task_id: None,
        purpose: GatePurpose::Plan,
        action_sha256: hash,
        evidence: vec![],
        evidence_sha256: evidence_manifest_hash(&[])?,
        created_ms: now,
        expires_ms: now + GATE_TTL_MS,
        nonce: new_id("nonce"),
    };
    os.write_request(&request)?;
    plan.state = PlanState::AwaitingApproval;
    os.write_plan(&plan)?;
    Ok(request)
}

/// Local desktop approval. `expected_hash` is the hash the user was shown; a mismatch means the
/// plan changed underneath them.
pub(crate) fn approve(store: &Store, workspace_id: &str, plan_id: &str, expected_hash: &str) -> Result<PlanV1> {
    let _g = PLAN_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let os = ostore(store, workspace_id)?;
    let mut plan = os.read_plan(plan_id)?;
    if plan.state != PlanState::AwaitingApproval {
        bail!("Request approval before approving this plan.");
    }
    let hash = plan_approval_hash(&plan)?;
    if hash != expected_hash {
        bail!("The plan changed after it was shown. Review it again.");
    }
    let mut local = read_local(store, plan_id)?;
    local.approved_hash = Some(hash);
    local.approved_plan = Some(plan.clone());
    write_local(store, plan_id, &local)?;
    plan.state = PlanState::Approved;
    os.write_plan(&plan)?;
    Ok(plan)
}

fn task_description(plan: &PlanV1, t: &PlanTask) -> String {
    let mut s = format!("Goal: {}\n\nObjective: {}\n", plan.goal, t.objective);
    if !t.test_commands.is_empty() {
        s.push_str("\nChecks to run (SentFinder does not run these itself):\n");
        for c in &t.test_commands {
            s.push_str(&format!("- {c}\n"));
        }
    }
    s.push_str(&format!("\nReviewer: @{}\nPlan {} (revision {}), step {}", t.reviewer_agent, plan.id, plan.revision, t.id));
    s
}

/// Dispatch every task whose dependencies are Done, through existing device-bound task creation.
/// Safe to call repeatedly: already-dispatched tasks are never created twice.
pub(crate) fn start(store: &Store, workspace_id: &str, plan_id: &str, local_device: &str) -> Result<PlanV1> {
    let _g = PLAN_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let os = ostore(store, workspace_id)?;
    let mut plan = os.read_plan(plan_id)?;
    if !matches!(plan.state, PlanState::Approved | PlanState::Running | PlanState::Blocked) {
        bail!("This plan is not approved.");
    }
    let hash = plan_approval_hash(&plan)?;
    let mut local = read_local(store, plan_id)?;
    if local.approved_hash.as_deref() != Some(hash.as_str()) {
        bail!("This plan has no approval for its current contents.");
    }
    // Dispatch only what was approved locally (state stays the synced one).
    let state = plan.state;
    if let Some(snap) = local.approved_plan.clone() {
        if plan_approval_hash(&snap)? != hash {
            bail!("The local approval record does not match this plan; approve it again.");
        }
        plan = snap;
        plan.state = state;
    }
    if plan.budget.max_usd.is_some() {
        bail!("A dollar cap can't be enforced: SentFinder has no verified pricing for these runs. Use a token cap instead.");
    }
    if let Some(cap) = plan.budget.max_tokens {
        let today = local_date(now_ms());
        let mut agents: Vec<&str> = plan.tasks.iter().map(|t| t.assigned_agent.as_str()).collect();
        agents.sort();
        agents.dedup();
        let spent: u64 = agents.iter().map(|a| spent_on(store.root(), a, &today).1).sum();
        if spent >= cap {
            bail!("Token budget reached ({spent} of {cap} used today by these agents).");
        }
    }
    let mut blocked = false;
    loop {
        let mut created = false;
        for t in &plan.tasks {
            if local.dispatched.contains_key(&t.id) {
                continue;
            }
            let mut ready = true;
            for d in &t.depends_on {
                match local.dispatched.get(d) {
                    None => ready = false,
                    Some(core_id) => match store.get_task(core_id) {
                        Ok(ct) if ct.status == sentfinder_core::TaskStatus::Done => {}
                        Ok(_) => ready = false,
                        Err(_) => {
                            blocked = true;
                            ready = false
                        }
                    },
                }
            }
            if !ready {
                continue;
            }
            let (task, _) = store.create_device_task(
                NewTask {
                    title: t.title.clone(),
                    description: task_description(&plan, t),
                    assigned_to: t.assigned_agent.clone(),
                    created_by: "plan".into(),
                    attachments: vec![],
                    action: None,
                    requester_device_id: local_device.into(),
                },
                &t.assigned_device_id,
            )?;
            local.dispatched.insert(t.id.clone(), task.id);
            write_local(store, plan_id, &local)?;
            created = true;
        }
        if !created {
            break;
        }
    }
    let all_done = plan.tasks.iter().all(|t| {
        local.dispatched.get(&t.id).is_some_and(|c| store.get_task(c).is_ok_and(|x| x.status == sentfinder_core::TaskStatus::Done))
    });
    plan.state = if blocked {
        PlanState::Blocked
    } else if all_done {
        PlanState::Completed
    } else {
        PlanState::Running
    };
    os.write_plan(&plan)?;
    Ok(plan)
}

// ───────────────────────── Tauri commands ─────────────────────────

fn emit(app: &AppHandle, ws: &str, id: &str) {
    let _ = app.emit("sf://plan", serde_json::json!({ "workspace_id": ws, "id": id }));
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
pub(crate) async fn plan_create(app: AppHandle, st: State<'_, App>, workspace_id: String, goal: String) -> Res<PlanV1> {
    let (store, dev) = ctx(&st, &workspace_id).await?;
    let ws = workspace_id.clone();
    let plan = blocking(move || create(&store, &ws, &goal, &known_agents(&store, &dev)?)).await?;
    emit(&app, &workspace_id, &plan.id);
    Ok(plan)
}

#[tauri::command]
pub(crate) async fn plan_save(app: AppHandle, st: State<'_, App>, workspace_id: String, plan: PlanV1) -> Res<PlanV1> {
    let (store, _) = ctx(&st, &workspace_id).await?;
    let ws = workspace_id.clone();
    let plan = blocking(move || save(&store, &ws, plan)).await?;
    emit(&app, &workspace_id, &plan.id);
    Ok(plan)
}

/// Validation messages for an unsaved edit (empty = valid).
#[tauri::command]
pub(crate) fn plan_validate(plan: PlanV1) -> Vec<String> {
    validation_errors(&plan)
}

#[tauri::command]
pub(crate) async fn plan_get(st: State<'_, App>, workspace_id: String, plan_id: String) -> Res<PlanV1> {
    let (store, _) = ctx(&st, &workspace_id).await?;
    blocking(move || get(&store, &workspace_id, &plan_id)).await
}

#[tauri::command]
pub(crate) async fn plan_list(st: State<'_, App>, workspace_id: String) -> Res<Vec<PlanV1>> {
    let (store, _) = ctx(&st, &workspace_id).await?;
    blocking(move || list(&store, &workspace_id)).await
}

#[tauri::command]
pub(crate) async fn plan_request_approval(app: AppHandle, st: State<'_, App>, workspace_id: String, plan_id: String) -> Res<GateRequest> {
    let (store, dev) = ctx(&st, &workspace_id).await?;
    let (ws, id) = (workspace_id.clone(), plan_id.clone());
    let r = blocking(move || request_approval(&store, &ws, &id, &dev, now_ms())).await?;
    emit(&app, &workspace_id, &plan_id);
    Ok(r)
}

/// Local desktop approval of the exact hash the user reviewed.
#[tauri::command]
pub(crate) async fn plan_approve(app: AppHandle, st: State<'_, App>, workspace_id: String, plan_id: String, plan_hash: String) -> Res<PlanV1> {
    let (store, _) = ctx(&st, &workspace_id).await?;
    let (ws, id) = (workspace_id.clone(), plan_id.clone());
    let p = blocking(move || approve(&store, &ws, &id, &plan_hash)).await?;
    emit(&app, &workspace_id, &plan_id);
    Ok(p)
}

/// The hash the approval will bind (shown to the user before approving).
#[tauri::command]
pub(crate) fn plan_hash(plan: PlanV1) -> Res<String> {
    plan_approval_hash(&plan).map_err(err)
}

#[tauri::command]
pub(crate) async fn plan_start(app: AppHandle, st: State<'_, App>, workspace_id: String, plan_id: String) -> Res<PlanV1> {
    let (store, dev) = ctx(&st, &workspace_id).await?;
    let (ws, id) = (workspace_id.clone(), plan_id.clone());
    let p = blocking(move || start(&store, &ws, &id, &dev)).await?;
    emit(&app, &workspace_id, &plan_id);
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sentfinder_core::{ConnectionMode, Device, Platform, TaskStatus};

    fn fixture() -> (tempfile::TempDir, Store, String) {
        let dir = tempfile::tempdir().unwrap();
        let host = Device { id: "dev-a".into(), name: "A".into(), platform: Platform::Windows, connection: ConnectionMode::Local, ping_ms: None, last_seen_timestamp: 0, is_host: true };
        let store = Store::init(dir.path(), "ws", host).unwrap();
        for h in ["claude", "hermes"] {
            store.ensure_agent(h, None, Some("dev-a".into())).ok();
        }
        let id = store.workspace().unwrap().id;
        (dir, store, id)
    }

    fn agents() -> Vec<KnownAgent> {
        ["claude", "hermes"].iter().map(|h| KnownAgent { handle: h.to_string(), device_id: "dev-a".into() }).collect()
    }

    fn approved(store: &Store, ws: &str, goal: &str) -> PlanV1 {
        let p = create(store, ws, goal, &agents()).unwrap();
        request_approval(store, ws, &p.id, "dev-a", 1000).unwrap();
        let h = plan_approval_hash(&get(store, ws, &p.id).unwrap()).unwrap();
        approve(store, ws, &p.id, &h).unwrap()
    }

    #[test]
    fn draft_is_one_task_per_line_with_independent_reviewer() {
        let p = draft_plan("w", "- add login\n2) write tests\n\n  * ship it", &agents(), 1).unwrap();
        assert_eq!(p.tasks.iter().map(|t| t.objective.as_str()).collect::<Vec<_>>(), ["add login", "write tests", "ship it"]);
        assert_eq!(p.tasks[0].assigned_agent, "claude");
        assert_eq!(p.tasks[0].reviewer_agent, "hermes");
        assert_eq!(p.tasks[1].assigned_agent, "hermes");
        assert!(validate_plan(&p).is_ok());
        assert!(draft_plan("w", "  \n ", &agents(), 1).is_err());
    }

    #[test]
    fn single_agent_draft_reports_validation_error_and_is_not_saved() {
        let (_d, store, ws) = fixture();
        let one = &agents()[..1];
        let p = create(&store, &ws, "do it", one).unwrap();
        assert_eq!(validation_errors(&p).len(), 1);
        assert!(get(&store, &ws, &p.id).is_err());
    }

    #[test]
    fn no_tasks_before_plan_approval() {
        let (_d, store, ws) = fixture();
        let p = create(&store, &ws, "one\ntwo", &agents()).unwrap();
        assert!(start(&store, &ws, &p.id, "dev-a").is_err());
        request_approval(&store, &ws, &p.id, "dev-a", 1).unwrap();
        // a gate request alone is not an approval
        assert!(start(&store, &ws, &p.id, "dev-a").is_err());
        assert!(store.list_tasks().unwrap().is_empty());
    }

    #[test]
    fn approve_requires_matching_hash() {
        let (_d, store, ws) = fixture();
        let p = create(&store, &ws, "one", &agents()).unwrap();
        request_approval(&store, &ws, &p.id, "dev-a", 1).unwrap();
        assert!(approve(&store, &ws, &p.id, &"0".repeat(64)).is_err());
    }

    #[test]
    fn edited_plan_needs_new_approval() {
        let (_d, store, ws) = fixture();
        let p = approved(&store, &ws, "one\ntwo");
        assert_eq!(p.state, PlanState::Approved);
        let mut edited = get(&store, &ws, &p.id).unwrap();
        edited.tasks[0].title = "changed".into();
        let saved = save(&store, &ws, edited).unwrap();
        assert_eq!(saved.state, PlanState::Draft);
        assert_eq!(saved.revision, p.revision + 1);
        assert!(start(&store, &ws, &p.id, "dev-a").is_err());
        assert!(store.list_tasks().unwrap().is_empty());
    }

    #[test]
    fn unchanged_save_keeps_approval_and_client_cannot_force_state() {
        let (_d, store, ws) = fixture();
        let p = approved(&store, &ws, "one");
        let mut same = get(&store, &ws, &p.id).unwrap();
        same.state = PlanState::Completed;
        same.revision = 99;
        let saved = save(&store, &ws, same).unwrap();
        assert_eq!(saved.state, PlanState::Approved);
        assert_eq!(saved.revision, p.revision);
    }

    #[test]
    fn save_rejects_invalid_edit_and_keeps_stored_plan() {
        let (_d, store, ws) = fixture();
        let p = create(&store, &ws, "one", &agents()).unwrap();
        let mut bad = p.clone();
        bad.tasks[0].reviewer_agent = bad.tasks[0].assigned_agent.clone();
        bad.tasks[0].reviewer_device_id = bad.tasks[0].assigned_device_id.clone();
        assert!(save(&store, &ws, bad).is_err());
        assert_eq!(get(&store, &ws, &p.id).unwrap().tasks[0].reviewer_agent, p.tasks[0].reviewer_agent);
    }

    #[test]
    fn dependencies_gate_dispatch_and_start_is_idempotent() {
        let (_d, store, ws) = fixture();
        let p = create(&store, &ws, "build\ntest", &agents()).unwrap();
        let mut e = p.clone();
        e.tasks[1].depends_on = vec![e.tasks[0].id.clone()];
        save(&store, &ws, e).unwrap();
        request_approval(&store, &ws, &p.id, "dev-a", 1).unwrap();
        let h = plan_approval_hash(&get(&store, &ws, &p.id).unwrap()).unwrap();
        approve(&store, &ws, &p.id, &h).unwrap();

        let r1 = start(&store, &ws, &p.id, "dev-a").unwrap();
        assert_eq!(r1.state, PlanState::Running);
        let tasks = store.list_tasks().unwrap();
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].assigned_device_id.as_deref(), Some("dev-a"));
        assert!(tasks[0].description.contains("build"));
        // duplicate start creates nothing
        start(&store, &ws, &p.id, "dev-a").unwrap();
        assert_eq!(store.list_tasks().unwrap().len(), 1);
        // dependency done -> second task dispatched
        store.update_task_status(&tasks[0].id, TaskStatus::Done).unwrap();
        start(&store, &ws, &p.id, "dev-a").unwrap();
        assert_eq!(store.list_tasks().unwrap().len(), 2);
        let last = store.list_tasks().unwrap().into_iter().find(|t| t.id != tasks[0].id).unwrap();
        store.update_task_status(&last.id, TaskStatus::Done).unwrap();
        assert_eq!(start(&store, &ws, &p.id, "dev-a").unwrap().state, PlanState::Completed);
        assert_eq!(store.list_tasks().unwrap().len(), 2);
    }

    #[test]
    fn usd_cap_blocks_start() {
        let (_d, store, ws) = fixture();
        let p = create(&store, &ws, "one", &agents()).unwrap();
        let mut e = p.clone();
        e.budget.max_usd = Some(5.0);
        save(&store, &ws, e).unwrap();
        request_approval(&store, &ws, &p.id, "dev-a", 1).unwrap();
        let h = plan_approval_hash(&get(&store, &ws, &p.id).unwrap()).unwrap();
        approve(&store, &ws, &p.id, &h).unwrap();
        assert!(start(&store, &ws, &p.id, "dev-a").unwrap_err().to_string().contains("dollar cap"));
        assert!(store.list_tasks().unwrap().is_empty());
    }

    #[test]
    fn approval_is_local_only_and_plan_lives_in_synced_dir() {
        let (d, store, ws) = fixture();
        let p = approved(&store, &ws, "one");
        assert!(d.path().join(format!(".sentfinder/plans/v1/{}.json", p.id)).exists());
        let local = d.path().join(format!(".sentfinder/local/orchestration/v1/plan-app/{}.json", p.id));
        assert!(local.exists());
        assert!(!sentfinder_core::is_synced_path(&format!("local/orchestration/v1/plan-app/{}.json", p.id)));
    }

    #[test]
    fn generated_ids_validate() {
        for _ in 0..5 {
            validate_id(&new_id("plan"), "plan").unwrap();
            validate_id(&new_id("task"), "task").unwrap();
            validate_id(&new_id("gate"), "gate").unwrap();
        }
    }
}
