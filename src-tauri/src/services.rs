//! In-app services: autopilot supervisor, agent-CLI detection, startup checks.
//!
//! Tauri-independent (tested without a window). `lib.rs` wraps these in commands.

use crate::permissions::Permission;
use crate::runtime::{EmitFn, Manager, SyncStatus};
use anyhow::{Result, anyhow, bail};
use sentfinder_cli::autopilot::{AutopilotOptions, DEFAULT_STALL_AFTER, RunRecord, run_until};
use sentfinder_cli::control::{self, ControlAction, ControlRequest, TrustEntry};
use sentfinder_core::activity::AgentActivity;
use sentfinder_core::locks::{self, LockHeld, LockInfo, LockOwner};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};
use tokio::sync::{Mutex, watch};

// ───────────────────────── presets & PATH ─────────────────────────

pub const AGENT_IDS: [&str; 3] = ["hermes", "claude", "codex"];

/// Autopilot command presets (from the README).
pub fn preset(id: &str) -> Vec<String> {
    let v: &[&str] = match id {
        "hermes" => &["hermes", "chat", "-Q", "-q"],
        "claude" => &["claude", "--allowedTools", "mcp__sentfinder", "-p"],
        "codex" => &["codex", "exec"],
        _ => &[],
    };
    v.iter().map(|s| s.to_string()).collect()
}

/// Merge PATH lists keeping order and dropping duplicates: login-shell entries first (that is
/// what a terminal would see), then the process's own PATH, then `extras` that exist on disk.
pub fn merge_paths(login: &str, current: &str, extras: &[PathBuf]) -> String {
    let mut seen: Vec<PathBuf> = Vec::new();
    let mut push = |p: PathBuf| {
        if !p.as_os_str().is_empty() && !seen.contains(&p) {
            seen.push(p);
        }
    };
    for p in std::env::split_paths(login) {
        push(p);
    }
    for p in std::env::split_paths(current) {
        push(p);
    }
    for p in extras {
        if p.is_dir() {
            push(p.clone());
        }
    }
    std::env::join_paths(seen).map(|o| o.to_string_lossy().into_owned()).unwrap_or_else(|_| current.to_string())
}

/// `$SHELL -l -c 'printf %s "$PATH"'` with a timeout (macOS GUI apps don't inherit the shell PATH).
#[cfg(unix)]
pub fn login_shell_path(timeout: Duration) -> Option<String> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    let shell = std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/zsh".into());
    let mut child = Command::new(shell)
        .args(["-l", "-c", "printf %s \"$PATH\""])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let mut out = String::new();
                child.stdout.take()?.read_to_string(&mut out).ok()?;
                // Login shells may print banners first; PATH is the last line.
                let path = out.lines().last().unwrap_or("").trim().to_string();
                return (status.success() && !path.is_empty()).then_some(path);
            }
            Ok(None) if start.elapsed() < timeout => std::thread::sleep(Duration::from_millis(25)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

#[cfg(not(unix))]
pub fn login_shell_path(_timeout: Duration) -> Option<String> {
    None
}

fn path_extras() -> Vec<PathBuf> {
    if cfg!(target_os = "macos") {
        let mut v = vec![PathBuf::from("/opt/homebrew/bin"), PathBuf::from("/usr/local/bin")];
        if let Some(h) = home_dir() {
            for rel in [".local/bin", ".cargo/bin", ".npm-global/bin", ".bun/bin"] {
                v.push(h.join(rel));
            }
        }
        v
    } else {
        vec![]
    }
}

/// Process PATH plus common tool dirs (no shell started; instant).
pub fn quick_path_env() -> String {
    merge_paths("", &std::env::var("PATH").unwrap_or_default(), &path_extras())
}

/// The PATH to use for child processes and CLI detection: the login shell's PATH first (what a
/// terminal sees), then the process PATH, then common tool dirs. May take up to 3 s.
pub fn resolve_path_env() -> String {
    let current = std::env::var("PATH").unwrap_or_default();
    let login = login_shell_path(Duration::from_secs(3)).unwrap_or_default();
    merge_paths(&login, &current, &path_extras())
}

pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).filter(|p| !p.as_os_str().is_empty())
}

/// Find an executable on `path_env` (Windows: also tries PATHEXT, e.g. `claude.cmd`).
pub fn which(name: &str, path_env: &str) -> Option<PathBuf> {
    let exts: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into())
            .split(';')
            .filter(|e| !e.is_empty())
            .map(|e| e.to_ascii_lowercase())
            .collect()
    } else {
        vec![]
    };
    for dir in std::env::split_paths(&OsString::from(path_env)) {
        let base = dir.join(name);
        let mut candidates = vec![base.clone()];
        if cfg!(windows) && base.extension().is_none() {
            candidates = exts.iter().map(|e| dir.join(format!("{name}{e}"))).collect();
        }
        for c in candidates {
            if is_executable(&c) {
                return Some(c);
            }
        }
    }
    None
}

#[cfg(unix)]
fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    p.metadata().map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0).unwrap_or(false)
}

#[cfg(not(unix))]
fn is_executable(p: &Path) -> bool {
    p.is_file()
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct AgentCli {
    /// "hermes" | "claude" | "codex"
    pub id: String,
    pub found: bool,
    pub path: Option<String>,
    pub preset: Vec<String>,
}

pub fn detect_agent_clis(path_env: &str) -> Vec<AgentCli> {
    AGENT_IDS
        .iter()
        .map(|id| {
            let found = which(id, path_env);
            AgentCli { id: id.to_string(), found: found.is_some(), path: found.map(|p| p.display().to_string()), preset: preset(id) }
        })
        .collect()
}

// ───────────────────────── MCP config detection ─────────────────────────

fn read_text(p: &Path) -> Option<String> {
    std::fs::read_to_string(p).ok()
}

/// Hermes: `~/.hermes/config.yaml` or `%LOCALAPPDATA%/hermes/config.yaml` mentions `sentfinder`.
pub fn hermes_mcp_configured(home: Option<&Path>, local_app_data: Option<&Path>) -> bool {
    let mut files = vec![];
    if let Some(h) = home {
        files.push(h.join(".hermes").join("config.yaml"));
    }
    if let Some(l) = local_app_data {
        files.push(l.join("hermes").join("config.yaml"));
    }
    files.iter().filter_map(|f| read_text(f)).any(|t| t.to_ascii_lowercase().contains("sentfinder"))
}

/// Claude Code: `~/.claude.json` has `mcpServers.sentfinder` (user scope) or in any project entry.
pub fn claude_mcp_configured(home: Option<&Path>) -> bool {
    let Some(v) = home.and_then(|h| read_text(&h.join(".claude.json"))).and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
    else {
        return false;
    };
    if v.pointer("/mcpServers/sentfinder").is_some() {
        return true;
    }
    v.get("projects")
        .and_then(|p| p.as_object())
        .is_some_and(|projects| projects.values().any(|p| p.pointer("/mcpServers/sentfinder").is_some()))
}

/// Codex CLI: `~/.codex/config.toml` has a `[mcp_servers.sentfinder]` table.
pub fn codex_mcp_configured(home: Option<&Path>) -> bool {
    home.and_then(|h| read_text(&h.join(".codex").join("config.toml"))).is_some_and(|t| {
        t.lines().map(str::trim).any(|l| {
            let l: String = l.chars().filter(|c| !c.is_whitespace() && *c != '"' && *c != '\'').collect();
            l.starts_with("[mcp_servers.sentfinder]") || l.starts_with("[mcp_servers.sentfinder.")
        })
    })
}

pub fn mcp_configured(agent_cli: &str) -> bool {
    let home = home_dir();
    let lad = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    match agent_cli {
        "hermes" => hermes_mcp_configured(home.as_deref(), lad.as_deref()),
        "claude" => claude_mcp_configured(home.as_deref()),
        "codex" => codex_mcp_configured(home.as_deref()),
        _ => false,
    }
}

/// What to paste to register SentFinder's MCP server for `agent_cli` (agent handle `handle`).
pub fn mcp_setup_snippet(agent_cli: &str, workspace_dir: &str, handle: &str) -> String {
    let dir = workspace_dir.replace('\\', "/");
    match agent_cli {
        "hermes" => format!("mcp_servers:\n  sentfinder:\n    command: sentfinder\n    args: [mcp, \"{dir}\", --agent, {handle}]"),
        "codex" => format!("[mcp_servers.sentfinder]\ncommand = \"sentfinder\"\nargs = [\"mcp\", \"{dir}\", \"--agent\", \"{handle}\"]"),
        _ => format!("claude mcp add sentfinder -- sentfinder mcp \"{dir}\" --agent {handle}"),
    }
}

// ───────────────────────── autopilot config & status ─────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AutopilotConfig {
    pub workspace_id: String,
    pub agent: String,
    pub command: Vec<String>,
    pub enabled: bool,
    /// Model override for the agent CLI (`--model`/`-m`); `None` = the CLI's own default.
    #[serde(default)]
    pub model: Option<String>,
    /// Kill a run after this many seconds; `None` = [`DEFAULT_TIMEOUT_SECS`].
    #[serde(default)]
    pub timeout_secs: Option<u64>,
}

