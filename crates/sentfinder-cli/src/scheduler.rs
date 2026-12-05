//! Scheduled-task runner and the `sentfinder schedule` command (workstream 3).
//!
//! The scheduling logic (cron, slots, dedupe, missed-slot policy) lives in
//! [`sentfinder_core::schedule`]; this module adds what needs a process:
//!
//! * [`Scheduler`] — one per workspace per device, guarded by `.sentfinder/local/scheduler.lock`
//!   so `serve`, `autopilot` and the app never run two at once (a second process simply idles and
//!   takes over when the holder exits).
//! * [`spawn`] — the 20 s tick loop that `sentfinder serve`, `sentfinder autopilot` and the app's
//!   services start.
//! * [`run_command`] — `sentfinder schedule <dir> list|add|remove|run|enable|disable`.
//! * [`tool_defs`] / [`mcp_schedule_task`] / [`mcp_list_schedules`] expose drafts to MCP.

use anyhow::{Context, Result, anyhow, bail};
use clap::Subcommand;
use sentfinder_core::schedule::{
    self, LocalZone, Schedule, ScheduleKind, ScheduleView, TickCtx, TickKind, TickReport, fmt_local,
};
use sentfinder_core::{Store, now_ms};
use serde_json::{Value, json};
use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How often a runner looks for due slots.
pub const TICK: Duration = Duration::from_secs(20);

/// One scheduler for one workspace folder on this device.
pub struct Scheduler {
    store: Store,
    device_id: String,
    device_name: String,
    guard: Option<File>,
}

impl Scheduler {
    pub fn new(root: &Path) -> Result<Scheduler> {
        let store = Store::open(root)?;
        let device_id = crate::device_id(root)?;
        Ok(Scheduler { store, device_id, device_name: crate::device_name(), guard: None })
    }

    /// Do we currently hold `scheduler.lock`?
    pub fn holds_lock(&self) -> bool {
        self.guard.is_some()
    }

    fn ensure_lock(&mut self) -> Result<bool> {
        if self.guard.is_some() {
            return Ok(true);
        }
        let path = schedule::scheduler_lock_path(self.store.root());
        let g = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(&path)?;
        // Keep the file in place: unlinking would allow different processes to lock different inodes.
        match g.try_lock() {
            Ok(()) => {
                self.guard = Some(g);
                Ok(true)
            }
            Err(TryLockError::WouldBlock) => Ok(false),
            Err(TryLockError::Error(e)) => Err(e.into()),
        }
    }

    /// One runner step. `Ok(None)` when another process on this device holds the lock.
    pub fn tick(&mut self, now_ms: i64) -> Result<Option<TickReport>> {
        if !self.ensure_lock()? {
            return Ok(None);
        }
        let ctx = TickCtx { device_id: &self.device_id, device_name: &self.device_name, zone: &LocalZone };
        schedule::tick(&self.store, &ctx, now_ms).map(Some)
    }
}

/// Owns the scheduler task for exactly as long as its containing service is alive.
pub struct Runner(tokio::task::JoinHandle<()>);

impl Drop for Runner {
    fn drop(&mut self) { self.0.abort(); }
}

pub fn spawn(root: PathBuf) -> Runner {
    Runner(spawn_every(root, TICK))
}

fn spawn_every(root: PathBuf, every: Duration) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let sched = match Scheduler::new(&root) {
            Ok(s) => Arc::new(Mutex::new(s)),
            Err(e) => {
                tracing::warn!("scheduler: cannot start for {}: {e:#}", root.display());
                return;
            }
        };
        let mut timer = tokio::time::interval(every);
        timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            timer.tick().await;
            let s = sched.clone();
            let out = tokio::task::spawn_blocking(move || s.lock().unwrap_or_else(|e| e.into_inner()).tick(now_ms())).await;
            match out {
                Ok(Ok(Some(report))) => log_report(&report),
                Ok(Ok(None)) => {}
                Ok(Err(e)) => tracing::warn!("scheduler: {e:#}"),
                Err(e) => tracing::warn!("scheduler task failed: {e}"),
            }
        }
    })
}

