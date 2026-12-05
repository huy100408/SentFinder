//! Scheduled tasks: cron-style schedules that message or assign tasks to agents.
//!
//! * `.sentfinder/schedules.json` (synced) holds the [`Schedule`]s.
//! * [`Cron`] is a small 5-field parser (`*`, lists, ranges, steps, `MON..SUN` / `JAN..DEC`,
//!   `@hourly`-style macros) with a DST-safe next-run calculation in the *local* time of the
//!   device that fires the schedule (a [`Zone`]).
//! * Each schedule id is bound to one device. A separate local grant authorizes the exact
//!   configuration; activity and reachability are never runtime failover signals. A synced
//!   UTC-minute marker and deterministic feed ids aid recovery/dedupe, not distributed locking.
//! * [`tick`] is the whole runner step (pure of threads/timers); `sentfinder-cli::scheduler`
//!   adds the local single-runner lock and the 20 s timer.
//!
//! DST rules (same as Vixie cron): a local time skipped by a spring-forward gap fires once, shifted
//! by the gap (02:30 → 03:30); a local time repeated by a fall-back overlap fires once (first
//! occurrence) unless the hour field is a wildcard (`*`, `*/n`), in which case it fires in both
//! real hours.

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fmt;
use std::path::{Path, PathBuf};

use crate::activity::clean_text;
use crate::locks;
use crate::model::{FeedEvent, FeedKind, Task, TaskStatus};
use crate::store::Store;
use crate::util::{atomic_write, sha256_hex};

/// Author of every scheduled post (never `System`: it must wake the agent).
pub const AUTHOR: &str = "scheduler";
/// Synced list of schedules.
pub const SCHEDULES_FILE: &str = "schedules.json";
/// Synced per-slot fire markers: `schedule_runs/<id>/<slot>.json`.
pub const RUNS_DIR: &str = "schedule_runs";
/// A missed slot is still fired when it is younger than this; older ones are skipped (and noted).
pub const MISSED_GRACE_MS: i64 = 3_600_000;
/// Slots older than this are pruned from `schedule_runs/`.
const MARKER_KEEP_MS: i64 = 14 * 24 * 3_600_000;
const NAME_MAX: usize = 80;
const TEXT_MAX: usize = 4000;
const TASK_TITLE_MAX: usize = 80;

// ───────────────────────────── civil time helpers ─────────────────────────────

/// Days since 1970-01-01 of a proleptic Gregorian date.
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Inverse of [`days_from_civil`]: `(year, month 1-12, day 1-31)`.
pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// 0 = Sunday … 6 = Saturday.
fn weekday_of_days(days: i64) -> u32 {
    (days + 4).rem_euclid(7) as u32
}

/// A time zone, reduced to the one thing cron needs: the UTC offset in force at an instant.
pub trait Zone {
    /// Seconds east of UTC at `utc_secs` (Unix time).
    fn offset_secs(&self, utc_secs: i64) -> i32;
}

/// The machine's local time zone (system rules, DST included).
#[derive(Debug, Clone, Copy, Default)]
pub struct LocalZone;

impl Zone for LocalZone {
    fn offset_secs(&self, utc_secs: i64) -> i32 {
        use chrono::{Local, TimeZone};
        match Local.timestamp_opt(utc_secs, 0) {
            chrono::LocalResult::Single(dt) | chrono::LocalResult::Ambiguous(dt, _) => dt.offset().local_minus_utc(),
            chrono::LocalResult::None => 0,
        }
    }
}

/// A fixed UTC offset (no DST), seconds east of UTC.
#[derive(Debug, Clone, Copy)]
pub struct FixedZone(pub i32);

impl Zone for FixedZone {
    fn offset_secs(&self, _utc_secs: i64) -> i32 {
        self.0
    }
}

/// `YYYY-MM-DD HH:MM` of an instant in `zone`.
pub fn fmt_local(ms: i64, zone: &dyn Zone) -> String {
    let secs = ms.div_euclid(1000);
    let local = secs + zone.offset_secs(secs) as i64;
    let (y, mo, d) = civil_from_days(local.div_euclid(86_400));
    let tod = local.rem_euclid(86_400);
    format!("{y:04}-{mo:02}-{d:02} {:02}:{:02}", tod / 3600, tod % 3600 / 60)
}

/// `2026-12-05T02:00Z` — the slot (UTC minute) as ISO text.
pub fn slot_iso(slot_ms: i64) -> String {
    let secs = slot_ms.div_euclid(1000);
    let (y, mo, d) = civil_from_days(secs.div_euclid(86_400));
    let tod = secs.rem_euclid(86_400);
    format!("{y:04}-{mo:02}-{d:02}T{:02}:{:02}Z", tod / 3600, tod % 3600 / 60)
}

/// `20261205T0200Z` — the slot as a file-name-safe key (Windows forbids `:`).
pub fn slot_key(slot_ms: i64) -> String {
    slot_iso(slot_ms).replace(['-', ':'], "")
}

/// Inverse of [`slot_key`] (also accepts the ISO form).
pub fn parse_slot_key(key: &str) -> Option<i64> {
    let digits: String = key.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() != 12 || !key.ends_with('Z') {
        return None;
    }
    let n = |r: std::ops::Range<usize>| digits[r].parse::<i64>().ok();
    let (y, mo, d, h, mi) = (n(0..4)?, n(4..6)?, n(6..8)?, n(8..10)?, n(10..12)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 {
        return None;
    }
    let slot = (days_from_civil(y, mo as u32, d as u32) * 86_400 + h * 3600 + mi * 60) * 1000;
    (key == slot_key(slot) || key == slot_iso(slot)).then_some(slot)
}

// ───────────────────────────── cron ─────────────────────────────

/// Why a cron expression was rejected (text is shown to the user).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CronError(pub String);

impl fmt::Display for CronError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for CronError {}

fn cerr<T>(msg: impl Into<String>) -> std::result::Result<T, CronError> {
    Err(CronError(msg.into()))
}

const MONTHS: [(&str, &str); 12] = [
    ("jan", "january"),
    ("feb", "february"),
    ("mar", "march"),
    ("apr", "april"),
    ("may", "may"),
    ("jun", "june"),
    ("jul", "july"),
    ("aug", "august"),
    ("sep", "september"),
    ("oct", "october"),
    ("nov", "november"),
    ("dec", "december"),
];
const DAYS: [(&str, &str); 7] = [
    ("sun", "sunday"),
    ("mon", "monday"),
    ("tue", "tuesday"),
    ("wed", "wednesday"),
    ("thu", "thursday"),
    ("fri", "friday"),
    ("sat", "saturday"),
];
const DAY_NAMES: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const MONTH_NAMES: [&str; 12] =
    ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

/// A parsed 5-field cron expression: `minute hour day-of-month month day-of-week`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cron {
    minutes: u64,
    hours: u32,
    doms: u32,
    months: u16,
    dows: u8,
    dom_star: bool,
    dow_star: bool,
    hour_wild: bool,
}

struct FieldSpec<'a> {
    label: &'a str,
    min: u32,
    max: u32,
    /// Largest value accepted when written out (day-of-week allows 7 = Sunday).
    max_in: u32,
    names: Option<(&'a [(&'a str, &'a str)], u32)>,
}

fn parse_value(tok: &str, f: &FieldSpec) -> std::result::Result<u32, CronError> {
    if tok.is_empty() {
        return cerr(format!("{}: empty value", f.label));
    }
    let v = if tok.chars().all(|c| c.is_ascii_digit()) {
        tok.parse::<u32>().map_err(|_| CronError(format!("{}: {tok:?} is too large", f.label)))?
    } else if let Some((names, base)) = f.names {
        let t = tok.to_ascii_lowercase();
        match names.iter().position(|(abbr, full)| t == *abbr || t == *full) {
            Some(i) => i as u32 + base,
            None => return cerr(format!("{}: unknown name {tok:?}", f.label)),
        }
    } else {
        return cerr(format!("{}: {tok:?} is not a number", f.label));
    };
    if v < f.min || v > f.max_in {
        return cerr(format!("{}: {v} is out of range {}-{}", f.label, f.min, f.max_in));
    }
    Ok(v)
}

/// Bit set of the values of one field, and whether it starts with `*`.
fn parse_field(src: &str, f: &FieldSpec) -> std::result::Result<(u64, bool), CronError> {
    let mut bits = 0u64;
    for part in src.split(',') {
        if part.is_empty() {
            return cerr(format!("{}: empty item in list", f.label));
        }
        let (range, step) = match part.split_once('/') {
            Some((r, s)) => {
                let step: u32 = s.parse().map_err(|_| CronError(format!("{}: bad step {s:?}", f.label)))?;
                if step == 0 {
                    return cerr(format!("{}: step must be at least 1", f.label));
                }
                (r, Some(step))
            }
            None => (part, None),
        };
        let (lo, hi) = if range == "*" {
            (f.min, f.max)
        } else if let Some((a, b)) = range.split_once('-') {
            let (a, b) = (parse_value(a, f)?, parse_value(b, f)?);
            if a > b {
                return cerr(format!("{}: range {a}-{b} is backwards", f.label));
            }
            (a, b)
        } else {
            let a = parse_value(range, f)?;
            (a, if step.is_some() { f.max } else { a })
        };
        let mut v = lo;
        while v <= hi {
            bits |= 1u64 << v;
            let Some(next) = v.checked_add(step.unwrap_or(1)) else { break };
            v = next;
        }
    }
    Ok((bits, src.starts_with('*')))
}

impl Cron {
    /// Parse `m h dom mon dow` (or `@hourly|@daily|@midnight|@weekly|@monthly|@yearly|@annually`).
    pub fn parse(expr: &str) -> std::result::Result<Cron, CronError> {
        let expr = expr.trim();
        let expanded = match expr.to_ascii_lowercase().as_str() {
            "@yearly" | "@annually" => "0 0 1 1 *",
            "@monthly" => "0 0 1 * *",
            "@weekly" => "0 0 * * 0",
            "@daily" | "@midnight" => "0 0 * * *",
            "@hourly" => "0 * * * *",
            _ if expr.starts_with('@') => return cerr(format!("unknown macro {expr:?}")),
            _ => expr,
        };
        let f: Vec<&str> = expanded.split_whitespace().collect();
        if f.len() != 5 {
            return cerr(format!("expected 5 fields (minute hour day-of-month month day-of-week), got {}", f.len()));
        }
        let (minutes, _) = parse_field(f[0], &FieldSpec { label: "minute", min: 0, max: 59, max_in: 59, names: None })?;
        let (hours, hour_wild) = parse_field(f[1], &FieldSpec { label: "hour", min: 0, max: 23, max_in: 23, names: None })?;
        let (doms, dom_star) = parse_field(f[2], &FieldSpec { label: "day-of-month", min: 1, max: 31, max_in: 31, names: None })?;
        let (months, _) = parse_field(f[3], &FieldSpec { label: "month", min: 1, max: 12, max_in: 12, names: Some((&MONTHS, 1)) })?;
        let (mut dows, dow_star) = parse_field(f[4], &FieldSpec { label: "day-of-week", min: 0, max: 6, max_in: 7, names: Some((&DAYS, 0)) })?;
        if dows & (1 << 7) != 0 {
            dows = (dows & !(1 << 7)) | 1;
        }
        Ok(Cron { minutes, hours: hours as u32, doms: doms as u32, months: months as u16, dows: dows as u8, dom_star, dow_star, hour_wild })
    }

