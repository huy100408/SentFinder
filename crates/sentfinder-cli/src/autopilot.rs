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
use sentfinder_core::{FeedEvent, FeedKind, Store, now_ms};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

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

/// Run the agent command with `prompt` appended. Output goes to the autopilot log.
pub async fn run_agent(root: &Path, agent: &str, command: &[String], prompt: &str, timeout: Duration) -> Result<i32> {
    let (prog, args) = command.split_first().context("autopilot needs a command after `--`")?;
    let log_path = root.join(".sentfinder").join("local").join(format!("autopilot-{}.log", norm(agent)));
    std::fs::create_dir_all(log_path.parent().expect("local dir"))?;
    let log = std::fs::OpenOptions::new().create(true).append(true).open(&log_path)?;
    let log_err = log.try_clone()?;
    let mk = |program: &str, pre: &[&str]| {
        let mut c = tokio::process::Command::new(program);
        c.args(pre)
            .args(args)
            .arg(prompt)
            .current_dir(root)
            .env("SENTFINDER_AGENT", norm(agent))
            .env("SENTFINDER_WORKSPACE", root)
            .stdin(Stdio::null())
            .kill_on_drop(true);
        c
    };
    let mut cmd = mk(prog, &[]);
    cmd.stdout(log.try_clone()?).stderr(log_err.try_clone()?);
    let child = match cmd.spawn() {
        Ok(c) => c,
        // Windows: npm-style shims (`claude.cmd`, `codex.cmd`) are not .exe files.
        Err(e) if cfg!(windows) && e.kind() == std::io::ErrorKind::NotFound => {
            let mut c = mk("cmd", &["/D", "/C", prog]);
            c.stdout(log).stderr(log_err);
            c.spawn().with_context(|| format!("could not start `{prog}`"))?
        }
        Err(e) => return Err(e).with_context(|| format!("could not start `{prog}`")),
    };
    match tokio::time::timeout(timeout, child.wait_with_output()).await {
        Ok(out) => Ok(out?.status.code().unwrap_or(-1)),
        Err(_) => anyhow::bail!("`{prog}` timed out after {}s (killed)", timeout.as_secs()),
    }
}

/// Main loop.
pub async fn run(root: &Path, opts: AutopilotOptions) -> Result<()> {
    let store = Store::open(root)?;
    let me = norm(&opts.agent);
    let mut cursor = load_cursor(root, &me, opts.catch_up)?;
    save_cursor(root, &me, &cursor)?;
    if !opts.once {
        eprintln!(
            "Autopilot for @{me} in \"{}\": waiting for inbox items (Ctrl-C to stop).\n  command: {} <prompt>",
            store.workspace()?.name,
            opts.command.join(" ")
        );
    }
    let mut last_warn = String::new();
    loop {
        let batch = pending(&store, &me, &cursor)?;
        if !batch.is_empty() {
            match gate(&mut cursor, &batch, &opts, now_ms()) {
                Gate::Run => {
                    let from: Vec<String> = batch.iter().map(|e| norm(&e.author)).collect();
                    eprintln!("📬 {} new item(s) for @{me} from {} — waking agent…", batch.len(), from.join(", "));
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
                    match run_agent(root, &me, &opts.command, &prompt, opts.timeout).await {
                        Ok(0) => eprintln!("✅ @{me} finished"),
                        Ok(code) => eprintln!("⚠️  agent exited with code {code} (see .sentfinder/local/autopilot-{me}.log)"),
                        Err(e) => eprintln!("⚠️  {e:#}"),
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
                }
                Gate::RateLimited => {
                    let w = format!("⏳ hourly limit of {} wake-ups reached; will retry", opts.max_runs_per_hour);
                    if w != last_warn {
                        eprintln!("{w}");
                        last_warn = w;
                    }
                }
            }
            save_cursor(root, &me, &cursor)?;
        }
        if opts.once {
            return Ok(());
        }
        tokio::time::sleep(opts.poll).await;
    }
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
}
