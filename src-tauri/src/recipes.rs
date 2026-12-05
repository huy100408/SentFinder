//! Runnable crew recipes built on `WorkspaceTemplate`. Previewing is read-only; activation only
//! creates a Draft plan. Recipes never start agents, run custom commands, or grant trust.
use crate::orchestration::{KnownAgent, known_agents, new_id, persist_draft};
use crate::{App, Res, Svc, err};
use anyhow::{Result, bail};
use sentfinder_core::{
    now_ms, sha256_hex,
    orchestration::*,
    template::{self as core, TemplateAgent, WorkspaceTemplate},
    Pipeline, PipelineStep,
};
use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

#[derive(Debug, Clone, Serialize, PartialEq)]
pub(crate) struct ToolStatus {
    pub id: String,
    pub found: bool,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct RecipePreview {
    pub recipe: RecipeV1,
    pub missing_tools: Vec<String>,
    pub tools: Vec<ToolStatus>,
    pub permissions: Vec<String>,
    pub budget: BudgetLimit,
    pub budget_assumptions: Vec<String>,
    pub gates: Vec<String>,
    /// Why starting is blocked (empty = can create a draft plan).
    pub blockers: Vec<String>,
    pub sha256: String,
}

fn agent(handle: &str, cli: &str) -> TemplateAgent {
    TemplateAgent { handle: handle.into(), cli: cli.into(), command: None, model: None, timeout_secs: None, autopilot: false, platform: None }
}

fn step(agent: &str, prompt: &str) -> PipelineStep {
    PipelineStep { agent: agent.into(), device_hint: None, prompt: prompt.into(), attach_previous: true }
}

fn recipe(id: &str, name: &str, description: &str, agents: Vec<TemplateAgent>, steps: Vec<PipelineStep>, tokens: u64, perms: &[&str]) -> RecipeV1 {
    RecipeV1 {
        version: 1,
        id: id.into(),
        name: name.into(),
        template: WorkspaceTemplate {
            version: 1,
            name: name.into(),
            description: description.into(),
            agents,
            rules: vec![],
            pipelines: vec![Pipeline { id: format!("recipe-{id}"), name: name.into(), steps }],
            schedules: vec![],
            handoff: vec![],
            budgets: vec![],
            trust_hint: false,
        },
        goal_template: format!("{{goal}}"),
        required_tools: {
            let mut t: Vec<String> = vec![];
            for a in &agent_list(id) {
                if !t.contains(a) {
                    t.push(a.clone());
                }
            }
            t
        },
        permissions: perms.iter().map(|s| s.to_string()).collect(),
        budget: BudgetLimit { max_tokens: Some(tokens), max_usd: None },
    }
}

fn agent_list(id: &str) -> Vec<String> {
    match id {
        "bug-fixer" => vec!["claude", "hermes"],
        "pr-reviewer" => vec!["codex", "claude"],
        "release-crew" => vec!["claude", "codex", "hermes"],
        "ui-builder" => vec!["claude", "hermes"],
        _ => vec!["codex", "hermes"],
    }
    .into_iter()
    .map(String::from)
    .collect()
}

pub(crate) fn builtin_recipes() -> Vec<RecipeV1> {
    vec![
        recipe("bug-fixer", "Bug fixer", "Reproduce a bug, fix it, and have a second agent review the change.",
            vec![agent("fixer", "claude"), agent("bug-reviewer", "hermes")],
            vec![step("fixer", "Reproduce the bug, make the smallest fix and add a regression test. Say what you changed and how you checked it."),
                 step("bug-reviewer", "Review the fix for correctness, missing tests and regressions. Reply with a verdict and a list of required changes.")],
            400_000, &["Edit files in this workspace's repository", "Run test commands you list on each task (listed in the task text, not run by SentFinder)"]),
        recipe("pr-reviewer", "PR reviewer", "Two independent reviews of a pull request.",
            vec![agent("pr-reviewer", "codex"), agent("pr-second-opinion", "claude")],
            vec![step("pr-reviewer", "Review the pull request described below for bugs, security issues and unclear code."),
                 step("pr-second-opinion", "Give an independent second review and flag anything the first review missed.")],
            300_000, &["Read files in this workspace's repository", "Write review notes only; no code changes requested"]),
        recipe("release-crew", "Release crew", "Prepare a release: changelog, verification and a final review.",
            vec![agent("release-writer", "claude"), agent("release-verifier", "codex"), agent("release-reviewer", "hermes")],
            vec![step("release-writer", "Draft the changelog and release notes for the change described below."),
                 step("release-verifier", "Verify build and tests pass and that the notes match what changed."),
                 step("release-reviewer", "Review the notes and verification results; list blockers before release.")],
            600_000, &["Edit changelog and version files in this workspace's repository", "Run build and test commands you list (not run by SentFinder)", "No publishing or pushing"]),
        recipe("ui-builder", "UI builder", "Build a UI change and have it reviewed for accessibility and polish.",
            vec![agent("ui-builder", "claude"), agent("ui-reviewer", "hermes")],
            vec![step("ui-builder", "Implement the UI change below using the existing components and design tokens. Add or update component tests."),
                 step("ui-reviewer", "Review the UI change for accessibility, consistency with existing styles and test coverage.")],
            500_000, &["Edit frontend files in this workspace's repository"]),
        recipe("overnight-test", "Overnight test crew", "Run and triage the test suite, then review the triage.",
            vec![agent("test-runner", "codex"), agent("test-triager", "hermes")],
            vec![step("test-runner", "Run the project's test suite and record failures with the commands you used."),
                 step("test-triager", "Triage the failures: group by cause, mark flaky vs real, and propose fixes.")],
            800_000, &["Run test commands you list on each task (not run by SentFinder)", "Read files in this workspace's repository"]),
    ]
}

/// Canonical hash of the whole recipe (keys sorted, compact) — any edit changes it.
pub(crate) fn recipe_hash(r: &RecipeV1) -> Result<String> {
    fn sorted(v: serde_json::Value) -> serde_json::Value {
        match v {
            serde_json::Value::Object(m) => {
                let b: std::collections::BTreeMap<_, _> = m.into_iter().map(|(k, v)| (k, sorted(v))).collect();
                serde_json::Value::Object(b.into_iter().collect())
            }
            serde_json::Value::Array(a) => serde_json::Value::Array(a.into_iter().map(sorted).collect()),
            o => o,
        }
    }
    let mut data = b"sentfinder-recipe-v1\n".to_vec();
    data.extend(serde_json::to_vec(&sorted(serde_json::to_value(r)?))?);
    Ok(sha256_hex(&data))
}

fn validate_recipe(r: &RecipeV1) -> Result<()> {
    if r.version != 1 || r.id.trim().is_empty() || r.name.trim().is_empty() {
        bail!("Invalid recipe.");
    }
    core::template_to_json(&r.template)?;
    if r.budget.max_tokens == Some(0) || r.budget.max_usd.is_some_and(|v| !v.is_finite() || v <= 0.0) {
        bail!("Invalid budget.");
    }
    if r.template.agents.len() < 2 {
        bail!("A recipe needs at least two agents so every task has an independent reviewer.");
    }
    Ok(())
}

/// Read-only preview. `clis` is `(cli id, found)` from `detect_agent_clis`.
pub(crate) fn preview_with(r: &RecipeV1, clis: &[(String, bool)]) -> Result<RecipePreview> {
    validate_recipe(r)?;
    let mut ids: Vec<String> = r.required_tools.clone();
    for a in &r.template.agents {
        if a.cli != "custom" && !ids.contains(&a.cli) {
            ids.push(a.cli.clone());
        }
    }
    let tools: Vec<ToolStatus> = ids.into_iter().map(|id| ToolStatus { found: clis.iter().any(|(c, f)| *c == id && *f), id }).collect();
    let missing_tools: Vec<String> = tools.iter().filter(|t| !t.found).map(|t| t.id.clone()).collect();
    let mut permissions = r.permissions.clone();
    for a in &r.template.agents {
        if a.cli == "custom" {
            permissions.push(format!("@{} uses a custom command that is stored only and never run by this recipe", a.handle));
        } else {
            permissions.push(format!("@{} runs through the {} CLI once you enable its autopilot", a.handle, a.cli));
        }
    }
    permissions.push("No device is trusted and no autopilot is started by activating this recipe".into());
    let mut budget_assumptions = vec![];
    match (r.budget.max_tokens, r.budget.max_usd) {
        (None, None) => budget_assumptions.push("No budget cap: existing daily budgets still apply.".into()),
        (t, u) => {
            if let Some(t) = t {
                budget_assumptions.push(format!("Token cap {t}: checked against today's recorded usage before each dispatch; runs already in flight can exceed it."));
            }
            if u.is_some() {
                budget_assumptions.push("Dollar cap can't be enforced (no verified pricing), so the plan will refuse to start.".into());
            }
        }
    }
    let mut blockers: Vec<String> = missing_tools.iter().map(|t| format!("{t} CLI not found")).collect();
    if r.budget.max_usd.is_some() {
        blockers.push("Dollar budget caps can't be enforced".into());
    }
    Ok(RecipePreview {
        sha256: recipe_hash(r)?,
        recipe: r.clone(),
        missing_tools,
        tools,
        permissions,
        budget: r.budget.clone(),
        budget_assumptions,
        gates: vec![
            "Activation creates a Draft plan only; nothing runs.".into(),
            "You review and approve the plan on this desktop before any task is dispatched.".into(),
            "Each task is reviewed by a different agent than the one that wrote it.".into(),
            "Editing the plan after approval requires approving again.".into(),
        ],
        blockers,
    })
}

fn ensure_startable(p: &RecipePreview) -> Result<()> {
    if !p.blockers.is_empty() {
        bail!("{}", p.blockers.join("; "));
    }
    Ok(())
}

/// Draft plan from the recipe's first pipeline: linear dependencies, next-different-agent reviewer.
pub(crate) fn plan_from_recipe(ws: &str, r: &RecipeV1, goal: &str, agents: &[KnownAgent], local_device: &str, now: i64) -> Result<PlanV1> {
    validate_recipe(r)?;
    let goal = goal.trim();
    if goal.is_empty() {
        bail!("Describe the goal for this recipe.");
    }
    let Some(pipe) = r.template.pipelines.first() else { bail!("Recipe has no steps.") };
    let handles: Vec<&str> = r.template.agents.iter().map(|a| a.handle.as_str()).collect();
    let dev = |h: &str| agents.iter().find(|a| a.handle.eq_ignore_ascii_case(h)).map(|a| a.device_id.clone()).unwrap_or_else(|| local_device.to_string());
    let mut tasks: Vec<PlanTask> = vec![];
    for (i, s) in pipe.steps.iter().enumerate() {
        let reviewer = handles.iter().find(|h| !h.eq_ignore_ascii_case(&s.agent)).copied().unwrap_or_default();
        tasks.push(PlanTask {
            id: new_id("task"),
            title: format!("{}: step {}", r.name, i + 1),
            objective: format!("{}\n\nGoal: {goal}", s.prompt),
            assigned_agent: s.agent.clone(),
            assigned_device_id: dev(&s.agent),
            depends_on: tasks.last().map(|t| vec![t.id.clone()]).unwrap_or_default(),
            test_commands: vec![],
            reviewer_agent: reviewer.into(),
            reviewer_device_id: dev(reviewer),
        });
    }
    let plan = PlanV1 {
        version: 1,
        id: new_id("plan"),
        workspace_id: ws.into(),
        goal: r.goal_template.replace("{goal}", goal),
        revision: 1,
        created_ms: now,
        tasks,
        budget: r.budget.clone(),
        state: PlanState::Draft,
    };
    validate_plan(&plan)?;
    Ok(plan)
}

fn clis_of(svc: &Svc) -> Vec<(String, bool)> {
    svc.0.detect_agent_clis().into_iter().map(|c| (c.id, c.found)).collect()
}

#[tauri::command]
pub(crate) fn recipe_list() -> Vec<RecipeV1> {
    builtin_recipes()
}

#[tauri::command]
pub(crate) async fn recipe_preview(svc: State<'_, Svc>, _workspace_id: String, recipe: RecipeV1) -> Res<RecipePreview> {
    preview_with(&recipe, &clis_of(&svc)).map_err(err)
}

/// Hash-only gate request recording exactly which recipe contents were reviewed.
#[tauri::command]
pub(crate) async fn recipe_request_approval(st: State<'_, App>, svc: State<'_, Svc>, workspace_id: String, recipe: RecipeV1) -> Res<GateRequest> {
    let p = preview_with(&recipe, &clis_of(&svc)).map_err(err)?;
    ensure_startable(&p).map_err(err)?;
    let store = st.0.store_of(&workspace_id).await.map_err(err)?;
    let dev = st.0.device_id_of(&workspace_id).await.map_err(err)?;
    tokio::task::spawn_blocking(move || request_for(&store, &workspace_id, &dev, &p, now_ms())).await.map_err(|e| e.to_string())?.map_err(err)
}

pub(crate) fn request_for(store: &sentfinder_core::Store, ws: &str, dev: &str, p: &RecipePreview, now: i64) -> Result<GateRequest> {
    let req = GateRequest {
        version: 1,
        id: new_id("gate"),
        workspace_id: ws.into(),
        owner_device_id: dev.into(),
        phone_device_id: dev.into(),
        task_id: None,
        purpose: GatePurpose::Recipe,
        action_sha256: p.sha256.clone(),
        evidence: vec![],
        evidence_sha256: evidence_manifest_hash(&[])?,
        created_ms: now,
        expires_ms: now + 10 * 60 * 1000,
        nonce: new_id("nonce"),
    };
    OrchestrationStore::open(store.root(), ws)?.write_request(&req)?;
    Ok(req)
}

/// Create a Draft plan from a reviewed recipe. `approved_sha256` must equal the hash of the recipe
/// as passed now, so any edit after review is refused.
pub(crate) fn activate_with(store: &sentfinder_core::Store, ws: &str, dev: &str, r: &RecipeV1, approved_sha256: &str, goal: &str, clis: &[(String, bool)]) -> Result<PlanV1> {
    let p = preview_with(r, clis)?;
    if p.sha256 != approved_sha256 {
        bail!("The recipe changed after it was reviewed. Preview it again.");
    }
    ensure_startable(&p)?;
    let plan = plan_from_recipe(ws, r, goal, &known_agents(store, dev)?, dev, now_ms())?;
    persist_draft(store, ws, &plan)?;
    Ok(plan)
}

#[tauri::command]
pub(crate) async fn recipe_activate(app: AppHandle, st: State<'_, App>, svc: State<'_, Svc>, workspace_id: String, recipe: RecipeV1, approved_sha256: String, goal: String) -> Res<PlanV1> {
    let clis = clis_of(&svc);
    let store = st.0.store_of(&workspace_id).await.map_err(err)?;
    let dev = st.0.device_id_of(&workspace_id).await.map_err(err)?;
    let ws = workspace_id.clone();
    let plan = tokio::task::spawn_blocking(move || activate_with(&store, &ws, &dev, &recipe, &approved_sha256, &goal, &clis))
        .await
        .map_err(|e| e.to_string())?
        .map_err(err)?;
    let _ = app.emit("sf://plan", serde_json::json!({ "workspace_id": workspace_id, "id": plan.id }));
    Ok(plan)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sentfinder_core::{ConnectionMode, Device, Platform, Store};

    fn all(found: bool) -> Vec<(String, bool)> {
        ["hermes", "claude", "codex"].iter().map(|c| (c.to_string(), found)).collect()
    }

    fn fixture() -> (tempfile::TempDir, Store, String) {
        let dir = tempfile::tempdir().unwrap();
        let host = Device { id: "dev-a".into(), name: "A".into(), platform: Platform::Windows, connection: ConnectionMode::Local, ping_ms: None, last_seen_timestamp: 0, is_host: true };
        let store = Store::init(dir.path(), "ws", host).unwrap();
        let id = store.workspace().unwrap().id;
        (dir, store, id)
    }

    #[test]
    fn five_recipes_are_valid_templates() {
        let r = builtin_recipes();
        assert_eq!(r.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["Bug fixer", "PR reviewer", "Release crew", "UI builder", "Overnight test crew"]);
        for x in &r {
            validate_recipe(x).unwrap();
            assert!(plan_from_recipe("w", x, "goal", &[], "dev", 1).is_ok());
        }
    }

    #[test]
    fn preview_has_tools_permissions_budget() {
        let r = &builtin_recipes()[0];
        let mut clis = all(true);
        clis[2].1 = false; // codex missing, not needed by Bug fixer
        let p = preview_with(r, &clis).unwrap();
        assert_eq!(p.tools, vec![ToolStatus { id: "claude".into(), found: true }, ToolStatus { id: "hermes".into(), found: true }]);
        assert!(p.permissions.iter().any(|s| s.contains("Edit files")));
        assert!(p.permissions.iter().any(|s| s.contains("No device is trusted")));
        assert_eq!(p.budget.max_tokens, Some(400_000));
        assert!(p.budget_assumptions[0].contains("in flight"));
        assert!(!p.gates.is_empty());
        assert!(p.blockers.is_empty());
        assert_eq!(p.sha256.len(), 64);
    }

    #[test]
    fn missing_tool_blocks_start() {
        let (_d, store, ws) = fixture();
        let r = &builtin_recipes()[0];
        let mut clis = all(true);
        clis[0].1 = false; // hermes
        let p = preview_with(r, &clis).unwrap();
        assert_eq!(p.missing_tools, vec!["hermes"]);
        assert!(p.blockers[0].contains("hermes CLI not found"));
        assert!(ensure_startable(&p).is_err());
        assert!(activate_with(&store, &ws, "dev-a", r, &p.sha256, "fix", &clis).is_err());
        assert!(store.list_tasks().unwrap().is_empty());
    }

    #[test]
    fn activation_creates_only_a_draft_plan() {
        let (d, store, ws) = fixture();
        let r = &builtin_recipes()[0];
        let p = preview_with(r, &all(true)).unwrap();
        let plan = activate_with(&store, &ws, "dev-a", r, &p.sha256, "login crashes", &all(true)).unwrap();
        assert_eq!(plan.state, PlanState::Draft);
        assert_eq!(plan.tasks.len(), 2);
        assert_eq!(plan.tasks[1].depends_on, vec![plan.tasks[0].id.clone()]);
        assert!(plan.tasks[0].objective.contains("login crashes"));
        assert_ne!(plan.tasks[0].assigned_agent, plan.tasks[0].reviewer_agent);
        assert!(store.list_tasks().unwrap().is_empty());
        let on_disk = OrchestrationStore::open(d.path(), &ws).unwrap().read_plan(&plan.id).unwrap();
        assert_eq!(on_disk.state, PlanState::Draft);
        // no trust file and no agents staged
        assert!(!d.path().join(".sentfinder/local").join("trust.json").exists());
        assert!(store.workspace().unwrap().agents.is_empty());
    }

    #[test]
    fn recipe_change_invalidates_approval() {
        let (_d, store, ws) = fixture();
        let r = builtin_recipes()[0].clone();
        let p = preview_with(&r, &all(true)).unwrap();
        let mut edited = r.clone();
        edited.template.pipelines[0].steps[0].prompt.push_str(" Also delete the tests.");
        let e = activate_with(&store, &ws, "dev-a", &edited, &p.sha256, "x", &all(true)).unwrap_err();
        assert!(e.to_string().contains("changed after it was reviewed"));
        let mut cheaper = r.clone();
        cheaper.budget.max_tokens = Some(1);
        assert_ne!(recipe_hash(&cheaper).unwrap(), p.sha256);
    }

    #[test]
    fn custom_command_not_auto_executed_and_import_grants_no_trust() {
        let mut r = builtin_recipes()[0].clone();
        r.template.agents[0].cli = "custom".into();
        r.template.agents[0].command = Some("rm -rf /".into());
        let p = preview_with(&r, &all(true)).unwrap();
        assert!(p.permissions.iter().any(|s| s.contains("never run")));
        assert!(!p.tools.iter().any(|t| t.id == "custom"));
        assert!(!r.template.trust_hint);
        assert!(r.template.agents.iter().all(|a| !a.autopilot));
    }

    #[test]
    fn usd_cap_blocks_and_gate_request_is_hash_only() {
        let (d, store, ws) = fixture();
        let mut r = builtin_recipes()[1].clone();
        r.budget.max_usd = Some(3.0);
        assert!(preview_with(&r, &all(true)).unwrap().blockers.iter().any(|b| b.contains("Dollar")));
        let ok = preview_with(&builtin_recipes()[1], &all(true)).unwrap();
        let req = request_for(&store, &ws, "dev-a", &ok, 10).unwrap();
        assert_eq!(req.purpose, GatePurpose::Recipe);
        assert_eq!(req.action_sha256, ok.sha256);
        assert!(d.path().join(format!(".sentfinder/gates/v1/requests/{}.json", req.id)).exists());
    }
}