    fn day_matches(&self, month: u32, dom: u32, dow: u32) -> bool {
        if self.months & (1 << month) == 0 {
            return false;
        }
        let dom_ok = self.doms & (1 << dom) != 0;
        let dow_ok = self.dows & (1 << dow) != 0;
        // Vixie rule: when both day fields are restricted, either may match; otherwise both.
        if self.dom_star || self.dow_star { dom_ok && dow_ok } else { dom_ok || dow_ok }
    }

    /// UTC instants (Unix seconds) at which the local wall-clock time `local_secs` (seconds since
    /// the epoch as if the local clock were UTC) occurs: one normally, the gap-shifted instant when
    /// the time does not exist, and `(first, Some(second))` in a DST overlap.
    fn resolve(&self, local_secs: i64, zone: &dyn Zone) -> (i64, Option<i64>) {
        let a = zone.offset_secs(local_secs - 86_400);
        let b = zone.offset_secs(local_secs + 86_400);
        let ok = |off: i32| {
            let u = local_secs - off as i64;
            (zone.offset_secs(u) == off).then_some(u)
        };
        match (ok(a), if a == b { None } else { ok(b) }) {
            (Some(x), Some(y)) => (x.min(y), Some(x.max(y))),
            (Some(x), None) | (None, Some(x)) => (x, None),
            // Gap: the wall-clock time does not exist; use the pre-transition offset (shifts it forward).
            (None, None) => (local_secs - a as i64, None),
        }
    }

    /// The first run strictly after `after_ms` (Unix ms), or `None` if the expression never fires
    /// within the next 8 years (e.g. `0 0 31 2 *`).
    pub fn next_after(&self, after_ms: i64, zone: &dyn Zone) -> Option<i64> {
        let after_min = after_ms.div_euclid(60_000);
        let after_secs = after_ms.div_euclid(1000);
        let first_day = (after_secs + zone.offset_secs(after_secs) as i64).div_euclid(86_400);
        for day in first_day..first_day + 366 * 8 {
            let (_, month, dom) = civil_from_days(day);
            if !self.day_matches(month, dom, weekday_of_days(day)) {
                continue;
            }
            let mut best: Option<i64> = None;
            for h in (0..24).filter(|h| self.hours & (1 << h) != 0) {
                for m in (0..60).filter(|m| self.minutes & (1u64 << m) != 0) {
                    let local = day * 86_400 + h * 3600 + m * 60;
                    let (first, second) = self.resolve(local, zone);
                    for u in std::iter::once(first).chain(second.filter(|_| self.hour_wild)) {
                        if u.div_euclid(60) > after_min && best.is_none_or(|b| u < b) {
                            best = Some(u);
                        }
                    }
                }
            }
            if let Some(b) = best {
                return Some(b * 1000);
            }
        }
        None
    }

    /// The latest due slot within the same bounded horizon used by `next_after`.
    fn latest_due(&self, after_ms: i64, now_ms: i64, zone: &dyn Zone) -> Option<i64> {
        if now_ms.div_euclid(60_000) <= after_ms.div_euclid(60_000) { return None; }
        let secs = now_ms.div_euclid(1000);
        let local_day = |secs| (secs + i64::from(zone.offset_secs(secs))).div_euclid(86_400);
        let day = local_day(secs);
        // Include yesterday even if `after` is today: a gap crossing midnight can shift a slot.
        let floor = (day - 366 * 8).max(local_day(after_ms.div_euclid(1000)) - 1);
        let mut best = None;
        for day in (floor..=day).rev() {
            let (_, month, dom) = civil_from_days(day);
            if self.day_matches(month, dom, weekday_of_days(day)) {
                for h in (0..24).filter(|h| self.hours & (1 << h) != 0) {
                    for m in (0..60).filter(|m| self.minutes & (1u64 << m) != 0) {
                        let (first, second) = self.resolve(day * 86_400 + h * 3600 + m * 60, zone);
                        for utc in std::iter::once(first).chain(second.filter(|_| self.hour_wild)) {
                            let slot = utc.div_euclid(60) * 60_000;
                            if slot > after_ms && slot <= now_ms && best.is_none_or(|b| slot > b) {
                                best = Some(slot);
                            }
                        }
                    }
                }
            }
            // Earlier civil days cannot map later than two days behind this check.
            if best.is_some_and(|slot| slot >= (day + 1) * 86_400_000) { break; }
        }
        best
    }

    /// The next `count` runs after `after_ms`.
    pub fn next_runs(&self, after_ms: i64, count: usize, zone: &dyn Zone) -> Vec<i64> {
        let mut out = Vec::with_capacity(count);
        let mut cur = after_ms;
        while out.len() < count {
            match self.next_after(cur, zone) {
                Some(n) => {
                    out.push(n);
                    cur = n;
                }
                None => break,
            }
        }
        out
    }

    fn list(bits: u64, lo: u32, hi: u32) -> Vec<u32> {
        (lo..=hi).filter(|v| bits & (1u64 << v) != 0).collect()
    }

    /// Plain-language description, e.g. "Weekdays at 09:00", "Every 15 minutes".
    pub fn describe(&self) -> String {
        let mins = Self::list(self.minutes, 0, 59);
        let hrs = Self::list(self.hours as u64, 0, 23);
        let dows = Self::list(self.dows as u64, 0, 6);
        let doms = Self::list(self.doms as u64, 1, 31);
        let months = Self::list(self.months as u64, 1, 12);

        // time phrase; `at` = starts with a clock time (reads as "<day> at <time>")
        let hh = |h: u32, m: u32| format!("{h:02}:{m:02}");
        let (time, at) = if mins.len() == 60 && hrs.len() == 24 {
            ("every minute".to_string(), false)
        } else if hrs.len() == 24 {
            match mins.as_slice() {
                [0] => ("every hour, on the hour".to_string(), false),
                [m] => (format!("every hour at minute {m}"), false),
                _ => match even_step(&mins, 60) {
                    Some(s) => (format!("every {s} minutes"), false),
                    None => (format!("every hour at minutes {}", join_nums(&mins)), false),
                },
            }
        } else if mins.len() == 1 && hrs.len() <= 6 {
            (join_and(&hrs.iter().map(|h| hh(*h, mins[0])).collect::<Vec<_>>()), true)
        } else if mins.len() == 1 {
            match even_step(&hrs, 24) {
                Some(s) if hrs[0] == 0 => (format!("every {s} hours at minute {}", mins[0]), false),
                _ => (format!("{} times a day (minute {})", hrs.len(), mins[0]), false),
            }
        } else {
            (format!("at minutes {} of hours {}", join_nums(&mins), join_nums(&hrs)), false)
        };

        // day phrase
        let every_dow = dows.len() == 7;
        let every_dom = doms.len() == 31;
        let day = if every_dow && every_dom {
            None
        } else if every_dom || (self.dom_star && !self.dow_star) {
            Some(dow_phrase(&dows))
        } else if every_dow || (self.dow_star && !self.dom_star) {
            Some(format!("on day {} of the month", join_nums(&doms)))
        } else {
            Some(format!("on day {} of the month or {}", join_nums(&doms), dow_phrase(&dows)))
        };
        let month = (months.len() < 12).then(|| format!("in {}", join_and(&months.iter().map(|m| MONTH_NAMES[*m as usize - 1].to_string()).collect::<Vec<_>>())));

        let mut s = if at {
            let d = match &day {
                None => "Every day".to_string(),
                Some(d) => capitalize(d),
            };
            format!("{d} at {time}")
        } else {
            match &day {
                None => capitalize(&time),
                Some(d) => format!("{}, {d}", capitalize(&time)),
            }
        };
        if let Some(m) = month {
            s.push(' ');
            s.push_str(&m);
        }
        s
    }
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

fn join_nums(v: &[u32]) -> String {
    v.iter().map(u32::to_string).collect::<Vec<_>>().join(", ")
}

fn join_and(v: &[String]) -> String {
    match v {
        [] => String::new(),
        [a] => a.clone(),
        [a, b] => format!("{a} and {b}"),
        _ => format!("{} and {}", v[..v.len() - 1].join(", "), v[v.len() - 1]),
    }
}

/// `Some(step)` when `v` is exactly `0, s, 2s, …` and runs to the end of `0..limit`.
fn even_step(v: &[u32], limit: u32) -> Option<u32> {
    let s = *v.get(1)?;
    (s > 0 && v.iter().enumerate().all(|(i, x)| *x == i as u32 * s) && v.last().is_some_and(|l| l + s >= limit)).then_some(s)
}

fn dow_phrase(dows: &[u32]) -> String {
    match dows {
        [1, 2, 3, 4, 5] => "on weekdays".into(),
        [0, 6] => "on weekends".into(),
        [d] => format!("every {}", DAY_NAMES[*d as usize]),
        _ => format!("on {}", join_and(&dows.iter().map(|d| DAY_NAMES[*d as usize].to_string()).collect::<Vec<_>>())),
    }
}

/// Parse + describe + upcoming runs, for previews (`ok == false` carries `error`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CronPreview {
    pub ok: bool,
    #[serde(default)]
    pub error: Option<String>,
    pub description: String,
    pub runs_ms: Vec<i64>,
}

pub fn preview(expr: &str, count: usize, now_ms: i64, zone: &dyn Zone) -> CronPreview {
    match Cron::parse(expr) {
        Ok(c) => CronPreview { ok: true, error: None, description: c.describe(), runs_ms: c.next_runs(now_ms, count.min(20), zone) },
        Err(e) => CronPreview { ok: false, error: Some(e.0), description: String::new(), runs_ms: vec![] },
    }
}

// ───────────────────────────── schedules ─────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScheduleKind {
    /// Post one message addressed to every `to` agent.
    #[default]
    Message,
    /// Create one task per `to` agent.
    Task,
}

fn default_true() -> bool {
    true
}

/// One entry of `.sentfinder/schedules.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Schedule {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    /// 5-field cron, local time of the device that fires it.
    #[serde(default)]
    pub cron: String,
    /// Agent handles (no `@`).
    #[serde(default)]
    pub to: Vec<String>,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub kind: ScheduleKind,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub created_by: String,
    #[serde(default)]
    pub created_ms: i64,
    /// Selected at creation/approval, never changed in place. Old/template records are drafts.
    #[serde(default)]
    pub emitter_device_id: String,
}

