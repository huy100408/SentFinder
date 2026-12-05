//! Signed remote controls for autopilots: pause, resume, stop the current run.
//!
//! A control is a small JSON file `.sentfinder/control/<target>/<id>.json` (synced like any other
//! workspace file) signed with the issuing device's key. The target device only acts on it when
//! the signature is valid, the request is for this workspace and agent, is fresh, was not seen
//! before, and the issuer is trusted (same machine, or listed in the local, never-synced
//! `.sentfinder/local/trust.json`). A control grants no permission: it can only pause, resume or
//! stop the autopilot's current run.

use anyhow::{Context, Result, bail};
use sentfinder_core::activity::clean_text;
use sentfinder_core::usage::{self, HandoffRule};
use sentfinder_core::{FeedEvent, FeedKind, Store, atomic_write, now_ms};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// A request is valid for this long after it was issued.
pub const CONTROL_TTL_MS: i64 = 10 * 60 * 1000;
/// Allowed clock skew between the issuing and the receiving device.
pub const CLOCK_SKEW_MS: i64 = 2 * 60 * 1000;
/// Processed request ids remembered per agent.
pub const PROCESSED_CAP: usize = 500;
/// Max characters of a request's reason.
pub const REASON_MAX: usize = 300;

const SIGN_PREFIX: &str = "sentfinder-control-v1\n";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlAction {
    Pause,
    Resume,
    StopRun,
    /// v0.4.0: add a note to what a (running or idle) agent is doing. Needs no trust.
    Steer,
    /// v0.4.0: stop the current run and hand its task to another agent. Needs trust.
    Handoff,
}

impl ControlAction {
    pub fn as_str(self) -> &'static str {
        match self {
            ControlAction::Pause => "pause",
            ControlAction::Resume => "resume",
            ControlAction::StopRun => "stop_run",
            ControlAction::Steer => "steer",
            ControlAction::Handoff => "handoff",
        }
    }

    /// Accepts `pause`, `resume`, `stop_run` (and `stop-run`, `stop`), `steer`, `handoff`.
    pub fn parse(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "pause" => Ok(ControlAction::Pause),
            "resume" => Ok(ControlAction::Resume),
            "stop_run" | "stop" => Ok(ControlAction::StopRun),
            "steer" => Ok(ControlAction::Steer),
            "handoff" | "hand_off" => Ok(ControlAction::Handoff),
            other => bail!("unknown control action {other:?} (expected pause, resume, stop_run, steer or handoff)"),
        }
    }

    fn verb(self) -> &'static str {
        match self {
            ControlAction::Pause => "pause",
            ControlAction::Resume => "resume",
            ControlAction::StopRun => "stop its current run",
            ControlAction::Steer => "take a steering note",
            ControlAction::Handoff => "hand off its current task",
        }
    }
}

/// Max characters of a steering note.
pub const STEER_MAX: usize = 2000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ControlRequest {
    pub id: String,
    pub workspace_id: String,
    /// Normalized handle of the agent being controlled.
    pub target: String,
    pub action: ControlAction,
    /// Handle of the agent (or `user`) that asked.
    pub from_agent: String,
    /// Device id (ed25519 public key) that signed the request.
    pub from_device: String,
    pub reason: String,
    pub issued_ms: i64,
    pub expires_ms: i64,
    /// Hex ed25519 signature over [`signing_bytes`].
    pub sig: String,
    /// Steering note (only for [`ControlAction::Steer`]; signed only for that action).
    #[serde(default)]
    pub text: String,
    /// Agent that receives the handed-off task (only for [`ControlAction::Handoff`]; signed
    /// only for that action).
    #[serde(default)]
    pub to: String,
}

pub fn norm(h: &str) -> String {
    h.trim().trim_start_matches('@').to_ascii_lowercase()
}

/// The exact bytes that are signed. The steering text / handoff target are appended only for
/// their own action, so requests written by 0.3.x verify unchanged.
pub fn signing_bytes(r: &ControlRequest) -> Vec<u8> {
    let mut fields: Vec<&str> = vec![
        r.id.as_str(),
        &r.workspace_id,
        &r.target,
        r.action.as_str(),
        &r.from_agent,
        &r.from_device,
        &r.reason,
    ];
    let (issued, expires) = (r.issued_ms.to_string(), r.expires_ms.to_string());
    fields.push(&issued);
    fields.push(&expires);
    match r.action {
        ControlAction::Steer => fields.push(&r.text),
        ControlAction::Handoff => fields.push(&r.to),
        _ => {}
    }
    format!("{SIGN_PREFIX}{}", fields.join("\n")).into_bytes()
}

fn local_dir(root: &Path) -> PathBuf {
    root.join(".sentfinder").join("local")
}

pub fn control_dir(root: &Path, target: &str) -> PathBuf {
    root.join(".sentfinder").join("control").join(norm(target))
}

pub(crate) fn valid_handle(h: &str) -> bool {
    !h.is_empty()
        && h.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        && !h.starts_with('.')
}

/// Build and sign a request (nothing is written).
pub fn build_request(
    root: &Path,
    workspace_id: &str,
    target: &str,
    action: ControlAction,
    from_agent: &str,
    reason: &str,
    now: i64,
) -> Result<ControlRequest> {
    build_request_ext(root, workspace_id, target, action, from_agent, reason, "", "", now)
}