/// Default run timeout of an in-app autopilot.
pub const DEFAULT_TIMEOUT_SECS: u64 = 1800;
const MIN_TIMEOUT_SECS: u64 = 10;
const MAX_TIMEOUT_SECS: u64 = 24 * 3600;

#[derive(Debug, Clone, Serialize)]
pub struct AutopilotStatus {
    pub agent: String,
    pub command: Vec<String>,
    pub enabled: bool,
    pub running: bool,
    /// Another live process (usually `sentfinder autopilot`) runs this agent.
    pub external_pid: Option<u32>,
    pub last_error: Option<String>,
    pub activity: Option<AgentActivity>,
    pub model: Option<String>,
    /// The effective run timeout in seconds.
    pub timeout_secs: u64,
}

#[derive(Debug, Clone, Default)]
struct TaskStatus {
    running: bool,
    external_pid: Option<u32>,
    last_error: Option<String>,
}

struct AutopilotTask {
    command: Vec<String>,
    model: Option<String>,
    timeout_secs: Option<u64>,
    stop: watch::Sender<bool>,
    join: tokio::task::JoinHandle<()>,
    status: Arc<StdMutex<TaskStatus>>,
}

type TaskKey = (String, String);

fn normalize_agent(agent: &str) -> Result<String> {
    let a = agent.trim().trim_start_matches('@').to_ascii_lowercase();
    if a.is_empty() || !a.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        bail!("agent handle must be letters, digits, '-' or '_' (e.g. hermes-mac)");
    }
    Ok(a)
}

fn configs_path(data_dir: &Path) -> PathBuf {
    data_dir.join("autopilots.json")
}

