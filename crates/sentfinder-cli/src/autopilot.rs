//! `sentfinder autopilot`: wake an agent whenever something lands in its SentFinder inbox.
//!
//! The loop watches the local `.sentfinder/feed.jsonl` (kept in sync by the app or
//! `sentfinder serve`), and runs the agent's own CLI (`hermes chat -Q -q`, `claude -p`,
//! `codex exec`, …) with a prompt describing new inbox items. The agent answers through its
//! SentFinder MCP tools. Nothing runs (and no tokens are spent) while idle.
//!
//! Intake is separate from dispatch: every 500 ms the loop (also *while* an agent run is in
//! progress) notices new inbox items, posts a non-waking receipt (`📥 Task received …`), and
//! puts them in a persisted queue. One run executes at a time; the next queued batch starts
//! the moment the previous one ends. Signed remote controls (see [`crate::control`]) can pause
//! the autopilot or stop the current run; the live steps of the run (see [`crate::stream`]) are
//! published in the synced activity record.
//!
//! Loop safety: two agents on autopilot could thank each other forever, so
//! * the prompt tells agents not to answer acknowledgements,
//! * consecutive agent-to-agent wake-ups are capped (`max_agent_turns`) until a human writes,
//! * total wake-ups per hour are capped (`max_runs_per_hour`).

use crate::control::{self, ControlAction, Controller, Verdict};
use crate::stream::{StreamFormat, StreamParser};
use anyhow::{Context, Result};
use sentfinder_core::activity::{
    ActivityState, ActivityStep, AgentActivity, EndReason, QUEUE_MAX, QueuedItem, STEPS_MAX, StepKind, clean_tail, clean_text,
    program_name, truncate_chars,
};
use sentfinder_core::locks::{LockOwner, autopilot_lock_path, try_acquire};
use sentfinder_core::usage::{self, Usage};
use sentfinder_core::{FeedEvent, FeedKind, Store, atomic_write, now_ms};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, VecDeque};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};
use tokio::sync::watch;

/// Idle is shown this long after a run finished.
const IDLE_AFTER_MS: i64 = 10 * 60 * 1000;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// How often the loop looks for new inbox items and controls.
pub const DETECT_INTERVAL: Duration = Duration::from_millis(500);
/// The inbox is fully re-read at least this often even if the feed file looks unchanged.
pub const FULL_REREAD: Duration = Duration::from_secs(5);
/// Default time without progress after which a running agent is flagged as stalled.
pub const DEFAULT_STALL_AFTER: Duration = Duration::from_secs(240);
/// Run records kept in `runs-<agent>.jsonl`.
const RUNS_KEPT: usize = 200;

#[derive(Debug, Clone)]
pub struct AutopilotOptions {
    pub agent: String,
    /// Program + leading args; the prompt is appended as the final argument.
    pub command: Vec<String>,
    /// Interval of the full inbox re-read (capped at 5 s); changes are detected every 500 ms.
    pub poll: Duration,
    pub timeout: Duration,
    pub max_runs_per_hour: usize,
    pub max_agent_turns: u32,
    /// Also handle inbox items that arrived before autopilot was first started.
    pub catch_up: bool,
    /// Show a desktop notification for every wake-up.
    pub notify: bool,
    /// Process what is pending once, then return (scripts/tests).
    pub once: bool,
    /// Who is running this loop (recorded in `autopilot-<agent>.lock`).
    pub owner: LockOwner,
    /// `PATH` for the agent process (GUI apps on macOS don't inherit the login shell's PATH).
    /// `None` keeps the current environment.
    pub path: Option<String>,
    /// Model override handed to the agent CLI (`--model`/`-m`), when it supports one.
    pub model: Option<String>,
    /// No new step/output for this long marks the run as stalled (and says so in the feed).
    pub stall_after: Duration,
}

/// Persistent cursor in `.sentfinder/local/autopilot-<agent>.json` (never synced).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Cursor {
    /// Items at or before this timestamp were received (or predate autopilot).
    pub since_ts: i64,
    /// Ids handled at exactly `since_ts` (timestamps can collide).
    pub handled_at_since: Vec<String>,
    /// Consecutive wake-ups caused by other agents without a human message in between.
    pub agent_streak: u32,
    /// Timestamps (ms) of recent wake-ups, for the hourly cap.
    pub recent_runs: VecDeque<i64>,
    /// Set when the streak cap paused autopilot; cleared by a human message.
    pub paused: bool,
    /// Timestamps (ms) of wake-ups in the last 24 h (the activity "runs today" counter).
    #[serde(default)]
    pub runs_24h: VecDeque<i64>,
    /// A handoff's task file and feed event can sync in either order. Set the initial backlog
    /// cutoff once, then track these tasks by id instead of the ordinary feed timestamp.
    #[serde(default)]
    device_task_floor: Option<i64>,
    #[serde(default)]
    received_device_tasks: BTreeSet<String>,
}

pub fn cursor_path(root: &Path, agent: &str) -> PathBuf {
    root.join(".sentfinder").join("local").join(format!("autopilot-{}.json", norm(agent)))
}

pub fn load_cursor(root: &Path, agent: &str, catch_up: bool) -> Result<Cursor> {
    let p = cursor_path(root, agent);
    match std::fs::read(&p) {
        Ok(b) => Ok(serde_json::from_slice(&b).unwrap_or_default()),
        Err(_) => Ok(Cursor { since_ts: if catch_up { 0 } else { now_ms() }, ..Default::default() }),
    }
}

pub fn save_cursor(root: &Path, agent: &str, c: &Cursor) -> Result<()> {
    let p = cursor_path(root, agent);
    std::fs::create_dir_all(p.parent().expect("local dir"))?;
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(c)?)?;
    std::fs::rename(&tmp, &p)?;
    Ok(())
}

fn norm(h: &str) -> String {
    h.trim().trim_start_matches('@').to_ascii_lowercase()
}

/// Humans post as `user` / `user@<device>`; everything else is an agent (or the system).
pub fn is_human(author: &str) -> bool {
    let a = norm(author);
    a == "user" || a.starts_with("user@")
}

/// Kinds that ask something of the agent. Status echoes (task updated/completed, pipeline
/// progress, device joins, receipts and control notices) are informational and never wake anyone.
fn wakes(kind: &FeedKind) -> bool {
    matches!(
        kind,
        FeedKind::Message | FeedKind::Image | FeedKind::TaskCreated | FeedKind::ApprovalDecided | FeedKind::Report
    )
}

/// New inbox items for `agent` after the cursor, oldest first.
pub fn pending(store: &Store, agent: &str, c: &Cursor) -> Result<Vec<FeedEvent>> {
    let me = norm(agent);
    let (events, _) = store.inbox(&me)?;
    Ok(pending_events(events, &me, c))
}

fn pending_for_device(store: &Store, me: &str, device: &str, c: &Cursor) -> Result<Vec<FeedEvent>> {
    let (events, _) = store.inbox_for_device(me, device)?;
    Ok(pending_events(events, me, c))
}

fn pending_events(events: Vec<FeedEvent>, me: &str, c: &Cursor) -> Vec<FeedEvent> {
    let mut seen_in_batch = BTreeSet::new();
    events
        .into_iter()
        .filter(|e| norm(&e.author) != me && norm(&e.author) != "sentfinder")
        .filter(|e| wakes(&e.kind))
        .filter(|e| {
            if e.is_device_task_created() {
                return e.ts > c.device_task_floor.unwrap_or(c.since_ts)
                    && e.task_id.as_ref().is_some_and(|id| {
                        !c.received_device_tasks.contains(id) && seen_in_batch.insert(id.clone())
                    });
            }
            e.ts > c.since_ts || (e.ts == c.since_ts && !c.handled_at_since.contains(&e.id))
        })
        .collect()
}

pub fn advance(c: &mut Cursor, handled: &[FeedEvent]) {
    for e in handled {
        if e.is_device_task_created() {
            if let Some(id) = &e.task_id {
                c.received_device_tasks.insert(id.clone());
            }
            continue;
        }
        if e.ts > c.since_ts {
            c.since_ts = e.ts;
            c.handled_at_since.clear();
        }
        if e.ts == c.since_ts && !c.handled_at_since.contains(&e.id) {
            c.handled_at_since.push(e.id.clone());
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum Gate {
    Run,
    /// Too many agent↔agent turns without a human; wait for a human message.
    PausedAgentLoop,
    /// Hourly cap reached; retry when the window frees up.
    RateLimited,
}

/// Decide whether this batch may wake the agent, updating streak/pause state.
pub fn gate(c: &mut Cursor, batch: &[FeedEvent], opts: &AutopilotOptions, now: i64) -> Gate {
    if batch.iter().any(|e| is_human(&e.author)) {
        c.agent_streak = 0;
        c.paused = false;
    }
    if c.paused {
        return Gate::PausedAgentLoop;
    }
    while c.recent_runs.front().is_some_and(|t| now - *t > 3_600_000) {
        c.recent_runs.pop_front();
    }
    if c.recent_runs.len() >= opts.max_runs_per_hour {
        return Gate::RateLimited;
    }
    if !batch.iter().any(|e| is_human(&e.author)) {
        if c.agent_streak >= opts.max_agent_turns {
            c.paused = true;
            return Gate::PausedAgentLoop;
        }
        c.agent_streak += 1;
    }
    c.recent_runs.push_back(now);
    while c.runs_24h.front().is_some_and(|t| now - *t > DAY_MS) {
        c.runs_24h.pop_front();
    }
    c.runs_24h.push_back(now);
    Gate::Run
}

/// The prompt handed to the agent CLI: short, answer-first.
pub fn build_prompt(store: &Store, agent: &str, batch: &[FeedEvent]) -> Result<String> {
    let me = norm(agent);
    let ws = store.workspace()?;
    let att_dir = store.sf_dir().join("attachments");
    let mut s = format!(
        "You are @{me} in the SentFinder workspace \"{}\" (folder: {}). New inbox items:\n\n",
        ws.name,
        store.root().display()
    );
    for e in batch {
        let who = if is_human(&e.author) { "the human user".to_string() } else { format!("@{}", norm(&e.author)) };
        s.push_str(&format!("- [{:?}] from {who} (event {}): {}\n", e.kind, e.id, e.text.trim()));
        if let Some(t) = &e.task_id {
            if let Ok(task) = store.get_task(t) {
                s.push_str(&format!("  Task {} \"{}\" (status {:?}): {}\n", task.id, task.title, task.status, task.description.trim()));
            }
        }
        for a in &e.attachments {
            s.push_str(&format!("  Attachment: {}\n", att_dir.join(a).display()));
        }
        if let Some(r) = &e.report_path {
            s.push_str(&format!("  Report: {}\n", store.sf_dir().join(r).display()));
        }
    }
    let peers: Vec<String> = ws
        .agents
        .iter()
        .filter(|a| norm(&a.handle) != me)
        .map(|peer| {
            let device = peer
                .device_id
                .as_deref()
                .and_then(|id| ws.devices.iter().find(|d| d.id == id).map(|d| d.name.as_str()).or(Some(id)))
                .unwrap_or("device unknown");
            format!("@{} — {}", norm(&peer.handle), device)
        })
        .collect();
    s.push_str("\nOther agents (handle — device): ");
    s.push_str(&if peers.is_empty() { "none registered".to_string() } else { peers.join("; ") });
    s.push_str(&format!(
        "\n\nAnswer first — people are waiting (use your `sentfinder` MCP tools):\n\
         1. Within ~2 minutes send a short reply with send_message (@mention whoever asked), even if the work is not finished.\n\
         2. Do only what was asked. No screenshots, downloads or OCR unless asked; at most a few verification commands.\n\
         3. For long work post short progress updates with send_message.\n\
         4. Finish assigned tasks with complete_task_with_handoff (task_id, short summary, files_changed, next_action).\n\
         5. You may delegate: assign_task for trackable work, or send_message with an @mention. To have a teammate on another device verify your fix, finish your part first, then assign a verification task with the change, repro steps, expected result and where to report back; ask for evidence and don't claim it passed until they verify it.\n\
         6. start_live_screen shares your screen (only with the owner's permission); get_live_screen views a teammate's; stop_live_screen when done.\n\
         7. Risky actions on another machine (shell commands, installs, deleting files) go through request_approval.\n\
         8. Open attachments by their file paths above. Keep replies short; do NOT reply to thanks, acknowledgements or FYIs — just stop. Never @mention yourself (@{me})."
    ));
    Ok(s)
}

pub fn desktop_notify(title: &str, body: &str) {
    let body: String = body.chars().take(180).collect();
    #[cfg(target_os = "macos")]
    {
        let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
        let _ = std::process::Command::new("osascript")
            .arg("-e")
            .arg(format!("display notification \"{}\" with title \"{}\"", esc(&body), esc(title)))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(windows)]
    {
        let esc = |s: &str| s.replace('\'', "''").replace('<', "&lt;").replace('>', "&gt;").replace('&', "&amp;");
        let ps = format!(
            "[Windows.UI.Notifications.ToastNotificationManager,Windows.UI.Notifications,ContentType=WindowsRuntime]>$null;\
             $x=[Windows.Data.Xml.Dom.XmlDocument,Windows.Data.Xml.Dom.XmlDocument,ContentType=WindowsRuntime]::new();\
             $x.LoadXml('<toast><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text></binding></visual></toast>');\
             [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('{{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}}\\WindowsPowerShell\\v1.0\\powershell.exe').Show([Windows.UI.Notifications.ToastNotification]::new($x))",
            esc(title),
            esc(&body)
        );
        let _ = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", &ps])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = std::process::Command::new("notify-send").arg(title).arg(&body).status();
    }
}

/// How an observed agent run ended.
#[derive(Debug, PartialEq)]
pub enum RunOutcome {
    Exited(i32),
    /// Cancelled by the stop signal (the agent process was killed).
    Stopped,
}

pub fn log_path(root: &Path, agent: &str) -> PathBuf {
    root.join(".sentfinder").join("local").join(format!("autopilot-{}.log", norm(agent)))
}

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// One wake-up of an agent: what to run and with which limits.
pub struct AgentRun<'a> {
    pub root: &'a Path,
    pub agent: &'a str,
    /// Program + leading args; `prompt` is appended as the last argument.
    pub command: &'a [String],
    pub prompt: &'a str,
    pub timeout: Duration,
    /// `PATH` for the process (`None`: inherit).
    pub path: Option<&'a str>,
}

fn build_command(run: &AgentRun, program: &Path, args: &[String], log: &std::fs::File) -> Result<tokio::process::Command> {
    let mut c = tokio::process::Command::new(program);
    // Windows batch files cannot accept multi-line arguments. Invoke the resolved script
    // directly so std applies its batch escaping, never build a `cmd /C` command string.
    let batch = cfg!(windows) && program.extension().and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"));
    let prompt = if batch { std::borrow::Cow::Owned(run.prompt.replace(['\r', '\n'], " ")) } else { std::borrow::Cow::Borrowed(run.prompt) };
    c.args(args)
        .arg(prompt.as_ref())
        .current_dir(run.root)
        .env("SENTFINDER_AGENT", norm(run.agent))
        .env("SENTFINDER_WORKSPACE", run.root)
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log.try_clone()?)
        .kill_on_drop(true);
    if let Some(p) = run.path {
        c.env("PATH", p);
    }
    #[cfg(windows)]
    c.creation_flags(CREATE_NO_WINDOW); // no console window flashing up from the GUI app
    Ok(c)
}

fn spawn_agent(run: &AgentRun, log_file: &Path) -> Result<tokio::process::Child> {
    let (prog, args) = run.command.split_first().context("autopilot needs a command after `--`")?;
    std::fs::create_dir_all(log_file.parent().expect("local dir"))?;
    let log = std::fs::OpenOptions::new().create(true).append(true).open(log_file)?;
    let program = Path::new(prog);
    let mut cmd = build_command(run, program, args, &log)?;
    match cmd.spawn() {
        Ok(c) => Ok(c),
        #[cfg(windows)]
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && program.extension().is_none() => {
            let search = run.path.map(std::ffi::OsString::from).or_else(|| std::env::var_os("PATH"));
            let dirs = search.as_ref().into_iter().flat_map(std::env::split_paths).filter(|p| p.is_absolute());
            let shim = dirs.flat_map(|dir| [dir.join(program).with_extension("cmd"), dir.join(program).with_extension("bat")])
                .find(|p| p.is_file()).with_context(|| format!("could not start `{}`", program_name(prog)))?;
            build_command(run, &shim, args, &log)?.spawn().with_context(|| format!("could not start `{}`", program_name(prog)))
        }
        Err(e) => Err(e).with_context(|| format!("could not start `{}`", program_name(prog))),
    }
}

/// Cleaned tail of whatever the agent wrote to the log since `offset`.
fn read_tail(log_file: &Path, offset: u64) -> Vec<String> {
    const WINDOW: u64 = 64 * 1024;
    let Ok(mut f) = std::fs::File::open(log_file) else { return vec![] };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let start = offset.max(len.saturating_sub(WINDOW));
    if start >= len || f.seek(SeekFrom::Start(start)).is_err() {
        return vec![];
    }
    let mut buf = Vec::new();
    if f.read_to_end(&mut buf).is_err() {
        return vec![];
    }
    clean_tail(&String::from_utf8_lossy(&buf))
}

async fn wait_stop(rx: &mut watch::Receiver<bool>) {
    loop {
        if *rx.borrow_and_update() {
            return;
        }
        if rx.changed().await.is_err() {
            return; // sender gone: treat as stop
        }
    }
}

async fn kill_child(child: &mut tokio::process::Child) {
    #[cfg(windows)]
    if let Some(pid) = child.id() {
        // `cmd /C` shims and node wrappers spawn grandchildren: take the whole tree.
        let _ = sentfinder_core::locks::terminate_pid(pid);
    }
    let _ = child.start_kill();
    let _ = child.wait().await;
}

/// Run the agent command with `prompt` appended. Output goes to the autopilot log. `on_tail` gets
/// the cleaned output tail about once a second while the agent runs (only when it changed) and
/// once more when the process ends. Sending `true` on `stop` kills the agent.
pub async fn run_agent_observed<F>(run: &AgentRun<'_>, stop: &mut watch::Receiver<bool>, mut on_tail: F) -> Result<RunOutcome>
where
    F: FnMut(Vec<String>) + Send,
{
    let timeout = run.timeout;
    let log_file = log_path(run.root, run.agent);
    std::fs::create_dir_all(log_file.parent().expect("local dir"))?;
    let offset = std::fs::metadata(&log_file).map(|m| m.len()).unwrap_or(0);
    let mut child = spawn_agent(run, &log_file)?;
    let prog = run.command.first().map(String::as_str).unwrap_or("agent");
    let deadline = tokio::time::sleep(timeout);
    tokio::pin!(deadline);
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    tick.tick().await; // the first tick fires immediately
    let mut last: Vec<String> = Vec::new();
    loop {
        tokio::select! {
            status = child.wait() => {
                let code = status?.code().unwrap_or(-1);
                let tail = read_tail(&log_file, offset);
                if tail != last {
                    on_tail(tail);
                }
                return Ok(RunOutcome::Exited(code));
            }
            _ = tick.tick() => {
                let tail = read_tail(&log_file, offset);
                if tail != last {
                    last = tail.clone();
                    on_tail(tail);
                }
            }
            _ = &mut deadline => {
                kill_child(&mut child).await;
                let tail = read_tail(&log_file, offset);
                if tail != last {
                    on_tail(tail);
                }
                anyhow::bail!("`{prog}` timed out after {}s (killed)", timeout.as_secs());
            }
            _ = wait_stop(stop) => {
                kill_child(&mut child).await;
                return Ok(RunOutcome::Stopped);
            }
        }
    }
}

/// Run the agent command with `prompt` appended and wait for it. Output goes to the autopilot log.
pub async fn run_agent(root: &Path, agent: &str, command: &[String], prompt: &str, timeout: Duration) -> Result<i32> {
    let (_tx, mut rx) = watch::channel(false);
    let run = AgentRun { root, agent, command, prompt, timeout, path: None };
    match run_agent_observed(&run, &mut rx, |_| {}).await? {
        RunOutcome::Exited(code) => Ok(code),
        RunOutcome::Stopped => Ok(-1),
    }
}

// ───────────────────────── Away mode launch gate ─────────────────────────

/// Settings file of one Away run; removed when dropped.
struct AwayLaunch {
    settings: PathBuf,
}

impl Drop for AwayLaunch {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.settings);
    }
}

