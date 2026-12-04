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
}

impl AgentActivity {
    /// Enforce the size limits and scrub the output before it is stored or synced.
    pub fn sanitized(mut self) -> Self {
        self.summary = truncate_chars(&self.summary, SUMMARY_MAX_CHARS);
        let joined = self.tail.join("\n");
        self.tail = clean_tail(&joined);
        self.command = program_name(&self.command);
        self
    }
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
            if SECRET_KEYS.iter().any(|s| key.ends_with(s)) {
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
}