pub fn load_configs(data_dir: &Path) -> Vec<AutopilotConfig> {
    std::fs::read(configs_path(data_dir)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save_configs(data_dir: &Path, c: &[AutopilotConfig]) -> Result<()> {
    std::fs::create_dir_all(data_dir)?;
    sentfinder_core::atomic_write(&configs_path(data_dir), &serde_json::to_vec_pretty(c)?)
}

/// Restart delays after a crash: 5 s, 15 s, then 60 s.
pub fn default_backoff() -> Vec<Duration> {
    [5, 15, 60].map(Duration::from_secs).to_vec()
}

fn is_me(info: &LockInfo) -> bool {
    info.pid == std::process::id()
}

/// Live `autopilot-*.lock` holders in a workspace folder (agent, holder).
fn external_autopilots(root: &Path) -> Vec<(String, LockInfo)> {
    let dir = root.join(".sentfinder").join("local");
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if let Some(agent) = name.strip_prefix("autopilot-").and_then(|n| n.strip_suffix(".lock"))
                && let Some(info) = locks::live_holder(&e.path()).filter(|i| !is_me(i))
            {
                out.push((agent.to_string(), info));
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

// ───────────────────────── startup status ─────────────────────────

#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    Checking,
    Starting,
    Ready,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Group {
    System,
    Workspace,
    Agents,
    Permissions,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum CheckStatus {
    Ok,
    Running,
    Starting,
    Warn,
    Error,
    Off,
}

#[derive(Debug, Clone, Serialize, PartialEq, Default)]
pub struct CheckAction {
    /// "copy_mcp_command" | "take_over" | "grant_permission"
    pub kind: String,
    pub label: String,
    /// copy_mcp_command: the text to copy · grant_permission: the permission id
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// take_over: arguments of the `take_over` command
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub what: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Check {
    pub id: String,
    pub group: Group,
    pub label: String,
    pub status: CheckStatus,
    pub detail: String,
    pub action: Option<CheckAction>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct StartupStatus {
    pub phase: Phase,
    pub checks: Vec<Check>,
}

fn check(id: impl Into<String>, group: Group, label: impl Into<String>, status: CheckStatus, detail: impl Into<String>) -> Check {
    Check { id: id.into(), group, label: label.into(), status, detail: detail.into(), action: None }
}

/// How long `run_startup` waits for nodes to leave "starting" before declaring ready.
const NODE_WAIT: Duration = Duration::from_secs(12);

pub type PermProvider = Arc<dyn Fn() -> Vec<Permission> + Send + Sync>;

pub struct Services {
    manager: Arc<Manager>,
    data_dir: PathBuf,
    emit: EmitFn,
    path_env: StdMutex<String>,
    perms: PermProvider,
    configs: StdMutex<Vec<AutopilotConfig>>,
    tasks: Mutex<HashMap<TaskKey, AutopilotTask>>,
    phase: StdMutex<Phase>,
    startup_lock: Mutex<()>,
    backoff: Vec<Duration>,
}

impl Services {
    pub fn new(manager: Arc<Manager>, data_dir: PathBuf, emit: EmitFn, path_env: String, perms: PermProvider) -> Arc<Services> {
        Self::with_backoff(manager, data_dir, emit, path_env, perms, default_backoff())
    }

    pub fn with_backoff(
        manager: Arc<Manager>,
        data_dir: PathBuf,
        emit: EmitFn,
        path_env: String,
        perms: PermProvider,
        backoff: Vec<Duration>,
    ) -> Arc<Services> {
        let configs = load_configs(&data_dir);
        Arc::new(Services {
            manager,
            data_dir,
            emit,
            path_env: StdMutex::new(path_env),
            perms,
            configs: StdMutex::new(configs),
            tasks: Mutex::new(HashMap::new()),
            phase: StdMutex::new(Phase::Checking),
            startup_lock: Mutex::new(()),
            backoff,
        })
    }

    pub fn path_env(&self) -> String {
        self.path_env.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Replace the PATH with the login shell's (macOS GUI apps don't inherit it). Blocks a worker
    /// thread for up to 3 s, so call it from startup, not from the UI thread.
    pub async fn resolve_login_path(&self) {
        if let Ok(p) = tokio::task::spawn_blocking(resolve_path_env).await {
            *self.path_env.lock().unwrap_or_else(|e| e.into_inner()) = p;
        }
    }

    pub fn permissions(&self) -> Vec<Permission> {
        (self.perms)()
    }

    fn changed(&self) {
        (self.emit)("sf://services", json!({}));
    }

    pub fn detect_agent_clis(&self) -> Vec<AgentCli> {
        detect_agent_clis(&self.path_env())
    }

    fn configs_for(&self, ws: &str) -> Vec<AutopilotConfig> {
        self.configs.lock().unwrap_or_else(|e| e.into_inner()).iter().filter(|c| c.workspace_id == ws).cloned().collect()
    }

    pub(crate) fn schedule_agents(&self, ws: &str) -> Vec<String> {
        self.configs_for(ws).into_iter().filter(|c| c.enabled).map(|c| c.agent).collect()
    }

    fn all_configs(&self) -> Vec<AutopilotConfig> {
        self.configs.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    // ── supervisor ──

    async fn start_task(self: &Arc<Self>, cfg: &AutopilotConfig) -> Result<()> {
        let key = (cfg.workspace_id.clone(), cfg.agent.clone());
        let root = self.manager.workspace_root(&cfg.workspace_id).await?;
        let mut tasks = self.tasks.lock().await;
        if let Some(t) = tasks.get(&key)
            && t.command == cfg.command
            && t.model == cfg.model
            && t.timeout_secs == cfg.timeout_secs
            && !t.join.is_finished()
        {
            return Ok(());
        }
        if let Some(old) = tasks.remove(&key) {
            Self::stop_one(old).await;
        }
        let status = Arc::new(StdMutex::new(TaskStatus::default()));
        let (stop_tx, stop_rx) = watch::channel(false);
        let me = self.clone();
        let (agent, command, st) = (cfg.agent.clone(), cfg.command.clone(), status.clone());
        let (model, timeout) = (cfg.model.clone(), Duration::from_secs(cfg.timeout_secs.unwrap_or(DEFAULT_TIMEOUT_SECS)));
        let join = tokio::spawn(async move { me.supervise(root, agent, command, model, timeout, stop_rx, st).await });
        tasks.insert(
            key,
            AutopilotTask { command: cfg.command.clone(), model: cfg.model.clone(), timeout_secs: cfg.timeout_secs, stop: stop_tx, join, status },
        );
        drop(tasks);
        self.changed();
        Ok(())
    }

    async fn stop_one(t: AutopilotTask) {
        let _ = t.stop.send(true);
        let mut join = t.join;
        if tokio::time::timeout(Duration::from_secs(15), &mut join).await.is_err() {
            join.abort();
        }
    }

    async fn stop_task(&self, key: &TaskKey) {
        let t = self.tasks.lock().await.remove(key);
        if let Some(t) = t {
            Self::stop_one(t).await;
            self.changed();
        }
    }

    /// Run one agent's autopilot until stopped: refuse to double-run (external lock), restart
    /// after crashes with backoff, publish status.
    async fn supervise(
        self: Arc<Self>,
        root: PathBuf,
        agent: String,
        command: Vec<String>,
        model: Option<String>,
        timeout: Duration,
        mut stop: watch::Receiver<bool>,
        status: Arc<StdMutex<TaskStatus>>,
    ) {
        let lock_path = locks::autopilot_lock_path(&root, &agent);
        let set = |f: &dyn Fn(&mut TaskStatus)| {
            let mut s = status.lock().unwrap_or_else(|e| e.into_inner());
            let before = (s.running, s.external_pid, s.last_error.clone());
            f(&mut s);
            before != (s.running, s.external_pid, s.last_error.clone())
        };
        let mut failures = 0usize;
        loop {
            if *stop.borrow() {
                break;
            }
            if let Some(info) = locks::live_holder(&lock_path).filter(|i| !is_me(i)) {
                if set(&|s| {
                    s.running = false;
                    s.external_pid = Some(info.pid);
                }) {
                    self.changed();
                }
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(2)) => continue,
                    _ = stop.changed() => break,
                }
            }
            if set(&|s| {
                s.running = true;
                s.external_pid = None;
                s.last_error = None;
            }) {
                self.changed();
            }
            let opts = AutopilotOptions {
                agent: agent.clone(),
                command: command.clone(),
                poll: Duration::from_secs(3),
                timeout,
                max_runs_per_hour: 30,
                max_agent_turns: 6,
                catch_up: false,
                notify: false,
                once: false,
                owner: LockOwner::App,
                path: Some(self.path_env()),
                model: model.clone(),
                stall_after: DEFAULT_STALL_AFTER,
            };
            let started = Instant::now();
            let result = run_until(&root, opts, stop.clone()).await;
            match result {
                Ok(()) => break, // stopped
                Err(e) if e.downcast_ref::<LockHeld>().is_some() => {
                    let pid = e.downcast_ref::<LockHeld>().map(|h| h.info.pid);
                    set(&|s| {
                        s.running = false;
                        s.external_pid = pid;
                    });
                    self.changed();
                    tokio::select! {
                        _ = tokio::time::sleep(Duration::from_secs(2)) => {}
                        _ = stop.changed() => break,
                    }
                }
                Err(e) => {
                    if started.elapsed() > Duration::from_secs(60) {
                        failures = 0;
                    }
                    let delay = self.backoff.get(failures).or(self.backoff.last()).copied().unwrap_or(Duration::from_secs(60));
                    failures += 1;
                    let msg = format!("{e:#}");
                    tracing::warn!("autopilot @{agent} stopped: {msg}; restarting in {delay:?}");
                    set(&|s| {
                        s.running = false;
                        s.last_error = Some(format!("{msg} — restarting in {}s", delay.as_secs()));
                    });
                    self.changed();
                    tokio::select! {
                        _ = tokio::time::sleep(delay) => {}
                        _ = stop.changed() => break,
                    }
                }
            }
        }
        let mut s = status.lock().unwrap_or_else(|e| e.into_inner());
        s.running = false;
    }

    /// Start every enabled autopilot whose workspace is loaded.
    pub async fn start_enabled(self: &Arc<Self>) {
        for cfg in self.all_configs().into_iter().filter(|c| c.enabled) {
            if let Err(e) = self.start_task(&cfg).await {
                tracing::warn!("autopilot @{} not started: {e:#}", cfg.agent);
            }
        }
    }

    /// Stop every autopilot (app quit).
    pub async fn shutdown(&self) {
        let tasks: Vec<AutopilotTask> = self.tasks.lock().await.drain().map(|(_, t)| t).collect();
        for t in &tasks {
            let _ = t.stop.send(true);
        }
        for t in tasks {
            Self::stop_one(t).await;
        }
    }

    // ── commands ──

    pub async fn list_autopilots(&self, ws: &str) -> Result<Vec<AutopilotStatus>> {
        let store = self.manager.store_of(ws).await?;
        let root = store.root().to_path_buf();
        let activity: HashMap<String, AgentActivity> = tokio::task::spawn_blocking(move || store.list_activity())
            .await??
            .into_iter()
            .map(|a| (a.agent.clone(), a))
            .collect();
        let cfgs = self.configs_for(ws);
        let tasks = self.tasks.lock().await;
        let mut out: Vec<AutopilotStatus> = cfgs
            .iter()
            .map(|c| {
                let st = tasks.get(&(ws.to_string(), c.agent.clone())).map(|t| t.status.lock().unwrap_or_else(|e| e.into_inner()).clone());
                let st = st.unwrap_or_default();
                let external = st.external_pid.or_else(|| {
                    // Not supervised (disabled) but someone else runs it: still worth showing.
                    if c.enabled { None } else { locks::live_holder(&locks::autopilot_lock_path(&root, &c.agent)).filter(|i| !is_me(i)).map(|i| i.pid) }
                });
                AutopilotStatus {
                    agent: c.agent.clone(),
                    command: c.command.clone(),
                    enabled: c.enabled,
                    running: st.running,
                    external_pid: external,
                    last_error: st.last_error,
                    activity: activity.get(&c.agent).cloned(),
                    model: c.model.clone(),
                    timeout_secs: c.timeout_secs.unwrap_or(DEFAULT_TIMEOUT_SECS),
                }
            })
            .collect();
        drop(tasks);
        // Autopilots started by hand (`sentfinder autopilot …`) that the app doesn't know yet.
        for (agent, info) in external_autopilots(&root) {
            if !cfgs.iter().any(|c| c.agent == agent) {
                out.push(AutopilotStatus {
                    activity: activity.get(&agent).cloned(),
                    agent,
                    command: vec![],
                    enabled: false,
                    running: false,
                    external_pid: Some(info.pid),
                    last_error: None,
                    model: None,
                    timeout_secs: DEFAULT_TIMEOUT_SECS,
                });
            }
        }
        Ok(out)
    }

    async fn status_of(&self, ws: &str, agent: &str) -> Result<AutopilotStatus> {
        self.list_autopilots(ws).await?.into_iter().find(|s| s.agent == agent).ok_or_else(|| anyhow!("autopilot @{agent} not found"))
    }

    pub async fn set_autopilot(self: &Arc<Self>, ws: &str, agent: &str, command: Vec<String>, enabled: bool) -> Result<AutopilotStatus> {
        let agent = normalize_agent(agent)?;
        let command: Vec<String> = command.into_iter().map(|c| c.trim().to_string()).filter(|c| !c.is_empty()).collect();
        if command.is_empty() {
            bail!("the agent command is empty (e.g. hermes chat -Q -q)");
        }
        let store = self.manager.store_of(ws).await?; // errors for unknown workspaces
        let cfg = {
            let mut cfgs = self.configs.lock().unwrap_or_else(|e| e.into_inner());
            // The model and timeout belong to the agent, not to one toggle: keep them.
            let (model, timeout_secs) = cfgs
                .iter()
                .find(|c| c.workspace_id == ws && c.agent == agent)
                .map(|c| (c.model.clone(), c.timeout_secs))
                .unwrap_or_default();
            let cfg = AutopilotConfig { workspace_id: ws.to_string(), agent: agent.clone(), command, enabled, model, timeout_secs };
            match cfgs.iter_mut().find(|c| c.workspace_id == ws && c.agent == agent) {
                Some(c) => *c = cfg.clone(),
                None => cfgs.push(cfg.clone()),
            }
            save_configs(&self.data_dir, &cfgs)?;
            cfg
        };
        if enabled {
            // The agent runs on this device: bind it so every device shows where it lives.
            let device = self.manager.device_id_of(ws).await?;
            let a = agent.clone();
            tokio::task::spawn_blocking(move || store.ensure_agent(&a, None, Some(device))).await??;
            self.start_task(&cfg).await?;
        } else {
            self.stop_task(&(ws.to_string(), agent.clone())).await;
        }
        self.changed();
        self.status_of(ws, &agent).await
    }

    /// Template setup may add a disabled preset, never overwrite an existing config or start a task.
    #[cfg(desktop)]
    pub(crate) fn insert_disabled_preset(&self, mut config: AutopilotConfig) -> Result<bool> {
        config.enabled = false;
        let mut locked = self.configs.lock().unwrap_or_else(|e| e.into_inner());
        if locked.iter().any(|c| c.workspace_id == config.workspace_id && c.agent == config.agent) {
            return Ok(false);
        }
        let mut next = locked.clone();
        next.push(config);
        save_configs(&self.data_dir, &next)?;
        *locked = next;
        drop(locked);
        self.changed();
        Ok(true)
    }

    /// Set (or clear, with `None`) the model and run timeout of a configured autopilot. A running
    /// supervisor is restarted to pick them up (which ends a run that is in progress).
    pub async fn set_autopilot_options(self: &Arc<Self>, ws: &str, agent: &str, model: Option<String>, timeout_secs: Option<u64>) -> Result<()> {
        let agent = normalize_agent(agent)?;
        let model = model.map(|m| m.trim().to_string()).filter(|m| !m.is_empty());
        if let Some(m) = &model
            && (m.chars().count() > 80 || m.chars().any(|c| c.is_control() || c.is_whitespace()))
        {
            bail!("the model name must be a single word of at most 80 characters (e.g. claude-sonnet-5)");
        }
        if let Some(t) = timeout_secs
            && !(MIN_TIMEOUT_SECS..=MAX_TIMEOUT_SECS).contains(&t)
        {
            bail!("the timeout must be between {MIN_TIMEOUT_SECS} seconds and 24 hours");
        }
        let cfg = {
            let mut cfgs = self.configs.lock().unwrap_or_else(|e| e.into_inner());
            let c = cfgs
                .iter_mut()
                .find(|c| c.workspace_id == ws && c.agent == agent)
                .ok_or_else(|| anyhow!("add @{agent} in the Autopilot settings first, then set its model and timeout"))?;
            c.model = model;
            c.timeout_secs = timeout_secs;
            let cfg = c.clone();
            save_configs(&self.data_dir, &cfgs)?;
            cfg
        };
        if cfg.enabled {
            self.start_task(&cfg).await?;
        }
        self.changed();
        Ok(())
    }

    /// Ask an agent's autopilot (on this or another device) to pause, resume or stop its
    /// current run. Signed with this device's key; the feed shows who asked.
    pub async fn control_agent(&self, ws: &str, agent: &str, action: &str, reason: &str) -> Result<ControlRequest> {
        let action = ControlAction::parse(action)?;
        let root = self.manager.workspace_root(ws).await?;
        let (agent, reason) = (agent.to_string(), reason.to_string());
        let req = tokio::task::spawn_blocking(move || control::issue(&root, &agent, action, "user", &reason)).await??;
        self.changed();
        Ok(req)
    }

    pub async fn list_trusted(&self, ws: &str) -> Result<Vec<TrustEntry>> {
        let root = self.manager.workspace_root(ws).await?;
        Ok(tokio::task::spawn_blocking(move || control::load_trust(&root)).await?)
    }

    pub async fn set_trusted(&self, ws: &str, agent: &str, device_id: &str, trusted: bool) -> Result<()> {
        let root = self.manager.workspace_root(ws).await?;
        let (agent, device_id) = (agent.to_string(), device_id.to_string());
        tokio::task::spawn_blocking(move || control::set_trusted(&root, &agent, &device_id, trusted)).await??;
        self.changed();
        Ok(())
    }

    /// The newest (max 50) finished runs of an agent on this device.
    pub async fn list_runs(&self, ws: &str, agent: &str) -> Result<Vec<RunRecord>> {
        let agent = normalize_agent(agent)?;
        let root = self.manager.workspace_root(ws).await?;
        Ok(tokio::task::spawn_blocking(move || sentfinder_cli::autopilot::list_runs(&root, &agent, 50)).await?)
    }

    pub async fn local_device_id(&self, ws: &str) -> Result<String> {
        self.manager.device_id_of(ws).await
    }

    pub async fn remove_autopilot(&self, ws: &str, agent: &str) -> Result<()> {
        let agent = normalize_agent(agent)?;
        self.stop_task(&(ws.to_string(), agent.clone())).await;
        {
            let mut cfgs = self.configs.lock().unwrap_or_else(|e| e.into_inner());
            cfgs.retain(|c| !(c.workspace_id == ws && c.agent == agent));
            save_configs(&self.data_dir, &cfgs)?;
        }
        self.changed();
        Ok(())
    }

    /// `what` = "serve" | "autopilot" (`agent` required for the latter).
    pub async fn take_over(self: &Arc<Self>, ws: &str, what: &str, agent: Option<String>) -> Result<()> {
        match what {
            "serve" => self.manager.take_over_serve(ws).await,
            "autopilot" => {
                let agent = normalize_agent(&agent.ok_or_else(|| anyhow!("take_over autopilot needs an agent"))?)?;
                let cfg = self
                    .configs_for(ws)
                    .into_iter()
                    .find(|c| c.agent == agent)
                    .ok_or_else(|| anyhow!("add @{agent} in the Autopilot settings first (pick its command), then take over"))?;
                let root = self.manager.workspace_root(ws).await?;
                let path = locks::autopilot_lock_path(&root, &agent);
                tokio::task::spawn_blocking(move || locks::take_over(&path, Duration::from_secs(10))).await??;
                let cfg = AutopilotConfig { enabled: true, ..cfg };
                {
                    let mut cfgs = self.configs.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(c) = cfgs.iter_mut().find(|c| c.workspace_id == ws && c.agent == agent) {
                        c.enabled = true;
                    }
                    save_configs(&self.data_dir, &cfgs)?;
                }
                self.start_task(&cfg).await?;
                self.changed();
                Ok(())
            }
            other => bail!("unknown take_over target {other:?} (expected \"serve\" or \"autopilot\")"),
        }
    }

    // ── startup ──

    fn set_phase(&self, p: Phase) {
        *self.phase.lock().unwrap_or_else(|e| e.into_inner()) = p;
    }

    pub fn phase(&self) -> Phase {
        *self.phase.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub async fn startup_status(&self) -> StartupStatus {
        StartupStatus { phase: self.phase(), checks: self.checks().await }
    }

    async fn emit_startup(&self) -> StartupStatus {
        let s = self.startup_status().await;
        (self.emit)("sf://startup", serde_json::to_value(&s).unwrap_or_default());
        s
    }

    /// Start everything (idempotent): workspace nodes (respecting locks), then enabled autopilots.
    /// Emits `sf://startup` after each step and returns the final status (phase `ready`).
    pub async fn run_startup(self: &Arc<Self>) -> StartupStatus {
        let _one_at_a_time = self.startup_lock.lock().await;
        self.set_phase(Phase::Starting);
        self.emit_startup().await;
        self.manager.start_all().await;
        self.emit_startup().await;
        // Give nodes a moment to come up so the checklist shows real results.
        let deadline = Instant::now() + NODE_WAIT;
        let mut last = self.sync_signature().await;
        while Instant::now() < deadline && last.contains("starting") {
            tokio::time::sleep(Duration::from_millis(400)).await;
            let now = self.sync_signature().await;
            if now != last {
                self.emit_startup().await;
                last = now;
            }
        }
        self.start_enabled().await;
        // Autopilot tasks flip to running within a few ms; let the first state settle.
        tokio::time::sleep(Duration::from_millis(150)).await;
        self.set_phase(Phase::Ready);
        self.emit_startup().await
    }

    async fn sync_signature(&self) -> String {
        self.manager.sync_status().await.iter().map(|s| format!("{}:{}:{}", s.workspace_id, s.state, s.peers)).collect::<Vec<_>>().join("|")
    }

    pub async fn checks(&self) -> Vec<Check> {
        let mut out = Vec::new();

        // system
        out.push(match which("sentfinder", &self.path_env()).or_else(sibling_cli) {
            Some(p) => check("cli", Group::System, "SentFinder CLI", CheckStatus::Ok, p.display().to_string()),
            None => check(
                "cli",
                Group::System,
                "SentFinder CLI",
                CheckStatus::Warn,
                "`sentfinder` is not on PATH — agents need it to start the MCP server",
            ),
        });
        let llm = tokio::task::spawn_blocking(sentfinder_core::llm::get_settings).await.ok();
        out.push(match llm {
            Some(s) if s.has_key => check("llm", Group::System, "Lil Finder (LLM)", CheckStatus::Ok, format!("{} · {}", s.model, s.base_url)),
            _ => check("llm", Group::System, "Lil Finder (LLM)", CheckStatus::Warn, "No API key yet — add one in Settings to chat with Lil Finder"),
        });

        // workspaces
        let syncs: Vec<SyncStatus> = self.manager.sync_status().await;
        for s in &syncs {
            out.push(sync_check(s));
        }

        // agents: autopilots
        let tasks_snapshot: HashMap<TaskKey, TaskStatus> = {
            let tasks = self.tasks.lock().await;
            tasks.iter().map(|(k, t)| (k.clone(), t.status.lock().unwrap_or_else(|e| e.into_inner()).clone())).collect()
        };
        for cfg in self.all_configs() {
            let ws_name = syncs.iter().find(|s| s.workspace_id == cfg.workspace_id).map(|s| s.name.as_str());
            let Some(ws_name) = ws_name else { continue };
            let st = tasks_snapshot.get(&(cfg.workspace_id.clone(), cfg.agent.clone())).cloned().unwrap_or_default();
            let label = format!("Autopilot · @{} · {ws_name}", cfg.agent);
            let id = format!("autopilot:{}:{}", cfg.workspace_id, cfg.agent);
            let mut c = if !cfg.enabled {
                check(id, Group::Agents, label, CheckStatus::Off, "Off")
            } else if let Some(pid) = st.external_pid {
                let mut c = check(id, Group::Agents, label, CheckStatus::Warn, format!("Already running outside the app (pid {pid})"));
                c.action = Some(CheckAction {
                    kind: "take_over".into(),
                    label: "Take over".into(),
                    workspace_id: Some(cfg.workspace_id.clone()),
                    what: Some("autopilot".into()),
                    agent: Some(cfg.agent.clone()),
                    ..Default::default()
                });
                c
            } else if st.running {
                check(id, Group::Agents, label, CheckStatus::Running, format!("Watching for messages · {}", cfg.command.first().map(|c| sentfinder_core::activity::program_name(c)).unwrap_or_default()))
            } else if let Some(e) = st.last_error {
                check(id, Group::Agents, label, CheckStatus::Error, e)
            } else {
                check(id, Group::Agents, label, CheckStatus::Starting, "Starting…")
            };
            if c.status == CheckStatus::Off {
                c.action = None;
            }
            out.push(c);
        }

        // agents: CLIs and MCP wiring
        let ws_dir = syncs.first().map(|s| s.path.clone());
        for cli in self.detect_agent_clis() {
            let name = cli_label(&cli.id);
            if cli.found {
                out.push(check(format!("agent-cli:{}", cli.id), Group::Agents, format!("{name} CLI"), CheckStatus::Ok, cli.path.clone().unwrap_or_default()));
                let id = format!("mcp:{}", cli.id);
                let label = format!("{name} → SentFinder MCP");
                if mcp_configured(&cli.id) {
                    out.push(check(id, Group::Agents, label, CheckStatus::Ok, "SentFinder tools are configured"));
                } else {
                    let handle = self
                        .all_configs()
                        .iter()
                        .find(|c| c.command.first().map(|p| sentfinder_core::activity::program_name(p)) == Some(cli.id.clone()))
                        .map(|c| c.agent.clone())
                        .unwrap_or_else(|| cli.id.clone());
                    let dir = ws_dir.clone().unwrap_or_else(|| "<workspace folder>".into());
                    let mut c = check(id, Group::Agents, label, CheckStatus::Warn, format!("{name} can't see SentFinder's tools yet"));
                    c.action = Some(CheckAction {
                        kind: "copy_mcp_command".into(),
                        label: "Copy setup".into(),
                        value: Some(mcp_setup_snippet(&cli.id, &dir, &handle)),
                        ..Default::default()
                    });
                    out.push(c);
                }
            } else {
                out.push(check(format!("agent-cli:{}", cli.id), Group::Agents, format!("{name} CLI"), CheckStatus::Off, "Not installed"));
            }
        }

        // macOS permissions
        if cfg!(target_os = "macos") {
            for p in (self.perms)() {
                let id = format!("perm:{}", p.id);
                if p.granted {
                    out.push(check(id, Group::Permissions, p.label, CheckStatus::Ok, "Granted"));
                } else {
                    let mut c = check(id, Group::Permissions, p.label.clone(), if p.required { CheckStatus::Warn } else { CheckStatus::Off }, p.why.clone());
                    c.action = Some(CheckAction {
                        kind: "grant_permission".into(),
                        label: format!("Grant {}", p.label),
                        value: Some(p.id.clone()),
                        ..Default::default()
                    });
                    out.push(c);
                }
            }
        }
        out
    }
}

fn cli_label(id: &str) -> &'static str {
    match id {
        "hermes" => "Hermes",
        "claude" => "Claude Code",
        _ => "Codex",
    }
}

/// A `sentfinder` binary shipped next to the app executable (counts as installed).
fn sibling_cli() -> Option<PathBuf> {
    let dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    which("sentfinder", &dir.to_string_lossy())
}

fn sync_check(s: &SyncStatus) -> Check {
    let id = format!("sync:{}", s.workspace_id);
    let label = format!("Sync · {}", s.name);
    match s.state.as_str() {
        "running" => check(id, Group::Workspace, label, CheckStatus::Running, s.detail.clone()),
        "starting" => check(id, Group::Workspace, label, CheckStatus::Starting, s.detail.clone()),
        "external" => {
            let mut c = check(id, Group::Workspace, label, CheckStatus::Warn, s.detail.clone());
            c.action = Some(CheckAction {
                kind: "take_over".into(),
                label: "Take over".into(),
                workspace_id: Some(s.workspace_id.clone()),
                what: Some("serve".into()),
                ..Default::default()
            });
            c
        }
        "error" => check(id, Group::Workspace, label, CheckStatus::Error, s.detail.clone()),
        _ => check(id, Group::Workspace, label, CheckStatus::Off, s.detail.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sentfinder_core::activity::ActivityState;
        use std::sync::Mutex as StdMutex2;

    type Log = Arc<StdMutex2<Vec<(String, serde_json::Value)>>>;

    fn perms() -> PermProvider {
        Arc::new(Vec::new)
    }

    struct Env {
        _d: tempfile::TempDir,
        dir: PathBuf,
        m: Arc<Manager>,
        svc: Arc<Services>,
        log: Log,
        ws: String,
        root: PathBuf,
    }

    async fn env() -> Env {
        let d = tempfile::tempdir().unwrap();
        let log: Log = Arc::new(StdMutex2::new(Vec::new()));
        let l2 = log.clone();
        let emit: EmitFn = Arc::new(move |n, v| l2.lock().unwrap().push((n.to_string(), v)));
        let data = d.path().join("appdata");
        let m = Manager::new(data.clone(), false, emit.clone());
        let root = d.path().join("Crew");
        let ws = m.create(root.to_str().unwrap(), None).await.unwrap();
        let svc = Services::with_backoff(
            m.clone(),
            data.clone(),
            emit,
            std::env::var("PATH").unwrap_or_default(),
            perms(),
            vec![Duration::from_millis(100), Duration::from_millis(200)],
        );
        Env { dir: data, m, svc, log, ws: ws.id, root, _d: d }
    }

    /// A scripted "agent" (see the autopilot tests): prints a line, optionally sleeps, exits 0.
    fn script(dir: &Path, name: &str, line: &str, sleep_s: u32) -> Vec<String> {
        #[cfg(windows)]
        {
            let p = dir.join(format!("{name}.ps1"));
            let mut s = format!("[Console]::Out.WriteLine('{line}'); [Console]::Out.Flush()\n");
            if sleep_s > 0 {
                s.push_str(&format!("Start-Sleep -Seconds {sleep_s}\n"));
            }
            std::fs::write(&p, s).unwrap();
            ["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", p.to_str().unwrap()].map(String::from).to_vec()
        }
        #[cfg(not(windows))]
        {
            let p = dir.join(format!("{name}.sh"));
            let mut s = format!("echo '{line}'\n");
            if sleep_s > 0 {
                s.push_str(&format!("sleep {sleep_s}\n"));
            }
            std::fs::write(&p, s).unwrap();
            vec!["sh".to_string(), p.to_str().unwrap().to_string()]
        }
    }

    async fn wait_for<F: Fn() -> bool>(what: &str, f: F) {
        for _ in 0..300 {
            if f() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("timed out waiting for {what}");
    }

    fn long_sleeper() -> std::process::Child {
        #[cfg(windows)]
        let c = std::process::Command::new("ping").args(["-n", "120", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn();
        #[cfg(not(windows))]
        let c = std::process::Command::new("sleep").arg("120").spawn();
        c.unwrap()
    }

    #[test]
    fn presets_match_the_readme() {
        assert_eq!(preset("hermes"), ["hermes", "chat", "-Q", "-q"]);
        assert_eq!(preset("claude"), ["claude", "--allowedTools", "mcp__sentfinder", "-p"]);
        assert_eq!(preset("codex"), ["codex", "exec"]);
        assert!(preset("nope").is_empty());
    }

    #[test]
    fn path_merge_dedupes_and_keeps_login_first() {
        let sep = if cfg!(windows) { ';' } else { ':' };
        let (a, b, c) = if cfg!(windows) { (r"C:\a", r"C:\b", r"C:\c") } else { ("/a", "/b", "/c") };
        let (login, cur) = (format!("{a}{sep}{b}"), format!("{b}{sep}{c}"));
        let merged = merge_paths(&login, &cur, &[]);
        let parts: Vec<_> = std::env::split_paths(&merged).collect();
        assert_eq!(parts, [PathBuf::from(a), PathBuf::from(b), PathBuf::from(c)]);
        // Extras are added only when they exist.
        let d = tempfile::tempdir().unwrap();
        let merged = merge_paths("", &cur, &[d.path().to_path_buf(), PathBuf::from("/definitely/not/here")]);
        let parts: Vec<_> = std::env::split_paths(&merged).collect();
        assert_eq!(parts.last().unwrap(), d.path());
        assert_eq!(parts.len(), 3);
    }

    #[cfg(unix)]
    #[test]
    fn login_shell_path_reads_the_shell_path_with_timeout() {
        let p = login_shell_path(Duration::from_secs(3)).expect("shell PATH");
        assert!(p.contains('/'));
    }

    #[test]
    fn which_finds_executables_and_detects_agent_clis() {
        let d = tempfile::tempdir().unwrap();
        let name = if cfg!(windows) { "hermes.cmd" } else { "hermes" };
        let p = d.path().join(name);
        std::fs::write(&p, "echo hi").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let path_env = d.path().to_string_lossy().to_string();
        assert_eq!(which("hermes", &path_env).unwrap(), p);
        assert!(which("claude", &path_env).is_none());
        let clis = detect_agent_clis(&path_env);
        assert_eq!(clis.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["hermes", "claude", "codex"]);
        assert!(clis[0].found && clis[0].path.as_deref() == Some(p.to_str().unwrap()));
        assert!(!clis[1].found && clis[1].path.is_none());
        assert_eq!(clis[2].preset, ["codex", "exec"]);
        // A non-executable file on unix isn't a CLI.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
            assert!(which("hermes", &path_env).is_none());
        }
    }

    #[test]
    fn mcp_config_detection() {
        let h = tempfile::tempdir().unwrap();
        let home = Some(h.path());
        assert!(!hermes_mcp_configured(home, None) && !claude_mcp_configured(home) && !codex_mcp_configured(home));

        std::fs::create_dir_all(h.path().join(".hermes")).unwrap();
        std::fs::write(h.path().join(".hermes/config.yaml"), "model: x\nmcp_servers:\n  other: {}\n").unwrap();
        assert!(!hermes_mcp_configured(home, None));
        std::fs::write(h.path().join(".hermes/config.yaml"), "mcp_servers:\n  SentFinder:\n    command: sentfinder\n").unwrap();
        assert!(hermes_mcp_configured(home, None));
        let lad = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(lad.path().join("hermes")).unwrap();
        std::fs::write(lad.path().join("hermes/config.yaml"), "mcp_servers:\n  sentfinder: {}\n").unwrap();
        assert!(hermes_mcp_configured(None, Some(lad.path())));

        std::fs::write(h.path().join(".claude.json"), r#"{"mcpServers":{"other":{}},"projects":{"/p":{"mcpServers":{}}}}"#).unwrap();
        assert!(!claude_mcp_configured(home));
        std::fs::write(h.path().join(".claude.json"), r#"{"mcpServers":{"sentfinder":{"command":"sentfinder"}}}"#).unwrap();
        assert!(claude_mcp_configured(home));
        std::fs::write(h.path().join(".claude.json"), r#"{"projects":{"/p":{"mcpServers":{"sentfinder":{}}}}}"#).unwrap();
        assert!(claude_mcp_configured(home));
        std::fs::write(h.path().join(".claude.json"), "{broken").unwrap();
        assert!(!claude_mcp_configured(home));

        std::fs::create_dir_all(h.path().join(".codex")).unwrap();
        std::fs::write(h.path().join(".codex/config.toml"), "[mcp_servers.other]\ncommand = \"x\"\n").unwrap();
        assert!(!codex_mcp_configured(home));
        std::fs::write(h.path().join(".codex/config.toml"), "[mcp_servers.sentfinder]\ncommand = \"sentfinder\"\n").unwrap();
        assert!(codex_mcp_configured(home));
        std::fs::write(h.path().join(".codex/config.toml"), "[ mcp_servers.\"sentfinder\" ]\ncommand = \"sentfinder\"\n").unwrap();
        assert!(codex_mcp_configured(home));
    }

    #[test]
    fn mcp_snippets() {
        assert_eq!(
            mcp_setup_snippet("claude", "D:\\Projects\\My App", "claude"),
            "claude mcp add sentfinder -- sentfinder mcp \"D:/Projects/My App\" --agent claude"
        );
        assert!(mcp_setup_snippet("hermes", "/w", "hermes-mac").contains("args: [mcp, \"/w\", --agent, hermes-mac]"));
        assert!(mcp_setup_snippet("codex", "/w", "codex").contains("[mcp_servers.sentfinder]"));
    }

    #[test]
    fn agent_handles_are_validated() {
        assert_eq!(normalize_agent(" @Hermes-Mac ").unwrap(), "hermes-mac");
        assert!(normalize_agent("").is_err());
        assert!(normalize_agent("a b").is_err());
        assert!(normalize_agent("../x").is_err());
    }

    #[test]
    fn startup_json_shape() {
        let mut c = check("sync:w", Group::Workspace, "Sync", CheckStatus::Running, "d");
        c.action = Some(CheckAction { kind: "take_over".into(), label: "Take over".into(), what: Some("serve".into()), ..Default::default() });
        let v = serde_json::to_value(StartupStatus { phase: Phase::Starting, checks: vec![c] }).unwrap();
        assert_eq!(v["phase"], "starting");
        assert_eq!(v["checks"][0]["group"], "workspace");
        assert_eq!(v["checks"][0]["status"], "running");
        assert_eq!(v["checks"][0]["action"]["kind"], "take_over");
        assert!(v["checks"][0]["action"].get("value").is_none());
    }

    #[tokio::test]
    async fn autopilot_config_persists_and_toggles_a_real_supervised_run() {
        let e = env().await;
        let cmd = script(&e.dir, "agent", "agent did the thing", 0);

        // Enable: persisted, agent bound to this device, supervisor running.
        let st = e.svc.set_autopilot(&e.ws, "@Bot", cmd.clone(), true).await.unwrap();
        assert_eq!(st.agent, "bot");
        assert!(st.enabled);
        let persisted: Vec<AutopilotConfig> = serde_json::from_slice(&std::fs::read(e.dir.join("autopilots.json")).unwrap()).unwrap();
        assert_eq!(persisted, vec![AutopilotConfig { workspace_id: e.ws.clone(), agent: "bot".into(), command: cmd.clone(), enabled: true, model: None, timeout_secs: None }]);
        let store = e.m.store_of(&e.ws).await.unwrap();
        let wsf = store.workspace().unwrap();
        let bound = wsf.agents.iter().find(|a| a.handle == "bot").expect("agent registered");
        assert_eq!(bound.device_id.as_deref(), Some(e.m.device_id_of(&e.ws).await.unwrap().as_str()));

        wait_for("autopilot running", || {
            std::fs::read(e.root.join(".sentfinder/local/autopilot-bot.lock")).is_ok()
        })
        .await;
        let s = e.svc.list_autopilots(&e.ws).await.unwrap();
        assert!(s[0].running && s[0].external_pid.is_none(), "{s:?}");
        // The Idle record is published by the autopilot itself.
        wait_for("idle activity", || store.read_activity("bot").unwrap().is_some_and(|a| a.state == ActivityState::Idle)).await;

        // A message for @bot wakes the real agent. Only the local log gets its stdout.
        e.m.post_message(&e.ws, "@bot please help", vec![]).await.unwrap();
        wait_for("activity done", || store.read_activity("bot").unwrap().is_some_and(|a| a.state == ActivityState::Done)).await;
        let a = store.read_activity("bot").unwrap().unwrap();
        assert_eq!(a.tail, vec!["1 output line(s) — see the local run log".to_string()]);
        assert!(!serde_json::to_string(&a).unwrap().contains("agent did the thing"));
        let log = std::fs::read_to_string(sentfinder_cli::autopilot::log_path(&e.root, "bot")).unwrap();
        assert!(log.contains("agent did the thing"));
        assert_eq!(a.platform, if cfg!(windows) { "windows" } else if cfg!(target_os = "macos") { "macos" } else { "linux" });
        let listed = e.svc.list_autopilots(&e.ws).await.unwrap();
        assert_eq!(listed[0].activity.as_ref().unwrap().state, ActivityState::Done);
        assert!(e.log.lock().unwrap().iter().any(|(n, _)| n == "sf://services"));

        // Disable stops it and releases the lock; config stays but disabled.
        let st = e.svc.set_autopilot(&e.ws, "bot", cmd.clone(), false).await.unwrap();
        assert!(!st.enabled && !st.running);
        assert!(!e.root.join(".sentfinder/local/autopilot-bot.lock").exists());

        // Restart of the app: a new Services on the same data dir restores it; run_startup starts it.
        let log2: Log = Arc::new(StdMutex2::new(Vec::new()));
        e.svc.set_autopilot(&e.ws, "bot", cmd, true).await.unwrap();
        e.svc.shutdown().await;
        assert!(!e.root.join(".sentfinder/local/autopilot-bot.lock").exists());
        // (the "app restart": a fresh Services loads the persisted, enabled config)
        let l = log2.clone();
        let svc2 = Services::with_backoff(
            e.m.clone(),
            e.dir.clone(),
            Arc::new(move |n, v| l.lock().unwrap().push((n.to_string(), v))),
            std::env::var("PATH").unwrap_or_default(),
            perms(),
            vec![Duration::from_millis(100)],
        );
        assert_eq!(svc2.all_configs().len(), 1);
        assert!(svc2.all_configs()[0].enabled);
        let status = svc2.run_startup().await;
        assert_eq!(status.phase, Phase::Ready);
        let ap = status.checks.iter().find(|c| c.id == format!("autopilot:{}:bot", e.ws)).expect("autopilot check");
        assert!(matches!(ap.status, CheckStatus::Running | CheckStatus::Starting), "{ap:?}");
        let names: Vec<String> = log2.lock().unwrap().iter().map(|(n, _)| n.clone()).collect();
        assert!(names.iter().filter(|n| *n == "sf://startup").count() >= 3, "{names:?}");
        svc2.shutdown().await;

        // remove_autopilot deletes the config.
        e.svc.remove_autopilot(&e.ws, "bot").await.unwrap();
        assert!(e.svc.list_autopilots(&e.ws).await.unwrap().is_empty());
        assert_eq!(load_configs(&e.dir), vec![]);
    }

    #[tokio::test]
    async fn options_trust_control_and_runs_commands() {
        let e = env().await;
        let cmd = script(&e.dir, "agent", "did it", 0);
        // Unknown agents can't be configured before they are added.
        assert!(e.svc.set_autopilot_options(&e.ws, "bot", Some("m".into()), None).await.is_err());
        let st = e.svc.set_autopilot(&e.ws, "bot", cmd.clone(), true).await.unwrap();
        assert_eq!((st.model.clone(), st.timeout_secs), (None, DEFAULT_TIMEOUT_SECS));

        e.svc.set_autopilot_options(&e.ws, "@Bot", Some(" claude-sonnet-5 ".into()), Some(600)).await.unwrap();
        let st = e.svc.status_of(&e.ws, "bot").await.unwrap();
        assert_eq!((st.model.as_deref(), st.timeout_secs), (Some("claude-sonnet-5"), 600));
        let persisted: Vec<AutopilotConfig> = serde_json::from_slice(&std::fs::read(e.dir.join("autopilots.json")).unwrap()).unwrap();
        assert_eq!((persisted[0].model.as_deref(), persisted[0].timeout_secs), (Some("claude-sonnet-5"), Some(600)));
        // Toggling keeps the options.
        e.svc.set_autopilot(&e.ws, "bot", cmd.clone(), true).await.unwrap();
        assert_eq!(e.svc.status_of(&e.ws, "bot").await.unwrap().model.as_deref(), Some("claude-sonnet-5"));
        // Old autopilots.json files (no model/timeout) still load.
        let old: Vec<AutopilotConfig> = serde_json::from_str(r#"[{"workspace_id":"w","agent":"a","command":["x"],"enabled":true}]"#).unwrap();
        assert_eq!((old[0].model.clone(), old[0].timeout_secs), (None, None));
        // Validation.
        assert!(e.svc.set_autopilot_options(&e.ws, "bot", Some("two words".into()), None).await.is_err());
        assert!(e.svc.set_autopilot_options(&e.ws, "bot", None, Some(1)).await.is_err());
        e.svc.set_autopilot_options(&e.ws, "bot", Some("  ".into()), None).await.unwrap();
        let st = e.svc.status_of(&e.ws, "bot").await.unwrap();
        assert_eq!((st.model, st.timeout_secs), (None, DEFAULT_TIMEOUT_SECS));

        // Trust list.
        let dev = e.svc.local_device_id(&e.ws).await.unwrap();
        assert_eq!(dev, e.m.device_id_of(&e.ws).await.unwrap());
        assert!(e.svc.list_trusted(&e.ws).await.unwrap().is_empty());
        e.svc.set_trusted(&e.ws, "Hermes", "dev-x", true).await.unwrap();
        let t = e.svc.list_trusted(&e.ws).await.unwrap();
        assert_eq!((t[0].agent.as_str(), t[0].device_id.as_str()), ("hermes", "dev-x"));
        assert!(t[0].added_ms > 0);
        e.svc.set_trusted(&e.ws, "hermes", "dev-x", false).await.unwrap();
        assert!(e.svc.list_trusted(&e.ws).await.unwrap().is_empty());

        // Control: a signed request file + feed line (the in-app autopilot, same device, obeys it).
        let store = e.m.store_of(&e.ws).await.unwrap();
        let req = e.svc.control_agent(&e.ws, "bot", "pause", "testing").await.unwrap();
        assert_eq!((req.target.as_str(), req.from_agent.as_str(), req.from_device.as_str()), ("bot", "user", dev.as_str()));
        wait_for("paused by the in-app autopilot", || store.read_activity("bot").unwrap().is_some_and(|a| a.paused && a.paused_by.as_deref() == Some("user"))).await;
        assert!(e.svc.control_agent(&e.ws, "bot", "explode", "").await.is_err());
        e.svc.control_agent(&e.ws, "bot", "resume", "").await.unwrap();
        wait_for("resumed", || store.read_activity("bot").unwrap().is_some_and(|a| !a.paused)).await;

        // Runs history (newest first, from this device).
        e.m.post_message(&e.ws, "@bot please help", vec![]).await.unwrap();
        wait_for("a finished run", || store.read_activity("bot").unwrap().is_some_and(|a| a.state == ActivityState::Done)).await;
        let runs = e.svc.list_runs(&e.ws, "bot").await.unwrap();
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].end_reason, sentfinder_core::activity::EndReason::Completed);
        assert!(e.svc.list_runs(&e.ws, "nobody").await.unwrap().is_empty());
        e.svc.shutdown().await;
    }

    #[tokio::test]
    async fn external_autopilot_blocks_in_app_run_until_take_over() {
        let e = env().await;
        let mut ext = long_sleeper();
        let lock = serde_json::json!({ "pid": ext.id(), "owner": "cli", "started_ms": 1 });
        let lp = e.root.join(".sentfinder/local/autopilot-bot.lock");
        std::fs::write(&lp, lock.to_string()).unwrap();

        // Unknown external autopilot is listed (disabled, with its pid).
        let listed = e.svc.list_autopilots(&e.ws).await.unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].external_pid, Some(ext.id()));
        assert!(listed[0].command.is_empty());
        let err = e.svc.take_over(&e.ws, "autopilot", Some("bot".into())).await.unwrap_err();
        assert!(err.to_string().contains("first"), "{err}");

        let cmd = script(&e.dir, "agent", "ran in app", 0);
        let st = e.svc.set_autopilot(&e.ws, "bot", cmd, true).await.unwrap();
        assert!(st.enabled);
        let mut st = e.svc.list_autopilots(&e.ws).await.unwrap().remove(0);
        for _ in 0..100 {
            if st.external_pid.is_some() && !st.running {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
            st = e.svc.list_autopilots(&e.ws).await.unwrap().remove(0);
        }
        assert!(!st.running, "must not double-run: {st:?}");
        assert_eq!(st.external_pid, Some(ext.id()));
        assert!(sentfinder_core::locks::pid_alive(ext.id()), "the external process is left alone");
        let checks = e.svc.checks().await;
        let c = checks.iter().find(|c| c.id.starts_with("autopilot:")).unwrap();
        assert_eq!(c.status, CheckStatus::Warn);
        let act = c.action.as_ref().unwrap();
        assert_eq!((act.kind.as_str(), act.what.as_deref(), act.agent.as_deref()), ("take_over", Some("autopilot"), Some("bot")));

        // Take over: the external pid is terminated and the in-app autopilot starts.
        e.svc.take_over(&e.ws, "autopilot", Some("bot".into())).await.unwrap();
        let _ = ext.wait();
        assert!(!sentfinder_core::locks::pid_alive(ext.id()));
        wait_for("in-app running", || {
            std::fs::read(&lp).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()).is_some_and(|v| v["owner"] == "app")
        })
        .await;
        let st = e.svc.list_autopilots(&e.ws).await.unwrap().remove(0);
        assert!(st.running && st.external_pid.is_none(), "{st:?}");
        assert!(e.svc.take_over(&e.ws, "bogus", None).await.is_err());
        e.svc.shutdown().await;
    }

    #[tokio::test]
    async fn crash_restarts_with_backoff_and_reports_last_error() {
        let e = env().await;
        // Make `.sentfinder/local` unusable so the autopilot loop fails to start (a crash)...
        let local = e.root.join(".sentfinder/local");
        let parked = e.root.join(".sentfinder/local.parked");
        std::fs::rename(&local, &parked).unwrap();
        std::fs::write(&local, b"not a directory").unwrap();
        let cmd = script(&e.dir, "agent", "recovered", 0);
        e.svc.set_autopilot(&e.ws, "bot", cmd, true).await.unwrap();
        let mut err = None;
        for _ in 0..100 {
            let st = e.svc.list_autopilots(&e.ws).await.unwrap().remove(0);
            if st.last_error.is_some() {
                err = st.last_error;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let err = err.expect("last_error reported");
        assert!(err.contains("restarting in 0s"), "{err}");
        let ck = e.svc.checks().await;
        let c = ck.iter().find(|c| c.id.starts_with("autopilot:")).unwrap();
        assert!(matches!(c.status, CheckStatus::Error | CheckStatus::Starting), "{c:?}");

        // ...then repair it: the supervisor's next attempt (after backoff) succeeds.
        std::fs::remove_file(&local).unwrap();
        std::fs::rename(&parked, &local).unwrap();
        let mut ok = false;
        for _ in 0..100 {
            let st = e.svc.list_autopilots(&e.ws).await.unwrap().remove(0);
            if st.running && st.last_error.is_none() {
                ok = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(ok, "autopilot never recovered");
        e.svc.shutdown().await;
    }

    #[tokio::test]
    async fn startup_checks_cover_system_workspace_agents() {
        let e = env().await;
        let before = e.svc.startup_status().await;
        assert_eq!(before.phase, Phase::Checking);
        let status = e.svc.run_startup().await;
        assert_eq!(status.phase, Phase::Ready);
        let ids: Vec<&str> = status.checks.iter().map(|c| c.id.as_str()).collect();
        assert!(ids.contains(&"cli") && ids.contains(&"llm"));
        assert!(ids.iter().any(|i| *i == format!("sync:{}", e.ws)));
        for a in AGENT_IDS {
            assert!(ids.contains(&format!("agent-cli:{a}").as_str()));
        }
        let sync = status.checks.iter().find(|c| c.id.starts_with("sync:")).unwrap();
        assert_eq!(sync.group, Group::Workspace);
        assert_eq!(sync.status, CheckStatus::Off); // networking disabled in tests
        // Idempotent.
        let again = e.svc.run_startup().await;
        assert_eq!(again.checks.len(), status.checks.len());
        assert_eq!(e.svc.phase(), Phase::Ready);
    }

    #[tokio::test]
    async fn sync_status_reports_external_serve_and_take_over_clears_it() {
        let e = env().await;
        // Simulate `sentfinder serve` holding the workspace: mark the runtime as external through
        // the same lock the real node would see.
        let mut ext = long_sleeper();
        std::fs::write(
            e.root.join(".sentfinder/local/serve.lock"),
            serde_json::json!({ "pid": ext.id(), "owner": "cli", "started_ms": 1 }).to_string(),
        )
        .unwrap();
        // take_over terminates the holder and removes its lock (the node loop then starts the node).
        e.svc.take_over(&e.ws, "serve", None).await.unwrap();
        let _ = ext.wait();
        assert!(!sentfinder_core::locks::pid_alive(ext.id()));
        assert!(!e.root.join(".sentfinder/local/serve.lock").exists());
        // Unknown workspace errors clearly.
        assert!(e.svc.take_over("nope", "serve", None).await.is_err());
    }
}