fn norm_handle(h: &str) -> String {
    h.trim().trim_start_matches('@').to_ascii_lowercase()
}

fn safe_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

impl Schedule {
    /// Normalise (handles lowercased without `@`, trimmed text) and check everything.
    pub fn validated(mut self) -> Result<Schedule> {
        self.name = self.name.trim().to_string();
        self.text = self.text.trim().to_string();
        self.cron = self.cron.split_whitespace().collect::<Vec<_>>().join(" ");
        if self.name.is_empty() {
            bail!("a schedule needs a name");
        }
        if self.name.chars().count() > NAME_MAX {
            bail!("name is longer than {NAME_MAX} characters");
        }
        if self.text.is_empty() {
            bail!("a schedule needs a message");
        }
        if self.text.chars().count() > TEXT_MAX {
            bail!("message is longer than {TEXT_MAX} characters");
        }
        self.name = clean_text(&self.name, NAME_MAX, false);
        self.text = clean_text(&self.text, TEXT_MAX, true);
        if self.name.is_empty() || self.text.is_empty() { bail!("a schedule needs a name and message"); }
        if self.cron.len() > 256 { bail!("cron expression is too long"); }
        Cron::parse(&self.cron).map_err(|e| anyhow!("cron: {e}"))?;
        let mut to: Vec<String> = Vec::new();
        for h in &self.to {
            let h = norm_handle(h);
            if h.is_empty() {
                continue;
            }
            if h.len() > 64 || !h.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
                bail!("agent handle {h:?} may only contain letters, digits, '-' and '_'");
            }
            if !to.contains(&h) {
                to.push(h);
            }
        }
        if to.is_empty() {
            bail!("pick at least one agent to send it to");
        }
        self.to = to;
        if !self.id.is_empty() && !safe_id(&self.id) {
            bail!("invalid schedule id {:?}", self.id);
        }
        Ok(self)
    }
}

fn schedules_path(store: &Store) -> PathBuf {
    store.sf_dir().join(SCHEDULES_FILE)
}

/// All schedules (missing file = none). A damaged file is an error rather than silently empty.
pub fn load_schedules(store: &Store) -> Result<Vec<Schedule>> {
    match std::fs::read(schedules_path(store)) {
        Ok(b) if b.iter().all(u8::is_ascii_whitespace) => Ok(vec![]),
        Ok(b) => serde_json::from_slice(&b).context("schedules.json is not valid"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(vec![]),
        Err(e) => Err(e).context("read schedules.json"),
    }
}

/// Replace the whole list (unchanged content is not rewritten, so peers see no churn).
pub fn save_schedules(store: &Store, list: &[Schedule]) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(list)?;
    if std::fs::read(schedules_path(store)).map(|old| old == bytes).unwrap_or(false) {
        return Ok(());
    }
    store.write_rel(SCHEDULES_FILE, &bytes)
}

// File locks cover local read/modify/write (including tick versus edit/revoke). They do not
// coordinate peers, and the persistent file is never synced. OS releases the lock on exit.
fn config_lock(store: &Store) -> Result<std::fs::File> {
    let local = store.sf_dir().join("local");
    std::fs::create_dir_all(&local)?;
    let file = std::fs::OpenOptions::new().create(true).truncate(false).write(true)
        .open(local.join("schedules-write.lock"))?;
    file.lock()?;
    Ok(file)
}

fn owner_prefix(device_id: &str) -> String {
    format!("s-{}-", &sha256_hex(device_id.as_bytes())[..24])
}

fn pin(store: &Store, s: &mut Schedule, local_id: &str, local_agents: &[String]) -> Result<()> {
    let id = suggested_emitter(store, &s.to[0], local_id, local_agents)?;
    if !id.is_empty() {
        s.id = format!("{}{}", owner_prefix(&id), uuid::Uuid::new_v4().simple());
        s.emitter_device_id = id;
    } else if s.id.is_empty() {
        s.id = format!("draft-{}", uuid::Uuid::new_v4().simple());
    }
    Ok(())
}

fn pinned_to(s: &Schedule, device_id: &str) -> bool {
    !device_id.is_empty() && s.emitter_device_id == device_id && safe_id(&s.id)
        && s.id.strip_prefix(&owner_prefix(device_id)).is_some_and(|tail| {
            tail.len() == 32 && tail.bytes().all(|b| b.is_ascii_hexdigit())
        })
}

/// Pick the first recipient's autopilot device based on local config/lock or synced activity.
/// If we know another autopilot exists but cannot locate the first recipient's, wait for a signal.
/// A host fallback uses the evidence available at setup time; selection never repeats at runtime.
fn suggested_emitter(store: &Store, first: &str, here: &str, local_agents: &[String]) -> Result<String> {
    let ws = store.workspace()?;
    let activity = store.list_activity()?;
    let known = |id: &str| ws.devices.iter().any(|d| d.id == id);
    if let Some(a) = activity.iter().find(|a| a.agent.eq_ignore_ascii_case(first) && known(&a.device_id)) {
        return Ok(a.device_id.clone());
    }
    if !here.is_empty() && known(here) && (local_agents.iter().any(|a| norm_handle(a) == first)
        || locks::live_holder(&locks::autopilot_lock_path(store.root(), first)).is_some()) {
        return Ok(here.into());
    }
    let another_local_lock = ws.agents.iter().any(|a| {
        let handle = norm_handle(&a.handle);
        !handle.is_empty() && handle.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            && locks::live_holder(&locks::autopilot_lock_path(store.root(), &handle)).is_some()
    });
    if !local_agents.is_empty() || another_local_lock || activity.iter().any(|a| known(&a.device_id)) {
        Ok(String::new())
    } else {
        Ok(ws.host_device_id)
    }
}

#[derive(Serialize, Deserialize)]
struct Grant {
    digest: String,
    approved_ms: i64,
}

fn grant_path(store: &Store, id: &str) -> PathBuf {
    store.sf_dir().join("local").join("schedule-approvals").join(format!("{id}.json"))
}

fn digest(store: &Store, s: &Schedule) -> Result<String> {
    Ok(sha256_hex(&serde_json::to_vec(&("sentfinder-schedule-v1", store.workspace()?.id, s))?))
}

fn grant(store: &Store, s: &Schedule, device_id: &str) -> Option<Grant> {
    if !pinned_to(s, device_id) || !s.enabled { return None; }
    let grant: Grant = serde_json::from_slice(&std::fs::read(grant_path(store, &s.id)).ok()?).ok()?;
    (grant.digest == digest(store, s).ok()?).then_some(grant)
}

fn revoke_grant(store: &Store, id: &str) -> Result<()> {
    if safe_id(id) {
        match std::fs::remove_file(grant_path(store, id)) {
            Ok(()) => {},
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {},
            Err(e) => return Err(e).context("revoke local schedule approval"),
        }
    }
    Ok(())
}

/// Save a draft. Creation metadata and an existing device pin cannot be chosen by callers.
/// Any changed configuration drops the local approval and must be reviewed again.
pub fn upsert_schedule(store: &Store, schedule: Schedule, by: &str, now_ms: i64) -> Result<Schedule> {
    save_draft(store, schedule, by, now_ms, "", &[])
}

pub fn save_draft(store: &Store, schedule: Schedule, by: &str, now_ms: i64, here: &str, local_agents: &[String]) -> Result<Schedule> {
    let mut s = schedule.validated()?;
    let _lock = config_lock(store)?;
    let mut list = load_schedules(store)?;
    if s.id.is_empty() {
        s.created_by = clean_text(by, NAME_MAX, false);
        s.created_ms = now_ms;
        s.emitter_device_id.clear();
        pin(store, &mut s, here, local_agents)?;
        list.push(s.clone());
    } else {
        let i = list.iter().position(|x| x.id == s.id).context("schedule no longer exists")?;
        let old = &list[i];
        if !old.emitter_device_id.is_empty() && !pinned_to(old, here) {
            bail!("only the pinned emitting device may edit this schedule");
        }
        if !old.emitter_device_id.is_empty() && old.to.first() != s.to.first() {
            bail!("the first recipient determines the pinned device; remove this schedule and create a new one to change it");
        }
        s.created_by = old.created_by.clone();
        s.created_ms = old.created_ms;
        s.emitter_device_id = old.emitter_device_id.clone();
        if *old != s {
            revoke_grant(store, &s.id)?;
        }
        list[i] = s.clone();
    }
    save_schedules(store, &list)?;
    Ok(s)
}

/// Only a local operator may call this (no MCP endpoint). Recheck the exact reviewed draft
/// under the write lock; synced data cannot mint a grant or change the contents it approves.
pub fn approve_schedule(store: &Store, expected: &Schedule, here: &str, local_agents: &[String], now_ms: i64) -> Result<Schedule> {
    let _lock = config_lock(store)?;
    let mut list = load_schedules(store)?;
    let i = list.iter().position(|s| s.id == expected.id).context("schedule no longer exists")?;
    if &list[i] != expected { bail!("schedule changed since review; reload and review it again"); }
    let mut s = expected.clone().validated()?;
    // Hand-edited legacy configs have not been scrubbed; review the scrubbed draft first.
    if &s != expected || s.created_by != clean_text(&s.created_by, NAME_MAX, false) {
        bail!("save a clean draft and review it before approving");
    }
    if s.emitter_device_id.is_empty() {
        pin(store, &mut s, here, local_agents)?;
    }
    if !pinned_to(&s, here) {
        bail!("approve this schedule on its pinned emitting device (or start the first recipient's autopilot to locate it)");
    }
    if grant(store, &s, here).is_some() { return Ok(s); }
    s.enabled = true;
    list[i] = s.clone();
    save_schedules(store, &list)?;
    atomic_write(&grant_path(store, &s.id), &serde_json::to_vec(&Grant { digest: digest(store, &s)?, approved_ms: now_ms })?)?;
    Ok(s)
}

/// Delete by id. A pinned schedule must be removed at its emitter so an offline emitter cannot
/// continue on a stale approved copy after a remote operator believes it has stopped.
pub fn remove_schedule(store: &Store, id: &str, here: &str) -> Result<bool> {
    let _lock = config_lock(store)?;
    let mut list = load_schedules(store)?;
    let Some(old) = list.iter().find(|s| s.id == id) else { return Ok(false) };
    if !old.emitter_device_id.is_empty() && !pinned_to(old, here) {
        bail!("remove this schedule on its pinned emitting device");
    }
    revoke_grant(store, id)?;
    list.retain(|s| s.id != id);
    save_schedules(store, &list)?;
    Ok(true)
}

pub fn find_schedule(store: &Store, id_or_name: &str) -> Result<Schedule> {
    let list = load_schedules(store)?;
    let q = id_or_name.trim();
    list.iter()
        .find(|s| s.id == q)
        .or_else(|| list.iter().find(|s| s.name.eq_ignore_ascii_case(q)))
        .cloned()
        .ok_or_else(|| anyhow!("no schedule {q:?}"))
}