fn log_report(r: &TickReport) {
    for e in &r.events {
        match e.kind {
            TickKind::Fired => tracing::info!("⏰ fired \"{}\" ({})", e.name, e.slot),
            TickKind::Skipped => tracing::info!("⏰ {}", e.detail),
            TickKind::Duplicate => tracing::debug!("⏰ \"{}\" {} already handled: {}", e.name, e.slot, e.detail),
        }
    }
    for e in &r.errors {
        tracing::warn!("⏰ schedule failed: {e}");
    }
}

// ───────────────────────────── CLI ─────────────────────────────

#[derive(Subcommand, Debug, Clone)]
pub enum ScheduleCmd {
    /// List schedules with their next runs
    List {
        #[arg(long)]
        json: bool,
    },
    /// Add a schedule, e.g. `add --name "Morning check" --cron "0 9 * * *" --to hermes-mac --text "check for updates and report"`
    Add {
        #[arg(long)]
        name: String,
        /// 5 fields (minute hour day-of-month month day-of-week), local time of the firing device
        #[arg(long)]
        cron: String,
        /// Agent handle; repeat for several
        #[arg(long = "to", required = true)]
        to: Vec<String>,
        #[arg(long)]
        text: String,
        /// `message` wakes the agents with a message, `task` assigns each one a task
        #[arg(long, default_value = "message")]
        kind: String,
        /// Create it switched off
        #[arg(long)]
        disabled: bool,
        /// Who is creating it
        #[arg(long = "as", default_value = "user")]
        as_agent: String,
    },
    /// Delete a schedule (id or name)
    Remove { schedule: String },
    /// Fire a schedule right now (id or name)
    Run { schedule: String },
    /// Approve the reviewed configuration and enable it on its pinned device
    #[command(visible_alias = "enable")]
    Approve { schedule: String },
    /// Switch a schedule off
    Disable { schedule: String },
}

pub fn parse_kind(s: &str) -> Result<ScheduleKind> {
    match s.trim().to_ascii_lowercase().as_str() {
        "message" | "msg" | "" => Ok(ScheduleKind::Message),
        "task" => Ok(ScheduleKind::Task),
        other => bail!("kind must be \"message\" or \"task\", not {other:?}"),
    }
}

fn human_author(who: &str) -> String {
    let who = who.trim().trim_start_matches('@');
    if who.is_empty() || who == "user" { format!("user@{}", crate::device_name()) } else { who.to_ascii_lowercase() }
}

fn next_text(v: &ScheduleView) -> String {
    match v.next_runs_ms.first() {
        Some(ms) if v.schedule.enabled => fmt_local(*ms, &LocalZone),
        _ if !v.schedule.enabled => "off".into(),
        _ if !v.approved_here => "not approved here".into(),
        _ => "never".into(),
    }
}

/// Implements `sentfinder schedule <dir> …`.
pub fn run_command(dir: &Path, cmd: ScheduleCmd) -> Result<()> {
    let store = Store::open(dir)?;
    let me = crate::device_id(dir)?;
    match cmd {
        ScheduleCmd::List { json } => {
            let views = schedule::schedule_views(&store, &me, &[], now_ms(), &LocalZone)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&json!({ "schedules": views }))?);
                return Ok(());
            }
            if views.is_empty() {
                println!("No schedules yet. Add one: sentfinder schedule <dir> add --name \"Morning\" --cron \"0 9 * * *\" --to <agent> --text \"…\"");
            }
            for v in &views {
                let s = &v.schedule;
                let to = s.to.iter().map(|a| format!("@{a}")).collect::<Vec<_>>().join(",");
                println!("{}  {}  {}  {} → {} | Emitter: {} | Next: {} | {}\n  {}", s.id, s.cron, format!("{:?}", s.kind).to_lowercase(), s.name, to,
                    if v.emitter_name.is_empty() { "waiting for first autopilot" } else { &v.emitter_name }, next_text(v), v.description,
                    sentfinder_core::activity::clean_text(&s.text, 4000, true));
            }
        }
        ScheduleCmd::Add { name, cron, to, text, kind, disabled, as_agent } => {
            let s = schedule::save_draft(
                &store,
                Schedule { name, cron, to, text, kind: parse_kind(&kind)?, enabled: !disabled, ..Schedule::default() },
                &human_author(&as_agent),
                now_ms(), &me, &[],
            )?;
            println!("saved draft {} {:?} — review and approve it on the emitting device", s.id, s.name);
        }
        ScheduleCmd::Remove { schedule: q } => {
            let s = schedule::find_schedule(&store, &q)?;
            schedule::remove_schedule(&store, &s.id, &me)?;
            println!("removed {} \"{}\"", s.id, s.name);
        }
        ScheduleCmd::Run { schedule: q } => {
            let ids = schedule::run_now(&store, &me, &q, now_ms())?;
            println!("fired {} now → {} event(s)", q, ids.len());
        }
        ScheduleCmd::Approve { schedule: q } => {
            let s = schedule::find_schedule(&store, &q)?;
            let allowed = schedule::approve_schedule(&store, &s, &me, &[], now_ms())?;
            println!("approved {} {:?} on this device", allowed.id, allowed.name);
        }
        ScheduleCmd::Disable { schedule: q } => {
            let mut s = schedule::find_schedule(&store, &q)?;
            s.enabled = false;
            schedule::save_draft(&store, s, "", now_ms(), &me, &[])?;
            println!("disabled {q}");
        }
    }
    Ok(())
}

