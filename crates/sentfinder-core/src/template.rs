//! Workspace templates: a portable `.sftemplate.json` describing a crew setup (agents, rules,
//! pipelines, schedules, handoff rules, budgets) that can be exported from a workspace, imported
//! into another one, or applied on a new device in one click.
//!
//! Two scopes:
//! * **workspace** — the shared, synced configuration (agents in the roster, rules, pipelines,
//!   `schedules.json`, `handoff.json`, `budgets.json`). Idempotent: anything that already exists
//!   (same id / same agent) is kept and reported as skipped.
//! * **device** — stage disabled autopilot presets for CLIs installed here and provide MCP and
//!   trust setup hints. Only the user can enable an autopilot or trust a device locally.
//!
//! Local command lines never leave the device. Imported custom commands are never installed.

use crate::activity::{clean_text, program_name};
use crate::{atomic_write, now_ms, Pipeline, Platform, Rule, Store, WorkspaceFile};
use crate::{PipelineStep, RuleAction, RuleActionKind, RuleTrigger, TriggerKind};
use anyhow::{anyhow, bail, Result};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::Value;
use std::{collections::BTreeMap, sync::Mutex};

pub const EXTENSION: &str = ".sftemplate.json";
pub const MAX_TEMPLATE_BYTES: usize = 256 * 1024;
pub const CLIS: [&str; 4] = ["hermes", "claude", "codex", "custom"];
const LIMIT_AGENTS: usize = 50;
const LIMIT_RULES: usize = 200;
const LIMIT_PIPELINES: usize = 100;
const LIMIT_SCHEDULES: usize = 100;
const LIMIT_OTHER: usize = 100;