/// [`build_request`] with the steering `text` (for [`ControlAction::Steer`]) or the handoff
/// target `to` (for [`ControlAction::Handoff`]).
#[allow(clippy::too_many_arguments)]
pub fn build_request_ext(
    root: &Path,
    workspace_id: &str,
    target: &str,
    action: ControlAction,
    from_agent: &str,
    reason: &str,
    text: &str,
    to: &str,
    now: i64,
) -> Result<ControlRequest> {
    let target = norm(target);
    let from_agent = norm(from_agent);
    if !valid_handle(&target) {
        bail!("agent handle must be letters, digits, '-' or '_' (got {target:?})");
    }
    if from_agent.is_empty() || from_agent.contains('\n') {
        bail!("who is asking? (empty or invalid from_agent)");
    }
    let (text, to) = match action {
        ControlAction::Steer => {
            let t = clean_text(text, STEER_MAX, true);
            if t.is_empty() {
                bail!("a steering note needs some text");
            }
            (t, String::new())
        }
        ControlAction::Handoff => {
            let to = norm(to);
            if !valid_handle(&to) {
                bail!("hand off to which agent? (got {to:?})");
            }
            if to == target {
                bail!("an agent cannot hand its task off to itself");
            }
            (String::new(), to)
        }
        _ => (String::new(), String::new()),
    };
    let mut req = ControlRequest {
        id: format!("c-{}", uuid::Uuid::new_v4().simple()),
        workspace_id: workspace_id.to_string(),
        target,
        action,
        from_agent,
        from_device: String::new(),
        reason: clean_text(reason, REASON_MAX, false),
        issued_ms: now,
        expires_ms: now + CONTROL_TTL_MS,
        sig: String::new(),
        text,
        to,
    };
    // The device id is part of the signed bytes, so learn it before signing.
    req.from_device = sentfinder_net::local_device_id(root)?;
    let (device, sig) = sentfinder_net::sign_with_device_key(root, &signing_bytes(&req))?;
    debug_assert_eq!(device, req.from_device);
    req.sig = sig;
    Ok(req)
}

/// Write a signed control request for `target` and announce it in the feed (System line).
pub fn issue(
    root: &Path,
    target: &str,
    action: ControlAction,
    from_agent: &str,
    reason: &str,
) -> Result<ControlRequest> {
    issue_ext(root, target, action, from_agent, reason, "", "")
}

/// [`issue`] with a steering `text` or handoff target `to`. Steering requests add no line of
/// their own: the target's autopilot announces `🧭 @x steered @me: …` when it applies the note.
pub fn issue_ext(
    root: &Path,
    target: &str,
    action: ControlAction,
    from_agent: &str,
    reason: &str,
    text: &str,
    to: &str,
) -> Result<ControlRequest> {
    let store = Store::open(root)
        .with_context(|| format!("{} is not a SentFinder workspace", root.display()))?;
    let ws = store.workspace()?;
    let req = build_request_ext(root, &ws.id, target, action, from_agent, reason, text, to, now_ms())?;
    let path = control_dir(root, &req.target).join(format!("{}.json", req.id));
    atomic_write(&path, &serde_json::to_vec_pretty(&req)?)?;
    if action == ControlAction::Steer {
        return Ok(req);
    }
    let who = if req.from_agent == "user" {
        "You".to_string()
    } else {
        format!("@{}", req.from_agent)
    };
    let icon = match action {
        ControlAction::Pause => "⏸",
        ControlAction::Resume => "▶️",
        ControlAction::StopRun => "⏹",
        ControlAction::Handoff => "🤝",
        ControlAction::Steer => "🧭",
    };
    let mut text = if action == ControlAction::Handoff {
        format!("{icon} {who} asked @{} to hand off its current task to @{}", req.target, req.to)
    } else {
        format!("{icon} {who} asked @{} to {}", req.target, action.verb())
    };
    if !req.reason.is_empty() {
        text.push_str(&format!(": {}", req.reason));
    }
    post_system(
        &store,
        &req.from_agent,
        &req.from_device,
        &text,
        vec![req.target.clone()],
        None,
    )?;
    Ok(req)
}

/// Append a `System` feed event (never wakes an agent).
pub fn post_system(
    store: &Store,
    author: &str,
    device_id: &str,
    text: &str,
    to_agents: Vec<String>,
    task_id: Option<String>,
) -> Result<FeedEvent> {
    let ev = FeedEvent {
        id: uuid::Uuid::now_v7().to_string(),
        ts: now_ms(),
        kind: FeedKind::System,
        author: author.to_string(),
        device_id: device_id.to_string(),
        text: clean_text(text, 1000, true),
        mentions: vec![],
        to_agents,
        attachments: vec![],
        task_id,
        approval_id: None,
        pipeline_run_id: None,
        report_path: None,
    };
    store.append_event(ev.clone())?;
    Ok(ev)
}

