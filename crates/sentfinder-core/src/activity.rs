//! Live "what is this agent doing" records, synced between devices.
//!
//! The device that runs an agent (CLI or in-app autopilot) writes
//! `.sentfinder/activity/<agent>.json`; the normal file sync carries it to every peer so any
//! device can show what a remote agent is up to. Only the program name of the command and the
//! last few (ANSI-stripped, secret-redacted) output lines are ever stored.

use anyhow::Result;
use serde::{Deserialize, Serialize};

/// Max output lines kept in [`AgentActivity::tail`].
pub const TAIL_MAX_LINES: usize = 40;
/// Max characters per tail line.
pub const TAIL_MAX_CHARS: usize = 400;
/// Max characters of [`AgentActivity::summary`].
pub const SUMMARY_MAX_CHARS: usize = 200;
/// Max entries in [`AgentActivity::steps`] (the newest are kept).
pub const STEPS_MAX: usize = 60;
/// Max entries in [`AgentActivity::queue`].
pub const QUEUE_MAX: usize = 20;
/// Max characters of [`ActivityStep::title`].
pub const STEP_TITLE_MAX: usize = 160;
/// Max characters of [`ActivityStep::detail`].
pub const STEP_DETAIL_MAX: usize = 600;
/// Max characters of free-text reasons/details (`pause_reason`, `end_detail`).
pub const REASON_MAX_CHARS: usize = 300;

/// What a live [`ActivityStep`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepKind {
    Received,
    Started,
    Tool,
    Command,
    #[default]
    Message,
    Output,
    Error,
    Control,
    Finished,
}

/// One redacted, size-limited line of what the running agent is doing.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ActivityStep {
    #[serde(default)]
    pub ts: i64,
    #[serde(default)]
    pub kind: StepKind,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub detail: String,
}

impl ActivityStep {
    /// Build a step with the size limits and secret scrubbing already applied.
    pub fn new(ts: i64, kind: StepKind, title: &str, detail: &str) -> Self {
        ActivityStep { ts, kind, title: clean_text(title, STEP_TITLE_MAX, false), detail: clean_text(detail, STEP_DETAIL_MAX, true) }
    }

    pub fn sanitized(self) -> Self {
        ActivityStep::new(self.ts, self.kind, &self.title, &self.detail)
    }
}

/// An inbox item that was received but has not started running yet.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct QueuedItem {
    #[serde(default)]
    pub event_id: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub from: String,
    #[serde(default)]
    pub received_ms: i64,
}

/// Why the last run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EndReason {
    Completed,
    Failed,
    Interrupted,
    TimedOut,
    Stopped,
    SpawnError,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ActivityState {
    #[default]
    Idle,
    Waking,
    Running,
    Done,
    Failed,
    Paused,
}

impl ActivityState {
    /// The agent is (about to be) doing something right now.
    pub fn is_busy(self) -> bool {
        matches!(self, ActivityState::Waking | ActivityState::Running)
    }
}