/// The executable that hosts the `away-hook` subcommand: `SENTFINDER_AWAY_HOOK_EXE`, else this
/// process when it is the CLI, else a `sentfinder` binary next to it (the Tauri app ships one).
fn away_hook_exe() -> Result<PathBuf> {
    if let Some(p) = std::env::var_os("SENTFINDER_AWAY_HOOK_EXE").filter(|p| !p.is_empty()) {
        return Ok(PathBuf::from(p));
    }
    let me = std::env::current_exe().context("cannot locate the running executable")?;
    let stem = me.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_ascii_lowercase();
    if stem == "sentfinder" {
        return Ok(me);
    }
    let name = if cfg!(windows) { "sentfinder.exe" } else { "sentfinder" };
    let sibling = me.parent().map(|d| d.join(name)).filter(|p| p.is_file());
    sibling.context("no `sentfinder` CLI next to this program to host the Away approval hook")
}

fn resolve_on_path(prog: &str, path: Option<&str>) -> String {
    if Path::new(prog).components().count() > 1 {
        return prog.to_string();
    }
    let search = path.map(std::ffi::OsString::from).or_else(|| std::env::var_os("PATH"));
    let exts: &[&str] = if cfg!(windows) { &["", ".exe", ".cmd", ".bat"] } else { &[""] };
    for dir in search.iter().flat_map(std::env::split_paths).filter(|d| d.is_absolute()) {
        for e in exts {
            let c = dir.join(format!("{prog}{e}"));
            if c.is_file() {
                return c.to_string_lossy().into_owned();
            }
        }
    }
    prog.to_string()
}

/// Away launch policy. `Ok(None)`: Away is off, run unchanged. `Ok(Some)`: Away is on, the runner
/// is proven and hooked (see [`away_command`]). `Err`: refuse to spawn.
fn away_gate(root: &Path, ws_id: &str, command: &[String], path: Option<&str>) -> Result<Option<AwayLaunch>> {
    use crate::away_hook as ah;
    if !ah::away_enabled(root, ws_id) {
        return Ok(None);
    }
    let first = command.first().context("Away: empty agent command")?;
    let runner = program_name(first).to_ascii_lowercase();
    anyhow::ensure!(
        ah::PROVEN_RUNNERS.contains(&runner.as_str()),
        "`{runner}` has no verified phone-approval hook. Turn Away off or use a supported runner ({}).",
        ah::PROVEN_RUNNERS.join(", ")
    );
    ah::probe_claude_version_env(&resolve_on_path(first, path), path).context("Claude Code version check failed")?;
    ah::refuse_claude_args(&command[1..])?;
    let exe = away_hook_exe()?;
    let ws = std::path::absolute(root).context("workspace path")?;
    ah::selftest(&exe, &ws).context("approval hook self-test failed")?;
    let run_id = format!("{}-{}", now_ms(), std::process::id());
    let settings = ah::generate_settings(&exe, &ws, &run_id, ah::DEFAULT_WAIT_SECS)?;
    let file = root.join(".sentfinder").join("local").join(format!("away-settings-{run_id}.json"));
    std::fs::create_dir_all(file.parent().expect("local dir"))?;
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&file)?;
    std::io::Write::write_all(&mut f, &serde_json::to_vec_pretty(&settings)?)?;
    Ok(Some(AwayLaunch { settings: file }))
}

/// `command` with `--settings <file>` right after the program.
fn away_command(command: &[String], launch: &AwayLaunch) -> Result<Vec<String>> {
    crate::away_hook::refuse_claude_args(command.get(1..).unwrap_or_default())?;
    let mut out = command.to_vec();
    out.splice(1..1, ["--settings".to_string(), launch.settings.to_string_lossy().into_owned()]);
    Ok(out)
}

// ───────────────────────── streaming flags & model ─────────────────────────

fn has_arg(command: &[String], names: &[&str]) -> bool {
    command.iter().any(|a| names.contains(&a.as_str()))
}

/// Add the model flag and the structured-output flag the agent CLI understands, without ever
/// touching the stored configuration. Returns the command to run and, when the CLI will now
/// print JSON lines, which dialect to parse. `stream = false` only adds the model flag.
///
/// * hermes `chat` → `--format stream-json` / `--model <m>` right after `chat`
/// * claude `-p/--print` → `--output-format stream-json --verbose` / `--model <m>` after the program
/// * codex `exec` → `--json` / `-m <m>` right after `exec`
pub fn agent_command(command: &[String], model: Option<&str>, stream: bool) -> (Vec<String>, Option<StreamFormat>) {
    let Some(first) = command.first() else { return (vec![], None) };
    let model = model.map(str::trim).filter(|m| !m.is_empty());
    let prog = program_name(first).to_ascii_lowercase();
    let has_model = has_arg(command, &["--model", "-m"]);
    let mut extra: Vec<String> = Vec::new();
    let mut fmt = None;
    let mut insert_at = 1;
    match prog.as_str() {
        "hermes" => {
            let Some(pos) = command.iter().skip(1).position(|a| a == "chat") else { return (command.to_vec(), None) };
            insert_at = pos + 2;
            if let Some(m) = model.filter(|_| !has_model) {
                extra.extend(["--model".into(), m.to_string()]);
            }
            if stream {
                if !has_arg(command, &["--format"]) {
                    extra.extend(["--format".into(), "stream-json".into()]);
                }
                fmt = Some(StreamFormat::Hermes);
            }
        }
        "claude" => {
            if !has_arg(command, &["-p", "--print"]) {
                return (command.to_vec(), None);
            }
            if let Some(m) = model.filter(|_| !has_model) {
                extra.extend(["--model".into(), m.to_string()]);
            }
            if stream {
                if !has_arg(command, &["--output-format"]) {
                    extra.extend(["--output-format".into(), "stream-json".into(), "--verbose".into()]);
                }
                fmt = Some(StreamFormat::Claude);
            }
        }
        "codex" => {
            let Some(pos) = command.iter().skip(1).position(|a| a == "exec") else { return (command.to_vec(), None) };
            insert_at = pos + 2;
            if let Some(m) = model.filter(|_| !has_model) {
                extra.extend(["-m".into(), m.to_string()]);
            }
            if stream {
                if !has_arg(command, &["--json"]) {
                    extra.push("--json".into());
                }
                fmt = Some(StreamFormat::Codex);
            }
        }
        _ => return (command.to_vec(), None),
    }
    let mut out = command.to_vec();
    let at = insert_at.min(out.len());
    out.splice(at..at, extra);
    (out, fmt)
}

fn valid_session(id: &str) -> bool {
    !id.is_empty() && id.len() <= 200 && id.as_bytes()[0].is_ascii_alphanumeric()
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn safe_model(name: &str) -> Option<String> {
    let model = clean_text(name.trim().rsplit('/').next()?, 80, false);
    valid_session(&model).then_some(model)
}

/// Keep the original executable, working directory and options (including tool restrictions).
/// Don't rewrite an explicit resume/fork selector: queue the note rather than risk a different session.
fn resume_command(command: &[String], session: &str) -> Option<Vec<String>> {
    if !valid_session(session) || has_arg(command, &["--resume", "-r", "--continue", "--fork-session", "--session-id", "resume", "--", "--last"]) {
        return None;
    }
    let prog = program_name(command.first()?).to_ascii_lowercase();
    let mut resumed = command.to_vec();
    match prog.as_str() {
        "hermes" => {
            let chat = command.iter().position(|s| s == "chat")?;
            resumed.splice(chat + 1..chat + 1, ["--resume".into(), session.into()]);
            for arg in ["-Q", "-q"] {
                if !resumed.iter().any(|x| x == arg) { resumed.push(arg.into()); }
            }
        }
        "claude" if has_arg(command, &["-p", "--print"]) => {
            let print = command.iter().position(|s| s == "-p" || s == "--print")?;
            // Put the selector before print/its positional prompt, but not inside another flag's args.
            resumed.splice(print..print, ["--resume".into(), session.into()]);
        }
        "codex" if command.iter().any(|s| s == "exec") => {
            resumed.extend(["resume".into(), session.into()]);
        }
        _ => return None,
    }
    Some(resumed)
}

fn plain_mode() -> bool {
    std::env::var("SENTFINDER_AUTOPILOT_PLAIN").map(|v| !v.is_empty() && v != "0" && !v.eq_ignore_ascii_case("false")).unwrap_or(false)
}

static HERMES_STREAM: tokio::sync::OnceCell<bool> = tokio::sync::OnceCell::const_new();

/// Does `hermes chat --help` mention `stream-json`? Probed once per process (10 s timeout).
pub async fn hermes_supports_stream(program: &str, path: Option<&str>) -> bool {
    let program = program.to_string();
    let path = path.map(str::to_string);
    *HERMES_STREAM
        .get_or_init(|| async move {
            // `pre` is the shell prefix (cmd /D /C <program>) when the program is a script shim;
            // the direct spawn passes no extra args (the program is argv[0] already).
            let build = |prog: &str, pre: &[&str]| {
                let mut c = tokio::process::Command::new(prog);
                c.args(pre).args(["chat", "--help"]).stdin(Stdio::null()).kill_on_drop(true);
                if let Some(p) = &path {
                    c.env("PATH", p);
                }
                #[cfg(windows)]
                c.creation_flags(CREATE_NO_WINDOW);
                c
            };
            let mut out = tokio::time::timeout(Duration::from_secs(10), build(&program, &[]).output()).await;
            if cfg!(windows) && matches!(&out, Ok(Err(e)) if e.kind() == std::io::ErrorKind::NotFound) {
                out = tokio::time::timeout(Duration::from_secs(10), build("cmd", &["/D", "/C", program.as_str()]).output()).await;
            }
            match out {
                Ok(Ok(o)) => {
                    let text = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
                    text.contains("stream-json")
                }
                _ => false,
            }
        })
        .await
}

/// The command to run for this wake-up (flags added at spawn time only).
async fn prepare_command(opts: &AutopilotOptions) -> (Vec<String>, Option<StreamFormat>) {
    let Some(first) = opts.command.first() else { return (vec![], None) };
    // Debug/wrapper override: parse the agent's JSON lines as this dialect, whatever the program is.
    if let Ok(f) = std::env::var("SENTFINDER_AUTOPILOT_FORMAT") {
        let forced = match f.trim().to_ascii_lowercase().as_str() {
            "hermes" => Some(StreamFormat::Hermes),
            "claude" => Some(StreamFormat::Claude),
            "codex" => Some(StreamFormat::Codex),
            _ => None,
        };
        if forced.is_some() {
            return (agent_command(&opts.command, opts.model.as_deref(), false).0, forced);
        }
    }
    let prog = program_name(first).to_ascii_lowercase();
    let stream = if plain_mode() {
        false
    } else if prog == "hermes" {
        hermes_supports_stream(first, opts.path.as_deref()).await
    } else {
        true
    };
    agent_command(&opts.command, opts.model.as_deref(), stream)
}

// ───────────────────────── queue & run history (local files) ─────────────────────────

/// One intake pass worth of inbox items, waiting for its turn.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QueuedBatch {
    pub received_ms: i64,
    pub events: Vec<FeedEvent>,
    /// The receipt already said "working on it now" (so no second `▶️` line when it starts).
    #[serde(default)]
    pub announced_working: bool,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct QueueFile {
    #[serde(default)]
    batches: Vec<QueuedBatch>,
}

pub fn queue_path(root: &Path, agent: &str) -> PathBuf {
    root.join(".sentfinder").join("local").join(format!("queue-{}.json", norm(agent)))
}

pub fn load_queue(root: &Path, agent: &str) -> Vec<QueuedBatch> {
    std::fs::read(queue_path(root, agent))
        .ok()
        .and_then(|b| serde_json::from_slice::<QueueFile>(&b).ok())
        .map(|q| q.batches)
        .unwrap_or_default()
}

fn save_queue(root: &Path, agent: &str, batches: &[QueuedBatch]) -> Result<()> {
    atomic_write(&queue_path(root, agent), &serde_json::to_vec_pretty(&QueueFile { batches: batches.to_vec() })?)
}

/// One finished run, appended to `.sentfinder/local/runs-<agent>.jsonl` (never synced).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunRecord {
    pub started_ms: i64,
    pub finished_ms: i64,
    pub summary: String,
    pub end_reason: EndReason,
    pub end_detail: String,
    pub exit_code: Option<i32>,
    /// Number of steps the run produced.
    pub steps: u32,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub usage: Option<Usage>,
    #[serde(default)]
    pub cost_usd: Option<f64>,
    #[serde(default)]
    pub cost_estimated: bool,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub first_reply_ms: Option<i64>,
    #[serde(default)]
    pub steered: u32,
    #[serde(default)]
    pub handed_off_to: Option<String>,
    #[serde(default)]
    pub quota_switches: u32,
}

#[derive(Serialize)]
struct RunLog<'a> {
    record: &'a RunRecord,
    steps: &'a VecDeque<ActivityStep>,
}

fn save_run_log(root: &Path, agent: &str, rec: &RunRecord, steps: &VecDeque<ActivityStep>) -> Result<()> {
    let agent = sentfinder_core::replay::normalize_agent(agent)?;
    let path = sentfinder_core::replay::run_log_path(root, &agent, rec.started_ms);
    atomic_write(&path, &serde_json::to_vec(&RunLog { record: rec, steps })?)?;
    let mut files: Vec<_> = std::fs::read_dir(path.parent().expect("run log dir"))?
        .flatten()
        .filter_map(|e| {
            let name = e.file_name();
            let n = name.to_str()?.strip_suffix(".json")?.parse::<i64>().ok()?;
            Some((n, e.path()))
        })
        .collect();
    files.sort_unstable_by_key(|(n, _)| *n);
    let excess = files.len().saturating_sub(RUNS_KEPT);
    for (_, path) in files.into_iter().take(excess) {
        std::fs::remove_file(path)?;
    }
    Ok(())
}

#[derive(Default)]
struct RunMetrics {
    usage: Option<Usage>,
    session_id: Option<String>,
    cost_usd: Option<f64>,
    cost_estimated: bool,
    quota_switches: u32,
    quota_seen: bool,
    steered: u32,
    handed_off_to: Option<String>,
    first_receipt_ms: Option<u64>,
}

fn update_rollup(root: &Path, agent: &str, device: &str, rec: &RunRecord, first_receipt_ms: Option<u64>) -> Result<()> {
    let mut rollup = usage::load_agent_usage(root, agent, device);
    let day = rollup.day_mut(&usage::local_date(rec.finished_ms));
    day.runs = day.runs.saturating_add(1);
    let outcome = match rec.end_reason {
        EndReason::Completed => &mut day.completed,
        EndReason::Failed | EndReason::SpawnError => &mut day.failed,
        EndReason::Interrupted => &mut day.interrupted,
        EndReason::TimedOut => &mut day.timed_out,
        EndReason::Stopped => &mut day.stopped,
    };
    *outcome = outcome.saturating_add(1);
    if let Some(u) = rec.usage {
        day.tokens_in = day.tokens_in.saturating_add(u.input).saturating_add(u.cache_read).saturating_add(u.cache_write);
        day.tokens_out = day.tokens_out.saturating_add(u.output);
    }
    if let Some(cost) = rec.cost_usd {
        day.cost_usd = (day.cost_usd + cost).min(f64::MAX);
        day.cost_estimated |= rec.cost_estimated;
    }
    day.run_ms = day.run_ms.saturating_add(rec.finished_ms.saturating_sub(rec.started_ms).max(0) as u64);
    if let Some(ms) = first_receipt_ms {
        day.first_receipt_count = day.first_receipt_count.saturating_add(1);
        day.first_receipt_ms_total = day.first_receipt_ms_total.saturating_add(ms);
    }
    if let Some(ms) = rec.first_reply_ms {
        day.first_reply_count = day.first_reply_count.saturating_add(1);
        day.first_reply_ms_total = day.first_reply_ms_total.saturating_add(ms.max(0) as u64);
    }
    day.quota_switches = day.quota_switches.saturating_add(rec.quota_switches);
    if let Some(m) = &rec.model {
        let n = day.models.entry(m.clone()).or_default();
        *n = n.saturating_add(1);
    }
    usage::save_agent_usage(root, &rollup)
}

pub fn runs_path(root: &Path, agent: &str) -> PathBuf {
    root.join(".sentfinder").join("local").join(format!("runs-{}.jsonl", norm(agent)))
}

pub fn append_run(root: &Path, agent: &str, rec: &RunRecord) -> Result<()> {
    let p = runs_path(root, agent);
    std::fs::create_dir_all(p.parent().expect("local dir"))?;
    let mut lines: Vec<String> = std::fs::read_to_string(&p).unwrap_or_default().lines().filter(|l| !l.trim().is_empty()).map(str::to_string).collect();
    lines.push(serde_json::to_string(rec)?);
    let skip = lines.len().saturating_sub(RUNS_KEPT);
    let mut text = lines[skip..].join("\n");
    text.push('\n');
    atomic_write(&p, text.as_bytes())
}