// ───────────────────────── trust list (local only) ─────────────────────────

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrustEntry {
    /// Agent handle, or `*` for any agent on that device.
    pub agent: String,
    pub device_id: String,
    #[serde(default)]
    pub added_ms: i64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct TrustFile {
    #[serde(default)]
    controllers: Vec<TrustEntry>,
}

pub fn trust_path(root: &Path) -> PathBuf {
    local_dir(root).join("trust.json")
}

pub fn load_trust(root: &Path) -> Vec<TrustEntry> {
    std::fs::read(trust_path(root))
        .ok()
        .and_then(|b| serde_json::from_slice::<TrustFile>(&b).ok())
        .map(|f| f.controllers)
        .unwrap_or_default()
}

fn save_trust(root: &Path, controllers: Vec<TrustEntry>) -> Result<()> {
    atomic_write(
        &trust_path(root),
        &serde_json::to_vec_pretty(&TrustFile { controllers })?,
    )
}

/// Trust (or stop trusting) `agent` on `device_id` to control this device's autopilots.
pub fn set_trusted(root: &Path, agent: &str, device_id: &str, trusted: bool) -> Result<()> {
    let agent = if agent.trim() == "*" {
        "*".to_string()
    } else {
        norm(agent)
    };
    let device_id = device_id.trim().to_string();
    if agent.is_empty() || device_id.is_empty() {
        bail!("agent and device id are required");
    }
    let mut list = load_trust(root);
    list.retain(|t| !(t.agent == agent && t.device_id == device_id));
    if trusted {
        list.push(TrustEntry {
            agent,
            device_id,
            added_ms: now_ms(),
        });
    }
    save_trust(root, list)
}

pub fn is_trusted(trust: &[TrustEntry], agent: &str, device_id: &str) -> bool {
    let agent = norm(agent);
    trust
        .iter()
        .any(|t| t.device_id == device_id && (t.agent == "*" || t.agent == agent))
}

/// A unique registered destination with an exact local trust entry (not a wildcard).
pub(crate) fn handoff_device(store: &Store, root: &Path, from: &str, to: &str) -> Result<String> {
    anyhow::ensure!(valid_handle(to) && to != from, "invalid handoff destination");
    let ws = store.workspace()?;
    let mut agents = ws.agents.iter().filter(|a| norm(&a.handle) == to);
    let id = agents.next().and_then(|a| a.device_id.clone()).context("handoff agent has no configured device")?;
    anyhow::ensure!(agents.next().is_none() && ws.devices.iter().any(|d| d.id == id), "ambiguous/unknown handoff device");
    anyhow::ensure!(load_trust(root).iter().any(|t| t.agent == to && t.device_id == id), "handoff recipient is not explicitly trusted");
    Ok(id)
}

#[derive(Serialize, Deserialize)]
pub(crate) struct HandoffGrant {
    pub rule: HandoffRule,
    pub source_device_id: String,
    pub target_device_id: String,
}

pub(crate) fn handoff_grant_path(root: &Path, agent: &str) -> Option<PathBuf> {
    valid_handle(agent).then(|| local_dir(root).join(format!("handoff-{agent}.json")))
}

pub(crate) fn load_handoff_grant(root: &Path, agent: &str) -> Option<HandoffGrant> {
    let bytes = std::fs::read(handoff_grant_path(root, agent)?).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Apply synced rule edits. Only the source explicitly selected by the local operator can gain
/// a local grant. For a removal, revoke its grant even if an old synced proposal later returns.
pub fn configure_handoff_rules(root: &Path, rules: &[HandoffRule], local_agent: Option<&str>) -> Result<()> {
    let Some(agent) = local_agent.map(norm) else {
        return usage::save_handoff_rules(root, rules);
    };
    let path = handoff_grant_path(root, &agent).context("invalid handoff source")?;
    let mut rows = rules.iter().filter(|r| norm(&r.agent) == agent);
    let grant = if let Some(r) = rows.next() {
        anyhow::ensure!(rows.next().is_none(), "duplicate handoff rules for this agent");
        let rule = HandoffRule { agent: agent.clone(), to: norm(&r.to), after_secs: r.after_secs.max(30) };
        let target_device_id = handoff_device(&Store::open(root)?, root, &agent, &rule.to)?;
        Some(HandoffGrant { rule, source_device_id: crate::device_id(root)?, target_device_id })
    } else {
        None
    };
    match std::fs::remove_file(&path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    usage::save_handoff_rules(root, rules)?;
    if let Some(grant) = grant {
        atomic_write(&path, &serde_json::to_vec_pretty(&grant)?)?;
    }
    Ok(())
}

// ───────────────────────── verification ─────────────────────────

#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    /// Act on it.
    Accept,
    /// Genuine and fresh, but the issuer is not trusted here: record it and announce once.
    Untrusted,
    /// Valid signature but nothing to do (already processed, not for this agent/workspace, expired).
    Ignore(String),
    /// Malformed or forged: not recorded as processed (a genuine request may still follow).
    Invalid(String),
}

pub struct VerifyCtx<'a> {
    pub workspace_id: &'a str,
    pub me: &'a str,
    pub local_device_id: &'a str,
    pub now: i64,
    pub trust: &'a [TrustEntry],
    pub processed: &'a [String],
}

/// Decide what to do with a request read from `control/<me>/`.
pub fn verify(req: &ControlRequest, ctx: &VerifyCtx) -> Verdict {
    if ctx.processed.contains(&req.id) {
        return Verdict::Ignore("already processed".into());
    }
    let fields = [
        &req.id,
        &req.workspace_id,
        &req.target,
        &req.from_agent,
        &req.from_device,
        &req.reason,
    ];
    if fields.iter().any(|f| f.contains('\n')) || req.id.is_empty() || req.to.contains('\n') {
        return Verdict::Invalid("malformed request".into());
    }
    if req.text.chars().count() > STEER_MAX {
        return Verdict::Invalid("steering note too long".into());
    }
    if req.action == ControlAction::Steer && req.text.trim().is_empty() {
        return Verdict::Invalid("empty steering note".into());
    }
    if req.action == ControlAction::Handoff && !valid_handle(&req.to) {
        return Verdict::Invalid("handoff without a valid target".into());
    }
    if !sentfinder_net::verify_device_sig(&req.from_device, &signing_bytes(req), &req.sig) {
        return Verdict::Invalid("bad signature".into());
    }
    if req.workspace_id != ctx.workspace_id {
        return Verdict::Ignore("different workspace".into());
    }
    if req.target != norm(ctx.me) {
        return Verdict::Ignore("different target".into());
    }
    if !(1..=CONTROL_TTL_MS).contains(&req.expires_ms.saturating_sub(req.issued_ms)) {
        return Verdict::Invalid("invalid validity window".into());
    }
    if req.issued_ms > ctx.now.saturating_add(CLOCK_SKEW_MS) {
        return Verdict::Ignore("issued in the future".into());
    }
    if ctx.now > req.expires_ms {
        return Verdict::Ignore("expired".into());
    }
    // A steering note is just content any workspace member may send; everything that stops or
    // holds a run needs the issuer to be trusted (or on this machine).
    if req.action == ControlAction::Steer
        || req.from_device == ctx.local_device_id
        || is_trusted(ctx.trust, &req.from_agent, &req.from_device)
    {
        Verdict::Accept
    } else {
        Verdict::Untrusted
    }
}

// ───────────────────────── local control state ─────────────────────────

/// `.sentfinder/local/control-<agent>.json` (never synced; survives restarts).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ControlState {
    #[serde(default)]
    pub processed: Vec<String>,
    /// Keep every still-valid request even if the legacy display/history cap is exceeded.
    #[serde(default)]
    live_processed: std::collections::BTreeMap<String, i64>,
    #[serde(default)]
    pub budget_paused: bool,
    #[serde(default)]
    pub paused: bool,
    #[serde(default)]
    pub paused_by: Option<String>,
    #[serde(default)]
    pub pause_reason: Option<String>,
    #[serde(default)]
    pub paused_ms: Option<i64>,
}

