//! Workspace statistics (v0.4.0): everything the Statistics tab and `sentfinder stats` show,
//! computed from real data only — the feed, tasks, approvals, activity records, the synced
//! `usage/*.json` rollups (all devices) and this device's local run history.
//!
//! Nothing here is stored except the small local uptime sampler file
//! (`.sentfinder/local/uptime.json`, never synced). Reports contain counters and handles only.

use crate::activity::{AgentActivity, EndReason, clean_text};
use crate::locks;
use crate::model::{ApprovalStatus, Device, FeedKind, TaskStatus};
use crate::store::Store;
use crate::usage::{self, normalize_agent, AgentUsage, Price, UsageDay};
use crate::util::atomic_write;
use anyhow::Result;
use chrono::{Duration as CDuration, Local, NaiveDate, TimeZone};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::Path;

pub const DAY_MS: i64 = 86_400_000;
/// A device that was not heard from for this long counts as offline (unless it is this one).
pub const DEVICE_ONLINE_MS: i64 = 5 * 60_000;
/// Uptime sampling resolution.
pub const SLOT_MS: i64 = 300_000;
const SLOTS_PER_DAY: usize = (DAY_MS / SLOT_MS) as usize;
/// Days of uptime samples kept in `local/uptime.json`.
const UPTIME_KEEP_DAYS: i64 = 100;
const TOP_SENDERS: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Coverage {
    #[default]
    Unavailable,
    Partial,
    Unknown,
    Complete,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct UsageCoverage {
    pub tokens: Coverage,
    pub cost: Coverage,
}

#[derive(Default)]
struct Evidence {
    available: bool,
    missing: bool,
    unknown: bool,
}

impl Evidence {
    fn record(&mut self, available: bool, runs: u32) {
        self.available |= available;
        self.missing |= !available && runs > 0;
        self.unknown |= available && runs > 1;
    }

    fn merge(&mut self, other: &Self) {
        self.available |= other.available;
        self.missing |= other.missing;
        self.unknown |= other.unknown;
    }

    fn coverage(&self) -> Coverage {
        if !self.available { Coverage::Unavailable }
        else if self.missing { Coverage::Partial }
        else if self.unknown { Coverage::Unknown }
        else { Coverage::Complete }
    }
}

#[derive(Default)]
struct DayUsage {
    data: UsageDay,
    tokens: Evidence,
    cost: Evidence,
    run_duration_count: u64,
}

impl DayUsage {
    fn coverage(&self) -> UsageCoverage {
        UsageCoverage { tokens: self.tokens.coverage(), cost: self.cost.coverage() }
    }

    fn add(&mut self, other: &Self) {
        add_day(&mut self.data, &other.data);
        self.tokens.merge(&other.tokens);
        self.cost.merge(&other.cost);
        self.run_duration_count += other.run_duration_count;
    }

    fn from_rollup(mut data: UsageDay) -> Self {
        // The shared rollup has sums, not observation counts. A positive sum proves at
        // least one observation, not that every run was metered. A bare zero proves neither.
        let mut out = Self::default();
        out.tokens.record(data.tokens() > 0, data.runs);
        let valid_cost = data.cost_usd.is_finite() && data.cost_usd >= 0.0;
        out.cost.record(valid_cost && (data.cost_usd > 0.0 || data.cost_estimated), data.runs);
        if !valid_cost {
            data.cost_usd = 0.0;
            data.cost_estimated = false;
        }
        out.run_duration_count = if data.run_ms > 0 { data.runs.into() } else { 0 };
        out.data = data;
        out
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct StatsRange {
    pub from_ms: i64,
    pub to_ms: i64,
    pub days: u32,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct StatsTotals {
    #[serde(default)]
    pub usage_coverage: UsageCoverage,
    pub messages: u64,
    pub tasks_created: u64,
    pub tasks_done: u64,
    pub approvals: u64,
    pub approvals_approved: u64,
    pub runs: u64,
    pub completed: u64,
    pub failed: u64,
    pub interrupted: u64,
    pub timed_out: u64,
    pub stopped: u64,
    pub tokens_in: u64,
    pub tokens_out: u64,
    pub cost_usd: f64,
    pub cost_estimated: bool,
    pub avg_receipt_ms: Option<f64>,
    pub avg_first_reply_ms: Option<f64>,
    pub avg_run_ms: Option<f64>,
    pub quota_switches: u64,
    pub handoffs: u64,
    pub steers: u64,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct StatsDay {
    #[serde(default)]
    pub usage_coverage: UsageCoverage,
    #[serde(default)]
    pub cost_estimated: bool,
    pub date: String,
    pub messages: u64,
    pub runs: u64,
    pub failed: u64,
    pub tokens: u64,
    pub cost_usd: f64,
    /// Extras beyond the contract: runs that completed, tasks completed that day, tokens split.
    pub completed: u64,
    pub tasks_done: u64,
    pub tokens_in: u64,
    pub tokens_out: u64,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct AgentStats {
    #[serde(default)]
    pub usage_coverage: UsageCoverage,
    #[serde(default)]
    pub today_usage_coverage: UsageCoverage,
    #[serde(default)]
    pub today_cost_estimated: bool,
    #[serde(default)]
    pub autopilot_known: bool,
    #[serde(default)]
    pub uptime_samples: u64,
    pub agent: String,
    /// Name of the device the agent lives on (falls back to its id).
    pub device: String,
    /// The device the agent lives on is reachable right now.
    pub online: bool,
    /// An autopilot for this agent is running (this device: live lock; remote: fresh, not stopped).
    pub autopilot: bool,
    pub runs: u64,
    /// `completed / (runs - stopped)`, `null` when nothing ran.
    pub success_rate: Option<f64>,
    pub avg_first_reply_ms: Option<f64>,
    pub avg_run_ms: Option<f64>,
    /// `failed + timed_out`.
    pub failures: u64,
    pub quota_switches: u64,
    pub models: BTreeMap<String, u64>,
    pub tokens: u64,
    pub cost_usd: f64,
    pub budget_usd: Option<f64>,
    pub spent_today_usd: f64,
    pub last_active_ms: Option<i64>,
    /// Share of the observed range (5-minute samples) in which the autopilot was running.
    pub uptime_pct: Option<f64>,
    // Extras beyond the contract.
    pub completed: u64,
    pub timed_out: u64,
    pub interrupted: u64,
    pub stopped: u64,
    pub avg_receipt_ms: Option<f64>,
    pub cost_estimated: bool,
    pub budget_tokens: Option<u64>,
    pub spent_today_tokens: u64,
    pub state: String,
    pub paused: bool,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct DeviceStats {
    pub id: String,
    pub name: String,
    pub online: bool,
    pub last_seen_ms: Option<i64>,
    pub platform: String,
    pub is_this_device: bool,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct SenderStats {
    pub who: String,
    pub messages: u64,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ModelStats {
    pub model: String,
    pub runs: u64,
}

/// Right-now numbers (independent of the selected range).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct StatsNow {
    #[serde(default)]
    pub usage_coverage: UsageCoverage,
    #[serde(default)]
    pub cost_estimated: bool,
    pub pending_approvals: u64,
    pub open_tasks: u64,
    pub agents_working: u64,
    pub today: String,
    pub spent_today_usd: f64,
    pub spent_today_tokens: u64,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct StatsReport {
    pub range: StatsRange,
    pub totals: StatsTotals,
    pub per_day: Vec<StatsDay>,
    pub agents: Vec<AgentStats>,
    pub devices: Vec<DeviceStats>,
    pub top_senders: Vec<SenderStats>,
    // Extras beyond the contract.
    pub models: Vec<ModelStats>,
    pub now: StatsNow,
    /// Any usage rollup or local run with token/cost data was found.
    pub has_usage: bool,
}

#[derive(Debug, Clone)]
pub struct StatsOptions {
    /// Window length in days, ending today (1 = today only). Clamped to 1..=365.
    pub days: u32,
    pub now_ms: i64,
    /// This device's id (to tell a live local autopilot from a stale activity record).
    pub local_device_id: Option<String>,
    /// Devices known to be connected right now (e.g. sync peers).
    pub online_device_ids: Vec<String>,
}

impl StatsOptions {
    pub fn new(days: u32, now_ms: i64) -> Self {
        StatsOptions { days, now_ms, local_device_id: None, online_device_ids: Vec::new() }
    }
}

// ------------------------------------------------------------------------------------------
// Calendar helpers

fn local_naive(ms: i64) -> NaiveDate {
    match Local.timestamp_millis_opt(ms).single() {
        Some(t) => t.date_naive(),
        None => NaiveDate::from_ymd_opt(1970, 1, 1).expect("valid date"),
    }
}

fn date_str(d: NaiveDate) -> String {
    d.format("%Y-%m-%d").to_string()
}

fn local_midnight_ms(d: NaiveDate) -> i64 {
    let naive = d.and_hms_opt(0, 0, 0).expect("midnight");
    match Local.from_local_datetime(&naive) {
        chrono::LocalResult::Single(t) => t.timestamp_millis(),
        chrono::LocalResult::Ambiguous(a, _) => a.timestamp_millis(),
        chrono::LocalResult::None => Local
            .from_local_datetime(&(naive + CDuration::hours(1)))
            .earliest()
            .map(|t| t.timestamp_millis())
            .unwrap_or(0),
    }
}

// ------------------------------------------------------------------------------------------
// Local run history (lenient: any 0.3.x/0.4.x record parses)

#[derive(Debug, Default, Deserialize)]
struct LocalRun {
    #[serde(default)]
    started_ms: i64,
    #[serde(default)]
    finished_ms: i64,
    #[serde(default)]
    end_reason: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    usage: Option<usage::Usage>,
    #[serde(default)]
    cost_usd: Option<f64>,
    #[serde(default)]
    cost_estimated: bool,
    #[serde(default)]
    first_reply_ms: Option<i64>,
    #[serde(default)]
    first_receipt_ms: Option<i64>,
    #[serde(default)]
    quota_switches: u32,
}

/// `agent → runs` from `.sentfinder/local/runs-<agent>.jsonl` of this device.
fn read_local_runs(root: &Path) -> BTreeMap<String, Vec<LocalRun>> {
    let mut out = BTreeMap::new();
    let Ok(rd) = fs::read_dir(root.join(".sentfinder").join("local")) else { return out };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let Some(agent) = name.strip_prefix("runs-").and_then(|n| n.strip_suffix(".jsonl")) else { continue };
        let Ok(text) = fs::read_to_string(e.path()) else { continue };
        let runs: Vec<LocalRun> = text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
        if !runs.is_empty() {
            out.entry(normalize_agent(agent)).or_insert_with(Vec::new).extend(runs);
        }
    }
    out
}

fn local_runs_to_days(runs: &[LocalRun], prices: &[Price], from_ms: i64, to_ms: i64) -> BTreeMap<String, DayUsage> {
    let mut days: BTreeMap<String, DayUsage> = BTreeMap::new();
    for r in runs {
        let at = r.finished_ms;
        if at <= 0 || at < from_ms || at > to_ms || r.end_reason.is_none() {
            continue;
        }
        let date = usage::local_date(at);
        let entry = days.entry(date).or_default();
        let d = &mut entry.data;
        d.runs += 1;
        match r.end_reason.as_deref() {
            Some("completed") => d.completed += 1,
            Some("failed") | Some("spawn_error") => d.failed += 1,
            Some("interrupted") => d.interrupted += 1,
            Some("timed_out") => d.timed_out += 1,
            Some("stopped") => d.stopped += 1,
            _ => {}
        }
        if r.finished_ms >= r.started_ms && r.started_ms > 0 {
            d.run_ms += (r.finished_ms - r.started_ms) as u64;
            entry.run_duration_count += 1;
        }
        if let Some(ms) = r.first_receipt_ms.filter(|m| *m >= 0) {
            d.first_receipt_ms_total += ms as u64;
            d.first_receipt_count += 1;
        }
        d.quota_switches = d.quota_switches.saturating_add(r.quota_switches);
        if let Some(ms) = r.first_reply_ms.filter(|m| *m >= 0) {
            d.first_reply_ms_total += ms as u64;
            d.first_reply_count += 1;
        }
        if let Some(m) = r.model.as_deref().map(str::trim).filter(|m| !m.is_empty()) {
            *d.models.entry(m.to_string()).or_insert(0) += 1;
        }
        entry.tokens.record(r.usage.is_some(), 1);
        if let Some(u) = r.usage.as_ref() {
            d.tokens_in = d.tokens_in.saturating_add(u.input);
            d.tokens_out = d.tokens_out.saturating_add(u.output);
        }
        let cost = r.cost_usd.map(|c| (c, r.cost_estimated)).or_else(|| {
            let u = r.usage.as_ref()?;
            usage::run_cost(u, r.model.as_deref().unwrap_or(""), prices)
        }).filter(|(c, _)| c.is_finite() && *c >= 0.0);
        entry.cost.record(cost.is_some(), 1);
        if let Some((c, est)) = cost {
            d.cost_usd += c;
            d.cost_estimated |= est;
        }
    }
    days
}

fn add_day(into: &mut UsageDay, d: &UsageDay) {
    into.runs = into.runs.saturating_add(d.runs);
    into.completed = into.completed.saturating_add(d.completed);
    into.failed = into.failed.saturating_add(d.failed);
    into.interrupted = into.interrupted.saturating_add(d.interrupted);
    into.timed_out = into.timed_out.saturating_add(d.timed_out);
    into.stopped = into.stopped.saturating_add(d.stopped);
    into.tokens_in = into.tokens_in.saturating_add(d.tokens_in);
    into.tokens_out = into.tokens_out.saturating_add(d.tokens_out);
    into.cost_usd += d.cost_usd;
    into.cost_estimated |= d.cost_estimated;
    into.run_ms = into.run_ms.saturating_add(d.run_ms);
    into.first_receipt_ms_total = into.first_receipt_ms_total.saturating_add(d.first_receipt_ms_total);
    into.first_receipt_count = into.first_receipt_count.saturating_add(d.first_receipt_count);
    into.first_reply_ms_total = into.first_reply_ms_total.saturating_add(d.first_reply_ms_total);
    into.first_reply_count = into.first_reply_count.saturating_add(d.first_reply_count);
    into.quota_switches = into.quota_switches.saturating_add(d.quota_switches);
    for (m, n) in &d.models {
        let count = into.models.entry(clean_text(m, 120, false)).or_insert(0);
        *count = count.saturating_add(*n);
    }
}

fn avg(total: u64, count: u64) -> Option<f64> {
    (count > 0).then(|| total as f64 / count as f64)
}

// ------------------------------------------------------------------------------------------
// Device / autopilot liveness

fn device_is_online(d: &Device, opts: &StatsOptions) -> bool {
    opts.local_device_id.as_deref() == Some(d.id.as_str())
        || opts.online_device_ids.iter().any(|i| i == &d.id)
        || (d.last_seen_timestamp > 0 && opts.now_ms - d.last_seen_timestamp < DEVICE_ONLINE_MS)
}

/// A local lock is authoritative. A connected peer alone is not evidence of
/// autopilot liveness; without recent activity the remote state is unknown.
fn autopilot_status(root: &Path, agent: &str, activity: Option<&AgentActivity>, device_id: Option<&str>, online: bool, opts: &StatsOptions) -> Option<bool> {
    if locks::live_holder(&locks::autopilot_lock_path(root, agent)).is_some() {
        return Some(true);
    }
    if device_id.is_some() && device_id == opts.local_device_id.as_deref() {
        return Some(false);
    }
    let a = activity?;
    let stopped = a.paused && a.pause_reason.as_deref().is_some_and(|r| r.to_ascii_lowercase().contains("autopilot stopped"));
    let age = opts.now_ms.saturating_sub(a.updated_ms);
    (online && a.updated_ms > 0 && (0..DEVICE_ONLINE_MS).contains(&age)).then_some(!stopped)
}

// ------------------------------------------------------------------------------------------
// Uptime sampler (local only)

#[derive(Debug, Default, Serialize, Deserialize)]
struct UptimeFile {
    #[serde(default)]
    slot_secs: u32,
    /// agent → UTC day number → one char per 5-minute slot: `0` unseen, `1` seen down, `2` seen up.
    #[serde(default)]
    agents: BTreeMap<String, BTreeMap<String, String>>,
}

fn uptime_path(root: &Path) -> std::path::PathBuf {
    root.join(".sentfinder").join("local").join("uptime.json")
}

fn load_uptime(root: &Path) -> UptimeFile {
    fs::read(uptime_path(root)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn mark_slot(file: &mut UptimeFile, agent: &str, now_ms: i64, up: bool) {
    let day = now_ms.div_euclid(DAY_MS);
    let slot = (now_ms.rem_euclid(DAY_MS) / SLOT_MS) as usize;
    let days = file.agents.entry(agent.to_string()).or_default();
    let cells = days.entry(day.to_string()).or_insert_with(|| "0".repeat(SLOTS_PER_DAY));
    if cells.len() != SLOTS_PER_DAY {
        *cells = "0".repeat(SLOTS_PER_DAY);
    }
    let cur = cells.as_bytes()[slot];
    let next = if up { b'2' } else if cur == b'2' { b'2' } else { b'1' };
    if cur != next {
        let mut bytes = std::mem::take(cells).into_bytes();
        bytes[slot] = next;
        *cells = String::from_utf8(bytes).unwrap_or_default();
    }
    let oldest = day - UPTIME_KEEP_DAYS;
    days.retain(|k, _| k.parse::<i64>().map(|d| d >= oldest).unwrap_or(false));
}

/// Take one uptime sample for every agent that has autopilot evidence (a live lock or an
/// activity record). Cheap and idempotent per 5-minute slot; the app calls it every minute.
/// Unknown remote state isn't sampled as downtime.
pub fn record_uptime(store: &Store, opts: &StatsOptions) -> Result<()> {
    let root = store.root();
    let ws = store.workspace()?;
    let activity: HashMap<String, AgentActivity> = store.list_activity()?.into_iter().map(|a| (normalize_agent(&a.agent), a)).collect();
    let mut agents: BTreeSet<String> = ws.agents.iter().map(|a| normalize_agent(&a.handle)).collect();
    agents.extend(activity.keys().cloned());
    let mut file = load_uptime(root);
    file.slot_secs = (SLOT_MS / 1000) as u32;
    let before = serde_json::to_vec(&file)?;
    for agent in agents {
        let act = activity.get(&agent);
        let dev_id = act.map(|a| a.device_id.clone()).filter(|d| !d.is_empty()).or_else(|| ws.agents.iter().find(|a| normalize_agent(&a.handle) == agent).and_then(|a| a.device_id.clone()));
        let dev_online = dev_id
            .as_deref()
            .map(|id| ws.devices.iter().find(|d| d.id == id).map(|d| device_is_online(d, opts)).unwrap_or_else(|| opts.local_device_id.as_deref() == Some(id)))
            .unwrap_or(false);
        let has_lock = locks::read_lock(&locks::autopilot_lock_path(root, &agent)).is_some();
        if act.is_none() && !has_lock {
            continue; // no evidence this agent has an autopilot at all
        }
        if let Some(up) = autopilot_status(root, &agent, act, dev_id.as_deref(), dev_online, opts) {
            mark_slot(&mut file, &agent, opts.now_ms, up);
        }
    }
    let after = serde_json::to_vec(&file)?;
    if before != after {
        atomic_write(&uptime_path(root), &serde_json::to_vec(&file)?)?;
    }
    Ok(())
}

/// `up / seen` (percent) over `[from_ms, to_ms]`, `None` when nothing was sampled.
fn uptime(file: &UptimeFile, agent: &str, from_ms: i64, to_ms: i64) -> (Option<f64>, u64) {
    let Some(days) = file.agents.get(agent) else { return (None, 0) };
    let (mut seen, mut up) = (0u64, 0u64);
    let first = from_ms.div_euclid(DAY_MS);
    let last = to_ms.div_euclid(DAY_MS);
    for d in first..=last {
        let Some(cells) = days.get(&d.to_string()) else { continue };
        for (i, c) in cells.bytes().enumerate() {
            let slot_start = d * DAY_MS + i as i64 * SLOT_MS;
            if slot_start + SLOT_MS <= from_ms || slot_start > to_ms {
                continue;
            }
            match c {
                b'2' => {
                    seen += 1;
                    up += 1;
                }
                b'1' => seen += 1,
                _ => {}
            }
        }
    }
    ((seen > 0).then(|| (up as f64 / seen as f64 * 1000.0).round() / 10.0), seen)
}

// ------------------------------------------------------------------------------------------
// The report

pub fn compute_stats(store: &Store, opts: &StatsOptions) -> Result<StatsReport> {
    let root = store.root();
    let days = opts.days.clamp(1, 365);
    let today = local_naive(opts.now_ms);
    let dates: Vec<NaiveDate> = (0..days as i64).rev().map(|i| today - CDuration::days(i)).collect();
    let date_keys: Vec<String> = dates.iter().map(|d| date_str(*d)).collect();
    let from_ms = local_midnight_ms(dates[0]);
    let to_ms = opts.now_ms;
    let in_range = |ts: i64| ts >= from_ms && ts <= to_ms.max(from_ms);
    let day_idx: HashMap<&str, usize> = date_keys.iter().enumerate().map(|(i, d)| (d.as_str(), i)).collect();
    let mut per_day: Vec<StatsDay> = date_keys.iter().map(|d| StatsDay { date: d.clone(), ..Default::default() }).collect();
    let mut totals = StatsTotals::default();

    // Feed: messages, senders, handoffs, steers.
    let mut senders: BTreeMap<String, u64> = BTreeMap::new();
    for ev in store.read_feed(Some(from_ms - 1), None)? {
        if !in_range(ev.ts) {
            continue;
        }
        match ev.kind {
            FeedKind::Message | FeedKind::Image => {
                totals.messages += 1;
                if let Some(i) = day_idx.get(usage::local_date(ev.ts).as_str()) {
                    per_day[*i].messages += 1;
                }
                let who = ev.author.trim().trim_start_matches('@').to_string();
                if !who.is_empty() {
                    *senders.entry(who).or_insert(0) += 1;
                }
            }
            FeedKind::System => {
                if ev.text.starts_with("🤝 @") && (ev.text.contains(" handed its stalled task to @") || ev.text.contains(" handed off its task to @")) {
                    totals.handoffs += 1;
                }
                if ev.text.starts_with("🧭 @") && ev.text.contains(" steered @") {
                    totals.steers += 1;
                }
            }
            _ => {}
        }
    }
    let mut top: Vec<SenderStats> = senders.into_iter().map(|(who, messages)| SenderStats { who, messages }).collect();
    top.sort_by(|a, b| b.messages.cmp(&a.messages).then(a.who.cmp(&b.who)));
    top.truncate(TOP_SENDERS);

    // Tasks and approvals.
    let tasks = store.list_tasks()?;
    for t in &tasks {
        if in_range(t.created_at) {
            totals.tasks_created += 1;
        }
        if let Some(done) = t.completed_at.filter(|c| in_range(*c)) {
            totals.tasks_done += 1;
            if let Some(i) = day_idx.get(usage::local_date(done).as_str()) {
                per_day[*i].tasks_done += 1;
            }
        }
    }
    let open_tasks = tasks.iter().filter(|t| t.status != TaskStatus::Done).count() as u64;
    let approvals = store.list_approvals()?;
    for a in &approvals {
        if in_range(a.created_at) {
            totals.approvals += 1;
            if a.status == ApprovalStatus::Approved {
                totals.approvals_approved += 1;
            }
        }
    }
    let pending_approvals = approvals.iter().filter(|a| a.status == ApprovalStatus::Pending && a.expires_at > opts.now_ms).count() as u64;

    // Usage: synced rollups (every device) + this device's runs for days no rollup covers.
    let prices = usage::load_prices(root);
    let budgets = usage::load_budgets(root);
    let rollups: Vec<AgentUsage> = usage::list_usage(root);
    let local_runs = read_local_runs(root);
    let mut by_agent: BTreeMap<String, BTreeMap<String, DayUsage>> = BTreeMap::new();
    let mut seen_rollups = BTreeSet::new();
    let mut agent_device: HashMap<String, String> = HashMap::new();
    for u in &rollups {
        let agent = normalize_agent(&u.agent);
        if agent.is_empty() || !seen_rollups.insert((agent.clone(), u.device_id.clone())) {
            continue;
        }
        if !u.device_id.is_empty() {
            agent_device.entry(agent.clone()).or_insert_with(|| u.device_id.clone());
        }
        let m = by_agent.entry(agent).or_default();
        for d in &u.days {
            if day_idx.contains_key(d.date.as_str()) {
                m.entry(d.date.clone()).or_default().add(&DayUsage::from_rollup(d.clone()));
            }
        }
    }
    for (agent, runs) in &local_runs {
        let covered: BTreeSet<&str> = rollups
            .iter()
            .filter(|u| normalize_agent(&u.agent) == *agent && (opts.local_device_id.as_deref() == Some(u.device_id.as_str())))
            .flat_map(|u| u.days.iter().map(|d| d.date.as_str()))
            .collect();
        let m = by_agent.entry(agent.clone()).or_default();
        for (date, d) in local_runs_to_days(runs, &prices, from_ms, to_ms) {
            if !covered.contains(date.as_str()) {
                m.entry(date).or_default().add(&d);
            }
        }
    }

    // Per-agent rows.
    let ws = store.workspace()?;
    let activity: HashMap<String, AgentActivity> = store.list_activity()?.into_iter().map(|a| (normalize_agent(&a.agent), a)).collect();
    let uptime_file = load_uptime(root);
    let mut names: BTreeSet<String> = ws.agents.iter().map(|a| normalize_agent(&a.handle)).filter(|a| !a.is_empty()).collect();
    names.extend(by_agent.keys().cloned());
    names.extend(activity.keys().cloned());
    let today_key = date_str(today);
    let mut models_total: BTreeMap<String, u64> = BTreeMap::new();
    let mut agents: Vec<AgentStats> = Vec::new();
    let mut all_usage = DayUsage::default();
    let mut today_usage = DayUsage::default();
    let mut daily_usage: Vec<DayUsage> = (0..days).map(|_| DayUsage::default()).collect();
    let (mut receipt_ms, mut receipt_n, mut reply_ms, mut reply_n, mut run_ms_total) = (0u64, 0u64, 0u64, 0u64, 0u64);
    let (mut now_usd, mut now_tokens, mut working) = (0.0f64, 0u64, 0u64);
    for agent in names {
        let days_map = by_agent.get(&agent);
        let mut sum_usage = DayUsage::default();
        if let Some(m) = days_map {
            for (date, d) in m {
                sum_usage.add(d);
                if let Some(i) = day_idx.get(date.as_str()) {
                    daily_usage[*i].add(d);
                    let d = &d.data;
                    let p = &mut per_day[*i];
                    p.runs += d.runs as u64;
                    p.failed += (d.failed + d.timed_out) as u64;
                    p.completed += d.completed as u64;
                    p.tokens += d.tokens();
                    p.tokens_in += d.tokens_in;
                    p.tokens_out += d.tokens_out;
                    p.cost_usd += d.cost_usd;
                }
            }
        }
        all_usage.add(&sum_usage);
        let sum = &sum_usage.data;
        let today_day = days_map.and_then(|m| m.get(&today_key));
        if let Some(d) = today_day {
            today_usage.add(d);
        }
        let spent_usd = today_day.map(|d| d.data.cost_usd).unwrap_or(0.0);
        let spent_tokens = today_day.map(|d| d.data.tokens()).unwrap_or(0);
        now_usd += spent_usd;
        now_tokens += spent_tokens;

        let act = activity.get(&agent);
        let ws_agent = ws.agents.iter().find(|a| normalize_agent(&a.handle) == agent);
        let dev_id = act
            .map(|a| a.device_id.clone())
            .filter(|d| !d.is_empty())
            .or_else(|| ws_agent.and_then(|a| a.device_id.clone()))
            .or_else(|| agent_device.get(&agent).cloned());
        let device = dev_id.as_deref().and_then(|id| ws.devices.iter().find(|d| d.id == id));
        let online = device.map(|d| device_is_online(d, opts)).unwrap_or_else(|| dev_id.is_some() && dev_id == opts.local_device_id);
        let running = autopilot_status(root, &agent, act, dev_id.as_deref(), online, opts);
        let budget = usage::budget_for(&budgets, &agent);
        let last_active = [act.map(|a| a.updated_ms), act.and_then(|a| a.finished_ms), ws_agent.map(|a| a.last_active)]
            .into_iter()
            .flatten()
            .filter(|t| *t > 0)
            .max();
        let denom = sum.runs.saturating_sub(sum.stopped) as u64;
        if running == Some(true) && act.is_some_and(|a| !a.paused && a.state.is_busy()) {
            working += 1;
        }
        totals.runs += sum.runs as u64;
        totals.completed += sum.completed as u64;
        totals.failed += sum.failed as u64;
        totals.interrupted += sum.interrupted as u64;
        totals.timed_out += sum.timed_out as u64;
        totals.stopped += sum.stopped as u64;
        totals.tokens_in += sum.tokens_in;
        totals.tokens_out += sum.tokens_out;
        totals.cost_usd += sum.cost_usd;
        totals.cost_estimated |= sum.cost_estimated;
        totals.quota_switches += sum.quota_switches as u64;
        receipt_ms += sum.first_receipt_ms_total;
        receipt_n += sum.first_receipt_count as u64;
        reply_ms += sum.first_reply_ms_total;
        reply_n += sum.first_reply_count as u64;
        run_ms_total += sum.run_ms;
        let models: BTreeMap<String, u64> = sum.models.iter().map(|(k, v)| (k.clone(), *v as u64)).collect();
        for (m, n) in &models {
            *models_total.entry(m.clone()).or_insert(0) += n;
        }
        let (uptime_pct, uptime_samples) = uptime(&uptime_file, &agent, from_ms, to_ms);
        agents.push(AgentStats {
            device: device.map(|d| d.name.clone()).or_else(|| act.map(|a| a.device_name.clone()).filter(|n| !n.is_empty())).or(dev_id).unwrap_or_default(),
            agent,
            online,
            autopilot: running == Some(true),
            autopilot_known: running.is_some(),
            runs: sum.runs as u64,
            success_rate: (denom > 0).then(|| sum.completed as f64 / denom as f64),
            avg_first_reply_ms: avg(sum.first_reply_ms_total, sum.first_reply_count as u64),
            avg_run_ms: avg(sum.run_ms, sum_usage.run_duration_count),
            usage_coverage: sum_usage.coverage(),
            today_usage_coverage: today_day.map(DayUsage::coverage).unwrap_or_default(),
            today_cost_estimated: today_day.is_some_and(|d| d.data.cost_estimated),
            failures: (sum.failed + sum.timed_out) as u64,
            quota_switches: sum.quota_switches as u64,
            models,
            tokens: sum.tokens_in + sum.tokens_out,
            cost_usd: sum.cost_usd,
            budget_usd: budget.as_ref().and_then(|b| b.daily_usd).filter(|v| *v > 0.0),
            spent_today_usd: spent_usd,
            last_active_ms: last_active,
            uptime_pct,
            uptime_samples,
            completed: sum.completed as u64,
            timed_out: sum.timed_out as u64,
            interrupted: sum.interrupted as u64,
            stopped: sum.stopped as u64,
            avg_receipt_ms: avg(sum.first_receipt_ms_total, sum.first_receipt_count as u64),
            cost_estimated: sum.cost_estimated,
            budget_tokens: budget.as_ref().and_then(|b| b.daily_tokens).filter(|v| *v > 0),
            spent_today_tokens: spent_tokens,
            state: act.map(|a| format!("{:?}", a.state).to_ascii_lowercase()).unwrap_or_default(),
            paused: act.is_some_and(|a| a.paused),
        });
    }
    agents.sort_by(|a, b| b.runs.cmp(&a.runs).then(a.agent.cmp(&b.agent)));
    totals.avg_receipt_ms = avg(receipt_ms, receipt_n);
    totals.avg_first_reply_ms = avg(reply_ms, reply_n);
    totals.avg_run_ms = avg(run_ms_total, all_usage.run_duration_count);
    totals.usage_coverage = all_usage.coverage();
    for (day, usage) in per_day.iter_mut().zip(daily_usage) {
        day.usage_coverage = usage.coverage();
        day.cost_estimated = usage.data.cost_estimated;
    }
    let has_usage = totals.usage_coverage != UsageCoverage::default();

    let mut models: Vec<ModelStats> = models_total.into_iter().map(|(model, runs)| ModelStats { model, runs }).collect();
    models.sort_by(|a, b| b.runs.cmp(&a.runs).then(a.model.cmp(&b.model)));

    let devices: Vec<DeviceStats> = ws
        .devices
        .iter()
        .map(|d| DeviceStats {
            id: d.id.clone(),
            name: d.name.clone(),
            online: device_is_online(d, opts),
            last_seen_ms: (d.last_seen_timestamp > 0).then_some(d.last_seen_timestamp),
            platform: serde_json::to_value(d.platform).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default(),
            is_this_device: opts.local_device_id.as_deref() == Some(d.id.as_str()),
        })
        .collect();

    Ok(StatsReport {
        range: StatsRange { from_ms, to_ms, days },
        totals,
        per_day,
        agents,
        devices,
        top_senders: top,
        models,
        now: StatsNow { pending_approvals, open_tasks, agents_working: working, today: today_key, spent_today_usd: now_usd, spent_today_tokens: now_tokens, usage_coverage: today_usage.coverage(), cost_estimated: today_usage.data.cost_estimated },
        has_usage,
    })
}

// ------------------------------------------------------------------------------------------
// Validation for the editable price list and budgets (UI / CLI input)

const MAX_PRICE_PER_M: f64 = 100_000.0;

/// Clean and validate an edited price table: trims model globs, drops blank rows, rejects
/// negative / non-finite numbers and duplicate globs. An empty result means "use the defaults".
pub fn validate_prices(prices: &[Price]) -> Result<Vec<Price>> {
    let mut out: Vec<Price> = Vec::new();
    for p in prices {
        let model = p.model.trim();
        if model.is_empty() {
            continue;
        }
        for (label, v) in [("input", p.input_per_m), ("output", p.output_per_m), ("cache read", p.cache_read_per_m), ("cache write", p.cache_write_per_m)] {
            if !v.is_finite() || !(0.0..=MAX_PRICE_PER_M).contains(&v) {
                anyhow::bail!("{model}: {label} price must be a number between 0 and {MAX_PRICE_PER_M}");
            }
        }
        if out.iter().any(|o| o.model.eq_ignore_ascii_case(model)) {
            anyhow::bail!("{model} is listed twice");
        }
        out.push(Price { model: model.to_string(), ..p.clone() });
    }
    Ok(out)
}

/// Clean and validate budgets: normalizes handles, rejects negative / non-finite limits and
/// duplicates; rows without any limit are dropped (no limit = no budget).
pub fn validate_budgets(budgets: &[usage::Budget]) -> Result<Vec<usage::Budget>> {
    let mut out: Vec<usage::Budget> = Vec::new();
    for b in budgets {
        let agent = if b.agent.trim() == "*" { "*".to_string() } else { normalize_agent(&b.agent) };
        if agent.is_empty() {
            continue;
        }
        if let Some(v) = b.daily_usd {
            if !v.is_finite() || v < 0.0 || v > 1_000_000.0 {
                anyhow::bail!("@{agent}: daily budget must be a dollar amount between 0 and 1,000,000");
            }
        }
        let usd = b.daily_usd.filter(|v| *v > 0.0);
        let tokens = b.daily_tokens.filter(|v| *v > 0);
        if usd.is_none() && tokens.is_none() {
            continue;
        }
        if out.iter().any(|o| o.agent == agent) {
            anyhow::bail!("@{agent} has two budgets");
        }
        out.push(usage::Budget { agent, daily_usd: usd, daily_tokens: tokens });
    }
    Ok(out)
}

// ------------------------------------------------------------------------------------------
// Plain-text rendering for the CLI

fn fmt_ms(v: Option<f64>) -> String {
    match v {
        None => "—".into(),
        Some(ms) if ms < 1000.0 => format!("{ms:.0} ms"),
        Some(ms) if ms < 60_000.0 => format!("{:.1} s", ms / 1000.0),
        Some(ms) => format!("{}m {:02}s", (ms / 60_000.0) as u64, ((ms / 1000.0) as u64) % 60),
    }
}

fn fmt_tokens(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1_000..=999_999 => format!("{:.1}k", n as f64 / 1e3),
        _ => format!("{:.2}M", n as f64 / 1e6),
    }
}

fn fmt_pct(v: Option<f64>) -> String {
    v.map(|p| format!("{p:.0}%")).unwrap_or_else(|| "—".into())
}

/// Human-readable report (what `sentfinder stats` prints without `--json`).
fn with_coverage(label: String, coverage: Coverage, estimated: bool) -> String {
    let mut label = match coverage {
        Coverage::Unavailable => return "unavailable".into(),
        _ => label,
    };
    match (estimated, coverage) {
        (true, Coverage::Partial) => label += " (includes estimates; partial)",
        (true, Coverage::Unknown) => label += " (includes estimates; coverage unknown)",
        (true, _) => label += " (includes estimates)",
        (false, Coverage::Partial) => label += " (partial)",
        (false, Coverage::Unknown) => label += " (coverage unknown)",
        _ => {}
    }
    label
}

pub fn render_text(r: &StatsReport) -> String {
    let t = &r.totals;
    let mut s = String::new();
    let label = if r.range.days == 1 { "today".to_string() } else { format!("last {} days", r.range.days) };
    s += &format!("SentFinder statistics — {label}\n\n");
    s += &format!("  messages {:>6}   tasks {} created / {} done   approvals {} ({} approved)\n", t.messages, t.tasks_created, t.tasks_done, t.approvals, t.approvals_approved);
    s += &format!("  runs {:>10}   completed {}  failed {}  timed out {}  stopped {}  interrupted {}\n", t.runs, t.completed, t.failed, t.timed_out, t.stopped, t.interrupted);
    s += &format!(
        "  tokens {}   cost {}\n",
        with_coverage(format!("{} in / {} out", fmt_tokens(t.tokens_in), fmt_tokens(t.tokens_out)), t.usage_coverage.tokens, false),
        with_coverage(format!("${}", usage::fmt_usd(t.cost_usd)), t.usage_coverage.cost, t.cost_estimated),
    );
    s += &format!("  avg receipt {}   avg first reply {}   avg run {}\n", fmt_ms(t.avg_receipt_ms), fmt_ms(t.avg_first_reply_ms), fmt_ms(t.avg_run_ms));
    s += &format!("  quota switches {}   handoffs {}   steers {}\n", t.quota_switches, t.handoffs, t.steers);
    if !r.agents.is_empty() {
        s += "\nAgents\n";
        s += &format!("  {:<18} {:<7} {:>5} {:>8} {:>6} {:>7} {:>10} {:>9} {:>9}  models\n", "agent", "status", "runs", "success", "fails", "uptime", "tokens", "cost", "today");
        for a in &r.agents {
            let status = if a.autopilot && a.paused { "paused" } else if a.autopilot { "up" } else if a.autopilot_known { "down" } else { "unknown" };
            let models = a.models.iter().map(|(m, n)| format!("{m}×{n}")).collect::<Vec<_>>().join(", ");
            let today = with_coverage(format!("${}", usage::fmt_usd(a.spent_today_usd)), a.today_usage_coverage.cost, a.today_cost_estimated);
            let today = match a.budget_usd {
                Some(b) => format!("{today} / ${}", usage::fmt_usd(b)),
                None => today,
            };
            s += &format!(
                "  @{:<17} {:<7} {:>5} {:>8} {:>6} {:>7} {:>10} {:>9} {:>9}  {}\n",
                a.agent,
                status,
                a.runs,
                fmt_pct(a.success_rate.map(|v| v * 100.0)),
                a.failures,
                fmt_pct(a.uptime_pct),
                with_coverage(fmt_tokens(a.tokens), a.usage_coverage.tokens, false),
                with_coverage(format!("${}", usage::fmt_usd(a.cost_usd)), a.usage_coverage.cost, a.cost_estimated),
                today,
                models
            );
        }
    } else {
        s += "\nNo agents yet.\n";
    }
    if !r.devices.is_empty() {
        s += "\nDevices\n";
        for d in &r.devices {
            s += &format!("  {:<22} {:<8} {}\n", d.name, if d.online { "online" } else { "offline" }, d.last_seen_ms.map(|ms| format!("last seen {}", fmt_ago(r.range.to_ms - ms))).unwrap_or_default());
        }
    }
    if !r.top_senders.is_empty() {
        s += "\nTop senders\n";
        for x in &r.top_senders {
            s += &format!("  {:<22} {}\n", x.who, x.messages);
        }
    }
    if !r.has_usage {
        s += "\nNo token/cost data in this range. Not every run reports usage or cost.\n";
    }
    s
}

fn fmt_ago(ms: i64) -> String {
    let m = ms.max(0) / 60_000;
    match m {
        0 => "just now".into(),
        1..=59 => format!("{m} min ago"),
        60..=1439 => format!("{} h ago", m / 60),
        _ => format!("{} d ago", m / 1440),
    }
}

/// `EndReason` → the key used in usage rollups (kept here so tests and callers agree).
pub fn end_reason_key(r: EndReason) -> &'static str {
    match r {
        EndReason::Completed => "completed",
        EndReason::Failed | EndReason::SpawnError => "failed",
        EndReason::Interrupted => "interrupted",
        EndReason::TimedOut => "timed_out",
        EndReason::Stopped => "stopped",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::activity::ActivityState;
    use crate::model::{ConnectionMode, FeedEvent, Platform};
    use crate::usage::{save_agent_usage, save_budgets, Budget};
    use crate::util::now_ms;

    fn device(id: &str, name: &str, seen: i64) -> Device {
        Device { id: id.into(), name: name.into(), platform: Platform::Windows, connection: ConnectionMode::Local, ping_ms: None, last_seen_timestamp: seen, is_host: false }
    }

    fn store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::init(dir.path(), "t", device("dev-local-0001", "Desk", now_ms())).unwrap();
        (dir, s)
    }

    fn ev(store: &Store, id: &str, ts: i64, kind: FeedKind, author: &str, text: &str) {
        store
            .append_event(FeedEvent { id: id.into(), ts, kind, author: author.into(), device_id: "dev-local-0001".into(), text: text.into(), mentions: vec![], to_agents: vec![], attachments: vec![], task_id: None, approval_id: None, pipeline_run_id: None, report_path: None })
            .unwrap();
    }

    fn day(date: &str, runs: u32, completed: u32, failed: u32) -> UsageDay {
        UsageDay { date: date.into(), runs, completed, failed, tokens_in: 1000 * runs as u64, tokens_out: 200 * runs as u64, cost_usd: 0.5 * runs as f64, run_ms: 60_000 * runs as u64, first_reply_ms_total: 4_000 * runs as u64, first_reply_count: runs, first_receipt_ms_total: 800 * runs as u64, first_receipt_count: runs, ..Default::default() }
    }

    #[test]
    fn empty_workspace_has_zero_totals_and_honest_nulls() {
        let (_d, s) = store();
        let now = now_ms();
        let r = compute_stats(&s, &StatsOptions::new(7, now)).unwrap();
        assert_eq!(r.range.days, 7);
        assert_eq!(r.per_day.len(), 7);
        assert_eq!(r.per_day.last().unwrap().date, usage::local_date(now));
        assert_eq!(r.totals.messages, 0);
        assert_eq!(r.totals.runs, 0);
        assert_eq!(r.totals.avg_run_ms, None);
        assert_eq!(r.totals.avg_first_reply_ms, None);
        assert!(r.agents.is_empty() && r.top_senders.is_empty());
        assert!(!r.has_usage);
        assert_eq!(r.devices.len(), 1);
        assert!(r.range.from_ms <= now - 6 * DAY_MS + DAY_MS && r.range.from_ms > now - 8 * DAY_MS);
    }

    #[test]
    fn counts_feed_tasks_approvals_handoffs_and_senders_inside_the_range() {
        let (_d, s) = store();
        let now = now_ms();
        for i in 0..3 {
            ev(&s, &format!("m{i}"), now - 1000 * (i + 1), FeedKind::Message, "alice", "hi");
        }
        ev(&s, "m-bot", now - 500, FeedKind::Message, "hermes", "done");
        ev(&s, "m-old", now - 40 * DAY_MS, FeedKind::Message, "alice", "ancient");
        ev(&s, "h1", now - 100, FeedKind::System, "system", "🤝 @hermes handed its stalled task to @claude");
        ev(&s, "s1", now - 90, FeedKind::System, "system", "🧭 @bob steered @hermes: use tests");
        ev(&s, "sys", now - 80, FeedKind::System, "system", "paused");
        let (task, _) = s.create_task(crate::store::NewTask { title: "t".into(), description: "".into(), assigned_to: "hermes".into(), created_by: "alice".into(), attachments: vec![], action: None, requester_device_id: "dev-local-0001".into() }).unwrap();
        s.update_task_status(&task.id, TaskStatus::Done).unwrap();
        let r = compute_stats(&s, &StatsOptions::new(7, now + 1000)).unwrap();
        assert_eq!(r.totals.messages, 4, "old message excluded, system lines are not messages");
        assert_eq!(r.top_senders[0], SenderStats { who: "alice".into(), messages: 3 });
        assert_eq!(r.top_senders[1].who, "hermes");
        assert_eq!(r.totals.handoffs, 1);
        assert_eq!(r.totals.steers, 1);
        assert_eq!(r.totals.tasks_created, 1);
        assert_eq!(r.totals.tasks_done, 1);
        assert_eq!(r.per_day.iter().map(|d| d.messages).sum::<u64>(), 4);
        assert_eq!(r.per_day.last().unwrap().tasks_done, 1);
        let r30 = compute_stats(&s, &StatsOptions::new(90, now + 1000)).unwrap();
        assert_eq!(r30.totals.messages, 5, "the 40-day-old message counts in a 90-day range");
        assert_eq!(r30.now.open_tasks, 0);
    }

    #[test]
    fn aggregates_usage_rollups_across_devices_with_rates_and_budget() {
        let (d, s) = store();
        let now = now_ms();
        let today = usage::local_date(now);
        let yesterday = usage::local_date(now - DAY_MS);
        s.ensure_agent("hermes", None, Some("dev-local-0001".into())).unwrap();
        let mut a = AgentUsage::new("hermes", "dev-local-0001");
        let mut t = day(&today, 4, 3, 1);
        t.models.insert("claude-sonnet-4-5".into(), 3);
        t.models.insert("gpt-5".into(), 1);
        t.quota_switches = 2;
        a.days.push(day(&yesterday, 2, 2, 0));
        a.days.push(t);
        save_agent_usage(d.path(), &a).unwrap();
        // The same agent on another device adds to the totals.
        let mut b = AgentUsage::new("hermes", "dev-other-0002");
        let mut bd = day(&today, 1, 0, 0);
        bd.timed_out = 1;
        bd.cost_estimated = true;
        b.days.push(bd);
        save_agent_usage(d.path(), &b).unwrap();
        save_budgets(d.path(), &[Budget { agent: "hermes".into(), daily_usd: Some(5.0), daily_tokens: None }]).unwrap();

        let r = compute_stats(&s, &StatsOptions::new(7, now)).unwrap();
        let h = r.agents.iter().find(|x| x.agent == "hermes").unwrap();
        assert_eq!(h.runs, 7);
        assert_eq!(h.failures, 2, "failed + timed_out");
        assert_eq!(h.quota_switches, 2);
        assert_eq!(h.models["claude-sonnet-4-5"], 3);
        assert_eq!(h.tokens, 7 * 1200);
        assert!((h.cost_usd - 3.5).abs() < 1e-9);
        assert!((h.success_rate.unwrap() - 5.0 / 7.0).abs() < 1e-9);
        assert_eq!(h.avg_first_reply_ms, Some(4000.0));
        assert_eq!(h.avg_run_ms, Some(60_000.0));
        assert_eq!(h.avg_receipt_ms, Some(800.0));
        assert_eq!(h.budget_usd, Some(5.0));
        assert!((h.spent_today_usd - 2.5).abs() < 1e-9, "today = 4 runs + 1 run at $0.5");
        assert!(h.cost_estimated);
        assert_eq!(r.totals.runs, 7);
        assert!(r.totals.cost_estimated);
        assert!(r.has_usage);
        assert_eq!(r.per_day.last().unwrap().runs, 5);
        assert_eq!(r.per_day[5].runs, 2);
        assert_eq!(r.per_day.last().unwrap().failed, 2);
        assert_eq!(r.models[0].model, "claude-sonnet-4-5");
        assert!((r.now.spent_today_usd - 2.5).abs() < 1e-9);
        // Range of one day excludes yesterday.
        let r1 = compute_stats(&s, &StatsOptions::new(1, now)).unwrap();
        assert_eq!(r1.totals.runs, 5);
    }

    #[test]
    fn local_runs_fill_days_without_a_rollup_and_never_double_count() {
        let (d, s) = store();
        let now = now_ms();
        let today = usage::local_date(now);
        let local = d.path().join(".sentfinder/local");
        let rec = |start: i64, reason: &str, extra: &str| format!("{{\"started_ms\":{start},\"finished_ms\":{},\"summary\":\"x\",\"end_reason\":\"{reason}\",\"end_detail\":\"\",\"exit_code\":0,\"steps\":3{extra}}}\n", start + 30_000);
        let mut text = String::new();
        text += &rec(now - 100_000, "completed", ",\"model\":\"claude-sonnet-4-5\",\"usage\":{\"input\":1000000,\"output\":100000},\"first_reply_ms\":2000");
        text += &rec(now - 60_000, "failed", "");
        text += &rec(now - 20_000, "stopped", "");
        fs::write(local.join("runs-claude.jsonl"), text).unwrap();
        let r = compute_stats(&s, &StatsOptions::new(7, now + 60_000)).unwrap();
        let c = r.agents.iter().find(|a| a.agent == "claude").unwrap();
        assert_eq!((c.runs, c.completed, c.failures, c.stopped), (3, 1, 1, 1));
        assert!((c.success_rate.unwrap() - 0.5).abs() < 1e-9, "stopped runs are not in the denominator");
        assert_eq!(c.avg_run_ms, Some(30_000.0));
        assert_eq!(c.avg_first_reply_ms, Some(2000.0));
        // 1M in × $3 + 0.1M out × $15 = $4.50 from the default price table, flagged as an estimate.
        assert!((c.cost_usd - 4.5).abs() < 1e-6, "{}", c.cost_usd);
        assert!(c.cost_estimated && r.totals.cost_estimated);
        assert_eq!(c.models["claude-sonnet-4-5"], 1);

        // Once a rollup for this device covers today, the local runs for that day are not added again.
        let mut a = AgentUsage::new("claude", "dev-local-0001");
        a.days.push(day(&today, 10, 10, 0));
        save_agent_usage(d.path(), &a).unwrap();
        let mut o = StatsOptions::new(7, now + 60_000);
        o.local_device_id = Some("dev-local-0001".into());
        let r = compute_stats(&s, &o).unwrap();
        assert_eq!(r.agents.iter().find(|a| a.agent == "claude").unwrap().runs, 10);
    }

    #[test]
    fn local_usage_preserves_reported_zero_and_excludes_future_runs() {
        let (dir, s) = store();
        let now = local_midnight_ms(local_naive(now_ms())) + 12 * 3_600_000;
        let row = |end: i64, details: &str| format!("{{\"started_ms\":{},\"finished_ms\":{end},\"end_reason\":\"completed\"{details}}}\n", end - 1000);
        let log = row(now - 10, ",\"usage\":{\"input\":0,\"output\":0},\"cost_usd\":0.0")
            + &row(now - 1, "") + &row(now + 10, ",\"cost_usd\":2.0");
        fs::write(dir.path().join(".sentfinder/local/runs-claude.jsonl"), log).unwrap();
        let r = compute_stats(&s, &StatsOptions::new(1, now)).unwrap();
        assert_eq!(r.totals.runs, 2);
        assert_eq!(r.totals.cost_usd, 0.0);
        assert!(r.has_usage);
        let text = render_text(&r);
        assert!(text.contains("$0.00 (partial)"));
        let v = serde_json::to_value(&r).unwrap();
        assert_eq!(v["totals"]["usage_coverage"]["tokens"], "partial");
        assert_eq!(v["agents"][0]["today_usage_coverage"]["cost"], "partial");
    }

    #[test]
    fn positive_legacy_rollup_totals_do_not_prove_full_usage_coverage() {
        let (dir, s) = store();
        let now = now_ms();
        let mut rollup = AgentUsage::new("hermes", "dev-remote-0001");
        rollup.days.push(day(&usage::local_date(now), 3, 3, 0));
        save_agent_usage(dir.path(), &rollup).unwrap();
        let r = compute_stats(&s, &StatsOptions::new(1, now)).unwrap();
        assert_eq!(r.totals.tokens_in, 3000);
        let v = serde_json::to_value(&r).unwrap();
        assert_eq!(v["totals"]["usage_coverage"]["tokens"], "unknown");
        assert_eq!(v["per_day"][0]["usage_coverage"]["cost"], "unknown");
        assert!(render_text(&r).contains("coverage unknown"));
    }

    #[test]
    fn devices_online_and_last_seen() {
        let (_d, s) = store();
        let now = now_ms();
        s.upsert_device(device("dev-fresh-0002", "Mac", now - 60_000)).unwrap();
        s.upsert_device(device("dev-stale-0003", "Old PC", now - 3 * 3_600_000)).unwrap();
        s.upsert_device(device("dev-never-0004", "Phone", 0)).unwrap();
        let mut o = StatsOptions::new(1, now);
        o.local_device_id = Some("dev-local-0001".into());
        let r = compute_stats(&s, &o).unwrap();
        let by = |id: &str| r.devices.iter().find(|d| d.id == id).unwrap().clone();
        assert!(by("dev-local-0001").online && by("dev-local-0001").is_this_device);
        assert!(by("dev-fresh-0002").online);
        assert!(!by("dev-stale-0003").online);
        assert_eq!(by("dev-stale-0003").last_seen_ms, Some(now - 3 * 3_600_000));
        assert_eq!(by("dev-never-0004").last_seen_ms, None);
        o.online_device_ids = vec!["dev-stale-0003".into()];
        let r = compute_stats(&s, &o).unwrap();
        assert!(r.devices.iter().find(|d| d.id == "dev-stale-0003").unwrap().online, "sync peers count as online");
    }

    #[test]
    fn remote_autopilot_is_up_unless_it_says_it_stopped_and_local_needs_a_live_lock() {
        let (d, s) = store();
        let now = now_ms();
        s.upsert_device(device("dev-fresh-0002", "Mac", now - 30_000)).unwrap();
        let mut act = AgentActivity { agent: "hermes-mac".into(), device_id: "dev-fresh-0002".into(), device_name: "Mac".into(), state: ActivityState::Running, updated_ms: now - 1000, ..Default::default() };
        s.write_activity(&act).unwrap();
        let mut o = StatsOptions::new(1, now);
        o.local_device_id = Some("dev-local-0001".into());
        let r = compute_stats(&s, &o).unwrap();
        let a = r.agents.iter().find(|a| a.agent == "hermes-mac").unwrap();
        assert!(a.autopilot && a.online);
        assert_eq!(a.device, "Mac");
        assert_eq!(r.now.agents_working, 1);
        let mut later = o.clone();
        later.now_ms = now + 2 * DEVICE_ONLINE_MS;
        later.online_device_ids = vec!["dev-fresh-0002".into()];
        let still_connected = compute_stats(&s, &later).unwrap();
        assert!(still_connected.agents[0].online, "connected sync peer");
        assert!(!still_connected.agents[0].autopilot, "sync connection is not an autopilot heartbeat");
        assert_eq!(still_connected.now.agents_working, 0);
        act.paused = true;
        act.pause_reason = Some("Autopilot stopped".into());
        act.state = ActivityState::Idle;
        s.write_activity(&act).unwrap();
        assert!(!compute_stats(&s, &o).unwrap().agents[0].autopilot);

        // A stale local activity record with no lock is not "running"; a live lock is.
        let local = AgentActivity { agent: "claude".into(), device_id: "dev-local-0001".into(), updated_ms: now, ..Default::default() };
        s.write_activity(&local).unwrap();
        let claude = |r: &StatsReport| r.agents.iter().find(|a| a.agent == "claude").unwrap().autopilot;
        assert!(!claude(&compute_stats(&s, &o).unwrap()));
        let _g = locks::try_acquire(&locks::autopilot_lock_path(d.path(), "claude"), locks::LockOwner::Cli).unwrap();
        assert!(claude(&compute_stats(&s, &o).unwrap()));
    }

    #[test]
    fn uptime_is_sampled_per_slot_and_unknown_without_samples() {
        let (d, s) = store();
        let base = (now_ms() / DAY_MS) * DAY_MS + 3 * SLOT_MS; // UTC day start + 15 min
        let local = AgentActivity { agent: "claude".into(), device_id: "dev-local-0001".into(), updated_ms: base, ..Default::default() };
        s.write_activity(&local).unwrap();
        let mut o = StatsOptions::new(1, base);
        o.local_device_id = Some("dev-local-0001".into());
        let r = compute_stats(&s, &o).unwrap();
        assert_eq!(r.agents[0].uptime_pct, None, "no samples yet");

        // 2 slots down, then the autopilot starts: 3 slots up, one more sample in the same slot is idempotent.
        record_uptime(&s, &StatsOptions { now_ms: base, ..o.clone() }).unwrap();
        record_uptime(&s, &StatsOptions { now_ms: base + SLOT_MS, ..o.clone() }).unwrap();
        let _g = locks::try_acquire(&locks::autopilot_lock_path(d.path(), "claude"), locks::LockOwner::Cli).unwrap();
        for k in 2..5 {
            record_uptime(&s, &StatsOptions { now_ms: base + k * SLOT_MS, ..o.clone() }).unwrap();
        }
        record_uptime(&s, &StatsOptions { now_ms: base + 4 * SLOT_MS + 1000, ..o.clone() }).unwrap();
        let file = load_uptime(d.path());
        let cells = file.agents["claude"].values().next().unwrap();
        assert_eq!(&cells[3..8], "11222");
        let (pct, count) = uptime(&file, "claude", base - 10 * SLOT_MS, base + 10 * SLOT_MS);
        let pct = pct.unwrap();
        assert_eq!(count, 5);
        assert!((pct - 60.0).abs() < 1e-9, "{pct}");
        // An agent without any autopilot evidence is never sampled.
        assert!(!file.agents.contains_key("nobody"));
        // Reported through compute_stats when the sampled slots fall in the range.
        let mut o2 = o.clone();
        o2.now_ms = base + 5 * SLOT_MS;
        let r = compute_stats(&s, &o2).unwrap();
        let up = r.agents.iter().find(|a| a.agent == "claude").unwrap().uptime_pct;
        if r.range.from_ms <= base {
            assert_eq!(up, Some(60.0));
        }
    }

    #[test]
    fn budget_wildcard_applies_and_text_report_renders_without_data() {
        let (d, s) = store();
        let now = now_ms();
        s.ensure_agent("hermes", None, None).unwrap();
        save_budgets(d.path(), &[Budget { agent: "*".into(), daily_usd: Some(2.0), daily_tokens: Some(50_000) }]).unwrap();
        let r = compute_stats(&s, &StatsOptions::new(1, now)).unwrap();
        assert_eq!(r.agents[0].budget_usd, Some(2.0));
        assert_eq!(r.agents[0].budget_tokens, Some(50_000));
        let text = render_text(&r);
        assert!(text.contains("SentFinder statistics — today"));
        assert!(text.contains("@hermes"));
        assert!(text.contains("No token/cost data"));
        // The JSON shape the UI reads.
        let v = serde_json::to_value(&r).unwrap();
        for k in ["range", "totals", "per_day", "agents", "devices", "top_senders"] {
            assert!(v.get(k).is_some(), "{k}");
        }
        assert!(v["totals"]["avg_receipt_ms"].is_null());
        assert!(v["agents"][0]["uptime_pct"].is_null());
    }

    #[test]
    fn price_and_budget_validation() {
        let p = |m: &str, i: f64| Price { model: format!(" {m} "), input_per_m: i, output_per_m: 1.0, cache_read_per_m: 0.0, cache_write_per_m: 0.0 };
        let ok = validate_prices(&[p("claude-x-*", 3.0), p("", 1.0)]).unwrap();
        assert_eq!(ok.len(), 1);
        assert_eq!(ok[0].model, "claude-x-*");
        assert!(validate_prices(&[p("a", -1.0)]).is_err());
        assert!(validate_prices(&[p("a", f64::NAN)]).is_err());
        assert!(validate_prices(&[p("a", 1.0), p("A", 2.0)]).is_err());
        assert!(validate_prices(&[]).unwrap().is_empty());
        let b = |a: &str, usd: Option<f64>, t: Option<u64>| Budget { agent: a.into(), daily_usd: usd, daily_tokens: t };
        let ok = validate_budgets(&[b("@Hermes", Some(5.0), None), b("*", None, Some(10)), b("claude", None, None), b("", Some(1.0), None), b("zero", Some(0.0), Some(0))]).unwrap();
        assert_eq!(ok.iter().map(|b| b.agent.as_str()).collect::<Vec<_>>(), ["hermes", "*"]);
        assert!(validate_budgets(&[b("a", Some(-1.0), None)]).is_err());
        assert!(validate_budgets(&[b("a", Some(1.0), None), b("@A", Some(2.0), None)]).is_err());
    }

    #[test]
    fn old_synced_files_with_unknown_or_missing_fields_still_parse() {
        let (d, s) = store();
        let dir = usage::usage_dir(d.path());
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("old@dev00001.json"), r#"{"agent":"Old","days":[{"date":"2000-01-01","runs":1,"future_field":9}],"extra":true}"#).unwrap();
        fs::write(dir.join("broken@dev00002.json"), "{nope").unwrap();
        fs::write(d.path().join(".sentfinder/local/runs-x.jsonl"), "garbage\n{\"started_ms\":1}\n").unwrap();
        let r = compute_stats(&s, &StatsOptions::new(30, now_ms())).unwrap();
        assert_eq!(r.totals.runs, 0, "dates outside the range are ignored");
    }
}