/// The newest `limit` runs of an agent on this device, newest first.
pub fn list_runs(root: &Path, agent: &str, limit: usize) -> Vec<RunRecord> {
    let text = std::fs::read_to_string(runs_path(root, agent)).unwrap_or_default();
    let mut runs: Vec<RunRecord> = text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    runs.reverse();
    runs.truncate(limit);
    runs
}

// ───────────────────────── summaries ─────────────────────────

/// One-line description of what a batch asks for, e.g.
/// `Verify restored sky-blue UI (t-c66dfa57) from @hermes`.
pub fn summarize_batch(store: &Store, batch: &[FeedEvent]) -> String {
    let Some(first) = batch.first() else { return String::new() };
    let what = match first.task_id.as_deref().and_then(|t| store.get_task(t).ok()) {
        Some(task) => format!("{} ({})", task.title.trim(), task.id),
        None => {
            let line = first.text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("New message");
            truncate_chars(line, 90)
        }
    };
    let who = if is_human(&first.author) { "you".to_string() } else { format!("@{}", norm(&first.author)) };
    let more = if batch.len() > 1 { format!(" (+{} more)", batch.len() - 1) } else { String::new() };
    format!("{what} from {who}{more}")
}

/// Non-human authors of a batch (the ones whose inbox should show the receipt).
fn requesters(batch: &[FeedEvent], me: &str) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    for e in batch {
        let a = norm(&e.author);
        if is_human(&a) || a == me || a == "sentfinder" || a == "system" || a.is_empty() {
            continue;
        }
        if !v.contains(&a) {
            v.push(a);
        }
    }
    v
}

fn first_task(batch: &[FeedEvent]) -> Option<String> {
    batch.iter().find_map(|e| e.task_id.clone())
}

fn human_duration(d: Duration) -> String {
    let s = d.as_secs();
    if s < 90 { format!("{s} s") } else { format!("{} min", (s + 30) / 60) }
}

fn pretty_who(by: &str) -> String {
    if by == "user" || by.is_empty() { "you".into() } else { format!("@{by}") }
}

fn kill_note(by: &str, reason: &str) -> String {
    let who = if by == "user" { "you".to_string() } else { format!("@{by}") };
    if reason.trim().is_empty() { format!("by {who}") } else { format!("by {who}: {}", reason.trim()) }
}

// ───────────────────────── activity record ─────────────────────────

/// How a run ended (before it is written to the activity record and run history).
#[derive(Debug, Clone, PartialEq)]
pub struct RunEnd {
    pub reason: EndReason,
    pub detail: String,
    pub exit_code: Option<i32>,
    /// The whole autopilot is shutting down (not an agent failure).
    pub app_stop: bool,
}

/// Keeps `.sentfinder/activity/<agent>.json` current. Write failures are logged, never fatal.
struct ActivityWriter<'a> {
    store: &'a Store,
    cur: AgentActivity,
    dirty: bool,
    steps_total: u32,
    run_steps: VecDeque<ActivityStep>,
}

impl<'a> ActivityWriter<'a> {
    fn new(store: &'a Store, root: &Path, agent: &str, command: &[String], model: Option<&str>) -> Self {
        let platform = serde_json::to_value(crate::this_platform())
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_else(|| "unknown".into());
        let cur = AgentActivity {
            agent: agent.to_string(),
            device_id: crate::device_id(root).unwrap_or_default(),
            device_name: crate::device_name(),
            platform,
            command: command.first().map(|c| program_name(c)).unwrap_or_default(),
            model: model.map(str::trim).filter(|m| !m.is_empty()).map(str::to_string),
            ..Default::default()
        };
        ActivityWriter { store, cur, dirty: false, steps_total: 0, run_steps: VecDeque::new() }
    }

    fn put(&mut self) {
        self.cur.updated_ms = now_ms();
        self.dirty = false;
        if let Err(e) = self.store.write_activity(&self.cur) {
            tracing::warn!("could not write activity for @{}: {e:#}", self.cur.agent);
        }
    }

    /// Write pending step/tail changes (called once per 500 ms tick).
    fn flush(&mut self) {
        if self.dirty {
            self.put();
        }
    }

    /// Start of the loop: resume a finished record from this device, otherwise publish Idle
    /// (a Running/Waking record left by a crashed run is stale).
    fn init(&mut self) {
        let keep = (self.cur.model.clone(), self.cur.device_name.clone(), self.cur.platform.clone(), self.cur.command.clone());
        if let Ok(Some(prev)) = self.store.read_activity(&self.cur.agent)
            && prev.device_id == self.cur.device_id
            && matches!(prev.state, ActivityState::Done | ActivityState::Failed | ActivityState::Idle)
        {
            self.cur = AgentActivity {
                model: keep.0,
                device_name: keep.1,
                platform: keep.2,
                command: keep.3,
                queue: vec![],
                paused: false,
                paused_by: None,
                pause_reason: None,
                paused_ms: None,
                stalled_since_ms: None,
                ..prev
            };
            self.dirty = true;
            return;
        }
        self.cur.state = ActivityState::Idle;
        self.cur.summary = "Waiting for messages".into();
        self.cur.started_ms = now_ms();
        self.put();
    }

    fn waking(&mut self, store: &Store, batch: &[FeedEvent], runs_today: usize) {
        let mut from: Vec<String> = Vec::new();
        for e in batch {
            let a = norm(&e.author);
            if !from.contains(&a) {
                from.push(a);
            }
        }
        let now = now_ms();
        self.cur.state = ActivityState::Waking;
        self.cur.summary = clean_text(&summarize_batch(store, batch), 200, false);
        self.cur.from = from;
        self.cur.task_ids = batch.iter().filter_map(|e| e.task_id.clone()).fold(Vec::new(), |mut v, t| {
            if !v.contains(&t) {
                v.push(t);
            }
            v
        });
        self.cur.event_ids = batch.iter().map(|e| e.id.clone()).collect();
        self.cur.started_ms = now;
        self.cur.finished_ms = None;
        self.cur.exit_code = None;
        self.cur.runs_today = runs_today as u32;
        self.cur.tail.clear();
        self.cur.steps.clear();
        self.steps_total = 0;
        self.run_steps.clear();
        self.cur.end_reason = None;
        self.cur.end_detail.clear();
        self.cur.stalled_since_ms = None;
        self.cur.last_progress_ms = now;
        self.cur.paused = false;
        self.cur.paused_by = None;
        self.cur.pause_reason = None;
        self.cur.paused_ms = None;
        self.put();
    }

    fn running(&mut self) {
        self.cur.state = ActivityState::Running;
        self.put();
    }

    fn tail(&mut self, tail: Vec<String>) {
        if tail != self.cur.tail {
            self.cur.tail = tail;
            self.dirty = true;
        }
    }

    /// Something happened (a step or an output line): the run is not stalled.
    fn progress(&mut self, now: i64) {
        self.cur.last_progress_ms = now;
        if self.cur.stalled_since_ms.take().is_some() {
            self.dirty = true;
        }
    }

    fn step(&mut self, step: ActivityStep) {
        let step = step.sanitized();
        if !matches!(step.kind, StepKind::Received | StepKind::Control) {
            self.progress(step.ts);
        }
        if self.run_steps.len() == sentfinder_core::replay::MAX_STEPS {
            self.run_steps.pop_front();
        }
        self.run_steps.push_back(step.clone());
        self.cur.steps.push(step);
        let over = self.cur.steps.len().saturating_sub(STEPS_MAX);
        self.cur.steps.drain(..over);
        self.steps_total = self.steps_total.saturating_add(1);
        self.dirty = true;
    }

    fn set_queue(&mut self, batches: &[QueuedBatch], store: &Store) {
        let items: Vec<QueuedItem> = batches
            .iter()
            .take(QUEUE_MAX)
            .map(|b| QueuedItem {
                event_id: b.events.first().map(|e| e.id.clone()).unwrap_or_default(),
                summary: summarize_batch(store, &b.events),
                from: b.events.first().map(|e| norm(&e.author)).unwrap_or_default(),
                received_ms: b.received_ms,
            })
            .collect();
        if items != self.cur.queue {
            self.cur.queue = items;
            self.dirty = true;
        }
    }

    fn set_pause(&mut self, by: &str, reason: Option<&str>, ms: Option<i64>) {
        self.cur.paused = true;
        self.cur.paused_by = Some(by.to_string());
        self.cur.pause_reason = reason.map(str::to_string).filter(|r| !r.is_empty());
        self.cur.paused_ms = ms;
        self.cur.state = ActivityState::Paused;
        self.put();
    }

    fn clear_pause(&mut self) {
        self.cur.paused = false;
        self.cur.paused_by = None;
        self.cur.pause_reason = None;
        self.cur.paused_ms = None;
        if self.cur.state == ActivityState::Paused {
            self.cur.state = ActivityState::Idle;
            self.cur.summary = "Waiting for messages".into();
        }
        self.put();
    }

    fn finish(&mut self, end: &RunEnd) {
        let now = now_ms();
        self.cur.state = if end.reason == EndReason::Completed { ActivityState::Done } else { ActivityState::Failed };
        self.cur.exit_code = if end.reason == EndReason::Completed { Some(0) } else { end.exit_code };
        self.cur.finished_ms = Some(now);
        self.cur.end_reason = Some(end.reason);
        self.cur.end_detail = clean_text(&end.detail, 300, false);
        self.cur.stalled_since_ms = None;
        if matches!(end.reason, EndReason::TimedOut | EndReason::SpawnError) {
            let mut t = std::mem::take(&mut self.cur.tail);
            t.extend(clean_tail(&end.detail));
            self.cur.tail = clean_tail(&t.join("\n"));
        }
        if self.cur.steps.last().map(|s| s.kind) != Some(StepKind::Finished) {
            let title = match end.reason {
                EndReason::Completed => "Finished".to_string(),
                EndReason::Failed => "Finished with errors".to_string(),
                EndReason::Interrupted => "Interrupted".to_string(),
                EndReason::TimedOut => "Timed out".to_string(),
                EndReason::Stopped => "Stopped".to_string(),
                EndReason::SpawnError => "Could not start".to_string(),
            };
            self.step(ActivityStep::new(now, StepKind::Finished, &title, &end.detail));
        }
        if self.cur.paused {
            self.cur.state = ActivityState::Paused;
        }
        self.put();
    }

    fn paused(&mut self, summary: &str) {
        if self.cur.state == ActivityState::Paused && self.cur.summary == summary {
            return;
        }
        self.cur.state = ActivityState::Paused;
        self.cur.summary = summary.to_string();
        self.cur.finished_ms = Some(now_ms());
        self.put();
    }

    fn idle_if_stale(&mut self, now: i64) {
        let stale = matches!(self.cur.state, ActivityState::Done | ActivityState::Failed)
            && self.cur.finished_ms.is_some_and(|t| now - t >= IDLE_AFTER_MS);
        if stale {
            self.cur.state = ActivityState::Idle;
            self.put();
        }
    }
}

// ───────────────────────── log pump ─────────────────────────

/// Incremental reader of the agent's log: JSON lines become steps, the rest feeds the tail.
struct LogPump {
    path: PathBuf,
    pos: u64,
    rem: Vec<u8>,
    plain_lines: u64,
    last_tail: Vec<String>,
    parser: Option<StreamParser>,
}

#[derive(Default)]
struct Pump {
    steps: Vec<ActivityStep>,
    model: Option<String>,
    session_id: Option<String>,
    usage: Vec<Usage>,
    quota_hit: bool,
    boundary: bool,
    /// New bytes or events arrived.
    progress: bool,
    tail: Option<Vec<String>>,
}

impl LogPump {
    fn new(path: PathBuf, fmt: Option<StreamFormat>) -> Self {
        let pos = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        LogPump { path, pos, rem: Vec::new(), plain_lines: 0, last_tail: Vec::new(), parser: fmt.map(StreamParser::new) }
    }

    fn read_new(&mut self) -> Vec<u8> {
        const MAX: u64 = 4 * 1024 * 1024;
        let Ok(mut f) = std::fs::File::open(&self.path) else { return vec![] };
        let len = f.metadata().map(|m| m.len()).unwrap_or(0);
        if len < self.pos {
            self.pos = 0;
        }
        let start = self.pos.max(len.saturating_sub(MAX));
        if start >= len || f.seek(SeekFrom::Start(start)).is_err() {
            return vec![];
        }
        let mut buf = Vec::new();
        if f.read_to_end(&mut buf).is_err() {
            return vec![];
        }
        self.pos = start + buf.len() as u64;
        buf
    }

    fn line(&mut self, bytes: &[u8], now: i64, out: &mut Pump) {
        let line = String::from_utf8_lossy(bytes);
        let line = line.trim_end_matches('\r');
        if let Some(p) = self.parser.as_mut() {
            let parsed = p.feed_line(line, now);
            if parsed.json {
                out.progress |= parsed.progress || !parsed.steps.is_empty();
                out.boundary |= parsed.boundary;
                out.steps.extend(parsed.steps);
                if let Some(u) = parsed.usage {
                    out.usage.push(u);
                }
                if let Some(id) = parsed.session_id.filter(|s| valid_session(s)) {
                    out.session_id = Some(id);
                }
                out.quota_hit |= parsed.quota_hit;
                if parsed.model.is_some() {
                    out.model = parsed.model;
                }
                return;
            }
        }
        if !line.trim().is_empty() {
            self.plain_lines = self.plain_lines.saturating_add(1);
            out.quota_hit |= usage::is_quota_marker(line);

        }
    }

    /// Read what the agent wrote since the last call. `last` = the process has ended.
    fn pump(&mut self, now: i64, last: bool) -> Pump {
        let mut out = Pump::default();
        let new = self.read_new();
        if !new.is_empty() {
            out.progress = true;
            self.rem.extend_from_slice(&new);
        }
        while let Some(i) = self.rem.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.rem.drain(..=i).collect();
            self.line(&line[..line.len() - 1], now, &mut out);
        }
        if last && !self.rem.is_empty() {
            let rest = std::mem::take(&mut self.rem);
            self.line(&rest, now, &mut out);
        }
        if last && let Some(p) = self.parser.as_mut() {
            out.steps.extend(p.finish(now));
        }
        // Custom/older CLIs can print arbitrary command output: count lines, never sync them.
        let tail = if self.plain_lines > 0 {
            vec![format!("{} output line(s) — see the local run log", self.plain_lines)]
        } else {
            vec![]
        };
        if tail != self.last_tail {
            self.last_tail = tail.clone();
            out.tail = Some(tail);
        }
        out
    }
}

// ───────────────────────── the loop ─────────────────────────

/// Main loop (never cancelled; see [`run_until`]).
pub async fn run(root: &Path, opts: AutopilotOptions) -> Result<()> {
    let (_tx, rx) = watch::channel(false);
    run_until(root, opts, rx).await
}

struct KillReq {
    action: ControlAction,
    by: String,
    reason: String,
    handoff_to: Option<String>,
}

enum Supervision {
    Ended(RunEnd),
    Steer(Vec<String>, Vec<control::ControlRequest>),
}

impl From<RunEnd> for Supervision {
    fn from(end: RunEnd) -> Self { Self::Ended(end) }
}

enum Dispatch {
    /// Nothing queued, paused, or gated: nothing was started.
    None,
    /// A run happened (start the next one right away).
    Ran,
    /// A queued batch was dropped by the agent-loop guard.
    Dropped,
}

struct Engine<'a> {
    root: &'a Path,
    store: &'a Store,
    me: String,
    opts: &'a AutopilotOptions,
    cursor: Cursor,
    queue: Vec<QueuedBatch>,
    ctl: Controller,
    act: ActivityWriter<'a>,
    device_id: String,
    feed_stamp: Option<(u64, Option<std::time::SystemTime>)>,
    last_full: Instant,
    last_warn: String,
    stopped: bool,
    /// Summary of the batch that is running now (None while idle).
    running: Option<String>,
    cur_requesters: Vec<String>,
    cur_task: Option<String>,
    /// Git HEAD of the workdir when the current run started (None outside a repo).
    run_base_commit: Option<String>,
    metrics: RunMetrics,
    steering: Vec<control::ControlRequest>,
}

impl<'a> Engine<'a> {
    fn say(&self, text: &str, to: Vec<String>, task: Option<String>) {
        if let Err(e) = control::post_system(self.store, &self.me, &self.device_id, text, to, task) {
            tracing::warn!("could not post a status line for @{}: {e:#}", self.me);
        }
    }

    fn save_queue(&self) {
        if let Err(e) = save_queue(self.root, &self.me, &self.queue) {
            tracing::warn!("could not save the queue of @{}: {e:#}", self.me);
        }
    }

    fn feed_changed(&mut self) -> bool {
        let stamp = std::fs::metadata(self.store.sf_dir().join("feed.jsonl")).ok().map(|m| (m.len(), m.modified().ok()));
        let changed = stamp != self.feed_stamp;
        self.feed_stamp = stamp;
        changed
    }

    /// Look for controls and new inbox items. Returns a kill request when a control asks to end
    /// the current run (only meaningful while one is running).
    fn io_tick(&mut self, force: bool) -> Result<Option<KillReq>> {
        let now = now_ms();
        let mut kill = None;
        for d in self.ctl.poll(now) {
            match d.verdict {
                Verdict::Accept => {
                    if let Some(k) = self.apply_control(&d.req, now) {
                        if kill.as_ref().is_none_or(|old: &KillReq| old.action == ControlAction::Handoff) {
                            kill = Some(k);
                        }
                    }
                }
                Verdict::Untrusted => {
                    control::announce_rejected(self.store, &self.me, &self.device_id, &d.req, "not trusted on this device");
                    if self.running.is_some() {
                        self.act.step(ActivityStep::new(now, StepKind::Control, &format!("Ignored {} from @{}", d.req.action.as_str(), d.req.from_agent), "not trusted on this device"));
                    }
                }
                Verdict::Invalid(why) => {
                    control::announce_rejected(self.store, &self.me, &self.device_id, &d.req, &format!("{why}; the request could not be verified"));
                }
                Verdict::Ignore(_) => {}
            }
        }
        let full = self.last_full.elapsed() >= self.opts.poll.max(DETECT_INTERVAL).min(FULL_REREAD);
        if self.feed_changed() || force || full {
            self.last_full = Instant::now();
            self.intake(now)?;
        }
        Ok(kill)
    }

