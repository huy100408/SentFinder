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
use sentfinder_core::{FeedEvent, FeedKind, Store, atomic_write, now_ms};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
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
    Ok(events
        .into_iter()
        .filter(|e| norm(&e.author) != me && norm(&e.author) != "sentfinder")
        .filter(|e| wakes(&e.kind))
        .filter(|e| e.ts > c.since_ts || (e.ts == c.since_ts && !c.handled_at_since.contains(&e.id)))
        .collect())
}

pub fn advance(c: &mut Cursor, handled: &[FeedEvent]) {
    for e in handled {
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

fn build_command(run: &AgentRun, program: &str, pre: &[&str], args: &[String], log: &std::fs::File) -> Result<tokio::process::Command> {
    let mut c = tokio::process::Command::new(program);
    c.args(pre)
        .args(args)
        .arg(run.prompt)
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
    let mut cmd = build_command(run, prog, &[], args, &log)?;
    match cmd.spawn() {
        Ok(c) => Ok(c),
        // Windows: npm-style shims (`claude.cmd`, `codex.cmd`) are not .exe files.
        Err(e) if cfg!(windows) && e.kind() == std::io::ErrorKind::NotFound => {
            let mut c = build_command(run, "cmd", &["/D", "/C", prog], args, &log)?;
            c.spawn().with_context(|| format!("could not start `{prog}`"))
        }
        Err(e) => Err(e).with_context(|| format!("could not start `{prog}`")),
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
        ActivityWriter { store, cur, dirty: false, steps_total: 0 }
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
        self.cur.summary = summarize_batch(store, batch);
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
        self.progress(step.ts);
        self.cur.steps.push(step);
        let over = self.cur.steps.len().saturating_sub(STEPS_MAX);
        self.cur.steps.drain(..over);
        self.steps_total += 1;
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
    raw: VecDeque<String>,
    last_tail: Vec<String>,
    parser: Option<StreamParser>,
}

#[derive(Default)]
struct Pump {
    steps: Vec<ActivityStep>,
    model: Option<String>,
    /// New bytes or events arrived.
    progress: bool,
    tail: Option<Vec<String>>,
}

impl LogPump {
    fn new(path: PathBuf, fmt: Option<StreamFormat>) -> Self {
        let pos = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        LogPump { path, pos, rem: Vec::new(), raw: VecDeque::new(), last_tail: Vec::new(), parser: fmt.map(StreamParser::new) }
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
                out.steps.extend(parsed.steps);
                if parsed.model.is_some() {
                    out.model = parsed.model;
                }
                return;
            }
        }
        if !line.trim().is_empty() {
            self.raw.push_back(line.to_string());
            while self.raw.len() > 200 {
                self.raw.pop_front();
            }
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
        let mut joined: Vec<String> = self.raw.iter().cloned().collect();
        // A half-written plain-text line is shown too (not JSON that is still arriving).
        if !self.rem.is_empty() {
            let partial = String::from_utf8_lossy(&self.rem).to_string();
            if !partial.trim_start().starts_with('{') {
                joined.push(partial);
            }
        }
        let tail = clean_tail(&joined.join("\n"));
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
                        kill = Some(k);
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
                self.running.as_ref().map(|_| KillReq { action: ControlAction::Pause, by, reason })
            }
            ControlAction::Resume => {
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
                    Some(KillReq { action: ControlAction::StopRun, by, reason })
                } else {
                    None
                }
            }
        }
    }

    /// New inbox items → receipt + queue.
    fn intake(&mut self, now: i64) -> Result<()> {
        let batch = pending(self.store, &self.me, &self.cursor)?;
        if batch.is_empty() {
            return Ok(());
        }
        advance(&mut self.cursor, &batch);
        save_cursor(self.root, &self.me, &self.cursor)?;
        let summary = summarize_batch(self.store, &batch);
        let n = self.queue.len() + 1;
        let (text, announced_working) = if self.ctl.state.paused {
            (format!("📥 Task received — on hold, @{} is paused", self.me), false)
        } else if let Some(current) = &self.running {
            (format!("📥 Task received — queued (#{n}) behind: {current}"), false)
        } else if let Some(first) = self.queue.first() {
            (format!("📥 Task received — queued (#{n}) behind: {}", summarize_batch(self.store, &first.events)), false)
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
        if self.ctl.state.paused || self.queue.is_empty() {
            return Ok(Dispatch::None);
        }
        let now = now_ms();
        let events = self.queue[0].events.clone();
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
        let summary = summarize_batch(self.store, &events);
        let from: Vec<String> = events.iter().map(|e| norm(&e.author)).collect();
        eprintln!("📬 {} new item(s) for @{me} from {} — waking agent…", events.len(), from.join(", "));
        self.cur_requesters = requesters(&events, &me);
        self.cur_task = first_task(&events);
        if !batch.announced_working {
            self.say(&format!("▶️ Now working on: {summary}"), self.cur_requesters.clone(), self.cur_task.clone());
        }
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
        self.act.running();
        let prog = command.first().map(|c| program_name(c)).unwrap_or_default();
        self.act.step(ActivityStep::new(
            now_ms(),
            StepKind::Started,
            &format!("Started {prog}"),
            self.opts.model.as_deref().map(|m| format!("model {m}")).unwrap_or_default().as_str(),
        ));
        let run = AgentRun { root: self.root, agent: &me, command: &command, prompt: &prompt, timeout: self.opts.timeout, path: self.opts.path.as_deref() };
        let log_file = log_path(self.root, &me);
        std::fs::create_dir_all(log_file.parent().expect("local dir"))?;
        let mut pump = LogPump::new(log_file.clone(), fmt);
        let end = match spawn_agent(&run, &log_file) {
            Ok(child) => self.supervise(child, &mut pump, stop).await,
            Err(e) => RunEnd { reason: EndReason::SpawnError, detail: format!("{e:#}"), exit_code: None, app_stop: false },
        };
        self.running = None;
        self.finish_run(&end, started_ms, &summary);
        Ok(())
    }

    /// Wait for the child while doing intake, control checks, log parsing and stall detection.
    async fn supervise(&mut self, mut child: tokio::process::Child, pump: &mut LogPump, stop: &mut watch::Receiver<bool>) -> RunEnd {
        let timeout = self.opts.timeout;
        let deadline = tokio::time::sleep(timeout);
        tokio::pin!(deadline);
        let tick_every = self.opts.poll.clamp(Duration::from_millis(10), DETECT_INTERVAL);
        let mut tick = tokio::time::interval(tick_every);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        tick.tick().await;
        let mut stall_announced = false;
        loop {
            tokio::select! {
                status = child.wait() => {
                    let code = match status { Ok(s) => s.code().unwrap_or(-1), Err(_) => -1 };
                    self.apply_pump(pump, true);
                    return match code {
                        0 => RunEnd { reason: EndReason::Completed, detail: String::new(), exit_code: Some(0), app_stop: false },
                        130 => RunEnd { reason: EndReason::Interrupted, detail: "stopped on its own device (Ctrl-C/Stop)".into(), exit_code: Some(130), app_stop: false },
                        c => RunEnd { reason: EndReason::Failed, detail: format!("exit {c}"), exit_code: Some(c), app_stop: false },
                    };
                }
                _ = tick.tick() => {
                    let kill = match self.io_tick(false) {
                        Ok(k) => k,
                        Err(e) => { tracing::warn!("intake failed for @{}: {e:#}", self.me); None }
                    };
                    self.apply_pump(pump, false);
                    self.check_stall(&mut stall_announced);
                    self.act.flush();
                    if let Some(k) = kill {
                        kill_child(&mut child).await;
                        self.apply_pump(pump, true);
                        let detail = kill_note(&k.by, &k.reason);
                        if k.action == ControlAction::Pause {
                            self.act.set_pause(&k.by, Some(&k.reason), self.ctl.state.paused_ms);
                        }
                        return RunEnd { reason: EndReason::Stopped, detail, exit_code: None, app_stop: false };
                    }
                }
                _ = &mut deadline => {
                    kill_child(&mut child).await;
                    self.apply_pump(pump, true);
                    return RunEnd { reason: EndReason::TimedOut, detail: format!("timed out after {} (killed)", human_duration(timeout)), exit_code: None, app_stop: false };
                }
                _ = wait_stop(stop) => {
                    kill_child(&mut child).await;
                    self.apply_pump(pump, true);
                    self.stopped = true;
                    return RunEnd { reason: EndReason::Stopped, detail: "autopilot stopped".into(), exit_code: None, app_stop: true };
                }
            }
        }
    }

    fn apply_pump(&mut self, pump: &mut LogPump, last: bool) {
        let now = now_ms();
        let p = pump.pump(now, last);
        if p.progress {
            self.act.progress(now);
        }
        if let Some(m) = p.model {
            self.act.cur.model = Some(m);
            self.act.dirty = true;
        }
        for s in p.steps {
            self.act.step(s);
        }
        if let Some(t) = p.tail {
            self.act.tail(t);
        }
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
        let rec = RunRecord {
            started_ms,
            finished_ms: now_ms(),
            summary: truncate_chars(summary, 200),
            end_reason: end.reason,
            end_detail: clean_text(&end.detail, 300, false),
            exit_code: if end.reason == EndReason::Completed { Some(0) } else { end.exit_code },
            steps: self.act.steps_total,
        };
        if let Err(e) = append_run(self.root, &me, &rec) {
            tracing::warn!("could not record the run of @{me}: {e:#}");
        }
        if end.reason != EndReason::Completed && !end.app_stop && !self.replied_since(started_ms) {
            let why = match end.reason {
                EndReason::Stopped => format!("stopped {}", end.detail),
                _ => end.detail.clone(),
            };
            self.say(&format!("⚠️ @{me} ended without replying: {why}"), self.cur_requesters.clone(), self.cur_task.clone());
        }
        self.cur_requesters.clear();
        self.cur_task = None;
        self.act.set_queue(&self.queue, self.store);
        self.act.flush();
    }

    /// Did the agent post anything of its own (not a status line) since the run started?
    fn replied_since(&self, started_ms: i64) -> bool {
        self.store
            .read_feed(Some(started_ms - 1), None)
            .map(|evs| evs.iter().any(|e| norm(&e.author) == self.me && e.kind != FeedKind::System))
            .unwrap_or(false)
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
    let cursor = load_cursor(root, &me, opts.catch_up)?;
    save_cursor(root, &me, &cursor)?;
    let ws = store.workspace()?;
    if !opts.once {
        eprintln!(
            "Autopilot for @{me} in \"{}\": waiting for inbox items (Ctrl-C to stop).\n  command: {} <prompt>",
            ws.name,
            opts.command.join(" ")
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
        assert_eq!(a.tail, vec!["working on it".to_string(), "all good".to_string()]);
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
        assert_eq!(a.tail, vec!["boom".to_string()]);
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
                && a.tail.iter().any(|l| l == "step one done")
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
        assert_eq!((out.steps[0].kind, out.steps[0].title.as_str()), (StepKind::Command, "$ ls -la"));
        assert_eq!(out.tail, Some(vec!["session_id: abc".to_string()]), "half-written JSON is not shown as output");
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
        assert_eq!(out.tail, Some(vec!["{\"type\":\"text\"}".to_string(), "hello".to_string()]));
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
                store.post_message("bot", "dev1", "@alice working on it", vec![], Platform::Windows).unwrap();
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
        // Debug override: parse the script's JSON lines as hermes stream-json.
        unsafe { std::env::set_var("SENTFINDER_AUTOPILOT_FORMAT", "hermes") };
        let dir = tempfile::tempdir().unwrap();
        let store = store_in(dir.path());
        store.post_message("alice", "dev1", "@bot go", vec![], Platform::Windows).unwrap();
        let cmd = script(
            dir.path(),
            "json",
            &[
                r#"{"type":"system","subtype":"init","model":"fake-model"}"#,
                r#"{"type":"tool_use","name":"terminal","input":{"command":"cargo test --token=abcdef123456"}}"#,
                r#"{"type":"tool_result","name":"terminal","output":"RAW TOOL OUTPUT","duration_ms":5,"is_error":false}"#,
                r#"{"type":"text","text":"All good"}"#,
                r#"{"type":"result","exit_code":0,"text":"All good","duration_ms":10}"#,
                "plain line",
            ],
            0,
            0,
        );
        let (_tx, rx) = watch::channel(false);
        run_until(dir.path(), wake_opts(cmd), rx).await.unwrap();
        unsafe { std::env::remove_var("SENTFINDER_AUTOPILOT_FORMAT") };
        let a = store.read_activity("bot").unwrap().unwrap();
        let kinds: Vec<StepKind> = a.steps.iter().map(|s| s.kind).collect();
        assert_eq!(kinds, [StepKind::Received, StepKind::Started, StepKind::Command, StepKind::Output, StepKind::Message, StepKind::Finished], "{:?}", a.steps);
        assert_eq!(a.model.as_deref(), Some("fake-model"));
        assert_eq!(a.tail, vec!["plain line".to_string()]);
        let raw = std::fs::read_to_string(dir.path().join(".sentfinder/activity/bot.json")).unwrap();
        assert!(!raw.contains("RAW TOOL OUTPUT") && !raw.contains("abcdef123456"), "{raw}");
        assert_eq!(list_runs(dir.path(), "bot", 1)[0].steps, 6);
        assert!(a.last_progress_ms > 0);
    }

    #[test]
    fn run_history_is_newest_first_and_bounded() {
        let dir = tempfile::tempdir().unwrap();
        for i in 0..(RUNS_KEPT as i64 + 5) {
            let rec = RunRecord { started_ms: i, finished_ms: i + 1, summary: format!("s{i}"), end_reason: EndReason::Completed, end_detail: String::new(), exit_code: Some(0), steps: 3 };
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