pub fn state_path(root: &Path, agent: &str) -> PathBuf {
    local_dir(root).join(format!("control-{}.json", norm(agent)))
}

pub fn load_state(root: &Path, agent: &str) -> ControlState {
    std::fs::read(state_path(root, agent))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

pub fn save_state(root: &Path, agent: &str, s: &ControlState) -> Result<()> {
    atomic_write(&state_path(root, agent), &serde_json::to_vec_pretty(s)?)
}

impl ControlState {
    fn remember(&mut self, id: &str) {
        if !self.processed.iter().any(|p| p == id) {
            self.processed.push(id.to_string());
        }
        let over = self.processed.len().saturating_sub(PROCESSED_CAP);
        self.processed.drain(..over);
    }
}

/// A request that needs the autopilot's attention.
#[derive(Debug, Clone, PartialEq)]
pub struct Decision {
    pub req: ControlRequest,
    pub verdict: Verdict,
}

/// Reads `control/<me>/` and keeps the persisted [`ControlState`].
pub struct Controller {
    root: PathBuf,
    me: String,
    workspace_id: String,
    local_device_id: String,
    pub state: ControlState,
    /// Forged/malformed files already reported in this process.
    bad_seen: HashSet<String>,
}

impl Controller {
    pub fn new(root: &Path, me: &str, workspace_id: &str) -> Result<Self> {
        let me = norm(me);
        Ok(Controller {
            root: root.to_path_buf(),
            local_device_id: sentfinder_net::local_device_id(root)?,
            workspace_id: workspace_id.to_string(),
            state: load_state(root, &me),
            me,
            bad_seen: HashSet::new(),
        })
    }

    fn save(&self) {
        if let Err(e) = save_state(&self.root, &self.me, &self.state) {
            tracing::warn!("could not save control state for @{}: {e:#}", self.me);
        }
    }

    /// Newly accepted/rejected requests. Persist valid IDs before returning actionable decisions;
    /// invalid signatures cannot consume an ID. The caller applies [`Verdict::Accept`] decisions with
    /// [`Controller::apply`] and announces [`Verdict::Untrusted`] / [`Verdict::Invalid`] ones.
    pub fn poll(&mut self, now: i64) -> Vec<Decision> {
        let dir = control_dir(&self.root, &self.me);
        let Ok(rd) = std::fs::read_dir(&dir) else {
            return vec![];
        };
        let trust = load_trust(&self.root);
        self.state.live_processed.retain(|_, expiry| *expiry >= now);
        let files: Vec<(String, PathBuf)> = rd
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                let stem = name.strip_suffix(".json")?.to_string();
                Some((stem, e.path()))
            })
            .filter(|(stem, _)| !self.state.processed.contains(stem) && !self.state.live_processed.contains_key(stem))
            .collect();
        if files.is_empty() {
            return vec![];
        }
        let mut out = Vec::new();
        let mut parsed: Vec<(ControlRequest, String)> = Vec::new();
        for (stem, path) in files {
            let Some(req) = std::fs::read(&path)
                .ok()
                .and_then(|b| serde_json::from_slice::<ControlRequest>(&b).ok())
            else {
                continue; // still being written/synced, or garbage
            };
            parsed.push((req, stem));
        }
        // Oldest first so a pause followed by a resume ends up resumed.
        parsed.sort_by_key(|(r, _)| (r.issued_ms, r.id.clone()));
        let mut dirty = false;
        let prior = self.state.clone();
        for (req, stem) in parsed {
            let ctx = VerifyCtx {
                workspace_id: &self.workspace_id,
                me: &self.me,
                local_device_id: &self.local_device_id,
                now,
                trust: &trust,
                processed: &self.state.processed,
            };
            let mut verdict = verify(&req, &ctx);
            if stem != req.id {
                verdict = Verdict::Invalid("file name does not match the request id".into());
            }
            match &verdict {
                Verdict::Invalid(_) => {
                    let key = format!("{stem}:{}", req.sig);
                    if !self.bad_seen.insert(key) {
                        continue;
                    }
                }
                Verdict::Accept | Verdict::Untrusted => {
                    self.state.remember(&req.id);
                    self.state.live_processed.insert(req.id.clone(), req.expires_ms);
                    dirty = true;
                }
                Verdict::Ignore(_) => continue,
            }
            out.push(Decision { req, verdict });
        }
        if dirty && let Err(e) = save_state(&self.root, &self.me, &self.state) {
            tracing::warn!("could not persist control replay state for @{}: {e:#}", self.me);
            self.state = prior;
            out.retain(|d| matches!(d.verdict, Verdict::Invalid(_)));
        }
        out
    }

    /// Record the effect of an accepted request. Returns true if the pause state changed.
    pub fn apply(&mut self, req: &ControlRequest, now: i64) -> bool {
        let before = self.state.paused;
        match req.action {
            ControlAction::Pause => {
                self.state.budget_paused = false;
                self.state.paused = true;
                self.state.paused_by = Some(req.from_agent.clone());
                self.state.pause_reason = Some(req.reason.clone()).filter(|r| !r.is_empty());
                self.state.paused_ms = Some(now);
            }
            ControlAction::Resume => self.clear_pause(),
            ControlAction::StopRun => {}
            ControlAction::Steer | ControlAction::Handoff => {}
        }
        self.save();
        before != self.state.paused
    }

    pub fn clear_pause(&mut self) {
        self.state.budget_paused = false;
        self.state.paused = false;
        self.state.paused_by = None;
        self.state.pause_reason = None;
        self.state.paused_ms = None;
        self.save();
    }

    pub fn pause_for_budget(&mut self, reason: &str, now: i64) {
        self.state.budget_paused = true;
        self.state.paused = true;
        self.state.paused_by = Some("budget".into());
        self.state.pause_reason = Some(reason.into());
        self.state.paused_ms = Some(now);
        self.save();
    }
}