/// Note: not the same type as [`crate::AgentActivity`] in the digest (that one counts messages);
/// this one lives at `sentfinder_core::activity::AgentActivity`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct AgentActivity {
    pub agent: String,
    #[serde(default)]
    pub device_id: String,
    #[serde(default)]
    pub device_name: String,
    /// "macos" | "windows" | "linux" | "ios" | "unknown"
    #[serde(default)]
    pub platform: String,
    #[serde(default)]
    pub state: ActivityState,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub from: Vec<String>,
    #[serde(default)]
    pub task_ids: Vec<String>,
    #[serde(default)]
    pub event_ids: Vec<String>,
    #[serde(default)]
    pub started_ms: i64,
    #[serde(default)]
    pub updated_ms: i64,
    #[serde(default)]
    pub finished_ms: Option<i64>,
    #[serde(default)]
    pub exit_code: Option<i32>,
    /// Wake-ups in the last 24 hours.
    #[serde(default)]
    pub runs_today: u32,
    #[serde(default)]
    pub tail: Vec<String>,
    /// Program name only (e.g. "hermes"); never arguments.
    #[serde(default)]
    pub command: String,
    /// What the running agent is doing, newest last (at most [`STEPS_MAX`]).
    #[serde(default)]
    pub steps: Vec<ActivityStep>,
    /// Received but not started yet (at most [`QUEUE_MAX`]).
    #[serde(default)]
    pub queue: Vec<QueuedItem>,
    #[serde(default)]
    pub paused: bool,
    #[serde(default)]
    pub paused_by: Option<String>,
    #[serde(default)]
    pub pause_reason: Option<String>,
    #[serde(default)]
    pub paused_ms: Option<i64>,
    /// Last time a new step or output line appeared.
    #[serde(default)]
    pub last_progress_ms: i64,
    #[serde(default)]
    pub stalled_since_ms: Option<i64>,
    #[serde(default)]
    pub end_reason: Option<EndReason>,
    #[serde(default)]
    pub end_detail: String,
    /// Model override this agent runs with (if configured).
    #[serde(default)]
    pub model: Option<String>,
}

impl AgentActivity {
    /// Enforce the size limits and scrub the output before it is stored or synced.
    pub fn sanitized(mut self) -> Self {
        self.summary = truncate_chars(&self.summary, SUMMARY_MAX_CHARS);
        let joined = self.tail.join("\n");
        self.tail = clean_tail(&joined);
        self.command = program_name(&self.command);
        let skip = self.steps.len().saturating_sub(STEPS_MAX);
        self.steps = self.steps.drain(skip..).map(ActivityStep::sanitized).collect();
        self.queue.truncate(QUEUE_MAX);
        for q in &mut self.queue {
            q.summary = clean_text(&q.summary, SUMMARY_MAX_CHARS, false);
            q.from = clean_text(&q.from, 80, false);
        }
        self.pause_reason = self.pause_reason.take().map(|r| clean_text(&r, REASON_MAX_CHARS, false));
        self.paused_by = self.paused_by.take().map(|r| clean_text(&r, 80, false));
        self.end_detail = clean_text(&self.end_detail, REASON_MAX_CHARS, false);
        self.model = self.model.take().map(|m| clean_text(&m, 80, false)).filter(|m| !m.is_empty());
        self
    }
}

/// ANSI-stripped, control-char-free, secret-redacted text of at most `max` characters.
/// `multiline = false` flattens line breaks into single spaces.
pub fn clean_text(raw: &str, max: usize, multiline: bool) -> String {
    let stripped = strip_ansi(raw);
    let lines: Vec<String> = stripped
        .split('\n')
        .map(|l| {
            let l: String = l.chars().map(|c| if c == '\t' { ' ' } else { c }).filter(|c| !c.is_control()).collect();
            redact(l.trim()).trim().to_string()
        })
        .filter(|l| !l.is_empty())
        .collect();
    let joined = lines.join(if multiline { "\n" } else { " " });
    truncate_chars(&joined, max)
}

/// File name (without directory) for an agent's activity record.
pub fn activity_file(agent: &str) -> String {
    let clean: String = agent
        .trim()
        .trim_start_matches('@')
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' { c } else { '_' })
        .collect();
    let clean = clean.trim_matches('.');
    format!("{}.json", if clean.is_empty() { "agent" } else { clean })
}

/// "C:\Tools\hermes.exe" / "/usr/bin/hermes" / "hermes" → "hermes".
pub fn program_name(command: &str) -> String {
    let first = command.split_whitespace().next().unwrap_or("");
    let base = first.rsplit(['/', '\\']).next().unwrap_or(first);
    let lower = base.to_ascii_lowercase();
    for ext in [".exe", ".cmd", ".bat", ".com", ".ps1"] {
        if lower.ends_with(ext) {
            return base[..base.len() - ext.len()].to_string();
        }
    }
    base.to_string()
}