// ───────────────────────────── MCP ─────────────────────────────

/// Tool definitions appended to the MCP tool list.
pub fn tool_defs() -> Vec<Value> {
    vec![
        json!({
            "name": "schedule_task",
            "description": "Propose a recurring agent message or task. A proposal never runs until a local operator reviews and approves it on its pinned emitting device.",
            "inputSchema": { "type": "object", "properties": {
                "name": { "type": "string", "description": "Short name, e.g. \"Morning update check\"" },
                "cron": { "type": "string", "description": "5 fields: minute hour day-of-month month day-of-week; lists, ranges, steps and names (MON-FRI, JAN) allowed. \"0 9 * * *\" = every day 09:00, \"0 9 * * 1-5\" = weekdays, \"0 * * * *\" = hourly, \"0 10 * * MON\" = Mondays 10:00" },
                "to": { "type": "array", "items": { "type": "string" }, "description": "Agent handles to wake, e.g. [\"hermes-mac\"]" },
                "text": { "type": "string", "description": "What the agent should do each time" },
                "kind": { "type": "string", "enum": ["message", "task"], "default": "message" }
            }, "required": ["name", "cron", "to", "text"] }
        }),
        json!({
            "name": "list_schedules",
            "description": "List the workspace's schedules with a plain-language description and the next three run times.",
            "inputSchema": { "type": "object", "properties": {} }
        }),
    ]
}

fn view_json(v: &ScheduleView) -> Value {
    let mut j = serde_json::to_value(v).unwrap_or(Value::Null);
    j["next_runs_local"] = json!(v.next_runs_ms.iter().map(|m| fmt_local(*m, &LocalZone)).collect::<Vec<_>>());
    j
}

fn str_arg(args: &Value, key: &str) -> Result<String> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .ok_or_else(|| anyhow!("missing required argument: {key}"))
}

pub fn mcp_schedule_task(store: &Store, here: &str, author: &str, args: &Value) -> Result<Value> {
    let to = serde_json::from_value::<Vec<String>>(args.get("to").cloned().unwrap_or_default())
        .context("to must be an array of agent handles")?;
    let kind = match args.get("kind") {
        None => ScheduleKind::Message,
        Some(value) => serde_json::from_value(value.clone()).context("kind must be message or task")?,
    };
    let s = schedule::save_draft(store, Schedule {
        name: str_arg(args, "name")?, cron: str_arg(args, "cron")?, to,
        text: str_arg(args, "text")?, kind, enabled: false, ..Schedule::default()
    }, author, now_ms(), here, &[])?;
    let view = schedule::schedule_views(store, here, &[], now_ms(), &LocalZone)?.into_iter()
        .find(|v| v.schedule.id == s.id).context("schedule vanished after saving")?;
    Ok(json!({ "schedule": view_json(&view), "note": "Draft only. Ask a human to review and approve it on the emitting device." }))
}

