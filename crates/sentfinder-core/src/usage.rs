//! Token usage, cost estimates, price tables, daily budgets and per-agent usage rollups (v0.4.0).
//!
//! File formats (all under `<workspace>/.sentfinder/`, synced like any other non-`local/` file):
//! - `prices.json`            `Vec<Price>` — editable, falls back to [`default_prices`]
//! - `budgets.json`           `Vec<Budget>` — one per agent (`"*"` = every agent without its own)
//! - `usage/<agent>@<device8>.json`  [`AgentUsage`] — one writer: the device running that autopilot
//!
//! Nothing here stores prompts, output or secrets: only counters.

use crate::util::{atomic_write, now_ms};
use anyhow::Result;
use chrono::{Datelike, Local, TimeZone};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Days of history kept in one [`AgentUsage`] file.
pub const USAGE_DAYS_MAX: usize = 90;

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Usage {
    #[serde(default)]
    pub input: u64,
    #[serde(default)]
    pub output: u64,
    #[serde(default)]
    pub cache_read: u64,
    #[serde(default)]
    pub cache_write: u64,
    /// Cost the CLI itself reported (claude `total_cost_usd`). Preferred over the price table.
    #[serde(default)]
    pub reported_cost_usd: Option<f64>,
}

impl Usage {
    pub fn total_tokens(&self) -> u64 {
        self.input.saturating_add(self.output).saturating_add(self.cache_read).saturating_add(self.cache_write)
    }

    pub fn is_empty(&self) -> bool {
        self.total_tokens() == 0 && self.reported_cost_usd.is_none()
    }

