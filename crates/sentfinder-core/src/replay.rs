//! Run replay: read a finished run's step log, render it as redacted Markdown and share it.
//!
//! The Engine writes the full per-run log to `.sentfinder/local/runs/<agent>/<started_ms>.json`
//! (`{record, steps}`, never synced). Older runs only have a summary line in
//! `.sentfinder/local/runs-<agent>.jsonl`; those replay with an empty timeline.
//!
//! The Markdown export is what leaves the device, so it contains only structured metadata and step
//! kinds/times. Scrubbing secrets isn't enough to classify arbitrary task/tool text. The line format of
//! the timeline is parsed again by the viewer (`src/lib/replay.ts`), so change both together.

use std::{io::Read, path::{Path, PathBuf}};

use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};

use crate::activity::{clean_text, ActivityStep, StepKind};
use crate::model::{FeedEvent, FeedKind};
use crate::store::Store;
use crate::util::now_ms;

/// Steps kept per replay (the Engine caps its log at the same number).
pub const MAX_STEPS: usize = 2000;
const SUMMARY_MAX: usize = 300;

/// Marker line the viewer uses to recognise (and read the times of) an exported replay.
pub const META_PREFIX: &str = "<!-- sentfinder-replay v1";

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ReplayUsage {
    #[serde(default)]
    pub input: u64,
    #[serde(default)]
    pub output: u64,
    #[serde(default)]
    pub cache_read: u64,
    #[serde(default)]
    pub cache_write: u64,
}

/// The run summary, read tolerantly: every field has a default so older and newer writers both parse.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ReplayRecord {
    #[serde(default)]
    pub started_ms: i64,
    #[serde(default)]
    pub finished_ms: i64,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub end_reason: Option<String>,
    #[serde(default)]
    pub end_detail: String,
    #[serde(default)]
    pub exit_code: Option<i32>,
    #[serde(default)]
    pub steps: u32,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub usage: Option<ReplayUsage>,
    #[serde(default)]
    pub cost_usd: Option<f64>,
    #[serde(default)]
    pub cost_estimated: bool,
    #[serde(default)]
    pub steered: u32,
    #[serde(default)]
    pub handed_off_to: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct RunLog {
    pub record: ReplayRecord,
    pub steps: Vec<ActivityStep>,
}

#[derive(Debug, Default, Deserialize)]
struct RunFile {
    #[serde(default)]
    record: ReplayRecord,
    #[serde(default)]
    steps: Vec<ActivityStep>,
}

/// `hermes-mac` / `@Hermes-Mac` → `hermes-mac`; anything that could leave the runs folder is refused.
pub fn normalize_agent(agent: &str) -> Result<String> {
    let a = agent.trim().trim_start_matches('@').to_ascii_lowercase();
    if a.is_empty() || !a.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Err(anyhow!("agent handle must be letters, digits, '-' or '_'"));
    }
    Ok(a)
}

pub fn run_log_path(root: &Path, agent: &str, started_ms: i64) -> PathBuf {
    root.join(".sentfinder").join("local").join("runs").join(agent).join(format!("{started_ms}.json"))
}

fn legacy_runs_path(root: &Path, agent: &str) -> PathBuf {
    root.join(".sentfinder").join("local").join(format!("runs-{agent}.jsonl"))
}