/// A schedule plus what the UI/MCP wants to show next to it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScheduleView {
    #[serde(flatten)]
    pub schedule: Schedule,
    pub description: String,
    pub valid: bool,
    /// Next three runs (Unix ms), empty when disabled/invalid.
    pub next_runs_ms: Vec<i64>,
    /// Latest fire marker of this schedule, if any.
    pub last_run_ms: Option<i64>,
    pub approved_here: bool,
    pub can_approve_here: bool,
    pub emitter_name: String,
}

pub fn schedule_views(store: &Store, here: &str, local_agents: &[String], now_ms: i64, zone: &dyn Zone) -> Result<Vec<ScheduleView>> {
    let ws = store.workspace()?;
    load_schedules(store)?.into_iter().map(|s| {
        let cron = Cron::parse(&s.cron).ok();
        let approved_here = grant(store, &s, here).is_some();
        let valid = s.clone().validated().is_ok();
        let suggested = if valid && s.emitter_device_id.is_empty() {
            suggested_emitter(store, &norm_handle(&s.to[0]), here, local_agents)?
        } else { s.emitter_device_id.clone() };
        let can_approve_here = valid && !here.is_empty() && if s.emitter_device_id.is_empty() {
            suggested == here
        } else { pinned_to(&s, here) };
        let emitter_name = ws.devices.iter().find(|d| d.id == suggested).map(|d| d.name.clone()).unwrap_or(suggested);
        let next_runs_ms = if approved_here { cron.as_ref().map(|c| c.next_runs(now_ms, 3, zone)).unwrap_or_default() } else { vec![] };
        Ok(ScheduleView {
            description: cron.as_ref().map(Cron::describe).unwrap_or_else(|| "Invalid cron expression".into()),
            valid, next_runs_ms, last_run_ms: last_fired_slot(store, &s.id),
            approved_here, can_approve_here, emitter_name, schedule: s,
        })
    }).collect()
}

// ───────────────────────────── slot markers ─────────────────────────────

/// Content of `schedule_runs/<id>/<slot>.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScheduleRun {
    pub schedule_id: String,
    /// `2026-12-05T02:00Z`
    pub slot: String,
    pub slot_ms: i64,
    pub fired_ms: i64,
    pub device_id: String,
    #[serde(default)]
    pub device_name: String,
    /// `fired` or `skipped` (missed while offline for too long).
    pub outcome: String,
    #[serde(default)]
    pub note: String,
}

fn runs_dir(store: &Store, schedule_id: &str) -> PathBuf {
    store.sf_dir().join(RUNS_DIR).join(schedule_id)
}

fn marker_path(store: &Store, schedule_id: &str, slot_ms: i64) -> PathBuf {
    runs_dir(store, schedule_id).join(format!("{}.json", slot_key(slot_ms)))
}

/// Create the marker exclusively and completely (temp file + hard link, which fails if the target
/// exists). `Ok(false)` = somebody else already holds this slot.
fn claim_marker(path: &Path, run: &ScheduleRun) -> Result<bool> {
    let dir = path.parent().ok_or_else(|| anyhow!("marker without directory"))?;
    std::fs::create_dir_all(dir)?;
    let bytes = serde_json::to_vec_pretty(run)?;
    let tmp = dir.join(format!(".claim-{}-{}.tmp", std::process::id(), uuid::Uuid::new_v4().simple()));
    std::fs::write(&tmp, &bytes)?;
    let result = match std::fs::hard_link(&tmp, path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        // Filesystems without hard links: exclusive create is still atomic about *who wins*.
        Err(_) => match std::fs::OpenOptions::new().write(true).create_new(true).open(path) {
            Ok(mut f) => {
                use std::io::Write;
                f.write_all(&bytes).and_then(|_| f.sync_all()).map(|_| true).map_err(anyhow::Error::from)
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
            Err(e) => Err(anyhow::Error::from(e)),
        },
    };
    let _ = std::fs::remove_file(&tmp);
    result
}

pub fn read_marker(store: &Store, schedule_id: &str, slot_ms: i64) -> Option<ScheduleRun> {
    if !safe_id(schedule_id) { return None; }
    serde_json::from_slice(&std::fs::read(marker_path(store, schedule_id, slot_ms)).ok()?).ok()
}

/// Newest slot with a marker (any outcome `fired`) for a schedule.
fn last_fired_slot(store: &Store, schedule_id: &str) -> Option<i64> {
    if !safe_id(schedule_id) { return None; }
    let mut best: Option<i64> = None;
    for e in std::fs::read_dir(runs_dir(store, schedule_id)).ok()?.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let Some(slot) = name.strip_suffix(".json").and_then(parse_slot_key) else { continue };
        if best.is_none_or(|b| slot > b) && read_marker(store, schedule_id, slot).is_some_and(|m| m.outcome == "fired") {
            best = Some(slot);
        }
    }
    best
}

/// Delete markers older than two weeks.
fn prune_markers(store: &Store, now_ms: i64, device_id: &str) {
    let Ok(rd) = std::fs::read_dir(store.sf_dir().join(RUNS_DIR)) else { return };
    for dir in rd.flatten() {
        let id = dir.file_name();
        if !id.to_string_lossy().starts_with(&owner_prefix(device_id)) || !dir.file_type().is_ok_and(|t| t.is_dir()) { continue; }
        let Ok(files) = std::fs::read_dir(dir.path()) else { continue };
        for f in files.flatten() {
            let name = f.file_name().to_string_lossy().to_string();
            if let Some(slot) = name.strip_suffix(".json").and_then(parse_slot_key)
                && slot < now_ms - MARKER_KEEP_MS
            {
                let _ = std::fs::remove_file(f.path());
            }
        }
    }
}

// ───────────────────────────── firing ─────────────────────────────

fn scheduled_text(s: &Schedule) -> String {
    format!("⏰ Scheduled ({}): {}", s.name, s.text)
}

fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut t: String = s.chars().take(max.saturating_sub(1)).collect();
    t.push('…');
    t
}

/// Deterministic feed-event id of the message posted for `schedule` in `slot`.
pub fn message_event_id(schedule_id: &str, slot_key: &str) -> String {
    format!("sched-{schedule_id}-{slot_key}")
}

fn task_ids(schedule_id: &str, slot_key: &str, agent: &str) -> (String, String) {
    let h = sha256_hex(format!("{schedule_id}|{slot_key}|{agent}").as_bytes());
    (format!("t-{}", &h[..24]), format!("sched-{schedule_id}-{slot_key}-{agent}"))
}

/// Post on the one authorized device, under the local config lock. A deterministic slot id
/// lets this runner complete a partially posted fan-out without duplicating existing events.
fn post_schedule(store: &Store, device_id: &str, s: &Schedule, slot: Option<i64>, now_ms: i64) -> Result<Vec<String>> {
    let text = scheduled_text(s);
    let key = slot.map(slot_key).unwrap_or_else(|| format!("run{}-{}", now_ms, &uuid::Uuid::new_v4().simple().to_string()[..6]));
    let mut ids = Vec::new();
    match s.kind {
        ScheduleKind::Message => {
            let id = message_event_id(&s.id, &key);
            store.append_event(FeedEvent {
                id: id.clone(),
                ts: now_ms,
                kind: FeedKind::Message,
                author: AUTHOR.into(),
                device_id: device_id.into(),
                text,
                mentions: s.to.clone(),
                to_agents: s.to.clone(),
                attachments: vec![],
                task_id: None,
                approval_id: None,
                pipeline_run_id: None,
                report_path: None,
            })?;
            ids.push(id);
        }
        ScheduleKind::Task => {
            for agent in &s.to {
                let (task_id, event_id) = task_ids(&s.id, &key, agent);
                let title = truncate_chars(&text, TASK_TITLE_MAX);
                if store.get_task(&task_id).is_err() {
                    let task = Task {
                        id: task_id.clone(),
                        title: title.clone(),
                        description: text.clone(),
                        assigned_to: agent.clone(),
                        assigned_device_id: None,
                        created_by: AUTHOR.into(),
                        status: TaskStatus::Todo,
                        handoff_report: None,
                        pipeline_run_id: None,
                        pipeline_step: None,
                        approval_id: None,
                        attachments: vec![],
                        created_at: now_ms,
                        updated_at: now_ms,
                        completed_at: None,
                    };
                    store.write_rel(&format!("tasks/{task_id}.json"), &serde_json::to_vec_pretty(&task)?)?;
                }
                store.append_event(FeedEvent {
                    id: event_id.clone(),
                    ts: now_ms,
                    kind: FeedKind::TaskCreated,
                    author: AUTHOR.into(),
                    device_id: device_id.into(),
                    text: title,
                    mentions: vec![agent.clone()],
                    to_agents: vec![agent.clone()],
                    attachments: vec![],
                    task_id: Some(task_id),
                    approval_id: None,
                    pipeline_run_id: None,
                    report_path: None,
                })?;
                ids.push(event_id);
            }
        }
    }
    Ok(ids)
}

/// "Run now": post immediately, outside the cron slots (no dedupe, no marker).
pub fn run_now(store: &Store, device_id: &str, id_or_name: &str, now_ms: i64) -> Result<Vec<String>> {
    let _lock = config_lock(store)?;
    let s = find_schedule(store, id_or_name)?;
    if grant(store, &s, device_id).is_none() { bail!("run now requires an enabled schedule approved on this emitting device"); }
    post_schedule(store, device_id, &s, None, now_ms)
}

// ───────────────────────────── runner step ─────────────────────────────