    /// Fold another reading into this one (several turns of one run).
    pub fn add(&mut self, other: &Usage) {
        self.input = self.input.saturating_add(other.input);
        self.output = self.output.saturating_add(other.output);
        self.cache_read = self.cache_read.saturating_add(other.cache_read);
        self.cache_write = self.cache_write.saturating_add(other.cache_write);
        self.reported_cost_usd = match (self.reported_cost_usd, other.reported_cost_usd) {
            (Some(a), Some(b)) => Some(a + b),
            (a, b) => a.or(b),
        };
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Price {
    /// Model name glob (`*` wildcard, case-insensitive), e.g. `claude-sonnet-*`.
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub input_per_m: f64,
    #[serde(default)]
    pub output_per_m: f64,
    #[serde(default)]
    pub cache_read_per_m: f64,
    #[serde(default)]
    pub cache_write_per_m: f64,
}

fn price(model: &str, i: f64, o: f64, cr: f64, cw: f64) -> Price {
    Price { model: model.into(), input_per_m: i, output_per_m: o, cache_read_per_m: cr, cache_write_per_m: cw }
}

/// Public list prices (USD per million tokens). First match wins, so specific globs come first.
/// These are editable defaults, not a billing source: costs derived from them are estimates.
pub fn default_prices() -> Vec<Price> {
    vec![
        price("claude-opus-4-5*", 5.0, 25.0, 0.5, 6.25),
        price("claude-opus-*", 15.0, 75.0, 1.5, 18.75),
        price("claude-sonnet-*", 3.0, 15.0, 0.3, 3.75),
        price("claude-haiku-*", 1.0, 5.0, 0.1, 1.25),
        price("claude-3-5-haiku*", 0.8, 4.0, 0.08, 1.0),
        price("claude-3-haiku*", 0.25, 1.25, 0.03, 0.3),
        price("gpt-5*-nano*", 0.05, 0.4, 0.005, 0.0),
        price("gpt-5*-mini*", 0.25, 2.0, 0.025, 0.0),
        price("gpt-5*", 1.25, 10.0, 0.125, 0.0),
        price("gpt-4.1*-nano*", 0.1, 0.4, 0.025, 0.0),
        price("gpt-4.1*-mini*", 0.4, 1.6, 0.1, 0.0),
        price("gpt-4.1*", 2.0, 8.0, 0.5, 0.0),
        price("gpt-4o*-mini*", 0.15, 0.6, 0.075, 0.0),
        price("gpt-4o*", 2.5, 10.0, 1.25, 0.0),
        price("o1-mini*", 1.1, 4.4, 0.55, 0.0),
        price("o1*", 15.0, 60.0, 7.5, 0.0),
        price("o3-mini*", 1.1, 4.4, 0.55, 0.0),
        price("o3*", 2.0, 8.0, 0.5, 0.0),
        price("o4-mini*", 1.1, 4.4, 0.275, 0.0),
    ]
}

/// Case-insensitive `*` glob.
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let t: Vec<char> = text.to_lowercase().chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star, mut mark) = (None::<usize>, 0usize);
    while ti < t.len() {
        if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if pi < p.len() && p[pi] == t[ti] {
            pi += 1;
            ti += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// Model names sometimes carry a provider prefix (`anthropic/claude-sonnet-4-5`).
fn bare_model(model: &str) -> &str {
    model.trim().rsplit('/').next().unwrap_or(model).trim()
}

/// Price-table estimate in USD, or `None` when no entry matches `model`.
pub fn estimate_cost(u: &Usage, model: &str, prices: &[Price]) -> Option<f64> {
    let m = bare_model(model);
    if m.is_empty() {
        return None;
    }
    let p = prices.iter().find(|p| !p.model.trim().is_empty() && glob_match(p.model.trim(), m))?;
    let per = |tokens: u64, per_m: f64| tokens as f64 * per_m / 1_000_000.0;
    Some(per(u.input, p.input_per_m) + per(u.output, p.output_per_m) + per(u.cache_read, p.cache_read_per_m) + per(u.cache_write, p.cache_write_per_m))
}

/// Cost of one run: the CLI-reported cost wins; otherwise the price table. Second value =
/// `cost_estimated` (true when the price table was used).
pub fn run_cost(u: &Usage, model: &str, prices: &[Price]) -> Option<(f64, bool)> {
    if let Some(c) = u.reported_cost_usd {
        return Some((c, false));
    }
    if u.total_tokens() == 0 {
        return None;
    }
    estimate_cost(u, model, prices).map(|c| (c, true))
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Budget {
    /// Agent handle (normalized, no `@`); `"*"` applies to every agent without its own entry.
    #[serde(default)]
    pub agent: String,
    #[serde(default)]
    pub daily_usd: Option<f64>,
    #[serde(default)]
    pub daily_tokens: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct UsageDay {
    /// Local calendar date `YYYY-MM-DD`.
    #[serde(default)]
    pub date: String,
    #[serde(default)]
    pub runs: u32,
    #[serde(default)]
    pub completed: u32,
    #[serde(default)]
    pub failed: u32,
    #[serde(default)]
    pub interrupted: u32,
    #[serde(default)]
    pub timed_out: u32,
    #[serde(default)]
    pub stopped: u32,
    #[serde(default)]
    pub tokens_in: u64,
    #[serde(default)]
    pub tokens_out: u64,
    #[serde(default)]
    pub cost_usd: f64,
    #[serde(default)]
    pub cost_estimated: bool,
    #[serde(default)]
    pub run_ms: u64,
    #[serde(default)]
    pub first_receipt_ms_total: u64,
    #[serde(default)]
    pub first_receipt_count: u32,
    #[serde(default)]
    pub first_reply_ms_total: u64,
    #[serde(default)]
    pub first_reply_count: u32,
    #[serde(default)]
    pub quota_switches: u32,
    #[serde(default)]
    pub models: BTreeMap<String, u32>,
}

impl UsageDay {
    pub fn new(date: &str) -> Self {
        UsageDay { date: date.into(), ..Default::default() }
    }

    /// Tokens counted against a daily token budget (input + output).
    pub fn tokens(&self) -> u64 {
        self.tokens_in.saturating_add(self.tokens_out)
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct AgentUsage {
    #[serde(default)]
    pub agent: String,
    #[serde(default)]
    pub device_id: String,
    /// Oldest first, at most [`USAGE_DAYS_MAX`].
    #[serde(default)]
    pub days: Vec<UsageDay>,
}

impl AgentUsage {
    pub fn new(agent: &str, device_id: &str) -> Self {
        AgentUsage { agent: normalize_agent(agent), device_id: device_id.into(), days: Vec::new() }
    }

    /// The entry for `date`, created (in date order) when missing; old days beyond 90 are dropped.
    pub fn day_mut(&mut self, date: &str) -> &mut UsageDay {
        if let Some(i) = self.days.iter().position(|d| d.date == date) {
            return &mut self.days[i];
        }
        self.days.push(UsageDay::new(date));
        self.days.sort_by(|a, b| a.date.cmp(&b.date));
        if self.days.len() > USAGE_DAYS_MAX {
            let drop = self.days.len() - USAGE_DAYS_MAX;
            self.days.drain(..drop);
        }
        let i = self.days.iter().position(|d| d.date == date).unwrap_or(self.days.len() - 1);
        &mut self.days[i]
    }

    pub fn day(&self, date: &str) -> Option<&UsageDay> {
        self.days.iter().find(|d| d.date == date)
    }
}

/// Lowercase handle without a leading `@`.
pub fn normalize_agent(agent: &str) -> String {
    agent.trim().trim_start_matches('@').to_ascii_lowercase()
}

// ---------------------------------------------------------------------------------------------
// Local calendar helpers (clock is always passed in, so tests can inject it)

/// Local date `YYYY-MM-DD` of a unix-ms timestamp.
pub fn local_date(ms: i64) -> String {
    match Local.timestamp_millis_opt(ms).single() {
        Some(t) => format!("{:04}-{:02}-{:02}", t.year(), t.month(), t.day()),
        None => "1970-01-01".into(),
    }
}

/// Unix-ms of the next local midnight after `ms`.
pub fn next_local_midnight_ms(ms: i64) -> i64 {
    let Some(t) = Local.timestamp_millis_opt(ms).single() else { return ms + 86_400_000 };
    let Some(next_day) = t.date_naive().succ_opt() else { return ms + 86_400_000 };
    let Some(naive) = next_day.and_hms_opt(0, 0, 0) else { return ms + 86_400_000 };
    match Local.from_local_datetime(&naive) {
        chrono::LocalResult::Single(d) => d.timestamp_millis(),
        chrono::LocalResult::Ambiguous(a, _) => a.timestamp_millis(),
        // Midnight skipped by a DST jump: the day starts an hour later.
        chrono::LocalResult::None => Local
            .from_local_datetime(&(naive + chrono::Duration::hours(1)))
            .earliest()
            .map(|d| d.timestamp_millis())
            .unwrap_or(ms + 86_400_000),
    }
}

// ---------------------------------------------------------------------------------------------
// Files

pub fn prices_path(root: &Path) -> PathBuf {
    root.join(".sentfinder").join("prices.json")
}
pub fn budgets_path(root: &Path) -> PathBuf {
    root.join(".sentfinder").join("budgets.json")
}
pub fn usage_dir(root: &Path) -> PathBuf {
    root.join(".sentfinder").join("usage")
}

/// `<agent>@<first 8 chars of device id>.json`, filesystem-safe.
pub fn usage_file_name(agent: &str, device_id: &str) -> String {
    let a = crate::activity::activity_file(agent);
    let a = a.trim_end_matches(".json");
    let d: String = device_id.chars().filter(|c| c.is_ascii_alphanumeric()).take(8).collect();
    format!("{a}@{}.json", if d.is_empty() { "local" } else { &d })
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Option<T> {
    let bytes = fs::read(path).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// The workspace's price table; the defaults when the file is missing, empty or unreadable.
pub fn load_prices(root: &Path) -> Vec<Price> {
    match read_json::<Vec<Price>>(&prices_path(root)) {
        Some(p) if !p.is_empty() => p,
        _ => default_prices(),
    }
}

pub fn save_prices(root: &Path, prices: &[Price]) -> Result<()> {
    let cleaned: Vec<Price> = prices
        .iter()
        .filter(|p| !p.model.trim().is_empty())
        .map(|p| Price { model: p.model.trim().to_string(), ..p.clone() })
        .collect();
    atomic_write(&prices_path(root), &serde_json::to_vec_pretty(&cleaned)?)
}

pub fn load_budgets(root: &Path) -> Vec<Budget> {
    read_json::<Vec<Budget>>(&budgets_path(root)).unwrap_or_default()
}

pub fn save_budgets(root: &Path, budgets: &[Budget]) -> Result<()> {
    let cleaned: Vec<Budget> = budgets
        .iter()
        .map(|b| Budget { agent: normalize_agent(&b.agent), ..b.clone() })
        .filter(|b| !b.agent.is_empty())
        .collect();
    atomic_write(&budgets_path(root), &serde_json::to_vec_pretty(&cleaned)?)
}

/// The budget that applies to `agent` (its own entry, else `"*"`).
pub fn budget_for(budgets: &[Budget], agent: &str) -> Option<Budget> {
    let me = normalize_agent(agent);
    budgets.iter().find(|b| normalize_agent(&b.agent) == me).or_else(|| budgets.iter().find(|b| b.agent.trim() == "*")).cloned()
}

pub fn load_agent_usage(root: &Path, agent: &str, device_id: &str) -> AgentUsage {
    let path = usage_dir(root).join(usage_file_name(agent, device_id));
    let mut u = read_json::<AgentUsage>(&path).unwrap_or_default();
    if u.agent.is_empty() {
        u.agent = normalize_agent(agent);
    }
    if u.device_id.is_empty() {
        u.device_id = device_id.into();
    }
    u
}

pub fn save_agent_usage(root: &Path, usage: &AgentUsage) -> Result<()> {
    let mut u = usage.clone();
    u.days.sort_by(|a, b| a.date.cmp(&b.date));
    if u.days.len() > USAGE_DAYS_MAX {
        let drop = u.days.len() - USAGE_DAYS_MAX;
        u.days.drain(..drop);
    }
    atomic_write(&usage_dir(root).join(usage_file_name(&u.agent, &u.device_id)), &serde_json::to_vec_pretty(&u)?)
}

/// Every usage rollup in the workspace (all agents, all devices).
pub fn list_usage(root: &Path) -> Vec<AgentUsage> {
    let mut out = Vec::new();
    let Ok(rd) = fs::read_dir(usage_dir(root)) else { return out };
    for e in rd.flatten() {
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()) != Some("json") {
            continue;
        }
        if let Some(u) = read_json::<AgentUsage>(&p) {
            out.push(u);
        }
    }
    out.sort_by(|a, b| (a.agent.clone(), a.device_id.clone()).cmp(&(b.agent.clone(), b.device_id.clone())));
    out
}

/// What `agent` has spent on `date` across all devices: `(usd, tokens in+out)`.
pub fn spent_on(root: &Path, agent: &str, date: &str) -> (f64, u64) {
    let me = normalize_agent(agent);
    let mut usd = 0.0;
    let mut tokens = 0u64;
    for u in list_usage(root) {
        if normalize_agent(&u.agent) != me {
            continue;
        }
        if let Some(d) = u.day(date) {
            usd += d.cost_usd;
            tokens = tokens.saturating_add(d.tokens());
        }
    }
    (usd, tokens)
}

/// `Some(reason)` when today's spend reached the budget (`daily budget $5.00 reached`).
pub fn budget_reached(budget: &Budget, spent_usd: f64, spent_tokens: u64) -> Option<String> {
    if let Some(limit) = budget.daily_usd.filter(|l| *l > 0.0) {
        if spent_usd >= limit {
            return Some(format!("daily budget ${} reached", fmt_usd(limit)));
        }
    }
    if let Some(limit) = budget.daily_tokens.filter(|l| *l > 0) {
        if spent_tokens >= limit {
            return Some(format!("daily token budget ({limit} tokens) reached"));
        }
    }
    None
}

/// `5` → `5.00`, `0.5` → `0.50`, `0.004` → `0.004`.
pub fn fmt_usd(v: f64) -> String {
    if v > 0.0 && v < 0.01 {
        format!("{v:.3}")
    } else {
        format!("{v:.2}")
    }
}

/// Convenience: is `now_ms()` still on `date`? (used by callers that keep a cached "today").
pub fn is_today(date: &str) -> bool {
    local_date(now_ms()) == date
}

/// Does this error/output line show a rate-limit or quota error, or a switch to a backup model?
/// (Same notion as the LLM client's failover: HTTP 429 / "rate limit or quota reached".)
pub fn is_quota_marker(text: &str) -> bool {
    let t = text.to_ascii_lowercase();
    const PHRASES: &[&str] = &[
        "rate limit",
        "rate-limit",
        "rate_limit",
        "ratelimit",
        "quota",
        "usage limit",
        "too many requests",
        "falling back to",
        "fallback model",
        "backup model",
        "switching to backup",
        "switching to fallback",
    ];
    PHRASES.iter().any(|p| t.contains(p))
        || t.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| w == "429")
}

// ---------------------------------------------------------------------------------------------
// Handoff-on-stall rules (`.sentfinder/handoff.json`, synced)

pub const HANDOFF_AFTER_DEFAULT_SECS: u64 = 600;

fn default_after_secs() -> u64 {
    HANDOFF_AFTER_DEFAULT_SECS
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HandoffRule {
    /// The agent whose stalled run is handed off.
    #[serde(default)]
    pub agent: String,
    /// Agent handle that receives the task.
    #[serde(default)]
    pub to: String,
    /// Stalled (no new step) for this long before handing off.
    #[serde(default = "default_after_secs")]
    pub after_secs: u64,
}

impl Default for HandoffRule {
    fn default() -> Self {
        HandoffRule { agent: String::new(), to: String::new(), after_secs: HANDOFF_AFTER_DEFAULT_SECS }
    }
}

pub fn handoff_rules_path(root: &Path) -> PathBuf {
    root.join(".sentfinder").join("handoff.json")
}

pub fn load_handoff_rules(root: &Path) -> Vec<HandoffRule> {
    read_json::<Vec<HandoffRule>>(&handoff_rules_path(root)).unwrap_or_default()
}

/// Normalizes handles, drops incomplete rows and self-handoffs, and floors `after_secs` at 30.
pub fn save_handoff_rules(root: &Path, rules: &[HandoffRule]) -> Result<()> {
    let cleaned: Vec<HandoffRule> = rules
        .iter()
        .map(|r| HandoffRule { agent: normalize_agent(&r.agent), to: normalize_agent(&r.to), after_secs: r.after_secs.max(30) })
        .filter(|r| !r.agent.is_empty() && !r.to.is_empty() && r.agent != r.to)
        .collect();
    atomic_write(&handoff_rules_path(root), &serde_json::to_vec_pretty(&cleaned)?)
}

/// The rule for `agent`, if any.
pub fn handoff_rule_for(rules: &[HandoffRule], agent: &str) -> Option<HandoffRule> {
    let me = normalize_agent(agent);
    rules.iter().find(|r| normalize_agent(&r.agent) == me).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glob_basics() {
        assert!(glob_match("claude-sonnet-*", "claude-sonnet-4-5-20250929"));
        assert!(glob_match("CLAUDE-*", "claude-opus-4"));
        assert!(glob_match("gpt-5*", "gpt-5"));
        assert!(glob_match("*", "anything"));
        assert!(glob_match("gpt-5*-mini*", "gpt-5-mini-2025"));
        assert!(!glob_match("gpt-5*-mini*", "gpt-5"));
        assert!(!glob_match("claude-sonnet-*", "claude-opus-4"));
        assert!(!glob_match("o3*", "opus"));
    }

    #[test]
    fn estimate_uses_first_matching_price_and_all_token_kinds() {
        let u = Usage { input: 1_000_000, output: 100_000, cache_read: 2_000_000, cache_write: 400_000, reported_cost_usd: None };
        let c = estimate_cost(&u, "claude-sonnet-4-5", &default_prices()).unwrap();
        // 3 + 1.5 + 0.6 + 1.5
        assert!((c - 6.6).abs() < 1e-9, "{c}");
        // specific glob beats generic one
        let opus45 = estimate_cost(&Usage { input: 1_000_000, ..Default::default() }, "claude-opus-4-5", &default_prices()).unwrap();
        let opus41 = estimate_cost(&Usage { input: 1_000_000, ..Default::default() }, "claude-opus-4-1", &default_prices()).unwrap();
        assert!((opus45 - 5.0).abs() < 1e-9 && (opus41 - 15.0).abs() < 1e-9);
        // provider prefix and case are ignored
        assert!(estimate_cost(&u, "Anthropic/Claude-Haiku-4-5", &default_prices()).is_some());
        assert!(estimate_cost(&u, "openai/gpt-5-mini", &default_prices()).is_some());
        assert!(estimate_cost(&u, "o3", &default_prices()).is_some());
        assert!(estimate_cost(&u, "mystery-model", &default_prices()).is_none());
        assert!(estimate_cost(&u, "", &default_prices()).is_none());
    }

    #[test]
    fn run_cost_prefers_reported_and_marks_estimates() {
        let prices = default_prices();
        let reported = Usage { input: 10, reported_cost_usd: Some(0.42), ..Default::default() };
        assert_eq!(run_cost(&reported, "claude-sonnet-4", &prices), Some((0.42, false)));
        let tokens = Usage { input: 1_000_000, ..Default::default() };
        assert_eq!(run_cost(&tokens, "claude-sonnet-4", &prices), Some((3.0, true)));
        assert_eq!(run_cost(&tokens, "unknown", &prices), None);
        assert_eq!(run_cost(&Usage::default(), "claude-sonnet-4", &prices), None);
    }

    #[test]
    fn prices_and_budgets_roundtrip_with_fallbacks() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(load_prices(dir.path()), default_prices());
        assert!(load_budgets(dir.path()).is_empty());
        let custom = vec![Price { model: "my-model*".into(), input_per_m: 1.0, output_per_m: 2.0, ..Default::default() }, Price::default()];
        save_prices(dir.path(), &custom).unwrap();
        let back = load_prices(dir.path());
        assert_eq!(back.len(), 1, "blank model rows are dropped");
        assert_eq!(back[0].model, "my-model*");
        fs::write(prices_path(dir.path()), "not json").unwrap();
        assert_eq!(load_prices(dir.path()), default_prices());

        save_budgets(dir.path(), &[Budget { agent: "@Hermes".into(), daily_usd: Some(5.0), daily_tokens: None }, Budget { agent: "*".into(), daily_usd: None, daily_tokens: Some(1000) }]).unwrap();
        let b = load_budgets(dir.path());
        assert_eq!(b[0].agent, "hermes");
        assert_eq!(budget_for(&b, "@HERMES").unwrap().daily_usd, Some(5.0));
        assert_eq!(budget_for(&b, "other").unwrap().daily_tokens, Some(1000));
        assert!(budget_for(&[], "x").is_none());
    }

    #[test]
    fn usage_rollup_caps_days_and_sums_across_devices() {
        let dir = tempfile::tempdir().unwrap();
        let mut a = AgentUsage::new("@Bot", "abcdef1234567890");
        for i in 0..100 {
            a.day_mut(&format!("2026-01-{:02}", i % 28 + 1));
        }
        assert_eq!(a.days.len(), 28);
        let mut a = AgentUsage::new("bot", "abcdef1234567890");
        for m in 1..=12 {
            for d in 1..=10 {
                a.day_mut(&format!("2026-{m:02}-{d:02}"));
            }
        }
        assert_eq!(a.days.len(), USAGE_DAYS_MAX);
        assert_eq!(a.days.last().unwrap().date, "2026-12-10");
        a.day_mut("2026-12-05").cost_usd = 1.5;
        a.day_mut("2026-12-05").tokens_in = 100;
        save_agent_usage(dir.path(), &a).unwrap();
        let mut b = AgentUsage::new("bot", "zzzzzzzz99999999");
        b.day_mut("2026-12-05").cost_usd = 0.5;
        b.day_mut("2026-12-05").tokens_out = 50;
        save_agent_usage(dir.path(), &b).unwrap();
        let mut other = AgentUsage::new("other", "abcdef1234567890");
        other.day_mut("2026-12-05").cost_usd = 99.0;
        save_agent_usage(dir.path(), &other).unwrap();
        assert!(usage_dir(dir.path()).join("bot@abcdef12.json").exists());
        assert_eq!(list_usage(dir.path()).len(), 3);
        let (usd, tokens) = spent_on(dir.path(), "@BOT", "2026-12-05");
        assert!((usd - 2.0).abs() < 1e-9 && tokens == 150);
        assert_eq!(spent_on(dir.path(), "bot", "2026-12-06"), (0.0, 0));
        let again = load_agent_usage(dir.path(), "bot", "abcdef1234567890");
        assert_eq!(again.days.len(), USAGE_DAYS_MAX);
    }

    #[test]
    fn budget_rules() {
        let b = Budget { agent: "x".into(), daily_usd: Some(5.0), daily_tokens: Some(1000) };
        assert!(budget_reached(&b, 4.99, 999).is_none());
        assert_eq!(budget_reached(&b, 5.0, 0).unwrap(), "daily budget $5.00 reached");
        assert!(budget_reached(&b, 0.0, 1000).unwrap().contains("token budget"));
        assert!(budget_reached(&Budget { agent: "x".into(), daily_usd: Some(0.0), daily_tokens: None }, 10.0, 0).is_none(), "0 = unlimited");
        assert!(budget_reached(&Budget::default(), 1e9, u64::MAX).is_none());
    }

    #[test]
    fn local_midnight_is_in_the_future_and_changes_the_date() {
        let now = now_ms();
        let mid = next_local_midnight_ms(now);
        assert!(mid > now && mid - now <= 25 * 3_600_000);
        assert_ne!(local_date(now), local_date(mid));
        assert_eq!(local_date(mid - 1), local_date(now));
        assert_eq!(local_date(mid), local_date(mid + 3_600_000));
    }

    #[test]
    fn handoff_rules_roundtrip_and_defaults() {
        let dir = tempfile::tempdir().unwrap();
        assert!(load_handoff_rules(dir.path()).is_empty());
        let r: Vec<HandoffRule> = serde_json::from_str(r#"[{"agent":"a","to":"b"}]"#).unwrap();
        assert_eq!(r[0].after_secs, 600);
        save_handoff_rules(
            dir.path(),
            &[
                HandoffRule { agent: "@A".into(), to: "@B".into(), after_secs: 5 },
                HandoffRule { agent: "x".into(), to: "x".into(), after_secs: 600 },
                HandoffRule { agent: "".into(), to: "y".into(), after_secs: 600 },
            ],
        )
        .unwrap();
        let back = load_handoff_rules(dir.path());
        assert_eq!(back, vec![HandoffRule { agent: "a".into(), to: "b".into(), after_secs: 30 }]);
        assert_eq!(handoff_rule_for(&back, "@A").unwrap().to, "b");
        assert!(handoff_rule_for(&back, "b").is_none());
    }

    #[test]
    fn quota_markers() {
        for yes in ["Error: 429 Too Many Requests", "rate limit exceeded", "Claude AI usage limit reached", "You exceeded your current quota", "falling back to claude-haiku", "HTTP 429"] {
            assert!(is_quota_marker(yes), "{yes}");
        }
        for no in ["compiled 3 files", "port 4290 in use", "listening on :8429x", ""] {
            assert!(!is_quota_marker(no), "{no}");
        }
    }

    #[test]
    fn old_files_without_new_fields_parse() {
        let d: UsageDay = serde_json::from_str(r#"{"date":"2026-12-05","runs":2}"#).unwrap();
        assert_eq!(d.runs, 2);
        assert!(d.models.is_empty() && !d.cost_estimated);
        let u: Usage = serde_json::from_str("{}").unwrap();
        assert!(u.is_empty());
    }
}
