//! `sentfinder autopilot`: wake an agent whenever something lands in its SentFinder inbox.
//!
//! The loop watches the local `.sentfinder/feed.jsonl` (kept in sync by the app or
//! `sentfinder serve`), batches new inbox items for the agent, and runs the agent's own CLI
//! (`hermes chat -Q -q`, `claude -p`, `codex exec`, …) with a prompt describing them. The agent
//! answers through its SentFinder MCP tools. Nothing runs (and no tokens are spent) while idle.
//!
//! Loop safety: two agents on autopilot could thank each other forever, so
//! * the prompt tells agents not to answer acknowledgements,
//! * consecutive agent-to-agent wake-ups are capped (`max_agent_turns`) until a human writes,
//! * total wake-ups per hour are capped (`max_runs_per_hour`).

use anyhow::{Context, Result};
use sentfinder_core::activity::{ActivityState, AgentActivity, clean_tail, program_name, truncate_chars};
use sentfinder_core::locks::{LockOwner, autopilot_lock_path, try_acquire};
use sentfinder_core::{FeedEvent, FeedKind, Store, now_ms};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::sync::watch;

/// Idle is shown this long after a run finished.
const IDLE_AFTER_MS: i64 = 10 * 60 * 1000;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;

#[derive(Debug, Clone)]
pub struct AutopilotOptions {
    pub agent: String,
    /// Program + leading args; the prompt is appended as the final argument.
    pub command: Vec<String>,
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
}

/// Persistent cursor in `.sentfinder/local/autopilot-<agent>.json` (never synced).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Cursor {
    /// Items at or before this timestamp were handled (or predate autopilot).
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
/// progress, device joins) are informational and never wake anyone.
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