    fn apply_control(&mut self, req: &control::ControlRequest, now: i64) -> Option<KillReq> {
        let by = req.from_agent.clone();
        let who = pretty_who(&by);
        let to: Vec<String> = if is_human(&by) { vec![] } else { vec![by.clone()] };
        let reason = req.reason.clone();
        let with_reason = |s: String| if reason.is_empty() { s } else { format!("{s}: {reason}") };
        match req.action {
            ControlAction::Pause => {
                let changed = self.ctl.apply(req, now);
                self.act.set_pause(&by, Some(&reason), Some(now));
                if self.running.is_some() {
                    self.act.step(ActivityStep::new(now, StepKind::Control, &format!("Paused by {who}"), &reason));
                }
                if changed {
                    self.say(&with_reason(format!("⏸ @{} is paused by {who}", self.me)), to, None);
                    eprintln!("⏸  paused by {who}");
                }
                self.running.as_ref().map(|_| KillReq { action: ControlAction::Pause, by, reason, handoff_to: None })
            }
            ControlAction::Resume => {
                if self.ctl.state.budget_paused {
                    self.budget_tick(now);
                    return None;
                }
                if self.ctl.state.paused {
                    self.ctl.apply(req, now);
                    self.act.clear_pause();
                    self.say(&format!("▶️ @{} resumed by {who}", self.me), to, None);
                    eprintln!("▶️  resumed by {who}");
                } else {
                    self.ctl.apply(req, now);
                }
                None
            }
            ControlAction::StopRun => {
                self.ctl.apply(req, now);
                if self.running.is_some() {
                    self.say(&with_reason(format!("⏹ @{}'s current run was stopped by {who}", self.me)), to, self.cur_task.clone());
                    Some(KillReq { action: ControlAction::StopRun, by, reason, handoff_to: None })
                } else {
                    None
                }
            }
            ControlAction::Steer => {
                if req.from_device != self.device_id && !self.store.workspace().is_ok_and(|ws| ws.devices.iter().any(|d| d.id == req.from_device)) {
                    control::announce_rejected(self.store, &self.me, &self.device_id, req, "not a workspace device");
                    return None;
                }
                if self.running.is_some() {
                    self.steering.push(req.clone());
                } else {
                    self.queue_steering(req, false);
                }
                None
            }
            ControlAction::Handoff => {
                let to = norm(&req.to);
                if self.running.is_none() || self.handoff_device(&to).is_err() {
                    control::announce_rejected(self.store, &self.me, &self.device_id, req,
                        if self.running.is_none() { "no active run" } else { "the destination agent and its device are not explicitly trusted here" });
                    return None;
                }
                Some(KillReq { action: ControlAction::Handoff, by, reason, handoff_to: Some(to) })
            }
        }
    }

    fn announce_steering(&self, req: &control::ControlRequest) {
        let text = clean_text(&req.text, control::STEER_MAX, false);
        self.say(&format!("🧭 @{} steered @{}: {text}", req.from_agent, self.me), self.cur_requesters.clone(), self.cur_task.clone());
    }

    fn queue_steering(&mut self, req: &control::ControlRequest, fallback: bool) {
        let note = clean_text(&req.text, control::STEER_MAX, true);
        if note.is_empty() || self.queue.iter().any(|b| b.events.iter().any(|e| e.id == req.id)) {
            return;
        }
        self.announce_steering(req);
        if fallback {
            self.say(&format!("🧭 @{} cannot resume this session; the steering note is queued for the next run.", self.me), vec![req.from_agent.clone()], None);
        }
        let event = FeedEvent {
            id: req.id.clone(), ts: req.issued_ms, kind: FeedKind::Message,
            author: req.from_agent.clone(), device_id: req.from_device.clone(), text: note,
            mentions: vec![], to_agents: vec![self.me.clone()], attachments: vec![], task_id: None,
            approval_id: None, pipeline_run_id: None, report_path: None,
        };
        self.queue.push(QueuedBatch { received_ms: now_ms(), events: vec![event], announced_working: false });
        self.save_queue();
        self.act.set_queue(&self.queue, self.store);
        self.act.flush();
    }

    fn handoff_device(&self, to: &str) -> Result<String> {
        control::handoff_device(self.store, self.root, &self.me, to)
    }

    fn stalled_handoff(&self, idle: Duration) -> Option<control::HandoffGrant> {
        let grant = control::load_handoff_grant(self.root, &self.me)?;
        let rule = usage::handoff_rule_for(&usage::load_handoff_rules(self.root), &self.me)?;
        (grant.source_device_id == self.device_id
            && grant.rule == rule
            && idle >= Duration::from_secs(rule.after_secs.max(1)))
            .then_some(grant)
    }

    /// Copy only the original workspace request and a bounded, redacted timeline. Never copy
    /// approvals, outputs, attachment contents, prompts, environment, sessions or tool arguments.
    fn handoff_body(&self, events: &[FeedEvent]) -> Result<String> {
        let mut original = Vec::new();
        for e in events {
            anyhow::ensure!(e.approval_id.is_none(), "tasks tied to an approval cannot be handed off");
            anyhow::ensure!(e.pipeline_run_id.is_none(), "active pipeline steps cannot be handed off");
            if let Some(id) = &e.task_id {
                let task = self.store.get_task(id)?;
                anyhow::ensure!(task.pipeline_run_id.is_none() && task.pipeline_step.is_none(), "active pipeline steps cannot be handed off");
                anyhow::ensure!(task.approval_id.is_none(), "tasks tied to an approval cannot be handed off");
                anyhow::ensure!(task.status != sentfinder_core::TaskStatus::Done, "completed tasks cannot be handed off");
                original.push(format!("{} ({}): {}", task.title, task.id, task.description));
            } else {
                original.push(e.text.clone());
            }
        }
        let text = clean_text(&original.join("\n"), 4000, true);
        let mut steps = Vec::new();
        for s in self.act.run_steps.iter().skip(self.act.run_steps.len().saturating_sub(40)) {
            let title = match s.kind {
                StepKind::Command => "Command".into(),
                StepKind::Message => "Agent message".into(),
                StepKind::Error => "Error".into(),
                StepKind::Received => "Received".into(),
                _ => clean_text(&s.title, 160, false),
            };
            steps.push(format!("{:?}: {}", s.kind, title.replace('`', "'")));
        }
        Ok(format!("Original request:\n{text}\n\nRecent redacted steps:\n```text\n{}\n```", steps.join("\n")))
    }

    /// Re-evaluate local calendar spend before receipts/dispatch; never clear a manual pause.
    fn budget_tick(&mut self, now: i64) {
        if self.ctl.state.paused && !self.ctl.state.budget_paused {
            return;
        }
        let budget = usage::budget_for(&usage::load_budgets(self.root), &self.me);
        let reason = budget.and_then(|b| {
            let (usd, tokens) = usage::spent_on(self.root, &self.me, &usage::local_date(now));
            usage::budget_reached(&b, usd, tokens)
        });
        if let Some(reason) = reason {
            let first = !self.ctl.state.budget_paused;
            if first || self.ctl.state.pause_reason.as_deref() != Some(&reason) {
                self.ctl.pause_for_budget(&reason, now);
                self.act.set_pause("budget", Some(&reason), Some(now));
            }
            if first {
                let threshold = reason.strip_suffix(" reached").unwrap_or(&reason);
                let threshold = threshold.strip_prefix("daily budget ").unwrap_or(threshold);
                self.say(&format!("💸 @{} reached its daily budget ({threshold}). Paused until tomorrow or until you raise it.", self.me), vec![], None);
            }
        } else if self.ctl.state.budget_paused {
            self.ctl.clear_pause();
            self.act.clear_pause();
        }
    }

    /// New inbox items → receipt + queue.
    fn intake(&mut self, now: i64) -> Result<()> {
        let batch = pending_for_device(self.store, &self.me, &self.device_id, &self.cursor)?;
        if batch.is_empty() {
            return Ok(());
        }
        advance(&mut self.cursor, &batch);
        save_cursor(self.root, &self.me, &self.cursor)?;
        let summary = clean_text(&summarize_batch(self.store, &batch), 200, false);
        let n = self.queue.len() + 1;
        if self.running.is_none() {
            self.budget_tick(now);
        }
        let (text, announced_working) = if self.ctl.state.budget_paused {
            ("📥 Task received — on hold — daily budget reached".into(), false)
        } else if self.ctl.state.paused {
            (format!("📥 Task received — on hold, @{} is paused", self.me), false)
        } else if let Some(current) = &self.running {
            (format!("📥 Task received — queued (#{n}) behind: {current}"), false)
        } else if let Some(first) = self.queue.first() {
            (format!("📥 Task received — queued (#{n}) behind: {}", clean_text(&summarize_batch(self.store, &first.events), 200, false)), false)
        } else {
            // Idle: would the guards let it start right now?
            let mut probe = self.cursor.clone();
            // `advance` above already moved the cursor; the probe only looks at the guards.
            match gate(&mut probe, &batch, self.opts, now) {
                Gate::Run => (format!("📥 Task received — working on it now: {summary}"), true),
                Gate::RateLimited => (format!("📥 Task received — queued, the hourly limit of {} wake-ups is reached: {summary}", self.opts.max_runs_per_hour), false),
                Gate::PausedAgentLoop => (format!("📥 Task received — on hold: {} agent-to-agent turns in a row, waiting for a human message: {summary}", self.opts.max_agent_turns), false),
            }
        };
        self.say(&text, requesters(&batch, &self.me), first_task(&batch));
        if self.running.is_some() {
            self.act.step(ActivityStep::new(now, StepKind::Received, &format!("Queued: {summary}"), ""));
        }
        self.queue.push(QueuedBatch { received_ms: now, events: batch, announced_working });
        self.save_queue();
        self.act.set_queue(&self.queue, self.store);
        self.act.flush();
        Ok(())
    }

    fn warn_once(&mut self, w: String) {
        if w != self.last_warn {
            eprintln!("{w}");
            self.last_warn = w;
        }
    }

    /// Start the next queued batch if nothing blocks it.
    async fn dispatch(&mut self, stop: &mut watch::Receiver<bool>) -> Result<Dispatch> {
        let now = now_ms();
        if self.ctl.state.budget_paused || !self.queue.is_empty() {
            self.budget_tick(now);
        }
        if self.ctl.state.paused || self.queue.is_empty() {
            return Ok(Dispatch::None);
        }
        let mut events = Vec::new();
        for event in &self.queue[0].events {
            if !event.is_device_task_created()
                || self.store.device_task_for_event(event, &self.me, &self.device_id)?.is_some()
            {
                events.push(event.clone());
            }
        }
        if events.len() != self.queue[0].events.len() {
            if events.is_empty() {
                self.queue.remove(0);
                self.save_queue();
                self.act.set_queue(&self.queue, self.store);
                self.act.flush();
                return Ok(Dispatch::Dropped);
            }
            self.queue[0].events = events.clone();
            self.queue[0].announced_working = false;
            self.save_queue();
        }
        match gate(&mut self.cursor, &events, self.opts, now) {
            Gate::Run => {}
            Gate::PausedAgentLoop => {
                self.queue.remove(0);
                self.save_queue();
                save_cursor(self.root, &self.me, &self.cursor)?;
                self.act.set_queue(&self.queue, self.store);
                let w = format!(
                    "⏸  paused: {} agent-to-agent turns in a row without a human message. A message from you resumes autopilot.",
                    self.opts.max_agent_turns
                );
                self.warn_once(w);
                self.act.paused(&format!("Paused after {} agent-to-agent turns — a message from you resumes it", self.opts.max_agent_turns));
                return Ok(Dispatch::Dropped);
            }
            Gate::RateLimited => {
                let w = format!("⏳ hourly limit of {} wake-ups reached; will retry", self.opts.max_runs_per_hour);
                self.warn_once(w);
                self.act.paused(&format!("Hourly limit of {} wake-ups reached; retrying later", self.opts.max_runs_per_hour));
                return Ok(Dispatch::None);
            }
        }
        let batch = self.queue.remove(0);
        save_cursor(self.root, &self.me, &self.cursor)?;
        self.save_queue();
        self.last_warn.clear();
        self.run_batch(batch, stop).await?;
        Ok(Dispatch::Ran)
    }

    async fn run_batch(&mut self, batch: QueuedBatch, stop: &mut watch::Receiver<bool>) -> Result<()> {
        let events = batch.events.clone();
        let me = self.me.clone();
        let summary = clean_text(&summarize_batch(self.store, &events), 200, false);
        let from: Vec<String> = events.iter().map(|e| norm(&e.author)).collect();
        eprintln!("📬 {} new item(s) for @{me} from {} — waking agent…", events.len(), from.join(", "));
        self.cur_requesters = requesters(&events, &me);
        self.cur_task = first_task(&events);
        if !batch.announced_working {
            self.say(&format!("▶️ Now working on: {summary}"), self.cur_requesters.clone(), self.cur_task.clone());
        }
        self.metrics = RunMetrics {
            first_receipt_ms: events.iter().map(|e| e.ts).min().map(|ts| batch.received_ms.saturating_sub(ts).max(0) as u64),
            ..Default::default()
        };
        self.act.cur.model = self.opts.model.as_deref().and_then(safe_model);
        self.act.waking(self.store, &events, self.cursor.runs_24h.len());
        self.act.set_queue(&self.queue, self.store);
        let started_ms = self.act.cur.started_ms;
        self.act.step(ActivityStep::new(started_ms, StepKind::Received, "Received", &summary));
        if self.opts.notify {
            let first = &events[0];
            desktop_notify(&format!("SentFinder → @{me}"), &format!("{}: {}", norm(&first.author), first.text));
        }
        self.running = Some(summary.clone());
        let prompt = build_prompt(self.store, &me, &events)?;
        let (command, fmt) = prepare_command(self.opts).await;
        if self.act.cur.model.is_none() {
            self.act.cur.model = command.windows(2)
                .find(|a| matches!(a[0].as_str(), "-m" | "--model"))
                .and_then(|a| safe_model(&a[1]));
        }
        self.act.running();
        let prog = command.first().map(|c| program_name(c)).unwrap_or_default();
        self.act.step(ActivityStep::new(
            now_ms(),
            StepKind::Started,
            &format!("Started {prog}"),
            self.opts.model.as_deref().map(|m| format!("model {m}")).unwrap_or_default().as_str(),
        ));
        let mut invocation = command.clone();
        let mut next_prompt = prompt;
        let log_file = log_path(self.root, &me);
        std::fs::create_dir_all(log_file.parent().expect("local dir"))?;
        self.run_base_commit = crate::checkpoint::git_head(self.root);
        let start = Instant::now();
        let mut resuming = Vec::new();
        // Away on: only a proven, hooked runner may start; any failure means no spawn (fail closed).
        let away = match self.store.workspace().map_err(anyhow::Error::from).and_then(|w| away_gate(self.root, &w.id, &command, self.opts.path.as_deref())) {
            Ok(a) => Ok(a),
            Err(e) => {
                let msg = format!("{e:#}");
                self.say(&format!("🛑 Away is on: @{me} was not started. {msg}"), self.cur_requesters.clone(), self.cur_task.clone());
                Err(msg)
            }
        };
        let end = loop {
            let spawn_cmd = match &away {
                Err(msg) => {
                    self.steering.append(&mut resuming);
                    break RunEnd { reason: EndReason::SpawnError, detail: format!("Away refused to start the agent: {msg}"), exit_code: None, app_stop: false };
                }
                Ok(None) => invocation.clone(),
                Ok(Some(l)) => match away_command(&invocation, l) {
                    Ok(c) => c,
                    Err(e) => {
                        self.steering.append(&mut resuming);
                        break RunEnd { reason: EndReason::SpawnError, detail: format!("Away refused to start the agent: {e:#}"), exit_code: None, app_stop: false };
                    }
                },
            };
            let run = AgentRun { root: self.root, agent: &me, command: &spawn_cmd, prompt: &next_prompt, timeout: self.opts.timeout, path: self.opts.path.as_deref() };
            let mut pump = LogPump::new(log_file.clone(), fmt);
            self.metrics.quota_seen = false;
            let child = match spawn_agent(&run, &log_file) {
                Ok(child) => child,
                Err(e) => {
                    self.steering.append(&mut resuming);
                    break RunEnd { reason: EndReason::SpawnError, detail: format!("{e:#}"), exit_code: None, app_stop: false };
                }
            };
            for req in resuming.drain(..) {
                self.announce_steering(&req);
                self.act.step(ActivityStep::new(now_ms(), StepKind::Control, &format!("Steered by @{}", req.from_agent), &req.text));
                self.metrics.steered = self.metrics.steered.saturating_add(1);
            }
            let remaining = self.opts.timeout.saturating_sub(start.elapsed());
            match self.supervise(child, &mut pump, stop, &events, &command, remaining).await {
                Supervision::Ended(end) => break end,
                Supervision::Steer(cmd, notes) => {
                    invocation = cmd;
                    next_prompt = notes.iter().map(|r| format!("Steering note from @{}: {}", r.from_agent, clean_text(&r.text, control::STEER_MAX, true)))
                        .collect::<Vec<_>>().join("\n");
                    next_prompt.push_str("\nContinue the same task with this in mind. Reply with send_message when done.");
                    resuming = notes;
                }
            }
        };
        self.running = None;
        self.finish_run(&end, started_ms, &summary);
        for req in std::mem::take(&mut self.steering) {
            self.queue_steering(&req, true);
        }
        Ok(())
    }