/// Load a run: the full step log when present, else the summary record with no steps.
pub fn load_run_log(root: &Path, agent: &str, started_ms: i64) -> Result<RunLog> {
    let agent = normalize_agent(agent)?;
    let path = run_log_path(root, &agent, started_ms);
    match std::fs::read_to_string(&path) {
        Ok(text) => {
        let file: RunFile = serde_json::from_str(&text).map_err(|e| anyhow!("the run log is unreadable: {e}"))?;
        let mut record = file.record;
        if record.started_ms == 0 {
            record.started_ms = started_ms;
        }
        anyhow::ensure!(record.started_ms == started_ms, "run log start time does not match its filename");
        return Ok(finish_log(record, file.steps));
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    let text = std::fs::read_to_string(legacy_runs_path(root, &agent)).unwrap_or_default();
    for line in text.lines().rev() {
        if let Ok(record) = serde_json::from_str::<ReplayRecord>(line)
            && record.started_ms == started_ms
        {
            return Ok(finish_log(record, Vec::new()));
        }
    }
    Err(anyhow!("No recorded run of @{agent} started at {started_ms} on this device (run logs are kept per device)."))
}

/// Re-apply the scrubber to everything that is shown or exported, and cap the step count.
fn finish_log(mut record: ReplayRecord, steps: Vec<ActivityStep>) -> RunLog {
    record.summary = clean_text(&record.summary, SUMMARY_MAX, false);
    record.end_detail = clean_text(&record.end_detail, SUMMARY_MAX, false);
    record.model = record.model.map(|s| clean_text(&s, 80, false));
    record.handed_off_to = record.handed_off_to.and_then(|s| normalize_agent(&s).ok());
    record.end_reason = record.end_reason.filter(|s| end_reason_label(Some(s)) != "Ended");
    let skip = steps.len().saturating_sub(MAX_STEPS);
    let steps: Vec<ActivityStep> = steps.into_iter().skip(skip).map(|step| {
        if step.kind == StepKind::Output {
            ActivityStep { title: "Output omitted".into(), detail: String::new(), ..step }
        } else {
            step.sanitized()
        }
    }).collect();
    if record.steps == 0 {
        record.steps = steps.len() as u32;
    }
    RunLog { record, steps }
}

pub fn end_reason_label(reason: Option<&str>) -> &'static str {
    match reason {
        Some("completed") => "Completed",
        Some("failed") => "Failed",
        Some("interrupted") => "Interrupted",
        Some("timed_out") => "Timed out",
        Some("stopped") => "Stopped",
        Some("spawn_error") => "Could not start",
        _ => "Ended",
    }
}

pub fn kind_label(kind: StepKind) -> &'static str {
    match kind {
        StepKind::Received => "Received",
        StepKind::Started => "Started",
        StepKind::Tool => "Tool",
        StepKind::Command => "Command",
        StepKind::Message => "Message",
        StepKind::Output => "Output",
        StepKind::Error => "Error",
        StepKind::Control => "Control",
        StepKind::Finished => "Finished",
    }
}

/// `2026-12-05 03:00:01 UTC` from epoch milliseconds (no time-zone database needed).
pub fn format_utc(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // Howard Hinnant's civil-from-days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02} UTC", rem / 3600, rem % 3600 / 60, rem % 60)
}

/// `1:05` under an hour, `1:02:03` from an hour on.
pub fn format_clock(ms: i64) -> String {
    let s = (ms.max(0) / 1000) as u64;
    let (h, m, sec) = (s / 3600, s % 3600 / 60, s % 60);
    if h > 0 { format!("{h}:{m:02}:{sec:02}") } else { format!("{m}:{sec:02}") }
}

fn format_duration(ms: i64) -> String {
    let s = (ms.max(0) / 1000) as u64;
    match (s / 3600, s % 3600 / 60, s % 60) {
        (0, 0, sec) => format!("{sec}s"),
        (0, m, sec) => format!("{m}m {sec}s"),
        (h, m, _) => format!("{h}h {m}m"),
    }
}

/// Redacted Markdown of a run. Contains no raw command output.
pub fn render_markdown(agent: &str, log: &RunLog) -> String {
    let agent = normalize_agent(agent).unwrap_or_else(|_| "agent".into());
    let r = &log.record;
    let first_ts = log.steps.iter().map(|s| s.ts).find(|t| *t > 0).unwrap_or(r.started_ms);
    let base = if r.started_ms > 0 { r.started_ms } else { first_ts };
    let mut md = format!("# 📼 Run replay — @{agent}\n{META_PREFIX} started_ms={} finished_ms={} -->\n\n", r.started_ms, r.finished_ms);
    md.push_str(&format!("- **Result:** {}\n", end_reason_label(r.end_reason.as_deref())));

    if r.started_ms > 0 {
        md.push_str(&format!("- **Started:** {}\n", format_utc(r.started_ms)));
    }
    if r.finished_ms > r.started_ms && r.started_ms > 0 {
        md.push_str(&format!("- **Duration:** {}\n", format_duration(r.finished_ms - r.started_ms)));
    }

    if let Some(u) = &r.usage {
        md.push_str(&format!("- **Tokens:** {} in · {} out\n", u.input, u.output));
    }
    if let Some(cost) = r.cost_usd {
        md.push_str(&format!("- **Cost:** ${cost:.4}{}\n", if r.cost_estimated { " (estimated)" } else { "" }));
    }
    if r.steered > 0 {
        md.push_str(&format!("- **Steered:** {} time{}\n", r.steered, if r.steered == 1 { "" } else { "s" }));
    }
    if r.handed_off_to.is_some() {
        md.push_str("- **Handed off:** Yes\n");
    }
    md.push_str(&format!("- **Steps:** {}\n", log.steps.len().max(r.steps as usize)));

    md.push_str("\n## Timeline\n\n");
    if log.steps.is_empty() {
        md.push_str("_No step log was recorded for this run._\n");
    }
    for (i, step) in log.steps.iter().rev().take(MAX_STEPS).rev().enumerate() {
        let offset = if step.ts > 0 { step.ts.saturating_sub(base) } else { 0 };
        let suffix = if step.kind == StepKind::Output { " — output omitted" } else { "" };
        md.push_str(&format!("{}. `+{}` **{}**{suffix}\n", i + 1, format_clock(offset), kind_label(step.kind)));
    }
    md.push_str("\n---\n_Exported from SentFinder. Task text, commands, messages and raw output are not included._\n");
    md
}