pub fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// Remove ANSI escape sequences (CSI, OSC, and other two-byte escapes).
pub fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        match it.peek().copied() {
            // CSI: ESC [ params... final byte 0x40..=0x7e
            Some('[') => {
                it.next();
                for n in it.by_ref() {
                    if ('\u{40}'..='\u{7e}').contains(&n) {
                        break;
                    }
                }
            }
            // OSC: ESC ] ... BEL or ESC \
            Some(']') => {
                it.next();
                while let Some(n) = it.next() {
                    if n == '\u{7}' {
                        break;
                    }
                    if n == '\u{1b}' {
                        if it.peek() == Some(&'\\') {
                            it.next();
                        }
                        break;
                    }
                }
            }
            // Charset designation / other 3-byte escapes (ESC ( B, ESC # 8 …)
            Some('(' | ')' | '*' | '+' | '#' | '%') => {
                it.next();
                it.next();
            }
            // Two-byte escape (ESC c, ESC 7 …)
            Some(_) => {
                it.next();
            }
            None => {}
        }
    }
    out
}

const SECRET_PREFIXES: &[&str] = &["sk-", "ghp_", "gho_", "ghu_", "ghs_", "github_pat_", "xoxb-", "xoxp-", "xoxa-", "AKIA", "AIza", "eyJ"];
const SECRET_KEYS: &[&str] = &["api_key", "apikey", "api-key", "token", "secret", "password", "passwd", "authorization", "auth_token"];

/// Mask obvious credentials (well-known token prefixes, `key=value` pairs with a sensitive key,
/// `Bearer <token>`) in one line of agent output.
pub fn redact(line: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut redact_next = false;
    for word in line.split(' ') {
        let lower = word.to_ascii_lowercase();
        if redact_next && !word.is_empty() {
            if lower == "bearer" || lower == "basic" {
                out.push(word.to_string());
            } else {
                out.push("[redacted]".into());
                redact_next = false;
            }
            continue;
        }
        let trimmed = word.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-');
        if lower == "bearer" {
            redact_next = true;
            out.push(word.to_string());
            continue;
        }
        if let Some((k, v)) = word.split_once(['=', ':']) {
            let key = k.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-').to_ascii_lowercase();
            let value = v.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-');
            let credential_value = value.len() >= 16 && SECRET_PREFIXES.iter().any(|p| value.starts_with(p));
            if credential_value || SECRET_KEYS.iter().any(|s| key.ends_with(s)) {
                if v.is_empty() {
                    redact_next = true; // `token: value`
                    out.push(word.to_string());
                } else {
                    out.push(format!("{k}{}[redacted]", &word[k.len()..k.len() + 1]));
                }
                continue;
            }
        }
        if trimmed.len() >= 16 && SECRET_PREFIXES.iter().any(|p| trimmed.starts_with(p)) {
            out.push(word.replacen(trimmed, "[redacted]", 1));
            continue;
        }
        out.push(word.to_string());
    }
    out.join(" ")
}

/// Turn raw process output into the stored tail: ANSI stripped, carriage-return progress
/// collapsed to the last frame, control chars dropped, secrets masked, blank lines skipped,
/// each line ≤ [`TAIL_MAX_CHARS`], at most [`TAIL_MAX_LINES`] lines (the newest).
pub fn clean_tail(raw: &str) -> Vec<String> {
    let stripped = strip_ansi(raw);
    let mut lines: Vec<String> = stripped
        .split('\n')
        .map(|l| {
            let l = l.trim_end_matches('\r');
            let l = l.rsplit('\r').next().unwrap_or(l);
            let l: String = l.chars().filter(|c| !c.is_control() || *c == '\t').collect();
            truncate_chars(redact(l.trim_end()).trim_end(), TAIL_MAX_CHARS)
        })
        .filter(|l| !l.trim().is_empty())
        .collect();
    if lines.len() > TAIL_MAX_LINES {
        lines.drain(..lines.len() - TAIL_MAX_LINES);
    }
    lines
}