/// Who/where this runner is.
pub struct TickCtx<'a> {
    pub device_id: &'a str,
    pub device_name: &'a str,
    pub zone: &'a dyn Zone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TickKind {
    /// Posted by this device.
    Fired,
    /// Missed while offline for more than an hour; noted instead of fired.
    Skipped,
    /// Another device/runner already handled this slot.
    Duplicate,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TickEvent {
    pub schedule_id: String,
    pub name: String,
    pub slot_ms: i64,
    pub slot: String,
    pub kind: TickKind,
    pub detail: String,
    pub event_ids: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TickReport {
    pub events: Vec<TickEvent>,
    pub errors: Vec<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct RunnerState {
    #[serde(default)]
    last_tick_ms: Option<i64>,
    #[serde(default)]
    last_prune_ms: i64,
}

fn state_path(store: &Store) -> PathBuf {
    store.sf_dir().join("local").join("scheduler.json")
}

fn read_state(store: &Store) -> RunnerState {
    std::fs::read(state_path(store)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn write_state(store: &Store, st: &RunnerState) -> Result<()> {
    atomic_write(&state_path(store), &serde_json::to_vec(st)?)
}

/// `.sentfinder/local/scheduler.lock` — one scheduler per workspace per device.
pub fn scheduler_lock_path(root: &Path) -> PathBuf {
    root.join(".sentfinder").join("local").join("scheduler.lock")
}

fn system_note(store: &Store, id: String, device_id: &str, text: String, now_ms: i64) -> Result<()> {
    store
        .append_event(FeedEvent {
            id,
            ts: now_ms,
            kind: FeedKind::System,
            author: AUTHOR.into(),
            device_id: device_id.into(),
            text,
            mentions: vec![],
            to_agents: vec![],
            attachments: vec![],
            task_id: None,
            approval_id: None,
            pipeline_run_id: None,
            report_path: None,
        })
        .map(|_| ())
}

fn feed_has_slot(store: &Store, s: &Schedule, key: &str) -> Result<bool> {
    let ids: BTreeSet<String> = store.feed_ids()?.into_iter().collect();
    Ok(match s.kind {
        ScheduleKind::Message => ids.contains(&message_event_id(&s.id, key)),
        ScheduleKind::Task => s.to.iter().all(|agent| ids.contains(&task_ids(&s.id, key, agent).1)),
    })
}

fn handle_slot(store: &Store, ctx: &TickCtx, s: &Schedule, slot_ms: i64, now_ms: i64) -> Result<TickEvent> {
    let key = slot_key(slot_ms);
    let mut ev = TickEvent { schedule_id: s.id.clone(), name: s.name.clone(), slot_ms, slot: slot_iso(slot_ms), kind: TickKind::Duplicate, detail: String::new(), event_ids: vec![] };
    let path = marker_path(store, &s.id, slot_ms);
    let previous = read_marker(store, &s.id, slot_ms);
    if previous.as_ref().is_some_and(|r| r.outcome == "fired" || r.outcome == "skipped") {
        ev.detail = "slot already finalised".into();
        return Ok(ev);
    }
    if feed_has_slot(store, s, &key)? {
        ev.detail = "already in the feed".into();
        return Ok(ev);
    }
    let mut run = ScheduleRun {
        schedule_id: s.id.clone(), slot: slot_iso(slot_ms), slot_ms, fired_ms: now_ms,
        device_id: ctx.device_id.to_string(), device_name: clean_text(ctx.device_name, NAME_MAX, false),
        outcome: "claimed".into(), note: String::new(),
    };
    // Claims are atomic on this device. On a restart, a complete marker suppresses the slot;
    // a pending marker is recoverable by the pinned device, which checks deterministic feed ids.
    if !claim_marker(&path, &run)? && !previous.is_some_and(|r| r.outcome == "claimed" && r.device_id == ctx.device_id && r.schedule_id == s.id && r.slot_ms == slot_ms) {
        ev.detail = "slot already claimed".into();
        return Ok(ev);
    }
    if now_ms.saturating_sub(slot_ms) >= MISSED_GRACE_MS {
        let text = format!("⏰ Skipped missed run of \"{}\" (due {} on the emitting device): runs one hour old or older are not replayed.", s.name, fmt_local(slot_ms, ctx.zone));
        let id = format!("sched-skip-{}-{key}", s.id);
        system_note(store, id.clone(), ctx.device_id, text.clone(), now_ms)?;
        run.outcome = "skipped".into();
        run.note = text.clone();
        ev.kind = TickKind::Skipped;
        ev.detail = text;
        ev.event_ids = vec![id];
    } else {
        ev.event_ids = post_schedule(store, ctx.device_id, s, Some(slot_ms), now_ms)?;
        ev.kind = TickKind::Fired;
        run.outcome = "fired".into();
    }
    atomic_write(&path, &serde_json::to_vec_pretty(&run)?)?;
    Ok(ev)
}

/// Run one poll under the runner lock. Only an approved device can emit; other peers can be
/// disconnected with identical stale data and still cannot start a competing automatic runner.
pub fn tick(store: &Store, ctx: &TickCtx, now_ms: i64) -> Result<TickReport> {
    let mut report = TickReport::default();
    let _lock = config_lock(store)?;
    let schedules = load_schedules(store)?;
    let mut state = read_state(store);
    for s in &schedules {
        let Some(grant) = grant(store, s, ctx.device_id) else { continue };
        let Ok(cron) = Cron::parse(&s.cron) else { continue };
        let from = state.last_tick_ms.unwrap_or(grant.approved_ms).max(grant.approved_ms).max(s.created_ms);
        if let Some(slot) = cron.latest_due(from, now_ms, ctx.zone) {
            match handle_slot(store, ctx, s, slot, now_ms) {
                Ok(ev) => report.events.push(ev),
                Err(e) => report.errors.push(format!("{}: {e:#}", s.name)),
            }
        }
    }
    if report.errors.is_empty() {
        state.last_tick_ms = Some(now_ms.max(state.last_tick_ms.unwrap_or(now_ms)));
        if now_ms.saturating_sub(state.last_prune_ms) > 3_600_000 {
            prune_markers(store, now_ms, ctx.device_id);
            state.last_prune_ms = now_ms;
        }
        write_state(store, &state)?;
    }
    Ok(report)
}

/// Agents named by schedules, for the UI pickers.
pub fn schedule_targets(store: &Store) -> Result<BTreeSet<String>> {
    Ok(load_schedules(store)?.into_iter().flat_map(|s| s.to).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ConnectionMode, Device, Platform};
    use std::sync::Arc;

    const UTC: FixedZone = FixedZone(0);

    fn ms(y: i64, mo: u32, d: u32, h: i64, mi: i64) -> i64 {
        (days_from_civil(y, mo, d) * 86_400 + h * 3600 + mi * 60) * 1000
    }

    /// America/New_York in 2026: EST -5 until 2026-03-08 07:00Z, EDT -4 until 2026-11-01 06:00Z.
    struct NewYork;
    impl Zone for NewYork {
        fn offset_secs(&self, utc_secs: i64) -> i32 {
            let start = ms(2026, 3, 8, 7, 0) / 1000;
            let end = ms(2026, 11, 1, 6, 0) / 1000;
            if utc_secs >= start && utc_secs < end { -4 * 3600 } else { -5 * 3600 }
        }
    }

    fn cron(s: &str) -> Cron {
        Cron::parse(s).unwrap_or_else(|e| panic!("{s}: {e}"))
    }

    fn next(expr: &str, after: i64, zone: &dyn Zone) -> Option<i64> {
        cron(expr).next_after(after, zone)
    }

    // ── parser ──

    #[test]
    fn parses_fields_lists_ranges_steps() {
        let c = cron("0,30 9-17/2 1,15 */3 1-5");
        assert_eq!(Cron::list(c.minutes, 0, 59), vec![0, 30]);
        assert_eq!(Cron::list(c.hours as u64, 0, 23), vec![9, 11, 13, 15, 17]);
        assert_eq!(Cron::list(c.doms as u64, 1, 31), vec![1, 15]);
        assert_eq!(Cron::list(c.months as u64, 1, 12), vec![1, 4, 7, 10]);
        assert_eq!(Cron::list(c.dows as u64, 0, 6), vec![1, 2, 3, 4, 5]);
        assert_eq!(Cron::list(cron("*/15 * * * *").minutes, 0, 59), vec![0, 15, 30, 45]);
        assert_eq!(Cron::list(cron("5/20 * * * *").minutes, 0, 59), vec![5, 25, 45]);
    }

    #[test]
    fn parses_names_and_sunday_seven() {
        assert_eq!(cron("0 9 * JAN,mar-may MON-FRI"), cron("0 9 * 1,3-5 1-5"));
        assert_eq!(cron("0 9 * * sun"), cron("0 9 * * 0"));
        assert_eq!(cron("0 9 * * 7"), cron("0 9 * * 0"));
        assert_eq!(cron("0 9 * * 5-7"), cron("0 9 * * 5,6,0"));
        assert_eq!(cron("0 9 * * Monday"), cron("0 9 * * 1"));
        assert_eq!(cron("0 0 1 December *"), cron("0 0 1 12 *"));
        assert_eq!(cron("@hourly"), cron("0 * * * *"));
        assert_eq!(cron("@daily"), cron("0 0 * * *"));
        assert_eq!(cron("  0   9 *  * *  "), cron("0 9 * * *"));
    }

    #[test]
    fn rejects_bad_expressions_with_a_reason() {
        for (bad, why) in [
            ("", "expected 5 fields"),
            ("* * * *", "got 4"),
            ("* * * * * *", "got 6"),
            ("60 * * * *", "out of range"),
            ("* 24 * * *", "out of range"),
            ("* * 0 * *", "out of range"),
            ("* * 32 * *", "out of range"),
            ("* * * 13 *", "out of range"),
            ("* * * * 8", "out of range"),
            ("*/0 * * * *", "at least 1"),
            ("5-1 * * * *", "backwards"),
            ("1,,2 * * * *", "empty"),
            ("a * * * *", "not a number"),
            ("* * * foo *", "unknown name"),
            ("* * * * funday", "unknown name"),
            ("@sometimes", "unknown macro"),
            ("*/x * * * *", "bad step"),
        ] {
            let e = Cron::parse(bad).unwrap_err();
            assert!(e.0.contains(why), "{bad:?}: {e}");
        }
    }

    // ── next-run ──

    #[test]
    fn next_run_basic_and_strictly_after() {
        let after = ms(2026, 12, 5, 8, 59);
        assert_eq!(next("0 9 * * *", after, &UTC), Some(ms(2026, 12, 5, 9, 0)));
        // exactly on the slot: the next one is tomorrow
        assert_eq!(next("0 9 * * *", ms(2026, 12, 5, 9, 0), &UTC), Some(ms(2026, 12, 6, 9, 0)));
        // seconds inside the minute do not re-fire it
        assert_eq!(next("0 9 * * *", ms(2026, 12, 5, 9, 0) + 30_000, &UTC), Some(ms(2026, 12, 6, 9, 0)));
        assert_eq!(next("* * * * *", after, &UTC), Some(ms(2026, 12, 5, 9, 0)));
        assert_eq!(next("0 * * * *", after, &UTC), Some(ms(2026, 12, 5, 9, 0)));
    }

    #[test]
    fn weekday_and_monday_presets() {
        // 2026-12-05 is a Saturday.
        assert_eq!(next("0 9 * * 1-5", ms(2026, 12, 5, 12, 0), &UTC), Some(ms(2026, 12, 7, 9, 0)));
        assert_eq!(next("0 10 * * 1", ms(2026, 12, 5, 12, 0), &UTC), Some(ms(2026, 12, 7, 10, 0)));
        assert_eq!(next("0 10 * * MON", ms(2026, 12, 7, 10, 0), &UTC), Some(ms(2026, 12, 14, 10, 0)));
        let runs = cron("0 9 * * MON-FRI").next_runs(ms(2026, 12, 4, 10, 0), 3, &UTC);
        assert_eq!(runs, vec![ms(2026, 12, 7, 9, 0), ms(2026, 12, 8, 9, 0), ms(2026, 12, 9, 9, 0)]);
    }

    #[test]
    fn month_end_leap_years_and_either_day_rule() {
        assert_eq!(next("0 0 29 2 *", ms(2026, 12, 5, 0, 0), &UTC), Some(ms(2028, 2, 29, 0, 0)));
        assert_eq!(next("0 0 31 * *", ms(2026, 4, 1, 0, 0), &UTC), Some(ms(2026, 5, 31, 0, 0)));
        assert_eq!(next("0 0 31 2 *", ms(2026, 1, 1, 0, 0), &UTC), None);
        // both day fields restricted → either matches (the 13th, or any Friday)
        let runs = cron("0 0 13 * 5").next_runs(ms(2026, 12, 5, 0, 0), 3, &UTC);
        assert_eq!(runs, vec![ms(2026, 12, 11, 0, 0), ms(2026, 12, 13, 0, 0), ms(2026, 12, 18, 0, 0)]);
        // year rollover
        assert_eq!(next("0 0 1 1 *", ms(2026, 12, 31, 23, 59), &UTC), Some(ms(2027, 1, 1, 0, 0)));
    }

    #[test]
    fn runs_in_the_local_time_of_the_zone() {
        // 09:00 in +07:00 is 02:00Z
        assert_eq!(next("0 9 * * *", ms(2026, 12, 5, 0, 0), &FixedZone(7 * 3600)), Some(ms(2026, 12, 5, 2, 0)));
        // a negative offset can move the local day backwards relative to UTC
        assert_eq!(next("0 22 * * *", ms(2026, 12, 5, 0, 0), &FixedZone(-5 * 3600)), Some(ms(2026, 12, 5, 3, 0)));
        // half-hour zone
        assert_eq!(next("30 9 * * *", ms(2026, 12, 5, 0, 0), &FixedZone(5 * 3600 + 1800)), Some(ms(2026, 12, 5, 4, 0)));
    }

    #[test]
    fn dst_keeps_the_wall_clock_across_spring_forward_and_fall_back() {
        let ny = NewYork;
        // Before spring forward 09:00 EST = 14:00Z; after, 09:00 EDT = 13:00Z.
        let runs = cron("0 9 * * *").next_runs(ms(2026, 3, 6, 20, 0), 4, &ny);
        assert_eq!(runs, vec![ms(2026, 3, 7, 14, 0), ms(2026, 3, 8, 13, 0), ms(2026, 3, 9, 13, 0), ms(2026, 3, 10, 13, 0)]);
        // Fall back (Nov 1): 09:00 EDT = 13:00Z on Oct 31, 09:00 EST = 14:00Z on Nov 2.
        let runs = cron("0 9 * * *").next_runs(ms(2026, 10, 31, 0, 0), 3, &ny);
        assert_eq!(runs, vec![ms(2026, 10, 31, 13, 0), ms(2026, 11, 1, 14, 0), ms(2026, 11, 2, 14, 0)]);
    }

    #[test]
    fn dst_gap_runs_once_shifted_and_hourly_does_not_double() {
        let ny = NewYork;
        // 02:30 does not exist on 2026-03-08: fires once, shifted to 03:30 EDT = 07:30Z.
        let runs = cron("30 2 * * *").next_runs(ms(2026, 3, 7, 0, 0), 3, &ny);
        assert_eq!(runs, vec![ms(2026, 3, 7, 7, 30), ms(2026, 3, 8, 7, 30), ms(2026, 3, 9, 6, 30)]);
        // hourly across the gap: one run per real hour, 02:00 (shifted) and 03:00 collapse into one
        let hourly = cron("0 * * * *").next_runs(ms(2026, 3, 8, 5, 30), 4, &ny);
        assert_eq!(hourly, vec![ms(2026, 3, 8, 6, 0), ms(2026, 3, 8, 7, 0), ms(2026, 3, 8, 8, 0), ms(2026, 3, 8, 9, 0)]);
    }

    #[test]
    fn dst_overlap_fixed_hour_fires_once_wildcard_hour_fires_twice() {
        let ny = NewYork;
        // 01:30 happens twice on 2026-11-01 (05:30Z EDT and 06:30Z EST).
        let fixed = cron("30 1 * * *").next_runs(ms(2026, 10, 31, 12, 0), 3, &ny);
        assert_eq!(fixed, vec![ms(2026, 11, 1, 5, 30), ms(2026, 11, 2, 6, 30), ms(2026, 11, 3, 6, 30)]);
        let hourly = cron("30 * * * *").next_runs(ms(2026, 11, 1, 4, 45), 4, &ny);
        assert_eq!(hourly, vec![ms(2026, 11, 1, 5, 30), ms(2026, 11, 1, 6, 30), ms(2026, 11, 1, 7, 30), ms(2026, 11, 1, 8, 30)]);
        let hours_star = cron("0 */1 * * *").next_runs(ms(2026, 11, 1, 4, 45), 3, &ny);
        assert_eq!(hours_star, vec![ms(2026, 11, 1, 5, 0), ms(2026, 11, 1, 6, 0), ms(2026, 11, 1, 7, 0)]);
    }

    #[test]
    fn local_zone_next_run_is_consistent_with_its_own_offset() {
        let now = ms(2026, 12, 5, 0, 0);
        let n = cron("0 9 * * *").next_after(now, &LocalZone).expect("a next run");
        let off = LocalZone.offset_secs(n / 1000) as i64;
        let local = n / 1000 + off;
        assert_eq!(local.rem_euclid(86_400), 9 * 3600, "09:00 on the local wall clock");
        assert!(n > now && n - now <= 25 * 3_600_000);
    }

    #[test]
    fn describe_reads_like_a_person() {
        let d = |s: &str| cron(s).describe();
        assert_eq!(d("0 9 * * *"), "Every day at 09:00");
        assert_eq!(d("0 9 * * 1-5"), "On weekdays at 09:00");
        assert_eq!(d("0 10 * * 1"), "Every Monday at 10:00");
        assert_eq!(d("0 * * * *"), "Every hour, on the hour");
        assert_eq!(d("*/15 * * * *"), "Every 15 minutes");
        assert_eq!(d("* * * * *"), "Every minute");
        assert_eq!(d("30 9,17 * * 0,6"), "On weekends at 09:30 and 17:30");
        assert_eq!(d("0 8 1 * *"), "On day 1 of the month at 08:00");
        assert_eq!(d("0 9 * 1,7 *"), "Every day at 09:00 in January and July");
        assert_eq!(d("15 * * * *"), "Every hour at minute 15");
    }

    #[test]
    fn slot_keys_round_trip() {
        let t = ms(2026, 12, 5, 2, 0);
        assert_eq!(slot_iso(t), "2026-12-05T02:00Z");
        assert_eq!(slot_key(t), "20261205T0200Z");
        assert_eq!(parse_slot_key("20261205T0200Z"), Some(t));
        assert_eq!(parse_slot_key("2026-12-05T02:00Z"), Some(t));
        assert_eq!(parse_slot_key("nonsense"), None);
        assert_eq!(parse_slot_key("20261305T0200Z"), None);
        assert_eq!(fmt_local(t, &FixedZone(7 * 3600)), "2026-12-05 09:00");
    }

    // ── storage ──

    fn device(id: &str, name: &str, host: bool) -> Device {
        Device { id: id.into(), name: name.into(), platform: Platform::Windows, connection: ConnectionMode::Local, ping_ms: Some(0), last_seen_timestamp: 0, is_host: host }
    }

    fn workspace() -> (tempfile::TempDir, Store) {
        let d = tempfile::tempdir().unwrap();
        let store = Store::init(d.path(), "T", device("host", "pc", true)).unwrap();
        (d, store)
    }

    fn sched(name: &str, cron: &str, to: &[&str], kind: ScheduleKind) -> Schedule {
        Schedule { name: name.into(), cron: cron.into(), to: to.iter().map(|s| s.to_string()).collect(), text: "check for updates and report".into(), kind, enabled: true, ..Schedule::default() }
    }

    fn ctx<'a>(id: &'a str, zone: &'a dyn Zone) -> TickCtx<'a> {
        TickCtx { device_id: id, device_name: id, zone }
    }

    fn approved(store: &Store, s: Schedule, by: &str, at: i64) -> Result<Schedule> {
        let s = upsert_schedule(store, s, by, at)?;
        approve_schedule(store, &s, "host", &[], at)
    }

    #[test]
    fn upsert_validates_assigns_ids_and_preserves_creation() {
        let (_d, store) = workspace();
        assert!(load_schedules(&store).unwrap().is_empty());
        let a = upsert_schedule(&store, sched("Morning", "0 9 * * *", &["@Hermes-Mac", "hermes-mac", "codex"], ScheduleKind::Message), "user@pc", 1000).unwrap();
        assert!(pinned_to(&a, "host"));
        assert_eq!(a.to, vec!["hermes-mac", "codex"]);
        assert_eq!((a.created_by.as_str(), a.created_ms), ("user@pc", 1000));
        // update keeps creation data and id
        let mut edit = a.clone();
        edit.cron = "0 10 * * 1".into();
        edit.created_by = "attacker".into();
        edit.created_ms = 5;
        let b = save_draft(&store, edit, "someone", 9999, "host", &[]).unwrap();
        assert_eq!((b.id.clone(), b.created_by.as_str(), b.created_ms), (a.id.clone(), "user@pc", 1000));
        assert_eq!(load_schedules(&store).unwrap(), vec![b.clone()]);
        // validation
        for bad in [
            sched("", "0 9 * * *", &["x"], ScheduleKind::Message),
            sched("n", "nope", &["x"], ScheduleKind::Message),
            sched("n", "0 9 * * *", &[], ScheduleKind::Message),
            sched("n", "0 9 * * *", &["bad handle"], ScheduleKind::Message),
            Schedule { text: "  ".into(), ..sched("n", "0 9 * * *", &["x"], ScheduleKind::Message) },
            Schedule { id: "../x".into(), ..sched("n", "0 9 * * *", &["x"], ScheduleKind::Message) },
        ] {
            assert!(upsert_schedule(&store, bad, "u", 1).is_err());
        }
        assert!(remove_schedule(&store, &b.id, "host").unwrap());
        assert!(!remove_schedule(&store, &b.id, "host").unwrap());
        assert!(load_schedules(&store).unwrap().is_empty());
    }

    #[test]
    fn synced_configuration_without_local_approval_cannot_post() {
        let (_d, store) = workspace();
        let due = ms(2026, 12, 5, 9, 0);
        let s = upsert_schedule(&store, sched("Review", "0 9 * * *", &["bot"], ScheduleKind::Message), "agent", due - 60_000).unwrap();
        assert!(run_now(&store, "host", &s.id, due).is_err());
        assert!(tick(&store, &ctx("host", &UTC), due).unwrap().events.is_empty());
        assert!(feed_scheduler(&store).is_empty());
    }

    #[test]
    fn a_large_cron_step_does_not_overflow() {
        let parsed = cron("15/4294967295 * * * *");
        assert_eq!(parsed.next_after(ms(2026, 12, 5, 8, 0), &UTC), Some(ms(2026, 12, 5, 8, 15)));
    }

    #[test]
    fn old_peers_files_and_missing_fields_still_parse() {
        let s: Schedule = serde_json::from_str(r#"{"id":"s-1","name":"n","cron":"0 9 * * *","to":["a"],"text":"t","kind":"task"}"#).unwrap();
        assert!(s.enabled);
        assert_eq!(s.kind, ScheduleKind::Task);
        assert_eq!(serde_json::to_value(ScheduleKind::Message).unwrap(), "message");
    }

    // ── firing ──

    fn feed_scheduler(store: &Store) -> Vec<FeedEvent> {
        store.read_feed(None, None).unwrap().into_iter().filter(|e| e.author == AUTHOR).collect()
    }

    #[test]
    fn firing_posts_a_waking_message_authored_by_scheduler() {
        let (_d, store) = workspace();
        let s = approved(&store, sched("Morning check", "0 9 * * *", &["hermes-mac"], ScheduleKind::Message), "user", ms(2026, 12, 1, 0, 0)).unwrap();
        let c = ctx("host", &UTC);
        // first tick two seconds after 09:00 → fires the 09:00 slot
        let now = ms(2026, 12, 5, 9, 0) + 2000;
        let r = tick(&store, &c, now).unwrap();
        assert_eq!(r.errors, Vec::<String>::new());
        assert_eq!(r.events.len(), 1);
        assert_eq!(r.events[0].kind, TickKind::Fired);
        let feed = feed_scheduler(&store);
        assert_eq!(feed.len(), 1);
        let e = &feed[0];
        assert_eq!(e.kind, FeedKind::Message, "System would not wake the agent");
        assert_eq!(e.text, "⏰ Scheduled (Morning check): check for updates and report");
        assert_eq!((e.to_agents.clone(), e.mentions.clone()), (vec!["hermes-mac".to_string()], vec!["hermes-mac".to_string()]));
        assert_eq!(e.id, message_event_id(&s.id, "20261205T0900Z"));
        // it shows up in the agent's inbox
        assert_eq!(store.inbox("hermes-mac").unwrap().0.len(), 1);
        // marker is on disk with the slot
        let m = read_marker(&store, &s.id, ms(2026, 12, 5, 9, 0)).unwrap();
        assert_eq!((m.slot.as_str(), m.outcome.as_str(), m.device_id.as_str()), ("2026-12-05T09:00Z", "fired", "host"));
        // further ticks in the same minute / later do not fire again
        assert!(tick(&store, &c, now + 20_000).unwrap().events.is_empty());
        assert!(tick(&store, &c, now + 40_000).unwrap().events.is_empty());
        assert_eq!(feed_scheduler(&store).len(), 1);
        // tomorrow's slot fires again
        let r = tick(&store, &c, ms(2026, 12, 6, 9, 0) + 5000).unwrap();
        assert_eq!(r.events.len(), 1);
        assert_eq!(feed_scheduler(&store).len(), 2);
    }

    #[test]
    fn task_kind_creates_one_task_per_agent_with_deterministic_ids() {
        let (_d, store) = workspace();
        let s = approved(&store, sched("Nightly", "30 2 * * *", &["a1", "b2"], ScheduleKind::Task), "user", ms(2026, 12, 1, 0, 0)).unwrap();
        let r = tick(&store, &ctx("host", &UTC), ms(2026, 12, 5, 2, 30) + 1000).unwrap();
        assert_eq!(r.events[0].event_ids.len(), 2);
        let tasks = store.list_tasks().unwrap();
        assert_eq!(tasks.len(), 2);
        for t in &tasks {
            assert_eq!(t.created_by, AUTHOR);
            assert_eq!(t.status, TaskStatus::Todo);
            assert!(t.title.starts_with("⏰ Scheduled (Nightly):"));
        }
        let ev: Vec<_> = feed_scheduler(&store);
        assert_eq!(ev.len(), 2);
        assert!(ev.iter().all(|e| e.kind == FeedKind::TaskCreated && e.task_id.is_some() && e.to_agents.len() == 1));
        assert_eq!(store.inbox("b2").unwrap().1.len(), 1, "task is actionable for b2");
        // re-posting the same slot is a no-op
        post_schedule(&store, "host", &s, Some(ms(2026, 12, 5, 2, 30)), 1).unwrap();
        assert_eq!(store.list_tasks().unwrap().len(), 2);
        assert_eq!(feed_scheduler(&store).len(), 2);
    }

    #[test]
    fn partitioned_peer_with_an_autopilot_cannot_duplicate_the_pinned_emitter() {
        let (_host, host) = workspace();
        let peer_dir = tempfile::tempdir().unwrap();
        let mut ws = host.workspace().unwrap();
        ws.devices.push(device("laptop", "Laptop", false));
        let peer = Store::adopt(peer_dir.path(), &ws).unwrap();
        let created = ms(2026, 12, 1, 0, 0);
        let now = ms(2026, 12, 5, 10, 5) + 3000;
        let s = approved(&host, sched("Dup", "*/5 * * * *", &["hermes"], ScheduleKind::Message), "user", created).unwrap();
        save_schedules(&peer, std::slice::from_ref(&s)).unwrap();
        peer.write_activity(&crate::activity::AgentActivity { agent: "hermes".into(), device_id: "laptop".into(), ..Default::default() }).unwrap();
        let _alp = locks::try_acquire(&locks::autopilot_lock_path(peer.root(), "hermes"), locks::LockOwner::Cli).unwrap();
        assert!(approve_schedule(&peer, &s, "laptop", &[], created).is_err());
        assert!(run_now(&peer, "laptop", &s.id, now).is_err());
        assert!(remove_schedule(&peer, &s.id, "laptop").is_err());
        let mut forged = s.clone();
        forged.emitter_device_id = "laptop".into();
        save_schedules(&peer, std::slice::from_ref(&forged)).unwrap();
        assert!(approve_schedule(&peer, &forged, "laptop", &[], created).is_err());
        assert!(tick(&peer, &ctx("laptop", &UTC), now).unwrap().events.is_empty());
        assert_eq!(tick(&host, &ctx("host", &UTC), now).unwrap().events[0].kind, TickKind::Fired);
        assert!(feed_scheduler(&peer).is_empty());
        assert_eq!(feed_scheduler(&host).len(), 1);
    }

    #[test]
    fn feed_check_dedupes_even_when_the_marker_has_not_synced_yet() {
        let (d, store) = workspace();
        let s = approved(&store, sched("FeedOnly", "0 9 * * *", &["hermes"], ScheduleKind::Message), "user", ms(2026, 12, 1, 0, 0)).unwrap();
        // A peer's post arrived through the feed sync, but its marker file did not (yet).
        post_schedule(&store, "peer", &s, Some(ms(2026, 12, 5, 9, 0)), ms(2026, 12, 5, 9, 0)).unwrap();
        let r = tick(&store, &ctx("host", &UTC), ms(2026, 12, 5, 9, 0) + 1000).unwrap();
        assert_eq!(r.events[0].kind, TickKind::Duplicate);
        assert_eq!(r.events[0].detail, "already in the feed");
        assert_eq!(feed_scheduler(&store).len(), 1);
        drop(d);
    }

    #[test]
    fn many_threads_racing_on_one_slot_produce_exactly_one_post() {
        let (d, store) = workspace();
        approved(&store, sched("Race", "0 9 * * *", &["hermes"], ScheduleKind::Message), "user", ms(2026, 12, 1, 0, 0)).unwrap();
        let root = Arc::new(d.path().to_path_buf());
        let now = ms(2026, 12, 5, 9, 0) + 1000;
        let fired: usize = std::thread::scope(|sc| {
            let hs: Vec<_> = (0..8)
                .map(|_| {
                    let root = root.clone();
                    sc.spawn(move || {
                        let st = Store::open(root.as_path()).unwrap();

                        let r = tick(&st, &ctx("host", &UTC), now).unwrap();
                        r.events.iter().filter(|e| e.kind == TickKind::Fired).count()
                    })
                })
                .collect();
            hs.into_iter().map(|h| h.join().unwrap()).sum()
        });
        assert_eq!(fired, 1);
        assert_eq!(feed_scheduler(&store).len(), 1);
    }

    #[test]
    fn setup_prefers_first_agent_and_never_automatically_moves_the_pin() {
        let (_d, store) = workspace();
        let mut ws = store.workspace().unwrap();
        ws.devices.push(device("mac-1", "Mac", false));
        store.write_rel("workspace.json", &serde_json::to_vec(&ws).unwrap()).unwrap();
        let draft = || sched("Who", "0 9 * * *", &["hermes-mac", "codex"], ScheduleKind::Message);
        assert_eq!(upsert_schedule(&store, draft(), "user", 0).unwrap().emitter_device_id, "host");
        store.write_activity(&crate::activity::AgentActivity { agent: "codex".into(), device_id: "mac-1".into(), ..Default::default() }).unwrap();
        let pending = upsert_schedule(&store, draft(), "user", 0).unwrap();
        assert!(pending.emitter_device_id.is_empty());
        assert!(approve_schedule(&store, &pending, "host", &[], 1).is_err());
        store.write_activity(&crate::activity::AgentActivity { agent: "hermes-mac".into(), device_id: "mac-1".into(), ..Default::default() }).unwrap();
        let pinned = approve_schedule(&store, &pending, "mac-1", &[], 1).unwrap();
        assert_eq!(pinned.emitter_device_id, "mac-1");
        store.write_activity(&crate::activity::AgentActivity { agent: "hermes-mac".into(), device_id: "host".into(), ..Default::default() }).unwrap();
        assert!(run_now(&store, "host", &pinned.id, 2).is_err());
        assert_eq!(run_now(&store, "mac-1", &pinned.id, 2).unwrap().len(), 1);
    }

    #[test]
    fn a_synced_edit_or_stale_review_cannot_use_an_existing_grant() {
        let (_d, store) = workspace();
        let due = ms(2026, 12, 5, 9, 0);
        let s = approved(&store, sched("Review", "0 9 * * *", &["bot"], ScheduleKind::Message), "user", due - 60_000).unwrap();
        let mut changed = s.clone();
        changed.text = "not what the user approved".into();
        save_schedules(&store, std::slice::from_ref(&changed)).unwrap();
        assert!(approve_schedule(&store, &s, "host", &[], due).is_err());
        assert!(run_now(&store, "host", &s.id, due).is_err());
        assert!(tick(&store, &ctx("host", &UTC), due).unwrap().events.is_empty());
        assert!(feed_scheduler(&store).is_empty());
        assert!(!crate::util::is_synced_path(&format!("local/schedule-approvals/{}.json", s.id)));
        save_schedules(&store, std::slice::from_ref(&s)).unwrap();
        save_draft(&store, changed, "user", due, "host", &[]).unwrap();
        save_schedules(&store, std::slice::from_ref(&s)).unwrap();
        assert!(run_now(&store, "host", &s.id, due).is_err(), "local edit revokes even if sync replays the old draft");
    }

    #[test]
    fn disabled_invalid_and_not_mine_schedules_do_not_fire() {
        let (_d, store) = workspace();
        let mut off = approved(&store, sched("Off", "0 9 * * *", &["hermes"], ScheduleKind::Message), "u", 0).unwrap();
        off.enabled = false;
        save_draft(&store, off, "u", 0, "host", &[]).unwrap();
        approved(&store, sched("Mine?", "0 9 * * *", &["hermes"], ScheduleKind::Message), "u", 0).unwrap();
        // hand-edited garbage cron in the synced file is skipped, not fatal
        let mut list = load_schedules(&store).unwrap();
        list.push(Schedule { id: "s-bad".into(), cron: "garbage".into(), ..list[0].clone() });
        save_schedules(&store, &list).unwrap();
        let now = ms(2026, 12, 5, 9, 0) + 1000;
        // laptop is not the host and has no autopilot → nothing
        // Non-emitters have separate workspace folders; do not advance the host cursor.
        assert!(run_now(&store, "laptop", "Mine?", now).is_err());
        // host: only the enabled valid one
        let r = tick(&store, &ctx("host", &UTC), now).unwrap();
        assert_eq!(r.events.len(), 1);
        assert_eq!(r.events[0].name, "Mine?");
    }

    #[test]
    fn missed_slot_fires_once_when_younger_than_an_hour() {
        let (_d, store) = workspace();
        let s = approved(&store, sched("Late", "0 9 * * *", &["hermes"], ScheduleKind::Message), "u", ms(2026, 12, 1, 0, 0)).unwrap();
        let c = ctx("host", &UTC);
        // the device was last running at 08:50 and wakes up at 09:40 → the 09:00 slot is 40 min old: fire
        write_state(&store, &RunnerState { last_tick_ms: Some(ms(2026, 12, 5, 8, 50)), last_prune_ms: 0 }).unwrap();
        let r = tick(&store, &c, ms(2026, 12, 5, 9, 40)).unwrap();
        assert_eq!(r.events.len(), 1);
        assert_eq!(r.events[0].kind, TickKind::Fired);
        assert_eq!(r.events[0].slot, "2026-12-05T09:00Z");
        assert!(read_marker(&store, &s.id, ms(2026, 12, 5, 9, 0)).is_some());
        // fresh start without any state also catches a slot from 30 minutes ago once
        let (_d2, store2) = workspace();
        approved(&store2, sched("Late", "0 9 * * *", &["hermes"], ScheduleKind::Message), "u", ms(2026, 12, 1, 0, 0)).unwrap();
        let r = tick(&store2, &c, ms(2026, 12, 5, 9, 30)).unwrap();
        assert_eq!(r.events.len(), 1);
        assert_eq!(r.events[0].kind, TickKind::Fired);
    }

    #[test]
    fn several_missed_slots_within_the_hour_fire_only_the_latest() {
        let (_d, store) = workspace();
        approved(&store, sched("Often", "*/10 * * * *", &["hermes"], ScheduleKind::Message), "u", ms(2026, 12, 1, 0, 0)).unwrap();
        write_state(&store, &RunnerState { last_tick_ms: Some(ms(2026, 12, 5, 9, 0)), last_prune_ms: 0 }).unwrap();
        let r = tick(&store, &ctx("host", &UTC), ms(2026, 12, 5, 9, 45)).unwrap();
        assert_eq!(r.events.len(), 1);
        assert_eq!(r.events[0].slot, "2026-12-05T09:40Z");
        assert_eq!(feed_scheduler(&store).len(), 1);
    }

    #[test]
    fn slots_older_than_an_hour_are_skipped_with_one_note() {
        let (d, store) = workspace();
        let s = approved(&store, sched("Daily", "0 9 * * *", &["hermes"], ScheduleKind::Message), "u", ms(2026, 12, 1, 0, 0)).unwrap();
        // offline since 08:00, back at 11:30: the 09:00 run is 2.5 h old
        write_state(&store, &RunnerState { last_tick_ms: Some(ms(2026, 12, 5, 8, 0)), last_prune_ms: 0 }).unwrap();
        let r = tick(&store, &ctx("host", &UTC), ms(2026, 12, 5, 11, 30)).unwrap();
        assert_eq!(r.events.len(), 1);
        assert_eq!(r.events[0].kind, TickKind::Skipped);
        assert!(r.events[0].detail.contains("Skipped missed run of \"Daily\""), "{}", r.events[0].detail);
        let feed = store.read_feed(None, None).unwrap();
        let note = feed.iter().find(|e| e.author == AUTHOR).unwrap();
        assert_eq!(note.kind, FeedKind::System, "the note must not wake anyone");
        assert!(note.to_agents.is_empty());
        assert_eq!(read_marker(&store, &s.id, ms(2026, 12, 5, 9, 0)).unwrap().outcome, "skipped");
        // A new runner using the same identity and local marker does not repeat the note
        let store_b = Store::open(d.path()).unwrap();
        write_state(&store_b, &RunnerState { last_tick_ms: Some(ms(2026, 12, 5, 8, 0)), last_prune_ms: 0 }).unwrap();
        let rb = tick(&store_b, &ctx("host", &UTC), ms(2026, 12, 5, 11, 31)).unwrap();
        assert_eq!(rb.events[0].kind, TickKind::Duplicate);
        assert_eq!(feed.iter().filter(|e| e.author == AUTHOR).count(), 1);
        // and the skipped slot is not fired later
        assert_eq!(store.read_feed(None, None).unwrap().iter().filter(|e| e.kind == FeedKind::Message).count(), 0);
    }

    #[test]
    fn never_fires_slots_before_the_schedule_was_created() {
        let (_d, store) = workspace();
        approved(&store, sched("New", "0 9 * * *", &["hermes"], ScheduleKind::Message), "u", ms(2026, 12, 5, 9, 30)).unwrap();
        // long-offline device, created 09:30, now 09:40: 09:00 is before creation
        write_state(&store, &RunnerState { last_tick_ms: Some(ms(2026, 12, 1, 0, 0)), last_prune_ms: 0 }).unwrap();
        let r = tick(&store, &ctx("host", &UTC), ms(2026, 12, 5, 9, 40)).unwrap();
        assert!(r.events.is_empty(), "{:?}", r.events);
    }

    #[test]
    fn partial_task_delivery_recovers_without_reposting_the_first_task() {
        let (_d, store) = workspace();
        let s = approved(&store, sched("Retry", "0 9 * * *", &["codex", "hermes"], ScheduleKind::Task), "u", ms(2026, 12, 1, 0, 0)).unwrap();
        let c = ctx("host", &UTC);
        // make writing the task fail: a *directory* sits where the task file must go
        let (task_id, _) = task_ids(&s.id, "20261205T0900Z", "hermes");
        std::fs::create_dir_all(store.sf_dir().join("tasks").join(format!("{task_id}.json")).join("blocker")).unwrap();
        let now = ms(2026, 12, 5, 9, 0) + 1000;
        let r = tick(&store, &c, now).unwrap();
        assert_eq!(r.errors.len(), 1, "{r:?}");
        assert_eq!(read_marker(&store, &s.id, ms(2026, 12, 5, 9, 0)).unwrap().outcome, "claimed");
        assert_eq!(feed_scheduler(&store).len(), 1);
        assert!(read_state(&store).last_tick_ms.is_none(), "window stays open");
        // fix the problem: the next tick fires it
        std::fs::remove_dir_all(store.sf_dir().join("tasks").join(format!("{task_id}.json"))).unwrap();
        let r = tick(&store, &c, now + 20_000).unwrap();
        assert_eq!(r.events.len(), 1);
        assert_eq!(r.events[0].kind, TickKind::Fired);
        assert_eq!(feed_scheduler(&store).len(), 2);
        assert_eq!(store.list_tasks().unwrap().len(), 2);
    }

    #[test]
    fn run_now_posts_every_time_without_touching_slots() {
        let (_d, store) = workspace();
        let s = approved(&store, sched("Manual", "0 9 * * *", &["hermes"], ScheduleKind::Message), "u", 0).unwrap();
        let a = run_now(&store, "host", &s.name, 1000).unwrap();
        let b = run_now(&store, "host", &s.id, 1000).unwrap();
        assert_ne!(a, b);
        assert_eq!(feed_scheduler(&store).len(), 2);
        assert!(!store.sf_dir().join(RUNS_DIR).join(&s.id).exists());
        assert!(run_now(&store, "host", "missing", 1).is_err());
    }

    #[test]
    fn old_markers_are_pruned_and_views_report_last_run() {
        let (_d, store) = workspace();
        let s = approved(&store, sched("Prune", "0 9 * * *", &["hermes"], ScheduleKind::Message), "u", 0).unwrap();
        let now = ms(2026, 12, 5, 12, 0);
        let old = ms(2026, 11, 1, 9, 0);
        let recent = ms(2026, 12, 4, 9, 0);
        for slot in [old, recent] {
            let run = ScheduleRun { schedule_id: s.id.clone(), slot: slot_iso(slot), slot_ms: slot, fired_ms: slot, device_id: "d".into(), device_name: String::new(), outcome: "fired".into(), note: String::new() };
            assert!(claim_marker(&marker_path(&store, &s.id, slot), &run).unwrap());
            assert!(!claim_marker(&marker_path(&store, &s.id, slot), &run).unwrap(), "exclusive");
        }
        prune_markers(&store, now, "host");
        assert!(read_marker(&store, &s.id, old).is_none());
        assert!(read_marker(&store, &s.id, recent).is_some());
        let v = schedule_views(&store, "host", &[], now, &UTC).unwrap();
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].last_run_ms, Some(recent));
        assert_eq!(v[0].next_runs_ms.len(), 3);
        assert_eq!(v[0].next_runs_ms[0], ms(2026, 12, 6, 9, 0));
        assert_eq!(v[0].description, "Every day at 09:00");
        // no temp files are left behind by claims
        let leftovers: Vec<_> = std::fs::read_dir(runs_dir(&store, &s.id)).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".tmp")).collect();
        assert!(leftovers.is_empty());
    }

    #[test]
    fn preview_reports_errors_and_runs() {
        let ok = preview("0 9 * * 1-5", 3, ms(2026, 12, 5, 0, 0), &UTC);
        assert!(ok.ok && ok.runs_ms.len() == 3 && ok.description == "On weekdays at 09:00");
        let bad = preview("0 25 * * *", 3, 0, &UTC);
        assert!(!bad.ok && bad.error.unwrap().contains("hour") && bad.runs_ms.is_empty());
    }
}