/// One-line feed summary from structured information only.
pub fn share_summary(log: &RunLog) -> String {
    format!("{} · {} steps", end_reason_label(log.record.end_reason.as_deref()), log.steps.len().max(log.record.steps as usize))
}

/// Post `📼 Run replay: @agent — <summary>` with the Markdown as a `.txt` attachment.
/// (`.txt` is on the attachment allow-list of every 0.3.x peer; `.md` is not.)
/// The message carries no mentions on purpose: sharing a replay must never wake the agent it is about.
pub fn share_to_workspace(store: &Store, author: &str, device_id: &str, agent: &str, log: &RunLog) -> Result<FeedEvent> {
    let agent = normalize_agent(agent)?;
    let attachment = store.save_attachment_bytes(render_markdown(&agent, log).as_bytes(), "txt")?;
    let ev = FeedEvent {
        id: uuid::Uuid::now_v7().to_string(),
        ts: now_ms(),
        kind: FeedKind::Message,
        author: author.to_string(),
        device_id: device_id.to_string(),
        text: format!("📼 Run replay: @{agent} — {}", share_summary(log)),
        mentions: vec![],
        to_agents: vec![],
        attachments: vec![attachment],
        task_id: None,
        approval_id: None,
        pipeline_run_id: None,
        report_path: None,
    };
    store.append_event(ev.clone())?;
    Ok(ev)
}