/// The prompt handed to the agent CLI.
pub fn build_prompt(store: &Store, agent: &str, batch: &[FeedEvent]) -> Result<String> {
    let me = norm(agent);
    let ws = store.workspace()?;
    let att_dir = store.sf_dir().join("attachments");
    let mut s = format!(
        "You are @{me} in the SentFinder workspace \"{}\" (folder: {}). New items just arrived in your inbox:\n\n",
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
    s.push_str("\nOther agents in this workspace (handle — device):\n");
    let mut has_peers = false;
    for peer in ws.agents.iter().filter(|a| norm(&a.handle) != me) {
        has_peers = true;
        let device = peer.device_id.as_deref().and_then(|id| {
            ws.devices.iter().find(|d| d.id == id).map(|d| d.name.as_str()).or(Some(id))
        }).unwrap_or("device unknown");
        s.push_str(&format!("- @{} — {}\n", norm(&peer.handle), device));
    }
    if !has_peers {
        s.push_str("- No other agents are registered.\n");
    }
    s.push_str(&format!(
        "\nHandle them now with your `sentfinder` MCP tools:\n\
         - Answer questions/requests with send_message, @mentioning whoever asked.\n\
         - You may delegate: use assign_task for trackable work, or send_message with an @mention for a request.\n\
         - If the human asks you to fix something and have a teammate verify it on another device, finish your part first. Then use assign_task to send that agent a verification task with the change, repro steps, expected result, and where to report back. Ask for evidence; don't claim it passed until they verify it.\n\
         - With the screen owner's permission, start_live_screen shares your primary screen. Use get_live_screen with the teammate's device to view their shared screen (omit the device for the latest peer share). Use stop_live_screen when done, or attach a screenshot with send_image instead.\n\
         - Do tasks assigned to you, then finish each with complete_task_with_handoff (task_id, a short summary, files_changed, next_action).\n\
         - Look at attachments by opening the file paths above.\n\
         - Anything risky on another machine (shell commands, installs, deleting files) goes through request_approval.\n\
         Rules: do NOT reply to messages that need no answer (thanks, acknowledgements, FYIs) — just stop. \
         Keep replies short. Never @mention yourself (@{me})."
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

/// Keeps `.sentfinder/activity/<agent>.json` current. Write failures are logged, never fatal.
struct ActivityWriter<'a> {
    store: &'a Store,
    cur: AgentActivity,
}

impl<'a> ActivityWriter<'a> {
    fn new(store: &'a Store, root: &Path, agent: &str, command: &[String]) -> Self {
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
            ..Default::default()
        };
        ActivityWriter { store, cur }
    }

    fn put(&mut self) {
        self.cur.updated_ms = now_ms();
        if let Err(e) = self.store.write_activity(&self.cur) {
            tracing::warn!("could not write activity for @{}: {e:#}", self.cur.agent);
        }
    }

    /// Start of the loop: resume a finished record from this device, otherwise publish Idle
    /// (a Running/Waking record left by a crashed run is stale).
    fn init(&mut self) {
        if let Ok(Some(prev)) = self.store.read_activity(&self.cur.agent)
            && prev.device_id == self.cur.device_id
            && matches!(prev.state, ActivityState::Done | ActivityState::Failed | ActivityState::Idle)
        {
            self.cur = AgentActivity { device_name: self.cur.device_name.clone(), platform: self.cur.platform.clone(), command: self.cur.command.clone(), ..prev };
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
        self.put();
    }

    fn running(&mut self) {
        self.cur.state = ActivityState::Running;
        self.put();
    }

    fn tail(&mut self, tail: Vec<String>) {
        if tail != self.cur.tail {
            self.cur.tail = tail;
            self.put();
        }
    }

    fn finished(&mut self, code: i32) {
        self.cur.state = if code == 0 { ActivityState::Done } else { ActivityState::Failed };
        self.cur.exit_code = Some(code);
        self.cur.finished_ms = Some(now_ms());
        self.put();
    }

    fn failed(&mut self, message: &str) {
        self.cur.state = ActivityState::Failed;
        self.cur.exit_code = None;
        self.cur.finished_ms = Some(now_ms());
        let mut t = std::mem::take(&mut self.cur.tail);
        t.extend(clean_tail(message));
        self.cur.tail = clean_tail(&t.join("\n"));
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

/// Main loop (never cancelled; see [`run_until`]).
pub async fn run(root: &Path, opts: AutopilotOptions) -> Result<()> {
    let (_tx, rx) = watch::channel(false);
    run_until(root, opts, rx).await
}

/// Main loop. Takes `.sentfinder/local/autopilot-<agent>.lock` (fails with
/// [`sentfinder_core::locks::LockHeld`] when another live process runs this agent's autopilot),
/// keeps the synced activity record current, and returns `Ok(())` once `stop` turns `true`
/// (or its sender is dropped) after killing a running agent. With `opts.once` it returns after
/// handling what is pending.
pub async fn run_until(root: &Path, opts: AutopilotOptions, mut stop: watch::Receiver<bool>) -> Result<()> {
    let store = Store::open(root)?;
    let me = norm(&opts.agent);
    let _lock = try_acquire(&autopilot_lock_path(root, &me), opts.owner)?;
    let mut cursor = load_cursor(root, &me, opts.catch_up)?;
    save_cursor(root, &me, &cursor)?;
    if !opts.once {
        eprintln!(
            "Autopilot for @{me} in \"{}\": waiting for inbox items (Ctrl-C to stop).\n  command: {} <prompt>",
            store.workspace()?.name,
            opts.command.join(" ")
        );
    }
    let mut act = ActivityWriter::new(&store, root, &me, &opts.command);
    act.init();
    let mut last_warn = String::new();
    let mut stopped = false;
    while !stopped {
        let batch = pending(&store, &me, &cursor)?;
        if !batch.is_empty() {
            match gate(&mut cursor, &batch, &opts, now_ms()) {
                Gate::Run => {
                    let from: Vec<String> = batch.iter().map(|e| norm(&e.author)).collect();
                    eprintln!("📬 {} new item(s) for @{me} from {} — waking agent…", batch.len(), from.join(", "));
                    act.waking(&store, &batch, cursor.runs_24h.len());
                    if opts.notify {
                        let first = &batch[0];
                        desktop_notify(
                            &format!("SentFinder → @{me}"),
                            &format!("{}: {}", norm(&first.author), first.text),
                        );
                    }
                    let prompt = build_prompt(&store, &me, &batch)?;
                    // Mark handled before running so a crash or timeout can't cause a retry storm.
                    advance(&mut cursor, &batch);
                    save_cursor(root, &me, &cursor)?;
                    act.running();
                    let run = AgentRun {
                        root,
                        agent: &me,
                        command: &opts.command,
                        prompt: &prompt,
                        timeout: opts.timeout,
                        path: opts.path.as_deref(),
                    };
                    let outcome = run_agent_observed(&run, &mut stop, |t| act.tail(t)).await;
                    match outcome {
                        Ok(RunOutcome::Exited(0)) => {
                            eprintln!("✅ @{me} finished");
                            act.finished(0);
                        }
                        Ok(RunOutcome::Exited(code)) => {
                            eprintln!("⚠️  agent exited with code {code} (see .sentfinder/local/autopilot-{me}.log)");
                            act.finished(code);
                        }
                        Ok(RunOutcome::Stopped) => {
                            stopped = true;
                        }
                        Err(e) => {
                            eprintln!("⚠️  {e:#}");
                            act.failed(&format!("{e:#}"));
                        }
                    }
                    last_warn.clear();
                }
                Gate::PausedAgentLoop => {
                    advance(&mut cursor, &batch);
                    let w = format!(
                        "⏸  paused: {} agent-to-agent turns in a row without a human message. A message from you resumes autopilot.",
                        opts.max_agent_turns
                    );
                    if w != last_warn {
                        eprintln!("{w}");
                        last_warn = w;
                    }
                    act.paused(&format!(
                        "Paused after {} agent-to-agent turns — a message from you resumes it",
                        opts.max_agent_turns
                    ));
                }
                Gate::RateLimited => {
                    let w = format!("⏳ hourly limit of {} wake-ups reached; will retry", opts.max_runs_per_hour);
                    if w != last_warn {
                        eprintln!("{w}");
                        last_warn = w;
                    }
                    act.paused(&format!("Hourly limit of {} wake-ups reached; retrying later", opts.max_runs_per_hour));
                }
            }
            save_cursor(root, &me, &cursor)?;
        }
        if stopped || opts.once {
            break;
        }
        act.idle_if_stale(now_ms());
        tokio::select! {
            _ = tokio::time::sleep(opts.poll) => {}
            _ = wait_stop(&mut stop) => stopped = true,
        }
    }
    if stopped {
        act.paused("Autopilot stopped");
    }
    Ok(())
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
        let mut w = ActivityWriter::new(&store, dir.path(), "bot", &["hermes".into()]);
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
}