static APPLY: Mutex<()> = Mutex::new(());
fn d_version() -> u32 {
    1
}
fn d_after() -> u64 {
    600
}
fn d_kind() -> String {
    "message".into()
}
fn d_creator() -> String {
    "template".into()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TemplateAgent {
    pub handle: String,
    /// `hermes` | `claude` | `codex` | `custom`
    pub cli: String,
    /// Only meaningful for `custom` (a command line). Never started automatically on import.
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub timeout_secs: Option<u64>,
    #[serde(default)]
    pub autopilot: bool,
    /// Optional hint: the agent is meant for this OS (`macos` | `windows` | `linux`).
    #[serde(default)]
    pub platform: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TemplateSchedule {
    pub id: String,
    pub name: String,
    pub cron: String,
    #[serde(default)]
    pub to: Vec<String>,
    #[serde(default)]
    pub text: String,
    /// `message` | `task`
    #[serde(default = "d_kind")]
    pub kind: String,
    /// Built-in templates ship schedules switched off; you turn them on.
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "d_creator")]
    pub created_by: String,
    #[serde(default)]
    pub created_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TemplateHandoff {
    pub agent: String,
    pub to: String,
    #[serde(default = "d_after")]
    pub after_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TemplateBudget {
    pub agent: String,
    #[serde(default)]
    pub daily_usd: Option<f64>,
    #[serde(default)]
    pub daily_tokens: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkspaceTemplate {
    #[serde(default = "d_version")]
    pub version: u32,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub agents: Vec<TemplateAgent>,
    #[serde(default)]
    pub rules: Vec<Rule>,
    #[serde(default)]
    pub pipelines: Vec<Pipeline>,
    #[serde(default)]
    pub schedules: Vec<TemplateSchedule>,
    #[serde(default)]
    pub handoff: Vec<TemplateHandoff>,
    #[serde(default)]
    pub budgets: Vec<TemplateBudget>,
    /// Suggest reviewing trust for other devices. This is not a grant of trust.
    #[serde(default)]
    pub trust_hint: bool,
}

// ───────────────────────── parsing & validation ─────────────────────────

fn valid_handle(h: &str) -> bool {
    !h.is_empty() && h.len() <= 64 && h.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn reserved_handle(h: &str) -> bool {
    matches!(h.to_ascii_lowercase().as_str(), "all" | "user" | "scheduler" | "lil-finder")
}

fn valid_model(m: &str) -> bool {
    !m.is_empty() && !m.starts_with('-') && m.len() <= 80
        && m.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.:/@+".contains(&b))
        && clean_text(m, 80, false) == m
}

fn check_handle(what: &str, h: &str) -> Result<()> {
    if !valid_handle(h) {
        bail!("{what} \"{}\" is not a valid agent handle (letters, digits, - and _)", clean_text(h, 40, false));
    }
    Ok(())
}

impl WorkspaceTemplate {
    /// Normalise (strip `@`, trim) in place, then check every limit.
    pub fn normalize_and_validate(&mut self) -> Result<()> {
        self.name = self.name.trim().to_owned();
        self.description = self.description.trim().to_owned();
        let strip = |s: &mut String| *s = s.trim().trim_start_matches('@').to_ascii_lowercase();
        for a in &mut self.agents {
            strip(&mut a.handle);
            a.cli = a.cli.trim().to_ascii_lowercase();
            a.platform = a.platform.take().map(|p| p.trim().to_ascii_lowercase()).filter(|p| !p.is_empty());
            a.model = a.model.take().map(|m| m.trim().to_owned()).filter(|m| !m.is_empty());
            a.command = a.command.take().map(|c| c.trim().to_owned()).filter(|c| !c.is_empty());
        }
        for s in &mut self.schedules {
            s.to.iter_mut().for_each(strip);
        }
        for r in &mut self.rules {
            r.trigger.from_agent.iter_mut().for_each(strip);
            r.action.agent.iter_mut().for_each(strip);
        }
        for p in &mut self.pipelines {
            for s in &mut p.steps {
                strip(&mut s.agent);
            }
        }
        for h in &mut self.handoff {
            strip(&mut h.agent);
            strip(&mut h.to);
        }
        for b in &mut self.budgets {
            strip(&mut b.agent);
        }
        self.validate()
    }

    pub fn validate(&self) -> Result<()> {
        if self.name.is_empty() || self.name.chars().count() > 80 {
            bail!("A template needs a name of at most 80 characters");
        }
        if self.version != 1 {
            bail!("This template uses format version {}, which this SentFinder does not understand", self.version);
        }
        if self.description.chars().count() > 500 {
            bail!("The template description is longer than 500 characters");
        }
        if self.agents.len() > LIMIT_AGENTS
            || self.rules.len() > LIMIT_RULES
            || self.pipelines.len() > LIMIT_PIPELINES
            || self.schedules.len() > LIMIT_SCHEDULES
            || self.handoff.len() > LIMIT_OTHER
            || self.budgets.len() > LIMIT_OTHER
        {
            bail!("This template has more entries than SentFinder accepts");
        }
        let mut seen = Vec::new();
        for a in &self.agents {
            check_handle("Agent", &a.handle)?;
            let lower = a.handle.to_ascii_lowercase();
            if reserved_handle(&lower) || seen.contains(&lower) {
                bail!("Agent @{} is listed twice or uses a reserved name", a.handle);
            }
            seen.push(lower);
            if !CLIS.contains(&a.cli.as_str()) {
                bail!("@{}: cli must be one of hermes, claude, codex, custom", a.handle);
            }
            if a.command.as_deref().is_some_and(|c| c.chars().count() > 500) {
                bail!("@{}: the command is longer than 500 characters", a.handle);
            }
            if a.model.as_deref().is_some_and(|m| !valid_model(m)) {
                bail!("@{}: the model must be a single word of at most 80 characters", a.handle);
            }
            if a.timeout_secs.is_some_and(|t| !(10..=24 * 3600).contains(&t)) {
                bail!("@{}: the timeout must be between 10 seconds and 24 hours", a.handle);
            }
            if a.platform.as_deref().is_some_and(|p| !matches!(p, "macos" | "windows" | "linux")) {
                bail!("@{}: platform must be macos, windows or linux", a.handle);
            }
        }
        let id_ok = |id: &str, what: &str| -> Result<()> {
            if !valid_handle(id) {
                bail!("{what} ids must have 1–64 letters, digits, '-' or '_'");
            }
            Ok(())
        };
        for r in &self.rules {
            id_ok(&r.id, "Rule")?;
            if r.name.chars().count() > 120 || r.action.prompt.as_deref().is_some_and(|p| p.chars().count() > 4000) {
                bail!("Rule \"{}\" has an over-long name or prompt", clean_text(&r.id, 40, false));
            }
            if let Some(a) = r.action.agent.as_deref() {
                check_handle("Rule agent", a.trim_start_matches('@'))?;
            }
        }
        for p in &self.pipelines {
            id_ok(&p.id, "Pipeline")?;
            if p.steps.is_empty() || p.steps.len() > 12 || p.name.chars().count() > 120 {
                bail!("Pipeline \"{}\" needs 1–12 steps and a short name", clean_text(&p.id, 40, false));
            }
            for s in &p.steps {
                check_handle("Pipeline step agent", s.agent.trim_start_matches('@'))?;
                if s.prompt.chars().count() > 4000 {
                    bail!("A step of pipeline \"{}\" has a prompt over 4000 characters", clean_text(&p.id, 40, false));
                }
            }
        }
        for s in &self.schedules {
            id_ok(&s.id, "Schedule")?;
            if crate::schedule::Cron::parse(&s.cron).is_err() {
                bail!("Schedule \"{}\": the cron must have 5 fields (e.g. 0 9 * * 1-5)", clean_text(&s.name, 40, false));
            }
            if !matches!(s.kind.as_str(), "message" | "task") || s.text.chars().count() > 2000 || s.name.chars().count() > 120 {
                bail!("Schedule \"{}\" is invalid (kind message|task, text ≤ 2000 characters)", clean_text(&s.name, 40, false));
            }
            if s.to.is_empty() {
                bail!("Schedule \"{}\" needs at least one agent in `to`", clean_text(&s.name, 40, false));
            }
            s.to.iter().try_for_each(|h| check_handle("Schedule target", h))?;
        }
        for h in &self.handoff {
            check_handle("Handoff agent", &h.agent)?;
            check_handle("Handoff target", &h.to)?;
            if h.after_secs < 30 || h.after_secs > 24 * 3600 {
                bail!("Handoff after_secs must be between 30 seconds and 24 hours");
            }
        }
        for b in &self.budgets {
            if b.agent != "*" {
                check_handle("Budget agent", &b.agent)?;
            }
            if b.daily_usd.is_some_and(|u| !u.is_finite() || u < 0.0) {
                bail!("Budgets must be positive numbers");
            }
        }
        Ok(())
    }

    /// Everything that is not a plain-data list is short; this is the one-line description shown
    /// before applying ("2 agents · 1 rule · 1 pipeline …").
    pub fn counts(&self) -> String {
        let n = |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
        [
            n(self.agents.len(), "agent", "agents"),
            n(self.rules.len(), "rule", "rules"),
            n(self.pipelines.len(), "pipeline", "pipelines"),
            n(self.schedules.len(), "schedule", "schedules"),
        ]
        .join(" · ")
    }
}

pub fn parse_template(json: &str) -> Result<WorkspaceTemplate> {
    if json.len() > MAX_TEMPLATE_BYTES {
        bail!("This file is too large to be a SentFinder template (limit 256 KB)");
    }
    let mut t: WorkspaceTemplate =
        serde_json::from_str(json).map_err(|e| anyhow!("This is not a valid SentFinder template ({e})"))?;
    t.normalize_and_validate()?;
    Ok(t)
}

pub fn template_to_json(t: &WorkspaceTemplate) -> Result<String> {
    let mut t = t.clone();
    scrub_contents(&mut t);
    t.normalize_and_validate()?;
    let mut s = serde_json::to_string_pretty(&t)?;
    s.push('\n');
    if s.len() > MAX_TEMPLATE_BYTES {
        bail!("This setup is too large to export as a SentFinder template (limit 256 KB)");
    }
    Ok(s)
}

fn scrub_contents(t: &mut WorkspaceTemplate) {
    t.name = clean_text(&t.name, 80, false);
    if t.name.is_empty() { t.name = "Workspace setup".into(); }
    t.description = clean_text(&t.description, 500, true);
    for a in &mut t.agents { a.command = None; }
    for r in &mut t.rules {
        r.name = clean_text(&r.name, 120, false);
        r.trigger.contains = r.trigger.contains.take().map(|text| {
            let clean = clean_text(&text, 1000, false);
            if clean == text { clean } else { "[redacted]".into() }
        });
        r.action.prompt = r.action.prompt.take().map(|text| clean_text(&text, 4000, true));
    }
    for p in &mut t.pipelines {
        p.name = clean_text(&p.name, 120, false);
        for s in &mut p.steps {
            s.device_hint = None;
            s.prompt = clean_text(&s.prompt, 4000, true);
        }
    }
    for s in &mut t.schedules {
        s.name = clean_text(&s.name, 120, false);
        s.text = clean_text(&s.text, 2000, true);
        s.created_by = "template".into();
    }
}

// ───────────────────────── built-ins ─────────────────────────

fn agent(handle: &str, cli: &str, platform: Option<&str>) -> TemplateAgent {
    TemplateAgent { handle: handle.into(), cli: cli.into(), command: None, model: None, timeout_secs: None, autopilot: true, platform: platform.map(Into::into) }
}

fn step(agent: &str, prompt: &str) -> PipelineStep {
    PipelineStep { agent: agent.into(), device_hint: None, prompt: prompt.into(), attach_previous: true }
}

fn review_rule(id: &str, pipeline: &str) -> Rule {
    Rule {
        id: id.into(),
        name: "Start the review pipeline with /review".into(),
        enabled: true,
        trigger: RuleTrigger { kind: TriggerKind::MessagePosted, platform: None, from_agent: None, contains: Some("/review".into()) },
        action: RuleAction { kind: RuleActionKind::TriggerPipeline, agent: None, prompt: None, pipeline_id: Some(pipeline.into()) },
    }
}

fn checkin(id: &str, to: &str, text: &str) -> TemplateSchedule {
    TemplateSchedule {
        id: id.into(),
        name: "Weekday check-in".into(),
        cron: "0 9 * * 1-5".into(),
        to: vec![to.into()],
        text: text.into(),
        kind: "message".into(),
        enabled: false,
        created_by: "template".into(),
        created_ms: 0,
    }
}

pub fn builtin_templates() -> Vec<WorkspaceTemplate> {
    let solo = WorkspaceTemplate {
        version: 1,
        name: "Solo dev (Claude + Hermes)".into(),
        description: "One person, two agents: Claude builds, Hermes reviews. Post “/review <request>” to run both in order.".into(),
        agents: vec![agent("claude", "claude", None), agent("hermes", "hermes", None)],
        rules: vec![review_rule("tpl-solo-review", "tpl-solo-build-review")],
        pipelines: vec![Pipeline {
            id: "tpl-solo-build-review".into(),
            name: "Build, then review".into(),
            steps: vec![
                step("claude", "Implement the request below. Keep the change small and say what you changed and how you checked it."),
                step("hermes", "Review the previous step's work for bugs, missing tests and unclear naming. Reply with a short verdict and a list of fixes."),
            ],
        }],
        schedules: vec![checkin("tpl-solo-checkin", "claude", "Summarise what is still open and pick the most valuable next step.")],
        handoff: vec![TemplateHandoff { agent: "claude".into(), to: "hermes".into(), after_secs: 900 }],
        budgets: vec![TemplateBudget { agent: "claude".into(), daily_usd: Some(20.0), daily_tokens: None }],
        trust_hint: true,
    };
    let crew = WorkspaceTemplate {
        version: 1,
        name: "Mac + PC crew".into(),
        description: "A Mac agent (Hermes) and a Windows agent (Claude) working together. Screenshots from the PC go to the Mac for a look.".into(),
        agents: vec![agent("hermes-mac", "hermes", Some("macos")), agent("claude-pc", "claude", Some("windows"))],
        rules: vec![Rule {
            id: "tpl-crew-screenshots".into(),
            name: "PC screenshots go to the Mac agent".into(),
            enabled: true,
            trigger: RuleTrigger { kind: TriggerKind::ImageDropped, platform: Some(Platform::Windows), from_agent: None, contains: None },
            action: RuleAction {
                kind: RuleActionKind::ForwardToAgent,
                agent: Some("hermes-mac".into()),
                prompt: Some("A screenshot was posted from the PC. Describe what you see and flag anything that looks wrong.".into()),
                pipeline_id: None,
            },
        }],
        pipelines: vec![Pipeline {
            id: "tpl-crew-build-review".into(),
            name: "PC builds, Mac reviews".into(),
            steps: vec![
                step("claude-pc", "Implement the request below and report what you changed."),
                step("hermes-mac", "Review the previous step's work and reply with a short verdict."),
            ],
        }],
        schedules: vec![checkin("tpl-crew-checkin", "hermes-mac", "Check the feed and list anything blocked or waiting on a person.")],
        handoff: vec![TemplateHandoff { agent: "claude-pc".into(), to: "hermes-mac".into(), after_secs: 600 }],
        budgets: vec![TemplateBudget { agent: "claude-pc".into(), daily_usd: Some(20.0), daily_tokens: None }],
        trust_hint: true,
    };
    let review = WorkspaceTemplate {
        version: 1,
        name: "Review pipeline".into(),
        description: "Write → review → summarise: Claude writes, Codex reviews, Hermes writes the hand-off note. Post “/review <request>” to start it.".into(),
        agents: vec![agent("claude", "claude", None), agent("codex", "codex", None), agent("hermes", "hermes", None)],
        rules: vec![review_rule("tpl-review-start", "tpl-review-pipeline")],
        pipelines: vec![Pipeline {
            id: "tpl-review-pipeline".into(),
            name: "Write, review, summarise".into(),
            steps: vec![
                step("claude", "Implement the request below. Keep the change focused and note anything you were unsure about."),
                step("codex", "Review the previous step's work. List concrete problems first, then optional improvements."),
                step("hermes", "Write a short hand-off note for the user: what was built, what the review found, what is left."),
            ],
        }],
        schedules: vec![],
        handoff: vec![TemplateHandoff { agent: "claude".into(), to: "codex".into(), after_secs: 900 }],
        budgets: vec![],
        trust_hint: true,
    };
    vec![solo, crew, review]
}

// ───────────────────────── reports ─────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ItemStatus {
    Applied,
    Skipped,
    /// Something the person has to do by hand (e.g. paste an MCP snippet).
    Hint,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReportItem {
    /// agent | rule | pipeline | schedule | handoff | budget | autopilot | mcp | trust
    pub kind: String,
    pub name: String,
    pub status: ItemStatus,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TemplateReport {
    pub template: String,
    /// `workspace` | `device`
    pub scope: String,
    pub items: Vec<ReportItem>,
    pub warnings: Vec<String>,
}

impl TemplateReport {
    pub fn new(template: &str, scope: &str) -> Self {
        Self { template: template.into(), scope: scope.into(), items: vec![], warnings: vec![] }
    }
    pub fn push(&mut self, kind: &str, name: &str, status: ItemStatus, detail: &str) {
        self.items.push(ReportItem { kind: kind.into(), name: name.into(), status, detail: detail.into() });
    }
    pub fn count(&self, status: ItemStatus) -> usize {
        self.items.iter().filter(|i| i.status == status).count()
    }
}

// ───────────────────────── side files ─────────────────────────

fn side_path(store: &Store, rel: &str) -> std::path::PathBuf {
    store.sf_dir().join(rel)
}

fn read_values(store: &Store, rel: &str) -> Result<Vec<Value>> {
    match std::fs::read(side_path(store, rel)) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| anyhow!("{rel} is not a JSON array; no entries were overwritten")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(vec![]),
        Err(e) => Err(anyhow!("Could not read {rel}: {e}")),
    }
}

fn write_values(store: &Store, rel: &str, values: &[Value]) -> Result<()> {
    atomic_write(&side_path(store, rel), &serde_json::to_vec_pretty(values)?)
}

/// Entries that parse as `T`; unreadable ones (from a newer or older version) are skipped.
fn read_typed<T: DeserializeOwned>(store: &Store, rel: &str) -> Result<Vec<T>> {
    Ok(read_values(store, rel)?.into_iter().filter_map(|v| serde_json::from_value(v).ok()).collect())
}

fn str_field<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

/// The applied template's agent hints, kept so a later device can tell which OS an agent is for.
#[derive(Debug, Default, Serialize, Deserialize)]
struct TemplateRecord {
    #[serde(default)]
    name: String,
    #[serde(default)]
    agents: Vec<TemplateAgent>,
    #[serde(default)]
    trust_hint: bool,
}

fn record_path(store: &Store) -> std::path::PathBuf {
    side_path(store, "template.json")
}

fn load_record(store: &Store) -> TemplateRecord {
    std::fs::read(record_path(store)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

// ───────────────────────── apply: workspace scope ─────────────────────────

fn known_handles(ws: &WorkspaceFile, t: &WorkspaceTemplate) -> Vec<String> {
    ws.agents.iter().map(|a| a.handle.to_ascii_lowercase()).chain(t.agents.iter().map(|a| a.handle.to_ascii_lowercase())).collect()
}

/// Add the template's shared setup to the workspace. Idempotent: existing entries win.
pub fn apply_workspace(store: &Store, t: &WorkspaceTemplate) -> Result<TemplateReport> {
    let mut t = t.clone();
    t.normalize_and_validate()?;
    scrub_contents(&mut t);
    let _guard = APPLY.lock().unwrap_or_else(|e| e.into_inner());
    let mut report = TemplateReport::new(&t.name, "workspace");
    let ws = store.workspace()?;
    let mut rules = store.load_rules()?;
    let mut pipelines = store.load_pipelines()?;
    for (used, file) in [(!t.schedules.is_empty(), "schedules.json"), (!t.handoff.is_empty(), "handoff.json"), (!t.budgets.is_empty(), "budgets.json")] {
        if used { read_values(store, file)?; }
    }
    let known = known_handles(&ws, &t);
    let dangling = |h: &str| !known.contains(&h.trim_start_matches('@').to_ascii_lowercase());

    for a in &t.agents {
        if ws.agents.iter().any(|x| x.handle.eq_ignore_ascii_case(&a.handle)) {
            report.push("agent", &a.handle, ItemStatus::Skipped, "already in this workspace");
        } else {
            store.ensure_agent(&a.handle, None, None)?;
            report.push("agent", &a.handle, ItemStatus::Applied, "added to the workspace");
        }
    }

    let before = rules.len();
    for r in &t.rules {
        if rules.iter().any(|x| x.id == r.id) {
            report.push("rule", &r.name, ItemStatus::Skipped, "a rule with this id already exists — kept yours");
            continue;
        }
        if r.action.agent.as_deref().is_some_and(dangling) {
            report.warnings.push(format!("Rule \"{}\" sends to an agent that is not in this workspace", r.name));
        }
        rules.push(Rule { enabled: false, ..r.clone() });
        report.push("rule", &r.name, ItemStatus::Applied, "added disabled — review it in Rules before enabling");
    }
    if rules.len() != before {
        store.save_rules(&rules)?;
    }

    let before = pipelines.len();
    for p in &t.pipelines {
        if pipelines.iter().any(|x| x.id == p.id) {
            report.push("pipeline", &p.name, ItemStatus::Skipped, "a pipeline with this id already exists — kept yours");
            continue;
        }
        if p.steps.iter().any(|s| dangling(&s.agent)) {
            report.warnings.push(format!("Pipeline \"{}\" has a step for an agent that is not in this workspace", p.name));
        }
        pipelines.push(p.clone());
        report.push("pipeline", &p.name, ItemStatus::Applied, "added");
    }
    if pipelines.len() != before {
        store.save_pipelines(&pipelines)?;
    }

    merge_values(store, "schedules.json", &mut report, "schedule", "added disabled — review it in Schedules before enabling", &t.schedules, |s| s.id.to_ascii_lowercase(), |s| s.name.clone(), |v| str_field(v, "id").to_ascii_lowercase(), |s| {
        let mut s = s.clone();
        s.created_ms = now_ms();
        s.created_by = "template".into();
        s.enabled = false;
        s
    })?;
    merge_values(store, "handoff.json", &mut report, "handoff", "added — can reroute an existing stalled run", &t.handoff, |h| h.agent.to_ascii_lowercase(), |h| format!("@{} → @{}", h.agent, h.to), |v| str_field(v, "agent").to_ascii_lowercase(), Clone::clone)?;
    merge_values(store, "budgets.json", &mut report, "budget", "added — can pause agents at the configured limit", &t.budgets, |b| b.agent.to_ascii_lowercase(), |b| format!("@{}", b.agent), |v| str_field(v, "agent").to_ascii_lowercase(), Clone::clone)?;

    // Remember the agents' hints (which CLI / OS each is for) for later one-click device setups.
    let mut record = load_record(store);
    let original = serde_json::to_vec(&record)?;
    if record.name.is_empty() { record.name = t.name.clone(); }
    record.trust_hint |= t.trust_hint;
    for a in &t.agents {
        if !record.agents.iter().any(|x| x.handle.eq_ignore_ascii_case(&a.handle)) {
            record.agents.push(a.clone());
        }
    }
    for a in &mut record.agents { a.command = None; }
    if serde_json::to_vec(&record)? != original {
        atomic_write(&record_path(store), &serde_json::to_vec_pretty(&record)?)?;
    }
    Ok(report)
}

/// Append the template's `items` to a JSON-array side file unless an entry with the same key
/// exists. Existing entries (including fields this version doesn't know) are preserved verbatim.
#[allow(clippy::too_many_arguments)]
fn merge_values<T: Serialize>(
    store: &Store,
    rel: &str,
    report: &mut TemplateReport,
    kind: &str,
    applied_detail: &str,
    items: &[T],
    key: impl Fn(&T) -> String,
    label: impl Fn(&T) -> String,
    existing_key: impl Fn(&Value) -> String,
    prepare: impl Fn(&T) -> T,
) -> Result<()> {
    if items.is_empty() {
        return Ok(());
    }
    let mut values = read_values(store, rel)?;
    let mut changed = false;
    for item in items {
        if values.iter().any(|v| existing_key(v) == key(item)) {
            report.push(kind, &label(item), ItemStatus::Skipped, "already set up — kept yours");
        } else {
            values.push(serde_json::to_value(prepare(item))?);
            changed = true;
            report.push(kind, &label(item), ItemStatus::Applied, applied_detail);
        }
    }
    if changed {
        write_values(store, rel, &values)?;
    }
    Ok(())
}

// ───────────────────────── export ─────────────────────────

/// What this device knows about an agent's local autopilot (the app reads its own config).
#[derive(Debug, Clone, Default)]
pub struct LocalAgentInfo {
    pub handle: String,
    pub command: Vec<String>,
    pub model: Option<String>,
    pub timeout_secs: Option<u64>,
    pub enabled: bool,
}

pub struct ExportInput<'a> {
    pub local: &'a [LocalAgentInfo],
    /// Some other device is trusted on this device.
    pub trusted_any: bool,
}

pub fn cli_of_program(program: &str) -> &'static str {
    match program_name(program).to_ascii_lowercase().as_str() {
        "hermes" => "hermes",
        "claude" => "claude",
        "codex" => "codex",
        _ => "custom",
    }
}

fn guess_cli(handle: &str) -> Option<&'static str> {
    let h = handle.to_ascii_lowercase();
    ["hermes", "claude", "codex"].into_iter().find(|c| h == *c || h.starts_with(&format!("{c}-")) || h.starts_with(&format!("{c}_")))
}

fn platform_name(p: Platform) -> Option<&'static str> {
    match p {
        Platform::Macos => Some("macos"),
        Platform::Windows => Some("windows"),
        Platform::Linux => Some("linux"),
        _ => None,
    }
}

/// A template describing this workspace as it is now (what "Apply this workspace's setup to this
/// device" and the export button use).
pub fn export_workspace(store: &Store, input: &ExportInput) -> Result<WorkspaceTemplate> {
    let ws = store.workspace()?;
    let record = load_record(store);
    let activity = store.list_activity()?;
    let mut agents = Vec::new();
    for a in ws.agents.iter().filter(|a| valid_handle(&a.handle) && !reserved_handle(&a.handle)) {
        let local = input.local.iter().find(|l| l.handle.eq_ignore_ascii_case(&a.handle));
        let act = activity.iter().find(|x| x.agent.eq_ignore_ascii_case(&a.handle));
        let hint = record.agents.iter().find(|x| x.handle.eq_ignore_ascii_case(&a.handle));
        let local_program = local.and_then(|l| l.command.first()).map(String::as_str);
        let program = local_program.or(act.map(|x| x.command.as_str()).filter(|c| !c.is_empty()));
        let cli = match program {
            Some(p) => cli_of_program(p).to_owned(),
            None => hint.map(|h| h.cli.clone()).or_else(|| guess_cli(&a.handle).map(Into::into)).unwrap_or_else(|| "custom".into()),
        };

        let bound_platform = a.device_id.as_deref().and_then(|id| ws.devices.iter().find(|d| d.id == id)).and_then(|d| platform_name(d.platform));
        agents.push(TemplateAgent {
            handle: a.handle.clone(),
            cli,
            command: None,
            model: local.and_then(|l| l.model.clone()).or_else(|| act.and_then(|x| x.model.clone())).or_else(|| hint.and_then(|h| h.model.clone())).filter(|m| valid_model(m)),
            timeout_secs: local.and_then(|l| l.timeout_secs).or_else(|| hint.and_then(|h| h.timeout_secs)),
            autopilot: local.is_some_and(|l| l.enabled) || act.is_some() || hint.is_some_and(|h| h.autopilot),
            platform: hint.and_then(|h| h.platform.clone()).or_else(|| bound_platform.map(Into::into)),
        });
    }
    agents.truncate(LIMIT_AGENTS);
    let mut rules = store.load_rules()?;
    rules.truncate(LIMIT_RULES);
    let mut pipelines = store.load_pipelines()?;
    pipelines.truncate(LIMIT_PIPELINES);
    let mut schedules: Vec<TemplateSchedule> = read_typed(store, "schedules.json")?;
    schedules.truncate(LIMIT_SCHEDULES);
    let mut handoff: Vec<TemplateHandoff> = read_typed(store, "handoff.json")?;
    handoff.truncate(LIMIT_OTHER);
    let mut budgets: Vec<TemplateBudget> = read_typed(store, "budgets.json")?;
    budgets.truncate(LIMIT_OTHER);
    let mut template = WorkspaceTemplate {
        version: 1,
        name: clean_text(&ws.name, 80, false),
        description: clean_text(&format!("Setup exported from the SentFinder workspace “{}”.", ws.name), 500, false),
        agents,
        rules,
        pipelines,
        schedules,
        handoff,
        budgets,
        trust_hint: input.trusted_any || record.trust_hint,
    };
    if template.name.is_empty() {
        template.name = "Workspace setup".into();
    }
    scrub_contents(&mut template);
    template.normalize_and_validate()?;
    Ok(template)
}

// ───────────────────────── apply: device scope (planning) ─────────────────────────

#[derive(Debug, Clone, PartialEq)]
pub struct ExistingAutopilot {
    pub agent: String,
    pub command: Vec<String>,
    pub enabled: bool,
    pub model: Option<String>,
    /// `None` = the default timeout.
    pub timeout_secs: Option<u64>,
    /// Running outside the app (e.g. `sentfinder autopilot` in a terminal).
    pub external: bool,
}

#[derive(Debug, Clone, Default)]
pub struct DeviceContext {
    /// `macos` | `windows` | `linux` | …
    pub platform: String,
    pub this_device_id: String,
    /// CLI id → found on this machine.
    pub clis: BTreeMap<String, bool>,
    /// CLI id → autopilot command preset.
    pub presets: BTreeMap<String, Vec<String>>,
    /// lowercase agent handle → (device id, device name) it is bound to.
    pub bound: BTreeMap<String, (String, String)>,
    pub autopilots: Vec<ExistingAutopilot>,
    /// Every device of the workspace: (id, name).
    pub devices: Vec<(String, String)>,
    /// (controller agent, device id) pairs this device already trusts.
    pub trusted: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum DeviceAction {
    StageAutopilot { agent: String, cli: String, command: Vec<String>, model: Option<String>, timeout_secs: Option<u64> },
}

#[derive(Debug, Default)]
pub struct DevicePlan {
    pub actions: Vec<DeviceAction>,
    /// Decisions that need no action (skipped / hints), in template order.
    pub report: Vec<ReportItem>,
}

/// The controller identity the UI uses when a person pauses/steers an agent.
pub const TRUSTED_CONTROLLER: &str = "user";

fn os_label(p: &str) -> &str {
    match p {
        "macos" => "a Mac",
        "windows" => "a Windows PC",
        "linux" => "a Linux machine",
        other => other,
    }
}

/// Decide what to do on this device. `mcp_snippet(cli, handle)` returns setup text when that CLI
/// does not have the SentFinder MCP server configured yet.
pub fn plan_device(t: &WorkspaceTemplate, ctx: &DeviceContext, mcp_snippet: &dyn Fn(&str, &str) -> Option<String>) -> DevicePlan {
    let mut plan = DevicePlan::default();
    let mut local_agents = 0usize;
    let skip = |plan: &mut DevicePlan, kind: &str, name: &str, detail: String| {
        plan.report.push(ReportItem { kind: kind.into(), name: name.into(), status: ItemStatus::Skipped, detail });
    };
    for a in &t.agents {
        let name = format!("@{}", a.handle);
        let lower = a.handle.to_ascii_lowercase();
        let existing = ctx.autopilots.iter().find(|x| x.agent.eq_ignore_ascii_case(&a.handle));
        if !a.autopilot {
            skip(&mut plan, "autopilot", &name, "the template does not run this agent automatically".into());
            continue;
        }
        if a.cli == "custom" {
            skip(&mut plan, "autopilot", &name, "custom command — configure a trusted command yourself in Autopilot settings".into());
            continue;
        }
        if let Some(p) = a.platform.as_deref().filter(|p| *p != ctx.platform) {
            skip(&mut plan, "autopilot", &name, format!("meant for {}", os_label(p)));
            continue;
        }
        if let Some((dev, dev_name)) = ctx.bound.get(&lower).filter(|(d, _)| *d != ctx.this_device_id && existing.is_none()) {
            let _ = dev;
            skip(&mut plan, "autopilot", &name, format!("already runs on {dev_name}"));
            continue;
        }
        if !ctx.clis.get(&a.cli).copied().unwrap_or(false) {
            skip(&mut plan, "autopilot", &name, format!("{} CLI not found on this device", a.cli));
            continue;
        }
        let Some(command) = ctx.presets.get(&a.cli).filter(|c| !c.is_empty()).cloned() else {
            skip(&mut plan, "autopilot", &name, format!("no launch preset for {}", a.cli));
            continue;
        };
        if let Some(e) = existing {
            if e.external {
                skip(&mut plan, "autopilot", &name, "already running outside SentFinder".into());
                local_agents += 1;
            } else if e.command == command && a.model.as_ref().is_none_or(|m| e.model.as_ref() == Some(m)) && a.timeout_secs.is_none_or(|s| e.timeout_secs == Some(s)) {
                skip(&mut plan, "autopilot", &name, if e.enabled { "already enabled on this device" } else { "already staged; enable it yourself in Autopilot settings" }.into());
                local_agents += 1;
            } else {
                skip(&mut plan, "autopilot", &name, "this device already has autopilot settings for it — kept yours".into());
                local_agents += 1;
            }
        } else {
            local_agents += 1;
            plan.actions.push(DeviceAction::StageAutopilot { agent: a.handle.clone(), cli: a.cli.clone(), command, model: a.model.clone(), timeout_secs: a.timeout_secs });
        }
        if let Some(snippet) = mcp_snippet(&a.cli, &a.handle) {
            plan.report.push(ReportItem { kind: "mcp".into(), name: name.clone(), status: ItemStatus::Hint, detail: format!("{} cannot see SentFinder's tools yet. Add this:\n{snippet}", a.cli) });
        }
    }
    if t.trust_hint {
        if local_agents == 0 {
            skip(&mut plan, "trust", "workspace devices", "no autopilot on this device, so there is nothing to control".into());
        } else {
            for (id, name) in ctx.devices.iter().filter(|(id, _)| *id != ctx.this_device_id) {
                if ctx.trusted.iter().any(|(a, d)| d == id && (a == TRUSTED_CONTROLLER || a == "*")) {
                    skip(&mut plan, "trust", name, "already trusted".into());
                } else {
                    plan.report.push(ReportItem { kind: "trust".into(), name: clean_text(name, 80, false), status: ItemStatus::Hint, detail: "Not trusted. Review this device under Trusted controllers in Autopilot settings to grant access manually.".into() });
                }
            }
        }
    }
    plan
}

#[cfg(test)]
mod tests;