pub fn mcp_list_schedules(store: &Store, here: &str) -> Result<Value> {
    let views = schedule::schedule_views(store, here, &[], now_ms(), &LocalZone)?;
    Ok(json!({ "schedules": views.iter().map(view_json).collect::<Vec<_>>() }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sentfinder_core::{ConnectionMode, Device, FeedKind, Platform};

    fn workspace() -> (tempfile::TempDir, Store) {
        let d = tempfile::tempdir().unwrap();
        let me = crate::device_id(d.path()).unwrap();
        let store = Store::init(d.path(), "T", Device { id: me, name: "pc".into(), platform: Platform::Windows, connection: ConnectionMode::Local, ping_ms: Some(0), last_seen_timestamp: 0, is_host: true }).unwrap();
        (d, store)
    }

    #[test]
    fn only_one_scheduler_per_workspace_holds_the_lock_and_another_takes_over() {
        let (d, _store) = workspace();
        let mut a = Scheduler::new(d.path()).unwrap();
        let mut b = Scheduler::new(d.path()).unwrap();
        let now = now_ms();
        assert!(a.tick(now).unwrap().is_some(), "first runner wins");
        assert!(a.holds_lock());
        assert!(schedule::scheduler_lock_path(d.path()).exists());
        assert!(b.tick(now).unwrap().is_none(), "second runner idles");
        assert!(!b.holds_lock());
        drop(a);
        assert!(schedule::scheduler_lock_path(d.path()).exists(), "persistent file is not the lock");
        assert!(b.tick(now).unwrap().is_some(), "second runner takes over");
        assert!(b.holds_lock());
    }

    #[test]
    fn a_stale_lock_from_a_dead_process_is_taken_over() {
        let (d, _store) = workspace();
        let path = schedule::scheduler_lock_path(d.path());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, r#"{"pid":4294967295,"owner":"cli","started_ms":1}"#).unwrap();
        let mut s = Scheduler::new(d.path()).unwrap();
        assert!(s.tick(now_ms()).unwrap().is_some());
        assert!(s.holds_lock());
    }

    #[test]
    fn the_runner_fires_a_due_schedule_once_as_scheduler() {
        let (d, store) = workspace();
        // every minute, created long ago: due at the first tick
        let s = schedule::upsert_schedule(
            &store,
            Schedule { name: "Every minute".into(), cron: "* * * * *".into(), to: vec!["hermes-mac".into()], text: "check for updates and report".into(), enabled: true, ..Schedule::default() },
            "user",
            now_ms() - 600_000,
        )
        .unwrap();
        let mut sch = Scheduler::new(d.path()).unwrap();
        let now = now_ms().div_euclid(60_000) * 60_000;
        schedule::approve_schedule(&store, &s, &crate::device_id(d.path()).unwrap(), &[], now - 600_000).unwrap();
        let r = sch.tick(now).unwrap().unwrap();
        assert!(r.errors.is_empty(), "{r:?}");
        assert_eq!(r.events.iter().filter(|e| e.kind == TickKind::Fired).count(), 1);
        let again = sch.tick(now + 1000).unwrap().unwrap();
        assert!(again.events.is_empty());
        let posts: Vec<_> = store.read_feed(None, None).unwrap().into_iter().filter(|e| e.author == "scheduler").collect();
        assert_eq!(posts.len(), 1);
        assert_eq!(posts[0].kind, FeedKind::Message);
        assert!(posts[0].text.starts_with("⏰ Scheduled (Every minute): check for updates"));
        assert_eq!(posts[0].to_agents, vec!["hermes-mac"]);
        assert_eq!(s.to, vec!["hermes-mac"]);
    }

    #[tokio::test]
    async fn spawned_runner_fires_and_releases_the_lock_when_aborted() {
        let (d, store) = workspace();
        let s = schedule::upsert_schedule(
            &store,
            Schedule { name: "Tick".into(), cron: "* * * * *".into(), to: vec!["codex".into()], text: "ping".into(), kind: ScheduleKind::Task, enabled: true, ..Schedule::default() },
            "user",
            now_ms() - 120_000,
        )
        .unwrap();
        schedule::approve_schedule(&store, &s, &crate::device_id(d.path()).unwrap(), &[], now_ms() - 120_000).unwrap();
        let h = spawn_every(d.path().to_path_buf(), Duration::from_millis(50));
        let mut posted = false;
        for _ in 0..100 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            if store.read_feed(None, None).unwrap().iter().any(|e| e.author == "scheduler" && e.kind == FeedKind::TaskCreated) {
                posted = true;
                break;
            }
        }
        assert!(posted, "the spawned runner never fired");
        assert!(schedule::scheduler_lock_path(d.path()).exists());
        h.abort();
        let _ = h.await;
        let mut successor = Scheduler::new(d.path()).unwrap();
        for _ in 0..50 {
            if successor.tick(now_ms()).unwrap().is_some() { return; }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("aborting the runner did not release the lock");
    }

    #[test]
    fn mcp_tools_save_draft_instead_of_activating_it() {
        let (d, store) = workspace();
        let me = crate::device_id(d.path()).unwrap();
        let made = mcp_schedule_task(&store, &me, "claude", &json!({"name":"Morning","cron":"0 9 * * *","to":["@Hermes-Mac"],"text":"check for updates and report","enabled":true})).unwrap();
        assert_eq!(made["schedule"]["to"], json!(["hermes-mac"]));
        assert_eq!(made["schedule"]["kind"], "message");
        assert_eq!(made["schedule"]["created_by"], "claude");
        assert_eq!(made["schedule"]["description"], "Every day at 09:00");
        assert_eq!(made["schedule"]["next_runs_ms"], json!([]));
        assert_eq!(made["schedule"]["enabled"], false);
        assert_eq!(made["schedule"]["approved_here"], false);
        let listed = mcp_list_schedules(&store, &me).unwrap();
        assert_eq!(listed["schedules"].as_array().unwrap().len(), 1);
        assert!(mcp_schedule_task(&store, &me, "claude", &json!({"name":"x","cron":"bad","to":["a"],"text":"t"})).is_err());
        assert!(mcp_schedule_task(&store, &me, "claude", &json!({"name":"x","cron":"0 9 * * *","to":[],"text":"t"})).is_err());
        let id = made["schedule"]["id"].as_str().unwrap();
        assert!(schedule::run_now(&store, &me, id, now_ms()).is_err());
        assert_eq!(tool_defs().len(), 2);
    }

    #[test]
    fn cli_commands_add_toggle_run_remove() {
        let (d, store) = workspace();
        run_command(d.path(), ScheduleCmd::Add { name: "Weekdays".into(), cron: "0 9 * * 1-5".into(), to: vec!["codex".into(), "hermes".into()], text: "stand-up".into(), kind: "task".into(), disabled: true, as_agent: "user".into() }).unwrap();
        let list = schedule::load_schedules(&store).unwrap();
        assert_eq!((list.len(), list[0].enabled, list[0].kind), (1, false, ScheduleKind::Task));
        assert!(run_command(d.path(), ScheduleCmd::Run { schedule: "weekdays".into() }).is_err());
        run_command(d.path(), ScheduleCmd::Approve { schedule: "weekdays".into() }).unwrap();
        assert!(schedule::find_schedule(&store, &list[0].id).unwrap().enabled);
        run_command(d.path(), ScheduleCmd::Run { schedule: list[0].id.clone() }).unwrap();
        assert_eq!(store.list_tasks().unwrap().len(), 2);
        run_command(d.path(), ScheduleCmd::List { json: true }).unwrap();
        run_command(d.path(), ScheduleCmd::List { json: false }).unwrap();
        assert!(run_command(d.path(), ScheduleCmd::Add { name: "Bad".into(), cron: "x".into(), to: vec!["a".into()], text: "t".into(), kind: "message".into(), disabled: false, as_agent: "user".into() }).is_err());
        assert!(parse_kind("weekly").is_err());
        run_command(d.path(), ScheduleCmd::Disable { schedule: "Weekdays".into() }).unwrap();
        assert!(run_command(d.path(), ScheduleCmd::Run { schedule: "Weekdays".into() }).is_err());
        run_command(d.path(), ScheduleCmd::Remove { schedule: "Weekdays".into() }).unwrap();
        assert!(schedule::load_schedules(&store).unwrap().is_empty());
    }
}