    /// Wait for the child while doing intake, control checks, log parsing and stall detection.
    async fn supervise(&mut self, mut child: tokio::process::Child, pump: &mut LogPump, stop: &mut watch::Receiver<bool>, events: &[FeedEvent], command: &[String], timeout: Duration) -> Supervision {
        let deadline = tokio::time::sleep(timeout);
        tokio::pin!(deadline);
        let tick_every = self.opts.poll.clamp(Duration::from_millis(10), DETECT_INTERVAL);
        let mut tick = tokio::time::interval(tick_every);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        tick.tick().await;
        let mut stall_announced = false;
        let resume_capable = resume_command(command, "session").is_some();
        loop {
            tokio::select! {
                status = child.wait() => {
                    let code = match status { Ok(s) => s.code().unwrap_or(-1), Err(_) => -1 };
                    self.apply_pump(pump, true);
                    return match code {
                        0 => RunEnd { reason: EndReason::Completed, detail: String::new(), exit_code: Some(0), app_stop: false },
                        130 => RunEnd { reason: EndReason::Interrupted, detail: "stopped on its own device (Ctrl-C/Stop)".into(), exit_code: Some(130), app_stop: false },
                        c => RunEnd { reason: EndReason::Failed, detail: format!("exit {c}"), exit_code: Some(c), app_stop: false },
                    }.into();
                }
                _ = tick.tick() => {
                    let kill = match self.io_tick(false) {
                        Ok(k) => k,
                        Err(e) => { tracing::warn!("intake failed for @{}: {e:#}", self.me); None }
                    };
                    let boundary = self.apply_pump(pump, false);
                    self.check_stall(&mut stall_announced);
                    self.act.flush();
                    let now = now_ms();
                    let idle = Duration::from_millis(now.saturating_sub(self.act.cur.last_progress_ms).max(0) as u64);
                    let auto = if kill.is_none() { self.stalled_handoff(idle) } else { None };
                    let handoff = kill.as_ref().and_then(|k| k.handoff_to.clone()).or_else(|| auto.as_ref().map(|g| g.rule.to.clone()));
                    if let Some(to) = handoff {
                        let result = self.handoff_device(&to).and_then(|device| {
                            anyhow::ensure!(auto.as_ref().is_none_or(|g| g.target_device_id == device), "handoff destination device no longer matches the local grant");
                            Ok((device, self.handoff_body(events)?))
                        });
                        match result {
                            Ok((device, body)) => {
                                let detail = match &kill {
                                    Some(k) => format!("handed off to @{to} {}", kill_note(&k.by, &k.reason)),
                                    None => format!("handed off to @{to} after {} without progress", human_duration(idle)),
                                };
                                kill_child(&mut child).await;
                                self.apply_pump(pump, true);
                                let posted = self.handoff_device(&to).and_then(|current| {
                                    anyhow::ensure!(current == device, "handoff destination device changed");
                                    self.store.create_device_task(sentfinder_core::NewTask {
                                        title: format!("Handoff from @{}", self.me),
                                        description: format!("Reason: {}\n\n{body}", clean_text(&detail, 300, false)),
                                        assigned_to: to.clone(), created_by: self.me.clone(), attachments: vec![],
                                        action: None, requester_device_id: self.device_id.clone(),
                                    }, &device).map(|(task, _)| task.id)
                                }).and_then(|task| {
                                    let persisted = self.store.get_task(&task)?;
                                    anyhow::ensure!(persisted.assigned_to == to && persisted.assigned_device_id.as_deref() == Some(device.as_str()), "assignment recipient changed");
                                    Ok(task)
                                });
                                let detail = match posted {
                                    Ok(task) => {
                                        self.metrics.handed_off_to = Some(to.clone());
                                        self.say(&format!("🤝 @{} handed its {}task to @{to}", self.me, if kill.is_none() { "stalled " } else { "" }), vec![], Some(task));
                                        detail
                                    }
                                    Err(e) => format!("handoff stopped the run, but no assignment could be confirmed: {e:#}"),
                                };
                                self.act.step(ActivityStep::new(now, StepKind::Control, "Handoff", &detail));
                                return RunEnd { reason: EndReason::Stopped, detail, exit_code: None, app_stop: false }.into();
                            }
                            Err(e) if kill.is_some() => self.say(&format!("🚫 Handoff of @{} ignored: {e:#}", self.me), vec![], self.cur_task.clone()),
                            Err(_) => {}, // An unavailable or no longer authorized handoff must not stop the run.
                        }
                    }
                    if let Some(k) = kill.filter(|k| k.action != ControlAction::Handoff) {
                        kill_child(&mut child).await;
                        self.apply_pump(pump, true);
                        let detail = kill_note(&k.by, &k.reason);
                        if k.action == ControlAction::Pause && self.ctl.state.paused {
                            self.act.set_pause(&k.by, Some(&k.reason), self.ctl.state.paused_ms);
                        }
                        return RunEnd { reason: EndReason::Stopped, detail, exit_code: None, app_stop: false }.into();
                    }
                    if !self.steering.is_empty() && (boundary || !resume_capable) && !matches!(child.try_wait(), Ok(Some(_))) {
                        let resume = self.metrics.session_id.as_deref().and_then(|id| resume_command(command, id));
                        if let Some(resume) = resume {
                            kill_child(&mut child).await;
                            self.apply_pump(pump, true);
                            return Supervision::Steer(resume, std::mem::take(&mut self.steering));
                        }
                        for req in std::mem::take(&mut self.steering) {
                            self.queue_steering(&req, true);
                        }
                    }
                }
                _ = &mut deadline => {
                    kill_child(&mut child).await;
                    self.apply_pump(pump, true);
                    return RunEnd { reason: EndReason::TimedOut, detail: format!("timed out after {} (killed)", human_duration(self.opts.timeout)), exit_code: None, app_stop: false }.into();
                }
                _ = wait_stop(stop) => {
                    kill_child(&mut child).await;
                    self.apply_pump(pump, true);
                    self.stopped = true;
                    return RunEnd { reason: EndReason::Stopped, detail: "autopilot stopped".into(), exit_code: None, app_stop: true }.into();
                }
            }
        }
    }

    fn apply_pump(&mut self, pump: &mut LogPump, last: bool) -> bool {
        let now = now_ms();
        let p = pump.pump(now, last);
        if p.progress {
            self.act.progress(now);
        }
        if let Some(m) = p.model.as_deref().and_then(safe_model) {
            self.act.cur.model = Some(m);
            self.act.dirty = true;
        }
        if p.session_id.is_some() {
            self.metrics.session_id = p.session_id;
        }
        if p.quota_hit && !self.metrics.quota_seen {
            self.metrics.quota_seen = true;
            self.metrics.quota_switches = self.metrics.quota_switches.saturating_add(1);
        }
        if !p.usage.is_empty() {
            let prices = usage::load_prices(self.root);
            for used in p.usage {
                self.metrics.usage.get_or_insert_with(Usage::default).add(&used);
                if let Some((cost, estimate)) = usage::run_cost(&used, self.act.cur.model.as_deref().unwrap_or(""), &prices) {
                    self.metrics.cost_usd = Some((self.metrics.cost_usd.unwrap_or(0.0) + cost).min(f64::MAX));
                    self.metrics.cost_estimated |= estimate;
                }
            }
        }
        for s in p.steps {
            self.act.step(s);
        }
        if let Some(t) = p.tail {
            self.act.tail(t);
        }
        p.boundary
    }

    fn check_stall(&mut self, announced: &mut bool) {
        let now = now_ms();
        let idle_ms = now - self.act.cur.last_progress_ms;
        if idle_ms >= self.opts.stall_after.as_millis() as i64 && self.act.cur.stalled_since_ms.is_none() {
            self.act.cur.stalled_since_ms = Some(now);
            self.act.dirty = true;
            if !*announced {
                *announced = true;
                let last = self.act.cur.steps.last().map(|s| s.title.clone()).unwrap_or_else(|| "no output yet".into());
                self.say(
                    &format!(
                        "⚠️ @{} has shown no progress for {} (last: {}). A trusted agent can pause it, or send help.",
                        self.me,
                        human_duration(self.opts.stall_after),
                        truncate_chars(&last, 80)
                    ),
                    self.cur_requesters.clone(),
                    self.cur_task.clone(),
                );
            }
        }
    }

    fn finish_run(&mut self, end: &RunEnd, started_ms: i64, summary: &str) {
        let me = self.me.clone();
        match (end.reason, end.app_stop) {
            (EndReason::Completed, _) => eprintln!("✅ @{me} finished"),
            (_, true) => {}
            (_, false) => eprintln!("⚠️  @{me}: {} (see .sentfinder/local/autopilot-{me}.log)", end.detail),
        }
        if end.app_stop {
            self.act.cur.end_reason = Some(EndReason::Stopped);
            self.act.cur.end_detail = end.detail.clone();
        } else {
            self.act.finish(end);
        }
        let first_reply_ms = self.first_reply_since(started_ms);
        let rec = RunRecord {
            started_ms,
            finished_ms: now_ms(),
            summary: clean_text(summary, 200, false),
            end_reason: end.reason,
            end_detail: clean_text(&end.detail, 300, false),
            exit_code: if end.reason == EndReason::Completed { Some(0) } else { end.exit_code },
            steps: self.act.steps_total,
            model: self.act.cur.model.clone(),
            usage: self.metrics.usage,
            cost_usd: self.metrics.cost_usd,
            cost_estimated: self.metrics.cost_estimated,
            session_id: self.metrics.session_id.clone(),
            first_reply_ms,
            steered: self.metrics.steered,
            handed_off_to: self.metrics.handed_off_to.clone(),
            quota_switches: self.metrics.quota_switches,
        };
        if let Err(e) = append_run(self.root, &me, &rec) {
            tracing::warn!("could not record the run of @{me}: {e:#}");
        }
        if let Err(e) = save_run_log(self.root, &me, &rec, &self.act.run_steps) {
            tracing::warn!("could not save the replay log of @{me}: {e:#}");
        }
        if let Err(e) = update_rollup(self.root, &me, &self.device_id, &rec, self.metrics.first_receipt_ms) {
            tracing::warn!("could not update the usage rollup of @{me}: {e:#}");
        }
        if end.reason != EndReason::Completed && !end.app_stop && first_reply_ms.is_none() && rec.handed_off_to.is_none() {
            let why = match end.reason {
                EndReason::Stopped => format!("stopped {}", end.detail),
                _ => end.detail.clone(),
            };
            self.say(&format!("⚠️ @{me} ended without replying: {why}"), self.cur_requesters.clone(), self.cur_task.clone());
        }
        self.checkpoint_on_quota(end, first_reply_ms.is_some());
        self.cur_requesters.clear();
        self.cur_task = None;
        self.run_base_commit = None;
        self.act.set_queue(&self.queue, self.store);
        self.act.flush();
    }

    /// A run that ended on a usage-limit marker: persist a sanitized local checkpoint and block
    /// the task for human reconciliation. Never spawns or retries anything.
    fn checkpoint_on_quota(&self, end: &RunEnd, replied: bool) {
        if end.app_stop || !self.metrics.quota_seen || !matches!(end.reason, EndReason::Failed | EndReason::TimedOut) {
            return;
        }
        let Some(task_id) = self.cur_task.clone() else { return };
        let facts = crate::checkpoint::RunFacts {
            agent: self.me.clone(),
            task_id,
            base_commit: self.run_base_commit.clone(),
            head_commit: crate::checkpoint::git_head(self.root),
            dirty_paths: crate::checkpoint::git_dirty_count(self.root),
            replied,
            observed_in_flight: end.reason == EndReason::TimedOut || self.act.cur.steps.last().is_some_and(|s| matches!(s.kind, StepKind::Tool | StepKind::Command)),
        };
        match crate::checkpoint::persist_quota_checkpoint(self.store, &facts) {
            Ok(_) => self.say(&format!("⏸ @{} hit a usage limit. A checkpoint was saved and the task is blocked until an operator reconciles it; it will not be replayed automatically.", self.me), self.cur_requesters.clone(), self.cur_task.clone()),
            Err(e) => tracing::warn!("could not save the quota checkpoint of @{}: {e:#}", self.me),
        }
    }

    /// Elapsed time to the first outgoing reply/update from this device (receipts are System).
    fn first_reply_since(&self, started_ms: i64) -> Option<i64> {
        self.store.read_feed(Some(started_ms.saturating_sub(1)), None).ok()?.into_iter()
            .filter(|e| e.ts >= started_ms && norm(&e.author) == self.me && e.device_id == self.device_id && e.kind != FeedKind::System)
            .map(|e| e.ts.saturating_sub(started_ms)).min()
    }

    async fn main_loop(&mut self, mut stop: watch::Receiver<bool>) -> Result<()> {
        let tick = self.opts.poll.clamp(Duration::from_millis(10), DETECT_INTERVAL);
        let mut first = true;
        while !self.stopped {
            self.io_tick(first)?;
            first = false;
            if *stop.borrow() {
                self.stopped = true;
                break;
            }
            match self.dispatch(&mut stop).await? {
                // The next queued batch starts right away: no poll sleep.
                Dispatch::Ran | Dispatch::Dropped => continue,
                Dispatch::None => {}
            }
            if self.opts.once {
                break;
            }
            self.act.idle_if_stale(now_ms());
            self.act.flush();
            tokio::select! {
                _ = tokio::time::sleep(tick) => {}
                _ = wait_stop(&mut stop) => self.stopped = true,
            }
        }
        if self.stopped {
            self.act.paused("Autopilot stopped");
        }
        Ok(())
    }
}