/// Read the same bounded content-addressed text written by the share path.
pub fn read_shared_run(store: &Store, id: &str) -> Result<String> {
    use anyhow::{Context, ensure};
    const LIMIT: u64 = 256 * 1024;
    let digest = id.strip_suffix(".txt").filter(|stem| {
        stem.len() == 16 && stem.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    }).ok_or_else(|| anyhow!("Invalid replay attachment ID."))?;
    let path = store.attachment_path(id)?;
    let root = store.root().canonicalize()?;
    let path = path.canonicalize().context("Replay attachment not available yet. Try again after sync.")?;
    ensure!(path == root.join(".sentfinder").join("attachments").join(id), "Invalid replay attachment path.");
    let mut bytes = Vec::new();
    std::fs::File::open(path)?.take(LIMIT + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= LIMIT, "Replay attachment is too large.");
    ensure!(crate::sha256_hex(&bytes).starts_with(digest), "Replay attachment checksum did not match.");
    let text = String::from_utf8(bytes)?;
    ensure!(text.lines().nth(1).is_some_and(|line| line.starts_with(META_PREFIX)), "This attachment is not a SentFinder run replay.");
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(ts: i64, kind: StepKind, title: &str, detail: &str) -> ActivityStep {
        ActivityStep { ts, kind, title: title.into(), detail: detail.into() }
    }

    fn sample() -> RunLog {
        RunLog {
            record: ReplayRecord {
                started_ms: 1_796_439_601_000,
                finished_ms: 1_796_439_601_000 + 123_000,
                summary: "Fix the login bug (t-1)".into(),
                end_reason: Some("completed".into()),
                steps: 4,
                model: Some("claude-sonnet-5".into()),
                usage: Some(ReplayUsage { input: 1200, output: 340, ..Default::default() }),
                cost_usd: Some(0.0123),
                cost_estimated: true,
                ..Default::default()
            },
            steps: vec![
                step(1_796_439_601_000, StepKind::Received, "Fix the login bug", ""),
                step(1_796_439_603_000, StepKind::Command, "$ cargo test", ""),
                step(1_796_439_650_000, StepKind::Output, "test result", "running 3 tests\ntest a ... ok\npassword=hunter2hunter2"),
                step(1_796_439_724_000, StepKind::Message, "Done — all tests pass", "Done — all tests pass.\nSecond line."),
            ],
        }
    }

    #[test]
    fn replay_export_drops_unclassified_freeform_text() {
        let mut log = sample();
        log.record.summary = "undisclosed task prompt".into();
        log.record.end_reason = Some("failed".into());
        log.record.end_detail = "undisclosed process error".into();
        log.steps[1].title = "undisclosed command arguments".into();
        log.steps[3].detail = "undisclosed agent text".into();
        let md = render_markdown("hermes", &log);
        assert!(!md.contains("undisclosed"), "{md}");
        assert!(!share_summary(&log).contains("undisclosed"));
        assert!(md.contains("**Command**") && md.contains("**Message**"));
    }

    #[test]
    fn local_replay_never_returns_raw_output_steps() {
        let d = tempfile::tempdir().unwrap();
        let log = sample();
        let p = run_log_path(d.path(), "hermes", log.record.started_ms);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, serde_json::to_vec(&log).unwrap()).unwrap();
        let loaded = load_run_log(d.path(), "hermes", log.record.started_ms).unwrap();
        assert_eq!(loaded.steps[2].title, "Output omitted");
        assert!(loaded.steps[2].detail.is_empty());
    }

    #[test]
    fn markdown_has_header_timeline_and_no_raw_output() {
        let md = render_markdown("@Hermes-Mac", &sample());
        assert!(md.starts_with("# 📼 Run replay — @hermes-mac\n<!-- sentfinder-replay v1 started_ms=1796439601000 finished_ms=1796439724000 -->\n"));
        assert!(md.contains("- **Result:** Completed\n"));
        assert!(md.contains("- **Started:** 2026-12-05 03:00:01 UTC\n"), "{md}");
        assert!(md.contains("- **Duration:** 2m 3s\n"));
        assert!(md.contains("- **Tokens:** 1200 in · 340 out\n"));
        assert!(md.contains("- **Cost:** $0.0123 (estimated)\n"));
        assert!(md.contains("1. `+0:00` **Received**\n"));
        assert!(md.contains("2. `+0:02` **Command**\n"));
        assert!(md.contains("3. `+0:49` **Output** — output omitted\n"));
        assert!(md.contains("4. `+2:03` **Message**\n"), "{md}");
        for leaked in ["running 3 tests", "test a ... ok", "hunter2"] {
            assert!(!md.contains(leaked), "raw output leaked: {leaked}");
        }
    }

    #[test]
    fn markdown_redacts_secrets_in_titles_and_details_even_if_the_log_was_not_scrubbed() {
        let mut log = sample();
        log.steps[1] = step(1_796_439_603_000, StepKind::Command, "$ curl -H 'Authorization: Bearer sk-abcdefghijklmnopqrstuvwxyz123456' x", "");
        log.steps[3] = step(1_796_439_724_000, StepKind::Message, "ok", "token=ghp_abcdefghijklmnopqrstuvwxyz0123456789");
        let md = render_markdown("hermes", &log);
        assert!(!md.contains("sk-abcdefghijklmnopqrstuvwxyz123456"), "{md}");
        assert!(!md.contains("ghp_abcdefghijklmnopqrstuvwxyz0123456789"), "{md}");
    }

    #[test]
    fn markdown_without_steps_says_so() {
        let log = RunLog { record: ReplayRecord { started_ms: 5, end_reason: Some("failed".into()), end_detail: "exit 2".into(), ..Default::default() }, steps: vec![] };
        let md = render_markdown("a", &log);
        assert!(md.contains("- **Result:** Failed\n"), "{md}");
        assert!(md.contains("_No step log was recorded for this run._"));
    }

    #[test]
    fn hour_long_offsets_and_dates_format() {
        assert_eq!(format_clock(3_723_000), "1:02:03");
        assert_eq!(format_clock(65_000), "1:05");
        assert_eq!(format_clock(-5), "0:00");
        assert_eq!(format_utc(0), "1970-01-01 00:00:00 UTC");
        assert_eq!(format_utc(951_782_400_000), "2000-02-29 00:00:00 UTC");
    }

    #[test]
    fn agent_names_cannot_escape_the_runs_folder() {
        assert_eq!(normalize_agent("@Hermes-Mac").unwrap(), "hermes-mac");
        for bad in ["", "..", "a/b", "a\\b", "a b", "../x"] {
            assert!(normalize_agent(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn loads_the_full_log_and_falls_back_to_the_summary_record() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let full = run_log_path(root, "hermes", 1000);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(
            &full,
            serde_json::json!({
                "record": { "started_ms": 1000, "finished_ms": 2000, "summary": "s", "end_reason": "stopped", "end_detail": "", "exit_code": null, "steps": 2, "future_field": 1 },
                "steps": [ { "ts": 1000, "kind": "received", "title": "hi", "detail": "" }, { "ts": 1500, "kind": "message", "title": "bye", "detail": "bye!" } ]
            })
            .to_string(),
        )
        .unwrap();
        let log = load_run_log(root, "@Hermes", 1000).unwrap();
        assert_eq!(log.steps.len(), 2);
        assert_eq!(log.record.end_reason.as_deref(), Some("stopped"));

        let legacy = legacy_runs_path(root, "hermes");
        std::fs::write(&legacy, "{\"started_ms\":7,\"finished_ms\":9,\"summary\":\"old\",\"end_reason\":\"completed\",\"end_detail\":\"\",\"exit_code\":0,\"steps\":3}\nnot json\n").unwrap();
        let old = load_run_log(root, "hermes", 7).unwrap();
        assert!(old.steps.is_empty());
        assert_eq!((old.record.summary.as_str(), old.record.steps), ("old", 3));

        let missing = load_run_log(root, "hermes", 8).unwrap_err().to_string();
        assert!(missing.contains("No recorded run"), "{missing}");
        assert!(load_run_log(root, "../etc", 1).is_err());
    }

    #[test]
    fn sharing_posts_a_feed_message_with_the_markdown_attachment_and_wakes_nobody() {
        use crate::model::{ConnectionMode, Device, Platform};
        let d = tempfile::tempdir().unwrap();
        let host = Device { id: "dev".into(), name: "Box".into(), platform: Platform::Windows, connection: ConnectionMode::Local, ping_ms: None, last_seen_timestamp: 0, is_host: true };
        let store = Store::init(d.path(), "Crew", host).unwrap();
        let ev = share_to_workspace(&store, "user@Box", "dev", "@Hermes", &sample()).unwrap();
        assert_eq!(ev.text, "📼 Run replay: @hermes — Completed · 4 steps");
        assert!(ev.mentions.is_empty() && ev.to_agents.is_empty(), "sharing must not wake the agent");
        assert_eq!(ev.attachments.len(), 1);
        assert!(ev.attachments[0].ends_with(".txt"));
        let saved = std::fs::read_to_string(store.attachment_path(&ev.attachments[0]).unwrap()).unwrap();
        assert_eq!(saved, render_markdown("hermes", &sample()));
        assert!(store.read_feed(None, None).unwrap().iter().any(|e| e.id == ev.id));
        assert!(share_to_workspace(&store, "u", "dev", "../x", &sample()).is_err());
    }

    #[test]
    fn loaded_steps_are_scrubbed_again_and_capped() {
        let d = tempfile::tempdir().unwrap();
        let p = run_log_path(d.path(), "a", 1);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        let steps: Vec<_> = (0..MAX_STEPS + 5)
            .map(|i| serde_json::json!({ "ts": i, "kind": "tool", "title": if i == MAX_STEPS + 4 { "key=sk-abcdefghijklmnopqrstuvwxyz123456" } else { "t" }, "detail": "" }))
            .collect();
        std::fs::write(&p, serde_json::json!({ "record": { "started_ms": 1 }, "steps": steps }).to_string()).unwrap();
        let log = load_run_log(d.path(), "a", 1).unwrap();
        assert_eq!(log.steps.len(), MAX_STEPS);
        assert!(!log.steps.last().unwrap().title.contains("sk-abcdefghijklmnopqrstuvwxyz123456"));
    }
}