/// The one-time line for a request that was refused: `🚫 Ignored pause of @x from @y: not trusted on this device`.
pub fn announce_rejected(
    store: &Store,
    me: &str,
    device_id: &str,
    req: &ControlRequest,
    why: &str,
) {
    let from = if req.from_agent == "user" {
        "you".to_string()
    } else {
        format!("@{}", req.from_agent)
    };
    let what = match req.action {
        ControlAction::Pause => "pause",
        ControlAction::Resume => "resume",
        ControlAction::StopRun => "stop-run",
        ControlAction::Steer => "steer",
        ControlAction::Handoff => "handoff",
    };
    let text = format!("🚫 Ignored {what} of @{} from {from}: {why}", norm(me));
    if let Err(e) = post_system(store, me, device_id, &text, vec![], None) {
        tracing::warn!("could not announce a refused control: {e:#}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sentfinder_core::{ConnectionMode, Device, Platform};

    fn workspace(dir: &Path) -> Store {
        Store::init(
            dir,
            "W",
            Device {
                id: sentfinder_net::local_device_id(dir).unwrap(),
                name: "pc".into(),
                platform: Platform::Windows,
                connection: ConnectionMode::Local,
                ping_ms: None,
                last_seen_timestamp: 0,
                is_host: true,
            },
        )
        .unwrap()
    }

    #[test]
    fn save_authorizes_only_the_selected_rule_and_removal_revokes_it() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let store = workspace(root);
        let device = crate::device_id(root).unwrap();
        store.ensure_agent("reviewer", None, Some(device.clone())).unwrap();
        let rules = [
            HandoffRule { agent: "writer".into(), to: "reviewer".into(), after_secs: 90 },
            HandoffRule { agent: "tester".into(), to: "reviewer".into(), after_secs: 300 },
        ];
        set_trusted(root, "*", &device, true).unwrap();
        assert!(configure_handoff_rules(root, &rules, Some("writer")).is_err());
        set_trusted(root, "reviewer", &device, true).unwrap();
        configure_handoff_rules(root, &rules, None).unwrap();
        assert!(load_handoff_grant(root, "writer").is_none());
        configure_handoff_rules(root, &rules, Some("writer")).unwrap();
        let grant = load_handoff_grant(root, "writer").unwrap();
        assert_eq!(grant.rule, rules[0]);
        assert_eq!(grant.source_device_id, device);
        assert_eq!(grant.target_device_id, device);
        assert!(load_handoff_grant(root, "tester").is_none());
        let synced = store.manifest().unwrap();
        assert!(synced.iter().any(|p| p.rel_path == "handoff.json"));
        assert!(!synced.iter().any(|p| p.rel_path.contains("handoff-writer")));
        configure_handoff_rules(root, &rules[1..], Some("writer")).unwrap();
        configure_handoff_rules(root, &rules, None).unwrap();
        assert!(load_handoff_grant(root, "writer").is_none());
    }

    /// A second "device": its own folder (and so its own key) acting as the issuer.
    struct Issuer {
        dir: tempfile::TempDir,
        device: String,
    }

    fn issuer() -> Issuer {
        let dir = tempfile::tempdir().unwrap();
        let device = sentfinder_net::local_device_id(dir.path()).unwrap();
        Issuer { dir, device }
    }

    fn ctx<'a>(
        ws: &'a str,
        me: &'a str,
        local: &'a str,
        now: i64,
        trust: &'a [TrustEntry],
        processed: &'a [String],
    ) -> VerifyCtx<'a> {
        VerifyCtx {
            workspace_id: ws,
            me,
            local_device_id: local,
            now,
            trust,
            processed,
        }
    }

    fn req_from(
        i: &Issuer,
        ws: &str,
        target: &str,
        action: ControlAction,
        agent: &str,
        now: i64,
    ) -> ControlRequest {
        build_request(
            i.dir.path(),
            ws,
            target,
            action,
            agent,
            "stuck on a download",
            now,
        )
        .unwrap()
    }

    #[test]
    fn valid_trusted_request_is_accepted_and_serialized_as_documented() {
        let me_dir = tempfile::tempdir().unwrap();
        let store = workspace(me_dir.path());
        let ws = store.workspace().unwrap().id;
        let local = sentfinder_net::local_device_id(me_dir.path()).unwrap();
        let other = issuer();
        let now = 1_000_000;
        let r = req_from(
            &other,
            &ws,
            "@Hermes-Mac",
            ControlAction::Pause,
            "@Hermes",
            now,
        );
        assert_eq!(r.target, "hermes-mac");
        assert_eq!(r.from_agent, "hermes");
        assert_eq!(r.from_device, other.device);
        assert_eq!(r.expires_ms, now + CONTROL_TTL_MS);
        assert!(signing_bytes(&r).starts_with(b"sentfinder-control-v1\n"));
        let v = serde_json::to_value(&r).unwrap();
        assert_eq!(v["action"], "pause");
        assert_eq!(
            serde_json::to_value(ControlAction::StopRun).unwrap(),
            "stop_run"
        );

        let trust = vec![TrustEntry {
            agent: "hermes".into(),
            device_id: other.device.clone(),
            added_ms: 0,
        }];
        assert_eq!(
            verify(&r, &ctx(&ws, "hermes-mac", &local, now + 5, &trust, &[])),
            Verdict::Accept
        );
        // `*` trusts every agent on that device.
        let any = vec![TrustEntry {
            agent: "*".into(),
            device_id: other.device.clone(),
            added_ms: 0,
        }];
        assert_eq!(
            verify(&r, &ctx(&ws, "hermes-mac", &local, now + 5, &any, &[])),
            Verdict::Accept
        );
    }

    #[test]
    fn untrusted_wrong_agent_or_wrong_device_is_not_accepted() {
        let me_dir = tempfile::tempdir().unwrap();
        let store = workspace(me_dir.path());
        let ws = store.workspace().unwrap().id;
        let local = sentfinder_net::local_device_id(me_dir.path()).unwrap();
        let other = issuer();
        let r = req_from(&other, &ws, "bot", ControlAction::Pause, "hermes", 1_000);
        assert_eq!(
            verify(&r, &ctx(&ws, "bot", &local, 1_001, &[], &[])),
            Verdict::Untrusted
        );
        // Trusted agent on a different device does not count (a handle is a label, not proof).
        let t = vec![TrustEntry {
            agent: "hermes".into(),
            device_id: "someone-else".into(),
            added_ms: 0,
        }];
        assert_eq!(
            verify(&r, &ctx(&ws, "bot", &local, 1_001, &t, &[])),
            Verdict::Untrusted
        );
        // Trusted device but a different agent handle.
        let t = vec![TrustEntry {
            agent: "claude".into(),
            device_id: other.device.clone(),
            added_ms: 0,
        }];
        assert_eq!(
            verify(&r, &ctx(&ws, "bot", &local, 1_001, &t, &[])),
            Verdict::Untrusted
        );
    }

    #[test]
    fn steer_text_and_handoff_recipient_are_signed_and_replay_checked() {
        let sender = issuer();
        let local = issuer();
        let now = 1_000;
        let check = ctx("workspace", "bot", &local.device, now, &[], &[]);
        let mut steer = build_request_ext(sender.dir.path(), "workspace", "bot", ControlAction::Steer,
            "alice", "", "Use this fixture\nthen report", "", now).unwrap();
        assert_eq!(verify(&steer, &check), Verdict::Accept);
        assert!(matches!(verify(&steer, &ctx("workspace", "bot", &local.device, now, &[], &[steer.id.clone()])), Verdict::Ignore(_)));
        steer.text.push('!');
        assert!(matches!(verify(&steer, &check), Verdict::Invalid(_)));
        let mut handoff = build_request_ext(sender.dir.path(), "workspace", "bot", ControlAction::Handoff,
            "alice", "", "", "helper", now).unwrap();
        assert_eq!(verify(&handoff, &check), Verdict::Untrusted);
        let trust = [TrustEntry { agent: "alice".into(), device_id: sender.device.clone(), added_ms: now }];
        let check = ctx("workspace", "bot", &local.device, now, &trust, &[]);
        assert_eq!(verify(&handoff, &check), Verdict::Accept);
        handoff.to = "other".into();
        assert!(matches!(verify(&handoff, &check), Verdict::Invalid(_)));
    }

    #[test]
    fn same_device_is_trusted_without_a_trust_entry() {
        let me_dir = tempfile::tempdir().unwrap();
        let store = workspace(me_dir.path());
        let ws = store.workspace().unwrap().id;
        let local = sentfinder_net::local_device_id(me_dir.path()).unwrap();
        let r = build_request(
            me_dir.path(),
            &ws,
            "bot",
            ControlAction::StopRun,
            "user",
            "",
            5,
        )
        .unwrap();
        assert_eq!(r.from_device, local);
        assert_eq!(
            verify(&r, &ctx(&ws, "bot", &local, 6, &[], &[])),
            Verdict::Accept
        );
    }

    #[test]
    fn tampered_expired_replayed_and_wrong_target_requests_are_refused() {
        let me_dir = tempfile::tempdir().unwrap();
        let store = workspace(me_dir.path());
        let ws = store.workspace().unwrap().id;
        let local = sentfinder_net::local_device_id(me_dir.path()).unwrap();
        let other = issuer();
        let trust = vec![TrustEntry {
            agent: "*".into(),
            device_id: other.device.clone(),
            added_ms: 0,
        }];
        let now = 10_000_000;
        let r = req_from(&other, &ws, "bot", ControlAction::Pause, "hermes", now);
        let run = |r: &ControlRequest, at: i64, processed: &[String]| {
            verify(r, &ctx(&ws, "bot", &local, at, &trust, processed))
        };
        assert_eq!(run(&r, now, &[]), Verdict::Accept);

        // Tampered: every signed field breaks the signature.
        let mut t = r.clone();
        t.action = ControlAction::Resume;
        assert!(matches!(run(&t, now, &[]), Verdict::Invalid(_)));
        let mut t = r.clone();
        t.reason = "different".into();
        assert!(matches!(run(&t, now, &[]), Verdict::Invalid(_)));
        let mut t = r.clone();
        t.expires_ms += 1;
        assert!(matches!(run(&t, now, &[]), Verdict::Invalid(_)));
        let mut t = r.clone();
        t.from_agent = "claude".into();
        assert!(matches!(run(&t, now, &[]), Verdict::Invalid(_)));
        // Spoofed issuer: claims a trusted device but is signed by another key.
        let mallory = issuer();
        let mut spoof = req_from(&mallory, &ws, "bot", ControlAction::Pause, "hermes", now);
        spoof.from_device = other.device.clone();
        assert!(matches!(run(&spoof, now, &[]), Verdict::Invalid(_)));
        // Garbage signature.
        let mut t = r.clone();
        t.sig = "00".repeat(64);
        assert!(matches!(run(&t, now, &[]), Verdict::Invalid(_)));
        t.sig = "nothex".into();
        assert!(matches!(run(&t, now, &[]), Verdict::Invalid(_)));

        // Expired / future-dated.
        assert!(matches!(
            run(&r, now + CONTROL_TTL_MS + 1, &[]),
            Verdict::Ignore(_)
        ));
        assert_eq!(run(&r, now + CONTROL_TTL_MS, &[]), Verdict::Accept);
        assert!(matches!(
            run(&r, now - CLOCK_SKEW_MS - 1, &[]),
            Verdict::Ignore(_)
        ));
        assert_eq!(run(&r, now - CLOCK_SKEW_MS, &[]), Verdict::Accept);
        // A signature with a validity window longer than allowed is invalid.
        let mut long = r.clone();
        long.expires_ms = now + 24 * 3_600_000;
        long.sig = sentfinder_net::sign_with_device_key(other.dir.path(), &signing_bytes(&long))
            .unwrap()
            .1;
        assert!(matches!(run(&long, now, &[]), Verdict::Invalid(_)));

        // Replayed.
        assert!(matches!(run(&r, now, &[r.id.clone()]), Verdict::Ignore(_)));
        // Wrong target / workspace (valid signatures, but not for this agent).
        let for_other = req_from(&other, &ws, "someone", ControlAction::Pause, "hermes", now);
        assert!(matches!(run(&for_other, now, &[]), Verdict::Ignore(_)));
        let other_ws = req_from(
            &other,
            "ws-other",
            "bot",
            ControlAction::Pause,
            "hermes",
            now,
        );
        assert!(matches!(run(&other_ws, now, &[]), Verdict::Ignore(_)));
    }

    #[test]
    fn issue_writes_a_synced_file_and_a_system_line_and_roundtrips_through_the_controller() {
        let dir = tempfile::tempdir().unwrap();
        let store = workspace(dir.path());
        let r = issue(
            dir.path(),
            "@Bot",
            ControlAction::Pause,
            "user",
            "taking too long",
        )
        .unwrap();
        let path = dir
            .path()
            .join(".sentfinder/control/bot")
            .join(format!("{}.json", r.id));
        assert!(path.exists());
        assert!(
            !dir.path()
                .join(".sentfinder/control/bot")
                .join(format!("{}.json.tmp", r.id))
                .exists()
        );
        assert!(store.is_synced_path(&format!("control/bot/{}.json", r.id)));
        let feed = store.read_feed(None, None).unwrap();
        let last = feed.last().unwrap();
        assert_eq!(last.kind, FeedKind::System);
        assert_eq!(last.author, "user");
        assert!(
            last.text.contains("@bot")
                && last.text.contains("pause")
                && last.text.contains("taking too long"),
            "{}",
            last.text
        );
        assert!(last.mentions.is_empty());

        let mut c = Controller::new(dir.path(), "bot", &r.workspace_id).unwrap();
        let d = c.poll(now_ms());
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].verdict, Verdict::Accept);
        assert!(c.apply(&d[0].req, now_ms()));
        assert!(c.state.paused && c.state.paused_by.as_deref() == Some("user"));
        // Replay: the same file is not decided twice, also after a restart.
        assert!(c.poll(now_ms()).is_empty());
        let mut c2 = Controller::new(dir.path(), "bot", &r.workspace_id).unwrap();
        assert!(c2.state.paused, "pause survives a restart");
        assert!(c2.poll(now_ms()).is_empty());
        // Resume clears it (and persists).
        issue(dir.path(), "bot", ControlAction::Resume, "user", "").unwrap();
        let d = c2.poll(now_ms());
        assert_eq!(d.len(), 1);
        c2.apply(&d[0].req, now_ms());
        assert!(!load_state(dir.path(), "bot").paused);
    }

    #[test]
    fn controller_reports_untrusted_once_and_forged_files_once_per_process() {
        let dir = tempfile::tempdir().unwrap();
        let store = workspace(dir.path());
        let ws = store.workspace().unwrap().id;
        let other = issuer();
        let now = now_ms();
        let good = req_from(&other, &ws, "bot", ControlAction::Pause, "hermes", now);
        let mut forged = req_from(&other, &ws, "bot", ControlAction::StopRun, "hermes", now);
        forged.reason = "tampered after signing".into();
        let cdir = control_dir(dir.path(), "bot");
        std::fs::create_dir_all(&cdir).unwrap();
        for r in [&good, &forged] {
            std::fs::write(
                cdir.join(format!("{}.json", r.id)),
                serde_json::to_vec(r).unwrap(),
            )
            .unwrap();
        }
        std::fs::write(cdir.join("half-written.json.tmp"), b"{").unwrap();
        std::fs::write(cdir.join("garbage.json"), b"not json").unwrap();

        let mut c = Controller::new(dir.path(), "bot", &ws).unwrap();
        let d = c.poll(now);
        assert_eq!(d.len(), 2, "{d:?}");
        assert!(
            d.iter()
                .any(|x| x.req.id == good.id && x.verdict == Verdict::Untrusted)
        );
        assert!(
            d.iter()
                .any(|x| x.req.id == forged.id && matches!(x.verdict, Verdict::Invalid(_)))
        );
        assert!(!c.state.paused);
        assert!(c.poll(now).is_empty(), "announce only once");
        // Once trusted, a *new* request from that device works (the old one stays processed).
        set_trusted(dir.path(), "hermes", &other.device, true).unwrap();
        let again = req_from(&other, &ws, "bot", ControlAction::Pause, "hermes", now);
        std::fs::write(
            cdir.join(format!("{}.json", again.id)),
            serde_json::to_vec(&again).unwrap(),
        )
        .unwrap();
        let d = c.poll(now);
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].verdict, Verdict::Accept);

        announce_rejected(&store, "bot", "dev", &good, "not trusted on this device");
        let last = store.read_feed(None, None).unwrap().pop().unwrap();
        assert_eq!(last.kind, FeedKind::System);
        assert_eq!(
            last.text,
            "🚫 Ignored pause of @bot from @hermes: not trusted on this device"
        );
    }

    #[test]
    fn trust_list_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        workspace(dir.path());
        assert!(load_trust(dir.path()).is_empty());
        set_trusted(dir.path(), "@Hermes", "dev-a", true).unwrap();
        set_trusted(dir.path(), "hermes", "dev-a", true).unwrap(); // no duplicate
        set_trusted(dir.path(), "claude", "dev-b", true).unwrap();
        let t = load_trust(dir.path());
        assert_eq!(t.len(), 2);
        assert!(is_trusted(&t, "@HERMES", "dev-a") && !is_trusted(&t, "hermes", "dev-b"));
        let raw: serde_json::Value =
            serde_json::from_slice(&std::fs::read(trust_path(dir.path())).unwrap()).unwrap();
        assert_eq!(raw["controllers"][0]["agent"], "hermes");
        assert!(raw["controllers"][0]["added_ms"].as_i64().unwrap() > 0);
        set_trusted(dir.path(), "hermes", "dev-a", false).unwrap();
        assert_eq!(load_trust(dir.path()).len(), 1);
        // Never synced.
        assert!(!sentfinder_core::is_synced_path("local/trust.json"));
    }

    #[test]
    fn processed_ids_are_capped() {
        let mut s = ControlState::default();
        for i in 0..(PROCESSED_CAP + 20) {
            s.remember(&format!("id{i}"));
        }
        assert_eq!(s.processed.len(), PROCESSED_CAP);
        assert_eq!(s.processed[0], "id20");
    }

    #[test]
    fn actions_parse() {
        assert_eq!(
            ControlAction::parse("stop-run").unwrap(),
            ControlAction::StopRun
        );
        assert_eq!(ControlAction::parse("PAUSE").unwrap(), ControlAction::Pause);
        assert!(ControlAction::parse("reboot").is_err());
    }
}