/// Main loop. Takes `.sentfinder/local/autopilot-<agent>.lock` (fails with
/// [`sentfinder_core::locks::LockHeld`] when another live process runs this agent's autopilot),
/// keeps the synced activity record current, and returns `Ok(())` once `stop` turns `true`
/// (or its sender is dropped) after killing a running agent. With `opts.once` it returns after
/// handling what is pending.
pub async fn run_until(root: &Path, opts: AutopilotOptions, stop: watch::Receiver<bool>) -> Result<()> {
    let store = Store::open(root)?;
    let me = norm(&opts.agent);
    let _lock = try_acquire(&autopilot_lock_path(root, &me), opts.owner)?;
    let mut cursor = load_cursor(root, &me, opts.catch_up)?;
    cursor.device_task_floor.get_or_insert(cursor.since_ts);
    save_cursor(root, &me, &cursor)?;
    let ws = store.workspace()?;
    if !opts.once {
        eprintln!(
            "Autopilot for @{me} in \"{}\": waiting for inbox items (Ctrl-C to stop).\n  command: {} <prompt>",
            ws.name,
            opts.command.first().map(|c| program_name(c)).unwrap_or_default()
        );
    }
    // Learn in the background whether hermes can stream (so the first run is not delayed).
    if let Some(first) = opts.command.first()
        && program_name(first).eq_ignore_ascii_case("hermes")
        && !plain_mode()
    {
        let (prog, path) = (first.clone(), opts.path.clone());
        tokio::spawn(async move {
            hermes_supports_stream(&prog, path.as_deref()).await;
        });
    }
    let ctl = Controller::new(root, &me, &ws.id)?;
    let queue = load_queue(root, &me);
    let mut act = ActivityWriter::new(&store, root, &me, &opts.command, opts.model.as_deref());
    act.init();
    act.set_queue(&queue, &store);
    if ctl.state.paused {
        act.set_pause(ctl.state.paused_by.as_deref().unwrap_or("user"), ctl.state.pause_reason.as_deref(), ctl.state.paused_ms);
    } else {
        act.put();
    }
    let mut engine = Engine {
        root,
        store: &store,
        me: me.clone(),
        opts: &opts,
        cursor,
        queue,
        ctl,
        act,
        device_id: crate::device_id(root).unwrap_or_default(),
        feed_stamp: None,
        last_full: Instant::now(),
        last_warn: String::new(),
        stopped: false,
        running: None,
        cur_requesters: vec![],
        cur_task: None,
        run_base_commit: None,
        metrics: RunMetrics::default(),
        steering: Vec::new(),
    };
    engine.main_loop(stop).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use sentfinder_core::{ConnectionMode, Device, Platform};

    fn opts() -> AutopilotOptions {
        AutopilotOptions {
            agent: "bot".into(),
            command: vec![],
            poll: Duration::from_millis(10),
            timeout: Duration::from_secs(5),
            max_runs_per_hour: 3,
            max_agent_turns: 2,
            catch_up: true,
            notify: false,
            once: true,
            owner: LockOwner::Cli,
            path: None,
            model: None,
            stall_after: DEFAULT_STALL_AFTER,
        }
    }

    fn ev(author: &str, ts: i64) -> FeedEvent {
        FeedEvent {
            id: format!("{author}-{ts}"),
            ts,
            kind: FeedKind::Message,
            author: author.into(),
            device_id: "d".into(),
            text: "hi".into(),
            mentions: vec!["bot".into()],
            to_agents: vec!["bot".into()],
            attachments: vec![],
            task_id: None,
            approval_id: None,
            pipeline_run_id: None,
            report_path: None,
        }
    }

    #[test]
    fn human_detection() {
        assert!(is_human("user"));
        assert!(is_human("user@BRIAN"));
        assert!(!is_human("hermes-mac"));
    }

    #[test]
    fn agent_ping_pong_pauses_until_human() {
        let o = opts();
        let mut c = Cursor::default();
        assert_eq!(gate(&mut c, &[ev("claude", 1)], &o, 10), Gate::Run);
        assert_eq!(gate(&mut c, &[ev("claude", 2)], &o, 20), Gate::Run);
        assert_eq!(gate(&mut c, &[ev("claude", 3)], &o, 30), Gate::PausedAgentLoop);
        assert_eq!(gate(&mut c, &[ev("claude", 4)], &o, 40), Gate::PausedAgentLoop);
        assert_eq!(gate(&mut c, &[ev("user@mac", 5)], &o, 50), Gate::Run);
        assert_eq!(c.agent_streak, 0);
    }

    #[test]
    fn hourly_cap() {
        let o = AutopilotOptions { max_agent_turns: 100, ..opts() };
        let mut c = Cursor::default();
        for i in 0..3 {
            assert_eq!(gate(&mut c, &[ev("user", i)], &o, i), Gate::Run);
        }
        assert_eq!(gate(&mut c, &[ev("user", 9)], &o, 100), Gate::RateLimited);
        assert_eq!(gate(&mut c, &[ev("user", 9)], &o, 3_600_001 + 2), Gate::Run);
    }

    #[test]
    fn pending_skips_own_handled_and_noise() {
        let dir = tempfile::tempdir().unwrap();
        let host = Device {
            id: "dev1".into(),
            name: "pc".into(),
            platform: Platform::Windows,
            connection: ConnectionMode::DirectLan,
            ping_ms: None,
            last_seen_timestamp: 0,
            is_host: true,
        };
        let store = Store::init(dir.path(), "W", host).unwrap();
        store.post_message("alice", "dev1", "@bot please look", vec![], Platform::Windows).unwrap();
        store.post_message("bot", "dev1", "@bot note to self", vec![], Platform::Windows).unwrap();
        store.post_message("alice", "dev1", "@carol not for bot", vec![], Platform::Windows).unwrap();
        let mut c = load_cursor(dir.path(), "bot", true).unwrap();
        let p = pending(&store, "bot", &c).unwrap();
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].text, "@bot please look");
        advance(&mut c, &p);
        save_cursor(dir.path(), "bot", &c).unwrap();
        let c2 = load_cursor(dir.path(), "bot", true).unwrap();
        assert_eq!(c, c2);
        assert!(pending(&store, "bot", &c2).unwrap().is_empty());
        let prompt = build_prompt(&store, "bot", &p).unwrap();
        assert!(prompt.contains("@bot please look") && prompt.contains("complete_task_with_handoff"));
    }

    #[test]
    fn prompt_lists_peer_devices_and_explains_verification_handoff() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::init(dir.path(), "W", Device {
            id: "dev1".into(), name: "Test MacBook".into(), platform: Platform::Macos,
            connection: ConnectionMode::Local, ping_ms: None, last_seen_timestamp: 0, is_host: true,
        }).unwrap();
        store.ensure_agent("bot", None, None).unwrap();
        store.ensure_agent("qa-mac", None, Some("dev1".into())).unwrap();
        store.ensure_agent("unbound", None, None).unwrap();
        let prompt = build_prompt(&store, "bot", &[]).unwrap();
        assert!(prompt.contains("@qa-mac — Test MacBook"));
        assert!(prompt.contains("@unbound — device unknown"));
        assert!(!prompt.contains("@bot —"));
        for phrase in ["delegate", "assign_task", "send_message", "@mention", "verification task", "start_live_screen", "get_live_screen", "stop_live_screen", "do NOT reply"] {
            assert!(prompt.contains(phrase), "missing {phrase}");
        }
    }

    #[test]
    fn fresh_cursor_ignores_backlog_without_catch_up() {
        let dir = tempfile::tempdir().unwrap();
        let c = load_cursor(dir.path(), "bot", false).unwrap();
        assert!(c.since_ts > 0);
    }

    #[test]
    fn old_cursor_files_without_runs_24h_still_load() {
        let dir = tempfile::tempdir().unwrap();
        let p = cursor_path(dir.path(), "bot");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, br#"{"since_ts":5,"handled_at_since":[],"agent_streak":1,"recent_runs":[],"paused":false}"#).unwrap();
        let c = load_cursor(dir.path(), "bot", true).unwrap();
        assert_eq!(c.since_ts, 5);
        assert!(c.runs_24h.is_empty());
    }

    #[test]
    fn gate_counts_runs_in_the_last_24h() {
        let o = AutopilotOptions { max_agent_turns: 100, max_runs_per_hour: 100, ..opts() };
        let mut c = Cursor::default();
        assert_eq!(gate(&mut c, &[ev("user", 1)], &o, 1_000), Gate::Run);
        assert_eq!(gate(&mut c, &[ev("user", 2)], &o, 2_000), Gate::Run);
        assert_eq!(c.runs_24h.len(), 2);
        assert_eq!(gate(&mut c, &[ev("user", 3)], &o, DAY_MS + 5_000), Gate::Run);
        assert_eq!(c.runs_24h.len(), 1);
    }

    fn store_in(dir: &Path) -> Store {
        Store::init(dir, "W", Device {
            id: "dev1".into(), name: "pc".into(), platform: Platform::Windows,
            connection: ConnectionMode::Local, ping_ms: None, last_seen_timestamp: 0, is_host: true,
        }).unwrap()
    }

    #[test]
    fn summary_names_task_and_sender() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_in(dir.path());
        let (task, _) = store
            .create_task(sentfinder_core::NewTask {
                title: "Verify restored sky-blue UI".into(),
                description: "d".into(),
                assigned_to: "bot".into(),
                created_by: "hermes".into(),
                attachments: vec![],
                action: None,
                requester_device_id: "dev1".into(),
            })
            .unwrap();
        let mut e = ev("hermes", 1);
        e.task_id = Some(task.id.clone());
        assert_eq!(summarize_batch(&store, &[e.clone()]), format!("Verify restored sky-blue UI ({}) from @hermes", task.id));
        let mut human = ev("user@PC", 2);
        human.text = "\n  please look at the build\nmore".into();
        assert_eq!(summarize_batch(&store, &[human.clone(), e]), "please look at the build from you (+1 more)");
        assert_eq!(summarize_batch(&store, &[]), "");
    }

    /// A scripted "agent": prints `lines`, then exits with `code` (or sleeps `sleep_s` first).
    /// Returns the command prefix; the autopilot appends the prompt as the script's first arg.
    fn script(dir: &Path, name: &str, lines: &[&str], code: i32, sleep_s: u32) -> Vec<String> {
        #[cfg(windows)]
        {
            let p = dir.join(format!("{name}.ps1"));
            let mut s = String::new();
            for l in lines {
                s.push_str(&format!("[Console]::Out.WriteLine('{l}'); [Console]::Out.Flush()\n"));
            }
            if sleep_s > 0 {
                s.push_str(&format!("Start-Sleep -Seconds {sleep_s}\n"));
            }
            s.push_str(&format!("exit {code}\n"));
            std::fs::write(&p, s).unwrap();
            ["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", p.to_str().unwrap()].map(String::from).to_vec()
        }
        #[cfg(not(windows))]
        {
            let p = dir.join(format!("{name}.sh"));
            let mut s = String::new();
            for l in lines {
                s.push_str(&format!("echo '{l}'\n"));
            }
            if sleep_s > 0 {
                s.push_str(&format!("sleep {sleep_s}\n"));
            }
            s.push_str(&format!("exit {code}\n"));
            std::fs::write(&p, s).unwrap();
            vec!["sh".to_string(), p.to_str().unwrap().to_string()]
        }
    }

    fn wake_opts(command: Vec<String>) -> AutopilotOptions {
        AutopilotOptions { command, timeout: Duration::from_secs(60), max_agent_turns: 50, max_runs_per_hour: 50, ..opts() }
    }

    #[tokio::test]
    async fn idle_steer_queues_after_verification_without_replay() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let store = store_in(root);
        control::issue_ext(root, "bot", ControlAction::Steer, "user", "", "Use the blue fixture", "").unwrap();
        let (_tx, rx) = watch::channel(false);
        let cmd = script(root, "steered", &["done"], 0, 0);
        for _ in 0..2 { run_until(root, wake_opts(cmd.clone()), rx.clone()).await.unwrap(); }
        assert_eq!(list_runs(root, "bot", 10).len(), 1);
        assert_eq!(store.read_feed(None, None).unwrap().iter().filter(|e| e.text.starts_with('🧭')).count(), 1);
    }

    #[tokio::test]
    async fn active_steer_waits_for_tool_result_and_resumes_the_same_script_session() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let store = store_in(root);
        #[cfg(windows)]
        let fixture = ("codex.cmd", r#"@echo off
if "%~3"=="resume" goto resumed
echo {"type":"thread.started","thread_id":"fixture-thread"}
echo {"type":"item.started","item":{"id":"task","type":"command_execution","command":"echo argv-must-stay-local"}}
:wait_boundary
if exist boundary (goto boundary)
ping -n 2 127.0.0.1 >nul
goto wait_boundary
:boundary
echo {"type":"item.completed","item":{"id":"task","type":"command_execution","exit_code":0,"aggregated_output":"private-output"}}
ping -n 12 127.0.0.1 >nul
exit /b 6
:resumed
if not "%~4"=="fixture-thread" exit /b 2
if "%~5"=="" exit /b 3
echo {"type":"turn.completed","usage":{"input_tokens":12,"cached_input_tokens":4,"output_tokens":7}}
exit /b 0
"#);
        #[cfg(not(windows))]
        let fixture = ("codex", r#"#!/bin/sh
if [ "$3" = resume ]; then
    [ "$4" = fixture-thread ] && [ -n "$5" ] || exit 2
    printf '%s\n' '{"type":"turn.completed","usage":{"input_tokens":12,"cached_input_tokens":4,"output_tokens":7}}'
    exit 0
fi
printf '%s\n' '{"type":"thread.started","thread_id":"fixture-thread"}' '{"type":"item.started","item":{"id":"task","type":"command_execution","command":"echo argv-must-stay-local"}}'
while [ ! -f boundary ]; do sleep 0.1; done
printf '%s\n' '{"type":"item.completed","item":{"id":"task","type":"command_execution","exit_code":0,"aggregated_output":"private-output"}}'
exec sleep 12
"#);
        let file = root.join(fixture.0);
        std::fs::write(&file, fixture.1).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let cmd = vec![file.to_string_lossy().into_owned(), "exec".into()];
        store.post_message("user", "dev1", "@bot run the fixture", vec![], Platform::Windows).unwrap();
        let (_tx, rx) = watch::channel(false);
        let orchestrate = async {
            wait_until("script command before boundary", 6, || store.read_activity("bot").unwrap().is_some_and(|a| a.steps.iter().any(|s| s.kind == StepKind::Command))).await;
            let req = control::issue_ext(root, "bot", ControlAction::Steer, "user", "", "Switch to blue", "").unwrap();
            wait_until("control verified", 4, || control::load_state(root, "bot").processed.contains(&req.id)).await;
            assert!(list_runs(root, "bot", 10).is_empty());
            assert!(!texts(&store).iter().any(|s| s.starts_with('🧭')));
            std::fs::write(root.join("boundary"), b"").unwrap();
        };
        let run = async { run_until(root, wake_opts(cmd), rx).await.unwrap() };
        tokio::time::timeout(Duration::from_secs(20), async { tokio::join!(run, orchestrate); }).await.unwrap();
        let runs = list_runs(root, "bot", 10);
        assert_eq!(runs.len(), 1);
        let rec = &runs[0];
        assert_eq!(rec.end_reason, EndReason::Completed);
        assert_eq!(rec.session_id.as_deref(), Some("fixture-thread"));
        assert_eq!(rec.steered, 1);
        assert_eq!(rec.usage.unwrap().total_tokens(), 19);
        let replay_path = sentfinder_core::replay::run_log_path(root, "bot", rec.started_ms);
        let log = std::fs::read_to_string(replay_path).unwrap();
        let activity = serde_json::to_string(&store.read_activity("bot").unwrap().unwrap()).unwrap();
        for value in [&log, &activity] {
            assert!(value.contains("Steered by @user"));
            assert!(!value.contains("argv-must-stay-local") && !value.contains("private-output"));
        }
        assert_eq!(texts(&store).iter().filter(|s| s.starts_with('🧭')).count(), 1);
    }

    #[tokio::test]
    async fn manual_handoff_leaves_the_active_pipeline_step_running() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let store = store_in(root);
        store.ensure_agent("helper", None, Some("dev1".into())).unwrap();
        control::set_trusted(root, "helper", "dev1", true).unwrap();
        store.save_pipelines(&[sentfinder_core::Pipeline {
            id: "review".into(), name: "Review".into(),
            steps: vec![sentfinder_core::PipelineStep {
                agent: "bot".into(), device_hint: None, prompt: "Review the draft".into(),
                attach_previous: false,
            }],
        }]).unwrap();
        let pipeline = store.trigger_pipeline("review", "draft", "user").unwrap();
        let cmd = script(root, "pipeline-handoff", &[], 0, 120);
        let (tx, rx) = watch::channel(false);
        let run = async { run_until(root, wake_opts(cmd), rx).await.unwrap(); };
        let request = async {
            wait_until("running pipeline step", 10, || store.read_activity("bot").unwrap().is_some_and(|a| a.state == ActivityState::Running)).await;
            control::issue_ext(root, "bot", ControlAction::Handoff, "user", "", "", "helper").unwrap();
            wait_until("handoff decision", 10, || texts(&store).iter().any(|s| s.contains("Handoff of @bot ignored") || s.contains("handed its task"))).await;
            let tasks = store.list_tasks().unwrap();
            let running = store.read_activity("bot").unwrap().unwrap().state == ActivityState::Running;
            let _ = tx.send(true);
            assert_eq!(tasks.len(), 1, "must not create a detached task");
            assert_eq!(tasks[0].pipeline_run_id.as_deref(), Some(pipeline.id.as_str()));
            assert!(running, "the original pipeline step must continue");
        };
        tokio::time::timeout(Duration::from_secs(25), async { tokio::join!(run, request); }).await.unwrap();
    }

    #[tokio::test]
    async fn synced_handoff_rule_needs_explicit_local_authorization() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let store = store_in(root);
        store.ensure_agent("helper", None, Some("dev1".into())).unwrap();
        control::set_trusted(root, "helper", "dev1", true).unwrap();
        atomic_write(&usage::handoff_rules_path(root), br#"[{"agent":"bot","to":"helper","after_secs":1}]"#).unwrap();
        store.post_message("user", "dev1", "@bot finish review", vec![], Platform::Windows).unwrap();
        let cmd = script(root, "stall-unapproved", &[], 0, 120);
        let (_tx, rx) = watch::channel(false);
        let opts = AutopilotOptions { timeout: Duration::from_secs(3), ..wake_opts(cmd) };
        tokio::time::timeout(Duration::from_secs(12), run_until(root, opts, rx)).await.unwrap().unwrap();
        assert_eq!(list_runs(root, "bot", 10)[0].end_reason, EndReason::TimedOut);
        assert!(store.list_tasks().unwrap().is_empty());
    }

    #[tokio::test]
    async fn stalled_handoff_requires_an_exact_device_pair_and_keeps_raw_output_local() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let store = store_in(root);
        store.ensure_agent("helper", None, Some("dev1".into())).unwrap();
        control::set_trusted(root, "*", "dev1", true).unwrap();
        atomic_write(&usage::handoff_rules_path(root), br#"[{"agent":"bot","to":"helper","after_secs":1}]"#).unwrap();
        store.post_message("user", "dev1", "@bot use blue; password=fixture-secret", vec![], Platform::Windows).unwrap();
        let cmd = script(root, "stall-handoff", &["RAW_PRIVATE_FIXTURE_LINE"], 0, 120);
        let (_tx, rx) = watch::channel(false);
        let run = async {
            run_until(root, wake_opts(cmd), rx).await.unwrap();
        };
        let trust = async {
            tokio::time::sleep(Duration::from_millis(2300)).await;
            assert!(store.list_tasks().unwrap().is_empty());
            control::set_trusted(root, "helper", "dev1", true).unwrap();
            let mut grant = control::HandoffGrant {
                rule: usage::HandoffRule { agent: "bot".into(), to: "helper".into(), after_secs: 1 },
                source_device_id: crate::device_id(root).unwrap(),
                target_device_id: "dev1".into(),
            };
            let path = control::handoff_grant_path(root, "bot").unwrap();
            grant.rule.after_secs = 30;
            atomic_write(&path, &serde_json::to_vec(&grant).unwrap()).unwrap();
            tokio::time::sleep(Duration::from_millis(1100)).await;
            assert!(store.list_tasks().unwrap().is_empty(), "a changed timeout must not grant a handoff");
            grant.rule.after_secs = 1;
            grant.target_device_id = "other-device".into();
            atomic_write(&path, &serde_json::to_vec(&grant).unwrap()).unwrap();
            tokio::time::sleep(Duration::from_millis(1100)).await;
            assert!(store.list_tasks().unwrap().is_empty(), "a different key must not receive the handoff");
            grant.target_device_id = "dev1".into();
            atomic_write(&path, &serde_json::to_vec(&grant).unwrap()).unwrap();
        };
        tokio::time::timeout(Duration::from_secs(15), async { tokio::join!(run, trust); }).await.unwrap();
        let tasks = store.list_tasks().unwrap();
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].assigned_to, "helper");
        assert_eq!(tasks[0].assigned_device_id.as_deref(), Some("dev1"));
        assert!(store.inbox("helper").unwrap().0.is_empty());
        assert!(tasks[0].description.contains("use blue"));
        assert!(!tasks[0].description.contains("fixture-secret"));
        assert!(!tasks[0].description.contains("RAW_PRIVATE_FIXTURE_LINE"));
        let rec = list_runs(root, "bot", 10).pop().unwrap();
        assert_eq!(rec.end_reason, EndReason::Stopped);
        assert_eq!(rec.handed_off_to.as_deref(), Some("helper"));
    }

    fn device_handoff_fixture(store: &Store, device: &str) -> (sentfinder_core::Task, FeedEvent) {
        let (task, _) = store.create_device_task(sentfinder_core::NewTask {
            title: "Review the handoff".into(), description: "Check the draft".into(),
            assigned_to: "bot".into(), created_by: "source".into(), attachments: vec![],
            action: None, requester_device_id: "source-device".into(),
        }, device).unwrap();
        let event = store.read_feed(None, None).unwrap().into_iter()
            .find(|e| e.kind == FeedKind::TaskCreated && e.task_id.as_deref() == Some(task.id.as_str())).unwrap();
        (task, event)
    }

    #[tokio::test]
    async fn delayed_device_handoff_wakes_the_right_runner_once_after_the_feed_cursor_advances() {
        let sender_dir = tempfile::tempdir().unwrap();
        let target_dir = tempfile::tempdir().unwrap();
        let other_dir = tempfile::tempdir().unwrap();
        let sender = store_in(sender_dir.path());
        let target = store_in(target_dir.path());
        let other = store_in(other_dir.path());
        let (task, created) = device_handoff_fixture(&sender, &crate::device_id(target_dir.path()).unwrap());
        let rel = format!("tasks/{}.json", task.id);
        let bytes = sender.read_rel(&rel).unwrap();
        // The creation event arrives now, but its task file has not finished syncing yet.
        target.append_event(created.clone()).unwrap();
        let mut later = ev("user", created.ts + 1);
        later.text = "Ordinary wake".into();
        target.append_event(later).unwrap();
        let (_tx, rx) = watch::channel(false);
        let cmd = script(target_dir.path(), "device-handoff-target", &[], 0, 0);
        run_until(target_dir.path(), wake_opts(cmd.clone()), rx.clone()).await.unwrap();
        assert_eq!(list_runs(target_dir.path(), "bot", 10).len(), 1);
        assert!(load_cursor(target_dir.path(), "bot", true).unwrap().since_ts > created.ts);
        target.write_rel(&rel, &bytes).unwrap();
        for _ in 0..2 { run_until(target_dir.path(), wake_opts(cmd.clone()), rx.clone()).await.unwrap(); }
        let runs = list_runs(target_dir.path(), "bot", 10);
        assert_eq!(runs.len(), 2, "one later wake for the handoff, even after a restart");
        assert!(runs.iter().any(|r| r.summary.contains("Review the handoff")));

        // Another device with the same handle has both records but must never start the task.
        other.append_event(created).unwrap();
        other.write_rel(&rel, &bytes).unwrap();
        let cmd = script(other_dir.path(), "device-handoff-other", &[], 0, 0);
        run_until(other_dir.path(), wake_opts(cmd), rx).await.unwrap();
        assert!(list_runs(other_dir.path(), "bot", 10).is_empty());
    }

    #[tokio::test]
    async fn device_handoff_is_revalidated_before_queued_dispatch() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let store = store_in(root);
        let (task, _) = device_handoff_fixture(&store, &crate::device_id(root).unwrap());
        control::issue(root, "bot", ControlAction::Pause, "user", "hold fixture").unwrap();
        let (_tx, rx) = watch::channel(false);
        let cmd = script(root, "device-handoff-done", &[], 0, 0);
        run_until(root, wake_opts(cmd.clone()), rx.clone()).await.unwrap();
        assert_eq!(load_queue(root, "bot").len(), 1);
        store.update_task_status(&task.id, sentfinder_core::TaskStatus::Done).unwrap();
        control::issue(root, "bot", ControlAction::Resume, "user", "").unwrap();
        run_until(root, wake_opts(cmd), rx).await.unwrap();
        assert!(load_queue(root, "bot").is_empty());
        assert!(list_runs(root, "bot", 10).is_empty(), "completed handoff must not run");
    }

    #[tokio::test]
    async fn daily_token_budget_holds_queue_until_raised() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_in(dir.path());
        let root = dir.path();
        let device = crate::device_id(root).unwrap();
        let mut rollup = sentfinder_core::usage::AgentUsage::new("bot", &device);
        rollup.day_mut(&sentfinder_core::usage::local_date(now_ms())).tokens_in = 12;
        sentfinder_core::usage::save_agent_usage(root, &rollup).unwrap();
        let save_limit = |n| sentfinder_core::usage::save_budgets(root, &[sentfinder_core::usage::Budget {
            agent: "bot".into(), daily_tokens: Some(n), daily_usd: None,
        }]).unwrap();
        save_limit(12);
        store.post_message("user", "dev1", "@bot budget test", vec![], Platform::Windows).unwrap();
        let (_tx, rx) = watch::channel(false);
        let cmd = script(root, "budget", &["hello"], 0, 0);
        for _ in 0..2 { run_until(root, wake_opts(cmd.clone()), rx.clone()).await.unwrap(); }
        assert!(list_runs(root, "bot", 10).is_empty());
        assert_eq!(load_queue(root, "bot").len(), 1);
        assert_eq!(store.read_activity("bot").unwrap().unwrap().paused_by.as_deref(), Some("budget"));
        let feed = store.read_feed(None, None).unwrap();
        assert_eq!(feed.iter().filter(|e| e.text.starts_with('💸')).count(), 1);
        assert!(feed.iter().any(|e| e.text.contains("on hold — daily budget reached")));
        save_limit(13);
        run_until(root, wake_opts(cmd), rx).await.unwrap();
        assert!(load_queue(root, "bot").is_empty());
        let rec = list_runs(root, "bot", 10).pop().unwrap();
        let log = sentfinder_core::replay::load_run_log(root, "bot", rec.started_ms).unwrap();
        assert!(log.steps.iter().any(|s| s.kind == StepKind::Started));
        let rollup = sentfinder_core::usage::load_agent_usage(root, "bot", &device);
        let day = rollup.day(&sentfinder_core::usage::local_date(now_ms())).unwrap();
        assert_eq!((day.runs, day.completed, day.first_receipt_count), (1, 1, 1));
    }

    #[tokio::test]
    async fn activity_goes_waking_running_done_and_failed() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_in(dir.path());
        store.post_message("alice", "dev1", "@bot please verify the build", vec![], Platform::Windows).unwrap();
        let (_tx, rx) = watch::channel(false);

        let cmd = script(dir.path(), "ok", &["working on it", "all good"], 0, 0);
        run_until(dir.path(), wake_opts(cmd), rx.clone()).await.unwrap();
        let a = store.read_activity("bot").unwrap().unwrap();
        assert_eq!(a.state, ActivityState::Done, "{a:?}");
        assert_eq!(a.exit_code, Some(0));
        assert_eq!(a.summary, "@bot please verify the build from @alice");
        assert_eq!(a.from, vec!["alice".to_string()]);
        assert_eq!(a.event_ids.len(), 1);
        assert_eq!(a.runs_today, 1);
        assert_eq!(a.tail, vec!["2 output line(s) — see the local run log"]);
        assert!(a.finished_ms.is_some() && a.finished_ms >= Some(a.started_ms));
        assert_eq!(a.device_id, crate::device_id(dir.path()).unwrap());
        assert!(!a.device_name.is_empty());
        assert_eq!(a.platform, if cfg!(windows) { "windows" } else if cfg!(target_os = "macos") { "macos" } else { "linux" });
        assert!(a.command == "powershell" || a.command == "sh", "command is the program name only: {}", a.command);

        store.post_message("alice", "dev1", "@bot one more", vec![], Platform::Windows).unwrap();
        let cmd = script(dir.path(), "bad", &["boom"], 3, 0);
        run_until(dir.path(), wake_opts(cmd), rx.clone()).await.unwrap();
        let a = store.read_activity("bot").unwrap().unwrap();
        assert_eq!(a.state, ActivityState::Failed, "{a:?}");
        assert_eq!(a.exit_code, Some(3));
        assert_eq!(a.tail, vec!["1 output line(s) — see the local run log"]);
        assert_eq!(a.runs_today, 2);

        // A command that can't start is a Failed run with the reason in the tail
        // (Windows falls back to `cmd /C`, whose own error lands in the log).
        store.post_message("alice", "dev1", "@bot third", vec![], Platform::Windows).unwrap();
        run_until(dir.path(), wake_opts(vec!["definitely-not-a-real-program-xyz".into()]), rx).await.unwrap();
        let a = store.read_activity("bot").unwrap().unwrap();
        assert_eq!(a.state, ActivityState::Failed);
        assert!(
            a.tail.iter().any(|l| l.contains("could not start") || l.contains("not recognized")),
            "{:?}",
            a.tail
        );
        // Lock is released between runs.
        assert!(!autopilot_lock_path(dir.path(), "bot").exists());
    }

    #[tokio::test]
    async fn running_streams_tail_then_stop_kills_agent_and_releases_lock() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_in(dir.path());
        store.post_message("alice", "dev1", "@bot long job", vec![], Platform::Windows).unwrap();
        let cmd = script(dir.path(), "slow", &["step one done"], 0, 120);
        let (tx, rx) = watch::channel(false);
        let root = dir.path().to_path_buf();
        let opts = AutopilotOptions { once: false, poll: Duration::from_millis(50), ..wake_opts(cmd.clone()) };
        let task = tokio::spawn(async move { run_until(&root, opts, rx).await });

        // Running with the streamed tail.
        let mut seen = None;
        for _ in 0..200 {
            if let Some(a) = store.read_activity("bot").unwrap()
                && a.state == ActivityState::Running
                && a.tail.iter().any(|l| l.starts_with("1 output line(s)"))
            {
                seen = Some(a);
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let seen = seen.expect("never saw Running + tail");
        assert!(seen.finished_ms.is_none());

        // A second autopilot for the same agent refuses to double-run.
        let (_tx2, rx2) = watch::channel(false);
        let err = run_until(dir.path(), AutopilotOptions { owner: LockOwner::App, ..wake_opts(cmd) }, rx2).await.unwrap_err();
        let held = err.downcast_ref::<sentfinder_core::locks::LockHeld>().expect("LockHeld");
        assert_eq!(held.info.pid, std::process::id());
        assert!(err.to_string().contains("autopilot for @bot is already running"), "{err}");

        // Stop: the agent is killed promptly and the loop ends cleanly.
        let t0 = std::time::Instant::now();
        tx.send(true).unwrap();
        tokio::time::timeout(Duration::from_secs(20), task).await.expect("stop timed out").unwrap().unwrap();
        assert!(t0.elapsed() < Duration::from_secs(20));
        let a = store.read_activity("bot").unwrap().unwrap();
        assert_eq!(a.state, ActivityState::Paused, "{a:?}");
        assert_eq!(a.summary, "Autopilot stopped");
        assert!(!autopilot_lock_path(dir.path(), "bot").exists());
    }

    #[tokio::test]
    async fn gating_publishes_paused_and_idle_state_is_published_at_start() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_in(dir.path());
        let (_tx, rx) = watch::channel(false);
        // Nothing pending: Idle is published.
        run_until(dir.path(), wake_opts(vec!["x".into()]), rx.clone()).await.unwrap();
        assert_eq!(store.read_activity("bot").unwrap().unwrap().state, ActivityState::Idle);
        // Hourly cap of 0: the batch is gated → Paused, agent never started.
        store.post_message("alice", "dev1", "@bot hi", vec![], Platform::Windows).unwrap();
        let o = AutopilotOptions { max_runs_per_hour: 0, ..wake_opts(vec!["definitely-not-a-real-program-xyz".into()]) };
        run_until(dir.path(), o, rx).await.unwrap();
        let a = store.read_activity("bot").unwrap().unwrap();
        assert_eq!(a.state, ActivityState::Paused);
        assert!(a.summary.contains("Hourly limit"), "{}", a.summary);
    }

    #[test]
    fn activity_goes_idle_ten_minutes_after_finishing() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_in(dir.path());
        let mut w = ActivityWriter::new(&store, dir.path(), "bot", &["hermes".into()], None);
        w.init();
        w.cur.state = ActivityState::Done;
        w.cur.finished_ms = Some(1_000);
        w.idle_if_stale(1_000 + IDLE_AFTER_MS - 1);
        assert_eq!(w.cur.state, ActivityState::Done);
        w.idle_if_stale(1_000 + IDLE_AFTER_MS);
        assert_eq!(w.cur.state, ActivityState::Idle);
        assert_eq!(store.read_activity("bot").unwrap().unwrap().state, ActivityState::Idle);
        assert_eq!(w.cur.command, "hermes");
    }

    // ───────────────────────── live coordination ─────────────────────────

    fn strs(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn stream_and_model_flags_are_added_per_cli_and_never_twice() {
        let (c, f) = agent_command(&strs(&["hermes", "chat", "-Q", "-q"]), Some("m1"), true);
        assert_eq!(c, strs(&["hermes", "chat", "--model", "m1", "--format", "stream-json", "-Q", "-q"]));
        assert_eq!(f, Some(StreamFormat::Hermes));
        // Probe said no: only the model flag.
        let (c, f) = agent_command(&strs(&["C:\\Tools\\hermes.exe", "chat", "-Q", "-q"]), Some("m"), false);
        assert_eq!(c, strs(&["C:\\Tools\\hermes.exe", "chat", "--model", "m", "-Q", "-q"]));
        assert_eq!(f, None);
        let (c, f) = agent_command(&strs(&["hermes", "chat", "-Q", "-q"]), None, false);
        assert_eq!((c, f), (strs(&["hermes", "chat", "-Q", "-q"]), None));

        let (c, f) = agent_command(&strs(&["claude", "--allowedTools", "mcp__sentfinder", "-p"]), Some("opus"), true);
        assert_eq!(c, strs(&["claude", "--model", "opus", "--output-format", "stream-json", "--verbose", "--allowedTools", "mcp__sentfinder", "-p"]));
        assert_eq!(f, Some(StreamFormat::Claude));
        // claude without -p/--print is interactive: untouched.
        let (c, f) = agent_command(&strs(&["claude", "--resume"]), Some("m"), true);
        assert_eq!((c, f), (strs(&["claude", "--resume"]), None));

        let (c, f) = agent_command(&strs(&["codex", "exec"]), Some("gpt-5"), true);
        assert_eq!(c, strs(&["codex", "exec", "-m", "gpt-5", "--json"]));
        assert_eq!(f, Some(StreamFormat::Codex));
        // Flags the user already chose are respected.
        let (c, _) = agent_command(&strs(&["codex", "exec", "--json", "-m", "x"]), Some("gpt-5"), true);
        assert_eq!(c, strs(&["codex", "exec", "--json", "-m", "x"]));
        // Unknown programs and blank models: untouched.
        let (c, f) = agent_command(&strs(&["my-agent", "--run"]), Some("m"), true);
        assert_eq!((c, f), (strs(&["my-agent", "--run"]), None));
        let (c, _) = agent_command(&strs(&["codex", "exec"]), Some("  "), false);
        assert_eq!(c, strs(&["codex", "exec"]));
        assert_eq!(agent_command(&[], Some("m"), true), (vec![], None));
    }

    fn append(p: &Path, s: &str) {
        use std::io::Write;
        std::fs::OpenOptions::new().create(true).append(true).open(p).unwrap().write_all(s.as_bytes()).unwrap();
    }

    #[test]
    fn log_pump_turns_json_lines_into_steps_and_keeps_other_lines_as_tail() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("a.log");
        append(&log, "output from an earlier run\n");
        let mut p = LogPump::new(log.clone(), Some(StreamFormat::Hermes));
        append(
            &log,
            "session_id: abc\n{\"type\":\"system\",\"subtype\":\"init\",\"model\":\"m9\"}\n{\"type\":\"tool_use\",\"name\":\"terminal\",\"input\":{\"command\":\"ls -la\"}}\n{\"type\":\"te",
        );
        let out = p.pump(5, false);
        assert!(out.progress);
        assert_eq!(out.model.as_deref(), Some("m9"));
        assert_eq!(out.steps.len(), 1);
        assert_eq!((out.steps[0].kind, out.steps[0].title.as_str()), (StepKind::Command, "$ command"));
        assert_eq!(out.tail, Some(vec!["1 output line(s) — see the local run log".to_string()]), "half-written JSON is not counted as output");
        append(&log, "xt\",\"text\":\"hi\"}\n");
        assert!(p.pump(6, false).steps.is_empty(), "text deltas wait for the next event");
        let out = p.pump(7, true);
        assert_eq!(out.steps.len(), 1);
        assert_eq!(out.steps[0].kind, StepKind::Message);
        assert!(!p.pump(8, true).progress);

        // Without a parser everything is output.
        let log2 = dir.path().join("b.log");
        let mut plain = LogPump::new(log2.clone(), None);
        append(&log2, "{\"type\":\"text\"}\nhello");
        let out = plain.pump(1, false);
        assert_eq!(out.tail, Some(vec!["1 output line(s) — see the local run log".to_string()]));
        assert_eq!(plain.pump(2, true).tail, Some(vec!["2 output line(s) — see the local run log".to_string()]));
        assert!(out.steps.is_empty());
    }

    fn feed_systems(store: &Store) -> Vec<FeedEvent> {
        store.read_feed(None, None).unwrap().into_iter().filter(|e| e.kind == FeedKind::System && e.author == "bot").collect()
    }

    fn texts(store: &Store) -> Vec<String> {
        feed_systems(store).into_iter().map(|e| e.text).collect()
    }

    async fn wait_until(what: &str, secs: u64, mut f: impl FnMut() -> bool) {
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_secs(secs) {
            if f() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("timed out waiting for {what}");
    }

    #[tokio::test]
    async fn idle_receipt_is_one_non_waking_line_for_the_requesters_and_is_not_repeated() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_in(dir.path());
        let (task, _) = store
            .create_task(sentfinder_core::NewTask {
                title: "Verify the build".into(),
                description: "d".into(),
                assigned_to: "bot".into(),
                created_by: "alice".into(),
                attachments: vec![],
                action: None,
                requester_device_id: "dev1".into(),
            })
            .unwrap();
        store.post_message("alice", "dev1", "@bot also this", vec![], Platform::Windows).unwrap();
        let (_tx, rx) = watch::channel(false);
        let cmd = script(dir.path(), "ok", &["done"], 0, 0);
        run_until(dir.path(), wake_opts(cmd.clone()), rx.clone()).await.unwrap();
        let receipts: Vec<FeedEvent> = feed_systems(&store).into_iter().filter(|e| e.text.starts_with("📥")).collect();
        assert_eq!(receipts.len(), 1, "one receipt per batch: {:?}", texts(&store));
        let r = &receipts[0];
        assert!(r.text.starts_with("📥 Task received — working on it now: "), "{}", r.text);
        assert_eq!(r.to_agents, vec!["alice".to_string()]);
        assert_eq!(r.task_id.as_deref(), Some(task.id.as_str()));
        assert!(!texts(&store).iter().any(|t| t.starts_with("▶️ Now working on")), "no second line when it started at once");
        // Receipts never wake anybody, not even their addressee.
        assert!(pending(&store, "alice", &Cursor::default()).unwrap().iter().all(|e| e.kind != FeedKind::System));
        // Nothing new: no new receipt.
        run_until(dir.path(), wake_opts(cmd), rx).await.unwrap();
        assert_eq!(texts(&store).iter().filter(|t| t.starts_with("📥")).count(), 1);
        assert!(load_queue(dir.path(), "bot").is_empty());
    }

    #[tokio::test]
    async fn queue_survives_a_restart_and_is_not_received_twice() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_in(dir.path());
        store.post_message("alice", "dev1", "@bot please look", vec![], Platform::Windows).unwrap();
        let (_tx, rx) = watch::channel(false);
        let cmd = script(dir.path(), "ok", &["done"], 0, 0);
        // The hourly cap holds the batch back: received, receipted, queued, not run.
        let held = AutopilotOptions { max_runs_per_hour: 0, ..wake_opts(cmd.clone()) };
        run_until(dir.path(), held, rx.clone()).await.unwrap();
        assert_eq!(load_queue(dir.path(), "bot").len(), 1);
        assert!(list_runs(dir.path(), "bot", 10).is_empty());
        let a = store.read_activity("bot").unwrap().unwrap();
        assert_eq!(a.queue.len(), 1);
        assert_eq!(a.queue[0].summary, "@bot please look from @alice");
        assert_eq!(a.queue[0].from, "alice");
        assert!(texts(&store).iter().any(|t| t.starts_with("📥 Task received — queued, the hourly limit of 0")), "{:?}", texts(&store));

        // A new process picks the queue up without another receipt.
        run_until(dir.path(), wake_opts(cmd), rx).await.unwrap();
        assert!(load_queue(dir.path(), "bot").is_empty());
        let runs = list_runs(dir.path(), "bot", 10);
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].end_reason, EndReason::Completed);
        assert_eq!(texts(&store).iter().filter(|t| t.starts_with("📥")).count(), 1);
        assert!(texts(&store).iter().any(|t| t.starts_with("▶️ Now working on: @bot please look from @alice")), "{:?}", texts(&store));
        let a = store.read_activity("bot").unwrap().unwrap();
        assert!(a.queue.is_empty());
        assert_eq!(a.state, ActivityState::Done);
    }

    #[tokio::test]
    async fn paused_agent_gets_an_on_hold_receipt_and_keeps_the_queue_until_resumed() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_in(dir.path());
        control::issue(dir.path(), "bot", ControlAction::Pause, "user", "holding").unwrap();
        store.post_message("alice", "dev1", "@bot hello", vec![], Platform::Windows).unwrap();
        let (_tx, rx) = watch::channel(false);
        let cmd = script(dir.path(), "ok", &["done"], 0, 0);
        run_until(dir.path(), wake_opts(cmd.clone()), rx.clone()).await.unwrap();
        let t = texts(&store);
        assert!(t.contains(&"📥 Task received — on hold, @bot is paused".to_string()), "{t:?}");
        assert!(t.contains(&"⏸ @bot is paused by you: holding".to_string()), "{t:?}");
        assert!(list_runs(dir.path(), "bot", 10).is_empty(), "paused: nothing runs");
        assert_eq!(load_queue(dir.path(), "bot").len(), 1);
        let a = store.read_activity("bot").unwrap().unwrap();
        assert_eq!(a.state, ActivityState::Paused);
        assert!(a.paused);
        assert_eq!((a.paused_by.as_deref(), a.pause_reason.as_deref()), (Some("user"), Some("holding")));
        assert!(a.paused_ms.is_some());
        // The pause persists across restarts (still on hold, still nothing runs)…
        run_until(dir.path(), wake_opts(cmd.clone()), rx.clone()).await.unwrap();
        assert!(list_runs(dir.path(), "bot", 10).is_empty());
        assert!(store.read_activity("bot").unwrap().unwrap().paused);
        // …until the owner resumes it.
        control::issue(dir.path(), "bot", ControlAction::Resume, "user", "").unwrap();
        run_until(dir.path(), wake_opts(cmd), rx).await.unwrap();
        let t = texts(&store);
        assert!(t.contains(&"▶️ @bot resumed by you".to_string()), "{t:?}");
        assert!(t.iter().any(|x| x.starts_with("▶️ Now working on: @bot hello from @alice")), "{t:?}");
        assert_eq!(list_runs(dir.path(), "bot", 10).len(), 1);
        let a = store.read_activity("bot").unwrap().unwrap();
        assert_eq!(a.state, ActivityState::Done);
        assert!(!a.paused && a.paused_by.is_none());
        assert!(load_queue(dir.path(), "bot").is_empty());
    }

    #[tokio::test]
    async fn untrusted_control_is_announced_once_and_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_in(dir.path());
        let ws = store.workspace().unwrap().id;
        let stranger = tempfile::tempdir().unwrap();
        let req = control::build_request(stranger.path(), &ws, "bot", ControlAction::Pause, "hermes", "stop it", now_ms()).unwrap();
        let cdir = control::control_dir(dir.path(), "bot");
        std::fs::create_dir_all(&cdir).unwrap();
        std::fs::write(cdir.join(format!("{}.json", req.id)), serde_json::to_vec(&req).unwrap()).unwrap();
        let (_tx, rx) = watch::channel(false);
        for _ in 0..2 {
            run_until(dir.path(), wake_opts(vec!["x".into()]), rx.clone()).await.unwrap();
        }
        let t = texts(&store);
        assert_eq!(t.iter().filter(|x| x.starts_with("🚫 Ignored pause of @bot from @hermes")).count(), 1, "{t:?}");
        assert!(!store.read_activity("bot").unwrap().unwrap().paused);
        assert!(!control::load_state(dir.path(), "bot").paused);
    }

    #[tokio::test]
    async fn second_message_is_received_while_running_queued_then_runs_right_after() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_in(dir.path());
        let cmd = script(dir.path(), "slow", &["working"], 0, 6);
        let (tx, rx) = watch::channel(false);
        let root = dir.path().to_path_buf();
        let opts = AutopilotOptions { once: false, poll: Duration::from_millis(50), ..wake_opts(cmd) };
        let task = tokio::spawn(async move { run_until(&root, opts, rx).await });

        store.post_message("alice", "dev1", "@bot first job", vec![], Platform::Windows).unwrap();
        wait_until("first run", 30, || store.read_activity("bot").unwrap().is_some_and(|a| a.state == ActivityState::Running)).await;
        assert!(texts(&store).iter().any(|t| t.starts_with("📥 Task received — working on it now: @bot first job")));

        let t0 = Instant::now();
        store.post_message("alice", "dev1", "@bot second job", vec![], Platform::Windows).unwrap();
        wait_until("queued receipt", 5, || texts(&store).iter().any(|t| t.starts_with("📥 Task received — queued (#1) behind: @bot first job from @alice"))).await;
        assert!(t0.elapsed() < Duration::from_millis(2500), "receipt took {:?}", t0.elapsed());
        let a = store.read_activity("bot").unwrap().unwrap();
        assert_eq!(a.state, ActivityState::Running, "still the first run");
        assert_eq!(a.queue.len(), 1);
        assert_eq!(a.queue[0].summary, "@bot second job from @alice");
        assert!(a.steps.iter().any(|s| s.kind == StepKind::Received && s.title.starts_with("Queued: ")), "{:?}", a.steps);
        assert_eq!(load_queue(dir.path(), "bot").len(), 1);

        wait_until("both runs", 90, || list_runs(dir.path(), "bot", 10).len() == 2).await;
        let runs = list_runs(dir.path(), "bot", 10);
        assert!(runs.iter().all(|r| r.end_reason == EndReason::Completed), "{runs:?}");
        // Newest first: the second batch started right after the first ended (never overlapping).
        assert!(runs[0].started_ms >= runs[1].finished_ms, "{runs:?}");
        assert!(runs[0].started_ms - runs[1].finished_ms < 2000, "no poll sleep between runs: {runs:?}");
        assert_eq!(runs[0].summary, "@bot second job from @alice");
        let t = texts(&store);
        assert_eq!(t.iter().filter(|x| x.starts_with("📥")).count(), 2, "{t:?}");
        assert_eq!(t.iter().filter(|x| x.starts_with("▶️ Now working on: @bot second job")).count(), 1, "{t:?}");
        tx.send(true).unwrap();
        tokio::time::timeout(Duration::from_secs(20), task).await.expect("stop").unwrap().unwrap();
    }

    #[tokio::test]
    async fn pause_kills_only_the_child_holds_the_queue_and_resume_dispatches_it() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_in(dir.path());
        let cmd = script(dir.path(), "forever", &["started"], 0, 120);
        let (tx, rx) = watch::channel(false);
        let root = dir.path().to_path_buf();
        let opts = AutopilotOptions { once: false, poll: Duration::from_millis(50), ..wake_opts(cmd) };
        let task = tokio::spawn(async move { run_until(&root, opts, rx).await });

        store.post_message("alice", "dev1", "@bot long job", vec![], Platform::Windows).unwrap();
        wait_until("running", 30, || store.read_activity("bot").unwrap().is_some_and(|a| a.state == ActivityState::Running)).await;
        store.post_message("alice", "dev1", "@bot next job", vec![], Platform::Windows).unwrap();
        wait_until("queued", 5, || store.read_activity("bot").unwrap().is_some_and(|a| a.queue.len() == 1)).await;

        // A same-device control pauses it: the child dies, the autopilot keeps running.
        let t0 = Instant::now();
        control::issue(dir.path(), "bot", ControlAction::Pause, "user", "taking too long").unwrap();
        wait_until("paused", 15, || {
            store.read_activity("bot").unwrap().is_some_and(|a| a.state == ActivityState::Paused && a.end_reason == Some(EndReason::Stopped))
        })
        .await;
        assert!(t0.elapsed() < Duration::from_secs(10), "pause must act at once: {:?}", t0.elapsed());
        let a = store.read_activity("bot").unwrap().unwrap();
        assert!(a.paused);
        assert_eq!((a.paused_by.as_deref(), a.pause_reason.as_deref()), (Some("user"), Some("taking too long")));
        assert_eq!(a.end_detail, "by you: taking too long");
        assert_eq!(a.queue.len(), 1, "the queue is held, not dropped");
        assert!(a.steps.iter().any(|s| s.kind == StepKind::Control), "{:?}", a.steps);
        assert!(!task.is_finished(), "only the child is killed");
        assert!(autopilot_lock_path(dir.path(), "bot").exists());
        assert!(control::load_state(dir.path(), "bot").paused, "persisted locally");
        // Held: no second run starts while paused.
        tokio::time::sleep(Duration::from_millis(1500)).await;
        let a = store.read_activity("bot").unwrap().unwrap();
        assert_eq!(a.state, ActivityState::Paused);
        assert_eq!(list_runs(dir.path(), "bot", 10).len(), 1);
        assert_eq!(load_queue(dir.path(), "bot").len(), 1);
        let t = texts(&store);
        assert!(t.contains(&"⏸ @bot is paused by you: taking too long".to_string()), "{t:?}");
        assert!(t.iter().any(|x| x.starts_with("⚠️ @bot ended without replying: stopped by you: taking too long")), "{t:?}");

        // Resume: the held batch is dispatched.
        control::issue(dir.path(), "bot", ControlAction::Resume, "user", "").unwrap();
        wait_until("resumed run", 30, || {
            store.read_activity("bot").unwrap().is_some_and(|a| a.state == ActivityState::Running && !a.paused && a.queue.is_empty() && a.summary.starts_with("@bot next job"))
        })
        .await;
        assert!(texts(&store).contains(&"▶️ @bot resumed by you".to_string()));
        assert!(load_queue(dir.path(), "bot").is_empty());

        // stop_run kills that run but does not pause.
        control::issue(dir.path(), "bot", ControlAction::StopRun, "user", "enough").unwrap();
        wait_until("stopped run", 15, || {
            store.read_activity("bot").unwrap().is_some_and(|a| a.end_reason == Some(EndReason::Stopped) && a.state == ActivityState::Failed)
        })
        .await;
        let a = store.read_activity("bot").unwrap().unwrap();
        assert!(!a.paused);
        assert_eq!(a.end_detail, "by you: enough");
        assert_eq!(list_runs(dir.path(), "bot", 10).len(), 2);

        tx.send(true).unwrap();
        tokio::time::timeout(Duration::from_secs(20), task).await.expect("stop").unwrap().unwrap();
        assert!(!autopilot_lock_path(dir.path(), "bot").exists());
    }

    #[tokio::test]
    async fn stall_is_flagged_once_and_clears_when_the_run_ends() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_in(dir.path());
        let cmd = script(dir.path(), "quiet", &[], 0, 7);
        store.post_message("alice", "dev1", "@bot quiet job", vec![], Platform::Windows).unwrap();
        let (_tx, rx) = watch::channel(false);
        let root = dir.path().to_path_buf();
        let opts = AutopilotOptions { poll: Duration::from_millis(50), stall_after: Duration::from_secs(1), ..wake_opts(cmd) };
        let task = tokio::spawn(async move { run_until(&root, opts, rx).await });
        wait_until("stalled", 30, || store.read_activity("bot").unwrap().is_some_and(|a| a.stalled_since_ms.is_some())).await;
        task.await.unwrap().unwrap();
        let stalls: Vec<String> = texts(&store).into_iter().filter(|t| t.starts_with("⚠️ @bot has shown no progress")).collect();
        assert_eq!(stalls.len(), 1, "{stalls:?}");
        assert!(stalls[0].contains("for 1 s") && stalls[0].contains("A trusted agent can pause it, or send help."), "{}", stalls[0]);
        let a = store.read_activity("bot").unwrap().unwrap();
        assert_eq!(a.state, ActivityState::Done);
        assert!(a.stalled_since_ms.is_none());
    }

    #[tokio::test]
    async fn end_reasons_are_recorded_and_silent_failures_are_announced() {
        let (_tx, rx) = watch::channel(false);
        for (code, reason, detail) in [(0, EndReason::Completed, ""), (3, EndReason::Failed, "exit 3"), (130, EndReason::Interrupted, "stopped on its own device (Ctrl-C/Stop)")] {
            let dir = tempfile::tempdir().unwrap();
            let store = store_in(dir.path());
            store.post_message("alice", "dev1", "@bot go", vec![], Platform::Windows).unwrap();
            run_until(dir.path(), wake_opts(script(dir.path(), "x", &["out"], code, 0)), rx.clone()).await.unwrap();
            let a = store.read_activity("bot").unwrap().unwrap();
            assert_eq!(a.end_reason, Some(reason), "{a:?}");
            assert_eq!(a.end_detail, detail);
            assert_eq!(a.exit_code, Some(code));
            assert_eq!(a.steps.last().map(|s| s.kind), Some(StepKind::Finished));
            let runs = list_runs(dir.path(), "bot", 5);
            assert_eq!((runs.len(), runs[0].end_reason, runs[0].exit_code), (1, reason, Some(code)));
            let silent = texts(&store).into_iter().find(|t| t.starts_with("⚠️ @bot ended without replying"));
            assert_eq!(silent.is_some(), reason != EndReason::Completed, "{:?}", texts(&store));
            if let Some(s) = silent {
                assert!(s.ends_with(detail), "{s}");
            }
        }
    }

    #[tokio::test]
    async fn timeout_is_timed_out_and_a_reply_suppresses_the_ended_without_replying_line() {
        let (_tx, rx) = watch::channel(false);
        for replied in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let store = store_in(dir.path());
            store.post_message("alice", "dev1", "@bot go", vec![], Platform::Windows).unwrap();
            let opts = AutopilotOptions { timeout: Duration::from_secs(4), ..wake_opts(script(dir.path(), "hang", &["hi"], 0, 60)) };
            let root = dir.path().to_path_buf();
            let rx2 = rx.clone();
            let task = tokio::spawn(async move { run_until(&root, opts, rx2).await });
            if replied {
                wait_until("running", 30, || store.read_activity("bot").unwrap().is_some_and(|a| a.state == ActivityState::Running)).await;
                let device = crate::device_id(dir.path()).unwrap();
                store.post_message("bot", &device, "@alice working on it", vec![], Platform::Windows).unwrap();
            }
            task.await.unwrap().unwrap();
            let a = store.read_activity("bot").unwrap().unwrap();
            assert_eq!(a.end_reason, Some(EndReason::TimedOut), "{a:?}");
            assert!(a.end_detail.starts_with("timed out after 4 s"), "{}", a.end_detail);
            assert_eq!(a.state, ActivityState::Failed);
            let silent = texts(&store).iter().any(|t| t.starts_with("⚠️ @bot ended without replying: timed out after 4 s"));
            assert_eq!(silent, !replied, "{:?}", texts(&store));
        }
    }

    #[tokio::test]
    async fn a_program_that_cannot_start_is_a_spawn_error_or_a_shell_failure() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_in(dir.path());
        store.post_message("alice", "dev1", "@bot go", vec![], Platform::Windows).unwrap();
        let (_tx, rx) = watch::channel(false);
        run_until(dir.path(), wake_opts(vec!["definitely-not-a-real-program-xyz".into()]), rx).await.unwrap();
        let a = store.read_activity("bot").unwrap().unwrap();
        // Windows retries through `cmd /C` (exit 1); elsewhere the spawn itself fails.
        assert!(matches!(a.end_reason, Some(EndReason::SpawnError | EndReason::Failed)), "{a:?}");
        assert_eq!(a.state, ActivityState::Failed);
        assert!(texts(&store).iter().any(|t| t.starts_with("⚠️ @bot ended without replying")));
    }

    #[tokio::test]
    async fn json_output_becomes_redacted_live_steps_without_raw_tool_output() {
        // Let the fixture advertise its dialect rather than changing the process-wide selector
        // while other autopilot tests are starting their own agents.
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let store = store_in(root);
        store.post_message("alice", "dev1", "@bot go", vec![], Platform::Windows).unwrap();
        let stdout = [
                r#"{"type":"system","subtype":"init","model":"claude-sonnet-fixture","session_id":"fixture-session"}"#,
                r#"{"type":"tool_use","name":"terminal","input":{"command":"cargo test --token=abcdef123456"}}"#,
                r#"{"type":"tool_result","name":"terminal","output":"RAW TOOL OUTPUT","duration_ms":5,"is_error":false}"#,
                r#"{"type":"text","text":"All good"}"#,
                r#"{"type":"result","exit_code":0,"text":"All good","duration_ms":10,"tokens":{"input":10000,"output":2000,"cache_read":3000,"cache_write":1000}}"#,
                "plain line",
        ].join("\n");
        std::fs::write(root.join("fixture-out.jsonl"), format!("{stdout}\n")).unwrap();
        #[cfg(windows)]
        let (name, fixture) = ("hermes.cmd", r#"@echo off
if "%~2"=="--help" (
  echo --format stream-json
  exit /b 0
)
type "%~dp0fixture-out.jsonl"
"#);
        #[cfg(not(windows))]
        let (name, fixture) = ("hermes", r#"#!/bin/sh
if [ "$2" = --help ]; then
    printf '%s\n' '--format stream-json'
    exit 0
fi
while IFS= read -r line; do printf '%s\n' "$line"; done < fixture-out.jsonl
"#);
        let file = root.join(name);
        std::fs::write(&file, fixture).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let cmd = vec![file.to_string_lossy().into_owned(), "chat".into(), "-q".into()];
        let (_tx, rx) = watch::channel(false);
        run_until(root, wake_opts(cmd), rx).await.unwrap();
        let a = store.read_activity("bot").unwrap().unwrap();
        let kinds: Vec<StepKind> = a.steps.iter().map(|s| s.kind).collect();
        assert_eq!(kinds, [StepKind::Received, StepKind::Started, StepKind::Command, StepKind::Output, StepKind::Message, StepKind::Finished], "{:?}", a.steps);
        assert_eq!(a.model.as_deref(), Some("claude-sonnet-fixture"));
        assert_eq!(a.tail, vec!["1 output line(s) — see the local run log"]);
        let raw = std::fs::read_to_string(dir.path().join(".sentfinder/activity/bot.json")).unwrap();
        assert!(!raw.contains("RAW TOOL OUTPUT") && !raw.contains("abcdef123456"), "{raw}");
        let rec = &list_runs(dir.path(), "bot", 1)[0];
        assert_eq!(rec.steps, 6);
        assert_eq!(rec.session_id.as_deref(), Some("fixture-session"));
        assert_eq!(rec.usage.unwrap().total_tokens(), 16_000);
        assert!((rec.cost_usd.unwrap() - 0.06465).abs() < 1e-10 && rec.cost_estimated);
        let rollup = usage::load_agent_usage(dir.path(), "bot", &a.device_id);
        let day = rollup.day(&usage::local_date(rec.finished_ms)).unwrap();
        assert_eq!((day.tokens_in, day.tokens_out), (14_000, 2_000));
        assert!(a.last_progress_ms > 0);
    }

    #[test]
    fn steering_resume_preserves_cli_options_and_rejects_unsafe_session_selectors() {
        let resume = |args: &[&str]| resume_command(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>(), "id-123").unwrap();
        assert_eq!(resume(&["hermes", "chat", "-Q", "-q"]), ["hermes", "chat", "--resume", "id-123", "-Q", "-q"]);
        assert_eq!(resume(&["claude", "--allowedTools", "send_message", "-p"]), ["claude", "--allowedTools", "send_message", "--resume", "id-123", "-p"]);
        assert_eq!(resume(&["codex", "exec", "--json"]), ["codex", "exec", "--json", "resume", "id-123"]);
        assert!(resume_command(&["codex".into(), "exec".into()], "--last").is_none());
        assert!(resume_command(&["custom".into()], "id-123").is_none());
    }

    #[test]
    fn run_history_is_newest_first_and_bounded() {
        let dir = tempfile::tempdir().unwrap();
        for i in 0..(RUNS_KEPT as i64 + 5) {
            let rec: RunRecord = serde_json::from_value(serde_json::json!({"started_ms": i, "finished_ms": i + 1,
                "summary": format!("s{i}"), "end_reason": "completed", "end_detail": "", "exit_code": 0, "steps": 3})).unwrap();
            append_run(dir.path(), "Bot", &rec).unwrap();
        }
        let all = list_runs(dir.path(), "bot", 1000);
        assert_eq!(all.len(), RUNS_KEPT);
        assert_eq!(all[0].summary, format!("s{}", RUNS_KEPT + 4));
        assert_eq!(list_runs(dir.path(), "bot", 50).len(), 50);
        let v = serde_json::to_value(&all[0]).unwrap();
        assert_eq!(v["end_reason"], "completed");
        assert_eq!(v["steps"], 3);
        assert!(list_runs(dir.path(), "nobody", 5).is_empty());
    }

}