/// Serialize for storage (pretty, stable).
pub fn to_bytes(a: &AgentActivity) -> Result<Vec<u8>> {
    Ok(serde_json::to_vec_pretty(a)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_serializes_lowercase() {
        assert_eq!(serde_json::to_string(&ActivityState::Running).unwrap(), "\"running\"");
        assert_eq!(serde_json::from_str::<ActivityState>("\"waking\"").unwrap(), ActivityState::Waking);
    }

    #[test]
    fn ansi_is_stripped() {
        assert_eq!(strip_ansi("\u{1b}[1;32mgreen\u{1b}[0m text"), "green text");
        assert_eq!(strip_ansi("a\u{1b}]0;title\u{7}b"), "ab");
        assert_eq!(strip_ansi("a\u{1b}]8;;http://x\u{1b}\\link\u{1b}]8;;\u{1b}\\"), "alink");
        assert_eq!(strip_ansi("x\u{1b}(By"), "xy");
        assert_eq!(strip_ansi("naïve ✓"), "naïve ✓");
    }

    #[test]
    fn tail_is_bounded_and_cleaned() {
        let mut raw = String::new();
        for i in 0..100 {
            raw.push_str(&format!("line {i}\n\n"));
        }
        raw.push_str(&"x".repeat(1000));
        raw.push('\n');
        raw.push_str("progress 10%\rprogress 100%\n");
        let t = clean_tail(&raw);
        assert_eq!(t.len(), TAIL_MAX_LINES);
        assert_eq!(t.last().unwrap(), "progress 100%");
        assert!(t.iter().all(|l| l.chars().count() <= TAIL_MAX_CHARS));
        assert!(t.iter().any(|l| l.ends_with('…')));
        assert!(clean_tail("\n  \n").is_empty());
    }

    #[test]
    fn secrets_are_redacted() {
        let r = redact("using key sk-abcdefghijklmnopqrstuvwx now");
        assert!(!r.contains("abcdefgh") && r.contains("[redacted]"), "{r}");
        assert!(!redact("OPENAI_API_KEY=abc123").contains("abc123"));
        assert!(!redact("Authorization: Bearer abc.def.ghi").contains("abc.def"));
        assert!(!redact("curl -H 'Authorization: Bearer abc.def.ghi'").contains("abc.def"));
        assert!(!redact("token: hunter2").contains("hunter2"));
        assert!(!redact("ghp_abcdefghijklmnopqrstuvwxyz0123456789").contains("abcdefgh"));
        assert_eq!(redact("compiled 3 files in 2s"), "compiled 3 files in 2s");
        assert_eq!(redact("see https://example.com/a:b"), "see https://example.com/a:b");
    }

    #[test]
    fn command_is_program_name_only() {
        assert_eq!(program_name("hermes"), "hermes");
        assert_eq!(program_name("C:\\Users\\x\\bin\\claude.cmd"), "claude");
        assert_eq!(program_name("/usr/local/bin/codex"), "codex");
        assert_eq!(program_name("hermes chat -Q -q"), "hermes");
        assert_eq!(program_name(""), "");
    }

    #[test]
    fn file_names_are_safe() {
        assert_eq!(activity_file("@Hermes-Mac"), "hermes-mac.json");
        assert_eq!(activity_file("../x/y"), "_x_y.json");
        assert_eq!(activity_file(".."), "agent.json");
        assert_eq!(activity_file(""), "agent.json");
    }

    #[test]
    fn sanitized_enforces_limits() {
        let a = AgentActivity {
            agent: "a".into(),
            summary: "s".repeat(500),
            command: "C:\\bin\\hermes.exe".into(),
            tail: vec!["\u{1b}[31mred\u{1b}[0m".into(); 60],
            ..Default::default()
        }
        .sanitized();
        assert_eq!(a.summary.chars().count(), SUMMARY_MAX_CHARS);
        assert_eq!(a.command, "hermes");
        assert_eq!(a.tail.len(), TAIL_MAX_LINES);
        assert_eq!(a.tail[0], "red");
    }

    #[test]
    fn old_records_without_live_fields_still_parse_and_new_ones_roundtrip() {
        let old: AgentActivity = serde_json::from_str(r#"{"agent":"bot","state":"done","summary":"x"}"#).unwrap();
        assert!(old.steps.is_empty() && old.queue.is_empty() && !old.paused && old.end_reason.is_none());
        let a = AgentActivity {
            agent: "bot".into(),
            steps: vec![ActivityStep::new(5, StepKind::Command, "$ ls", "")],
            queue: vec![QueuedItem { event_id: "e1".into(), summary: "s".into(), from: "alice".into(), received_ms: 9 }],
            paused: true,
            paused_by: Some("hermes".into()),
            end_reason: Some(EndReason::TimedOut),
            ..Default::default()
        };
        let v = serde_json::to_value(&a).unwrap();
        assert_eq!(v["steps"][0]["kind"], "command");
        assert_eq!(v["end_reason"], "timed_out");
        assert_eq!(serde_json::from_value::<AgentActivity>(v).unwrap(), a);
        assert_eq!(serde_json::to_string(&EndReason::SpawnError).unwrap(), "\"spawn_error\"");
        assert_eq!(serde_json::to_string(&StepKind::Received).unwrap(), "\"received\"");
    }

    #[test]
    fn sanitized_caps_and_redacts_steps_and_queue() {
        let steps: Vec<ActivityStep> = (0..80)
            .map(|i| ActivityStep {
                ts: i,
                kind: StepKind::Tool,
                title: format!("t{i} \u{1b}[31m{}\u{1b}[0m", "x".repeat(400)),
                detail: format!("OPENAI_API_KEY=abc123 and sk-abcdefghijklmnopqrstuv {}", "y".repeat(900)),
            })
            .collect();
        let queue: Vec<QueuedItem> = (0..30)
            .map(|i| QueuedItem { event_id: format!("e{i}"), summary: "q".repeat(500), from: "a".into(), received_ms: i })
            .collect();
        let a = AgentActivity {
            agent: "bot".into(),
            steps,
            queue,
            pause_reason: Some("token: hunter2 ".repeat(40)),
            end_detail: "d".repeat(900),
            ..Default::default()
        }
        .sanitized();
        assert_eq!(a.steps.len(), STEPS_MAX);
        assert_eq!(a.steps[0].ts, 20, "newest steps are kept");
        assert!(a.steps.iter().all(|s| s.title.chars().count() <= STEP_TITLE_MAX && s.detail.chars().count() <= STEP_DETAIL_MAX));
        assert!(a.steps.iter().all(|s| !s.title.contains('\u{1b}') && !s.detail.contains("abc123") && !s.detail.contains("abcdefghijklmnopqrstuv")));
        assert_eq!(a.queue.len(), QUEUE_MAX);
        assert_eq!(a.queue[0].event_id, "e0");
        assert!(a.queue.iter().all(|q| q.summary.chars().count() <= SUMMARY_MAX_CHARS));
        assert!(!a.pause_reason.unwrap().contains("hunter2"));
        assert!(a.end_detail.chars().count() <= REASON_MAX_CHARS);
    }

    #[test]
    fn clean_text_flattens_or_keeps_lines() {
        assert_eq!(clean_text("a\n\n b", 50, false), "a b");
        assert_eq!(clean_text("a\n\nb", 50, true), "a\nb");
        assert_eq!(clean_text("password=hunter2\nok", 50, true), "password=[redacted]\nok");
    }
}
