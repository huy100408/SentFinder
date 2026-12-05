//! Turns the structured output of agent CLIs into redacted [`ActivityStep`]s.
//!
//! Autopilot starts the agent with its JSON-lines mode (`hermes chat --format stream-json`,
//! `claude -p --output-format stream-json --verbose`, `codex exec --json`). Each line the agent
//! writes is fed to a [`StreamParser`]. Only what the CLI itself reported is turned into a step
//! (a command it ran, a tool it called, a message it wrote, whether a tool call failed).
//! Command arguments, raw tool output, prompts, environment variables and private reasoning
//! are not copied into activity. Tool errors can contribute a fixed quota status. Unknown JSON
//! produces no steps and plain lines are counted without publishing the text.

use sentfinder_core::activity::{ActivityStep, StepKind, truncate_chars};
use sentfinder_core::usage::{Usage, is_quota_marker};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// Which CLI's JSON dialect to parse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamFormat {
    Hermes,
    Claude,
    Codex,
}

/// What one log line turned into.
#[derive(Debug, Default, PartialEq)]
pub struct Parsed {
    /// The line was a JSON object (so it does not belong in the plain output tail).
    pub json: bool,
    /// The agent showed signs of life (any recognised event, even one without a visible step).
    pub progress: bool,
    pub steps: Vec<ActivityStep>,
    /// Model name reported by the CLI's init event.
    pub model: Option<String>,
    /// Token usage reported by a final/turn-complete event.
    pub usage: Option<Usage>,
    /// Session/thread id the CLI reported (used to resume the run when it is steered).
    pub session_id: Option<String>,
    /// The line shows a rate-limit/quota error or a switch to a backup model.
    pub quota_hit: bool,
    /// A completed tool result or flushed message; a checkpoint for steering.
    pub boundary: bool,
}

const COMMAND_TOOLS: &[&str] = &[
    "terminal",
    "shell",
    "bash",
    "execute_code",
    "execute_command",
    "run_command",
    "run_shell_command",
];
const HIDDEN_ARG_KEYS: &[&str] = &[
    "content",
    "new_string",
    "old_string",
    "text",
    "prompt",
    "data",
    "body",
    "patch",
    "diff",
    "input",
    "command",
    "commands",
    "cmd",
    "code",
    "args",
    "argv",
];
const SECRET_ARG_KEYS: &[&str] = &[
    "token",
    "secret",
    "password",
    "passwd",
    "authorization",
    "api_key",
    "apikey",
    "env",
    "cookie",
];


pub struct StreamParser {
    fmt: StreamFormat,
    /// Hermes streams the answer as text deltas; they become one Message step.
    text: String,
    /// Claude: tool_use id → tool name (to label the result).
    tools: HashMap<String, String>,
    /// Codex: item ids that already produced a step when they started.
    started: HashSet<String>,
}

impl StreamParser {
    pub fn new(fmt: StreamFormat) -> Self {
        StreamParser {
            fmt,
            text: String::new(),
            tools: HashMap::new(),
            started: HashSet::new(),
        }
    }

    pub fn format(&self) -> StreamFormat {
        self.fmt
    }

    /// Parse one output line.
    pub fn feed_line(&mut self, line: &str, now: i64) -> Parsed {
        let line = line.trim();
        if !line.starts_with('{') {
            return Parsed::default();
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            return Parsed::default();
        };
        if !v.is_object() {
            return Parsed::default();
        }
        let mut out = Parsed {
            json: true,
            ..Default::default()
        };
        match self.fmt {
            StreamFormat::Hermes => self.hermes(&v, now, &mut out),
            StreamFormat::Claude => self.claude(&v, now, &mut out),
            StreamFormat::Codex => self.codex(&v, now, &mut out),
        }
        out.boundary |= out.steps.iter().any(|s| matches!(s.kind, StepKind::Output | StepKind::Message));
        out
    }

    /// End of the stream: flush buffered text.
    pub fn finish(&mut self, now: i64) -> Vec<ActivityStep> {
        let mut v = Vec::new();
        self.flush_text(now, &mut v);
        v
    }

    fn flush_text(&mut self, now: i64, steps: &mut Vec<ActivityStep>) {
        let text = std::mem::take(&mut self.text);
        if !text.trim().is_empty() {
            steps.push(message_step(now, &text));
        }
    }

    // ── hermes ──

    fn hermes(&mut self, v: &Value, now: i64, out: &mut Parsed) {
        match str_of(v, "type") {
            "system" => {
                out.progress = true;
                if str_of(v, "subtype") == "init" {
                    out.model = non_empty(str_of(v, "model"));
                    out.session_id = non_empty(str_of(v, "session_id"));
                } else if is_quota_marker(str_of(v, "message")) || is_quota_marker(str_of(v, "text")) {
                    out.quota_hit = true;
                }
            }
            "text" => {
                out.progress = true;
                self.text.push_str(str_of(v, "text"));
            }
            "tool_use" => {
                out.progress = true;
                self.flush_text(now, &mut out.steps);
                let name = str_of(v, "name");
                out.steps.push(tool_use_step(now, name, v.get("input")));
            }
            "tool_result" => {
                out.boundary = true;
                out.progress = true;
                self.flush_text(now, &mut out.steps);
                let is_error = v.get("is_error").and_then(Value::as_bool).unwrap_or(false);
                let name = non_empty(str_of(v, "name")).unwrap_or_else(|| "tool".into());
                let output = v.get("output").map(value_text).unwrap_or_default();
                if is_error && is_quota_marker(&output) {
                    out.quota_hit = true;
                }
                out.steps.push(result_step(
                    now,
                    &name,
                    is_error,
                    v.get("duration_ms").and_then(Value::as_u64),
                    &output,
                ));
            }
            "result" => {
                out.progress = true;
                self.flush_text(now, &mut out.steps);
                let code = v.get("exit_code").and_then(Value::as_i64);
                let error = non_empty(&v.get("error").map(value_text).unwrap_or_default());
                let failed = error.is_some() || code.is_some_and(|c| c != 0);
                if error.as_deref().is_some_and(is_quota_marker) {
                    out.quota_hit = true;
                }
                out.session_id = non_empty(str_of(v, "session_id"));
                out.usage = v.get("tokens").and_then(hermes_usage);
                out.steps.push(finished_step(
                    now,
                    failed,
                    code,
                    v.get("duration_ms").and_then(Value::as_u64),
                    error.as_deref(),
                ));
            }
            _ => {}
        }
    }

    // ── claude ──

    fn claude(&mut self, v: &Value, now: i64, out: &mut Parsed) {
        match str_of(v, "type") {
            "system" => {
                if str_of(v, "subtype") == "init" {
                    out.progress = true;
                    out.model = non_empty(str_of(v, "model"));
                    out.session_id = non_empty(str_of(v, "session_id"));
                }
            }
            "assistant" => {
                out.progress = true;
                let Some(blocks) = v.pointer("/message/content").and_then(Value::as_array) else {
                    return;
                };
                for b in blocks {
                    match str_of(b, "type") {
                        "text" => {
                            let t = str_of(b, "text");
                            if !t.trim().is_empty() {
                                out.steps.push(message_step(now, t));
                            }
                        }
                        "tool_use" => {
                            let name = str_of(b, "name");
                            if let Some(id) = b.get("id").and_then(Value::as_str) {
                                self.tools.insert(id.to_string(), name.to_string());
                            }
                            out.steps.push(tool_use_step(now, name, b.get("input")));
                        }
                        _ => {} // thinking / redacted_thinking: private reasoning is dropped
                    }
                }
            }
            "user" => {
                out.progress = true;
                let Some(blocks) = v.pointer("/message/content").and_then(Value::as_array) else {
                    return;
                };
                for b in blocks.iter().filter(|b| str_of(b, "type") == "tool_result") {
                    out.boundary = true;
                    let is_error = b.get("is_error").and_then(Value::as_bool).unwrap_or(false);
                    let name = b
                        .get("tool_use_id")
                        .and_then(Value::as_str)
                        .and_then(|id| self.tools.get(id).cloned())
                        .unwrap_or_else(|| "tool".into());
                    let output = b.get("content").map(value_text).unwrap_or_default();
                    if is_error && is_quota_marker(&output) {
                        out.quota_hit = true;
                    }
                    out.steps
                        .push(result_step(now, &name, is_error, None, &output));
                }
            }
            "result" => {
                out.progress = true;
                let failed = v.get("is_error").and_then(Value::as_bool).unwrap_or(false);
                let error = if failed {
                    non_empty(&v.get("result").map(value_text).unwrap_or_default())
                } else {
                    None
                };
                if error.as_deref().is_some_and(is_quota_marker) {
                    out.quota_hit = true;
                }
                out.session_id = non_empty(str_of(v, "session_id"));
                out.usage = claude_usage(v);
                out.steps.push(finished_step(
                    now,
                    failed,
                    None,
                    v.get("duration_ms").and_then(Value::as_u64),
                    error.as_deref(),
                ));
            }
            _ => {}
        }
    }

    // ── codex ──

    fn codex(&mut self, v: &Value, now: i64, out: &mut Parsed) {
        let ty = str_of(v, "type");
        match ty {
            "item.started" | "item.completed" => {
                out.progress = true;
                let Some(item) = v.get("item") else { return };
                let completed = ty == "item.completed";
                let id = str_of(item, "id").to_string();
                let seen = !id.is_empty() && self.started.contains(&id);
                match str_of(item, "type") {
                    "command_execution" => {
                        let cmd = str_of(item, "command");
                        if !seen && !cmd.is_empty() {
                            out.steps.push(command_step(now));
                        }
                        if !completed && !id.is_empty() {
                            self.started.insert(id);
                        } else if completed {
                            out.boundary = true;
                            let code = item.get("exit_code").and_then(Value::as_i64);
                            match code {
                                Some(c) if c != 0 => out.steps.push(ActivityStep::new(
                                    now,
                                    StepKind::Error,
                                    &format!("exit {c}"),
                                    "",
                                )),
                                Some(_) => out.steps.push(ActivityStep::new(
                                    now,
                                    StepKind::Output,
                                    "exit 0",
                                    "",
                                )),
                                None => {}
                            }
                        }
                    }
                    "agent_message" => {
                        if completed {
                            let t = str_of(item, "text");
                            if !t.trim().is_empty() {
                                out.steps.push(message_step(now, t));
                            }
                        }
                    }
                    "mcp_tool_call" => {
                        if !seen {
                            let (server, tool) = (str_of(item, "server"), str_of(item, "tool"));
                            let name = if server.is_empty() {
                                tool.to_string()
                            } else {
                                format!("{server}/{tool}")
                            };
                            out.steps.push(ActivityStep::new(
                                now,
                                StepKind::Tool,
                                &name,
                                &compact_args(item.get("arguments")),
                            ));
                        }
                        if !completed && !id.is_empty() {
                            self.started.insert(id);
                        } else if completed {
                            out.boundary = true;
                            let (kind, title) = if str_of(item, "status") == "failed" {
                                (StepKind::Error, "tool call failed")
                            } else {
                                (StepKind::Output, "tool call done")
                            };
                            out.steps.push(ActivityStep::new(now, kind, title, ""));
                        }
                    }
                    _ => {} // reasoning and everything else is ignored
                }
            }
            "turn.failed" => {
                out.progress = true;
                let msg = v
                    .pointer("/error/message")
                    .and_then(Value::as_str)
                    .unwrap_or("turn failed");
                if is_quota_marker(msg) {
                    out.quota_hit = true;
                }
                out.steps.push(ActivityStep::new(
                    now,
                    StepKind::Error,
                    "Turn failed",
                    error_status(msg),
                ));
            }
            "error" => {
                out.progress = true;
                let msg = v.get("message").and_then(Value::as_str).unwrap_or("error");
                if is_quota_marker(msg) {
                    out.quota_hit = true;
                }
                out.steps.push(ActivityStep::new(
                    now,
                    StepKind::Error,
                    "Error",
                    error_status(msg),
                ));
            }
            "thread.started" => {
                out.progress = true;
                out.session_id = non_empty(str_of(v, "thread_id"));
            }
            "turn.completed" => {
                out.progress = true;
                out.usage = codex_usage(v.get("usage"));
            }
            "turn.started" => out.progress = true,
            _ => {}
        }
    }
}

// ── usage extraction ──

fn num(v: &Value, key: &str) -> u64 {
    v.get(key).and_then(Value::as_u64).unwrap_or(0)
}

/// hermes `result.tokens {input, output, total, cache_read, cache_write}`.
fn hermes_usage(t: &Value) -> Option<Usage> {
    let u = Usage {
        input: num(t, "input"),
        output: num(t, "output"),
        cache_read: num(t, "cache_read"),
        cache_write: num(t, "cache_write"),
        reported_cost_usd: None,
    };
    // Only a `total` (no split): count it as input so the run still shows token use.
    let u = if u.total_tokens() == 0 && num(t, "total") > 0 { Usage { input: num(t, "total"), ..u } } else { u };
    (!u.is_empty()).then_some(u)
}

/// claude `result.usage {input_tokens, output_tokens, cache_read_input_tokens,
/// cache_creation_input_tokens}` and `result.total_cost_usd`.
fn claude_usage(v: &Value) -> Option<Usage> {
    let t = v.get("usage").cloned().unwrap_or(Value::Null);
    let u = Usage {
        input: num(&t, "input_tokens"),
        output: num(&t, "output_tokens"),
        cache_read: num(&t, "cache_read_input_tokens"),
        cache_write: num(&t, "cache_creation_input_tokens"),
        reported_cost_usd: v.get("total_cost_usd").and_then(Value::as_f64).filter(|c| c.is_finite() && *c >= 0.0),
    };
    (!u.is_empty()).then_some(u)
}

/// codex `turn.completed.usage {input_tokens (includes cached), cached_input_tokens, output_tokens}`.
fn codex_usage(t: Option<&Value>) -> Option<Usage> {
    let t = t?;
    let cached = num(t, "cached_input_tokens");
    let u = Usage {
        input: num(t, "input_tokens").saturating_sub(cached),
        output: num(t, "output_tokens"),
        cache_read: cached,
        cache_write: 0,
        reported_cost_usd: None,
    };
    (!u.is_empty()).then_some(u)
}

// ── step builders ──

fn str_of<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

fn non_empty(s: &str) -> Option<String> {
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_string())
}

fn first_line(s: &str) -> &str {
    s.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("")
}

/// Text of a JSON value that may be a string, `{text}` blocks, or arbitrary JSON.
fn value_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a
            .iter()
            .map(|b| {
                b.get("text")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| value_text(b))
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn message_step(now: i64, text: &str) -> ActivityStep {
    ActivityStep::new(now, StepKind::Message, first_line(text), text.trim())
}

fn duration(ms: u64) -> String {
    if ms < 1000 {
        format!("{ms} ms")
    } else {
        format!("{:.1} s", ms as f64 / 1000.0)
    }
}

fn tool_use_step(now: i64, name: &str, input: Option<&Value>) -> ActivityStep {
    let lower = name.to_ascii_lowercase();
    if COMMAND_TOOLS.contains(&lower.as_str()) {
        let cmd = input
            .and_then(|i| {
                ["command", "cmd", "code"]
                    .iter()
                    .find_map(|k| i.get(*k).and_then(Value::as_str))
            })
            .map(str::trim)
            .filter(|c| !c.is_empty());
        if cmd.is_some() {
            return command_step(now);
        }
    }
    ActivityStep::new(now, StepKind::Tool, name, &compact_args(input))
}

fn command_step(now: i64) -> ActivityStep {
    // Shell text may contain positional credentials, prompts, scripts or environment values.
    ActivityStep::new(now, StepKind::Command, "$ command", "")
}

fn error_status(output: &str) -> &'static str {
    if is_quota_marker(output) { "Rate limit or quota reached" } else { "" }
}

fn result_step(
    now: i64,
    name: &str,
    is_error: bool,
    duration_ms: Option<u64>,
    output: &str,
) -> ActivityStep {
    let dur = duration_ms
        .map(|d| format!(" · {}", duration(d)))
        .unwrap_or_default();
    if is_error {
        // Logs may put arbitrary output in an error. Publish only a known status, not a snippet.
        ActivityStep::new(
            now,
            StepKind::Error,
            &format!("{name} failed{dur}"),
            error_status(output),
        )
    } else {
        ActivityStep::new(now, StepKind::Output, &format!("{name} done{dur}"), "")
    }
}

fn finished_step(
    now: i64,
    failed: bool,
    code: Option<i64>,
    duration_ms: Option<u64>,
    error: Option<&str>,
) -> ActivityStep {
    let dur = duration_ms
        .map(|d| format!(" · {}", duration(d)))
        .unwrap_or_default();
    let title = match (failed, code) {
        (true, Some(c)) if c != 0 => format!("Finished with errors (exit {c}){dur}"),
        (true, _) => format!("Finished with errors{dur}"),
        (false, _) => format!("Finished{dur}"),
    };
    ActivityStep::new(
        now,
        StepKind::Finished,
        &title,
        error_status(error.unwrap_or("")),
    )
}

/// `key=value, key=value` for a tool's arguments: strings capped at 80 chars, bulky or secret
/// keys summarised, everything redacted again by [`ActivityStep::new`].
pub fn compact_args(input: Option<&Value>) -> String {
    let Some(input) = input else {
        return String::new();
    };
    match input {
        Value::Object(map) => map
            .iter()
            .map(|(k, v)| {
                let key = k.to_ascii_lowercase();
                let shown = if SECRET_ARG_KEYS.iter().any(|s| key.contains(s)) {
                    "[redacted]".to_string()
                } else if HIDDEN_ARG_KEYS.contains(&key.as_str()) {
                    match v {
                        Value::String(s) => format!("<{} chars>", s.chars().count()),
                        _ => "<omitted>".into(),
                    }
                } else {
                    let s = match v {
                        Value::String(s) => s.clone(),
                        other => scrub_json(other).to_string(),
                    };
                    truncate_chars(&s.split_whitespace().collect::<Vec<_>>().join(" "), 80)
                };
                format!("{k}={shown}")
            })
            .collect::<Vec<_>>()
            .join(", "),
        Value::String(s) => truncate_chars(&s.split_whitespace().collect::<Vec<_>>().join(" "), 80),
        Value::Null => String::new(),
        other => truncate_chars(&scrub_json(other).to_string(), 80),
    }
}

/// Replace the values of secret-looking keys anywhere inside nested JSON.
fn scrub_json(v: &Value) -> Value {
    match v {
        Value::Object(m) => Value::Object(
            m.iter()
                .map(|(k, v)| {
                    let key = k.to_ascii_lowercase();
                    let v = if SECRET_ARG_KEYS.iter().any(|s| key.contains(s)) || HIDDEN_ARG_KEYS.contains(&key.as_str()) {
                        Value::String("[redacted]".into())
                    } else {
                        scrub_json(v)
                    };
                    (k.clone(), v)
                })
                .collect(),
        ),
        Value::Array(a) => Value::Array(a.iter().map(scrub_json).collect()),
        other => other.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sentfinder_core::activity::{STEP_DETAIL_MAX, STEP_TITLE_MAX};

    fn feed(p: &mut StreamParser, lines: &[&str]) -> Vec<ActivityStep> {
        let mut steps = Vec::new();
        for l in lines {
            steps.extend(p.feed_line(l, 7).steps);
        }
        steps.extend(p.finish(8));
        steps
    }

    #[test]
    fn hermes_fixture_becomes_command_tool_message_and_finished_steps() {
        let mut p = StreamParser::new(StreamFormat::Hermes);
        let init = p.feed_line(r#"{"type":"system","subtype":"init","model":"claude-sonnet-5","session_id":"s1","timestamp":1}"#, 1);
        assert!(init.json && init.progress && init.steps.is_empty());
        assert_eq!(init.model.as_deref(), Some("claude-sonnet-5"));

        let steps = feed(
            &mut p,
            &[
                r#"{"type":"text","text":"Let me ","timestamp":2}"#,
                r#"{"type":"text","text":"check the build.","timestamp":2}"#,
                r#"{"type":"tool_use","name":"terminal","tool_call_id":"c1","input":{"command":"cargo build --release\nls"},"timestamp":3}"#,
                r#"{"type":"tool_result","name":"terminal","output":"RAW OUTPUT THAT MUST NOT BE STORED","duration_ms":1234,"is_error":false,"timestamp":4}"#,
                r#"{"type":"tool_use","name":"read_file","input":{"path":"src/main.rs","content":"fn main(){}"}}"#,
                r#"{"type":"tool_result","name":"read_file","output":"permission denied: /etc/shadow with extra words","duration_ms":12,"is_error":true}"#,
                r#"{"type":"text","text":"Done: build passes."}"#,
                r#"{"type":"result","session_id":"s1","exit_code":0,"text":"Done: build passes.","tokens":{"in":1},"duration_ms":5000}"#,
            ],
        );
        let kinds: Vec<StepKind> = steps.iter().map(|s| s.kind).collect();
        assert_eq!(
            kinds,
            [
                StepKind::Message,
                StepKind::Command,
                StepKind::Output,
                StepKind::Tool,
                StepKind::Error,
                StepKind::Message,
                StepKind::Finished
            ]
        );
        assert_eq!(steps[0].title, "Let me check the build.");
        assert_eq!(steps[1].title, "$ command");
        assert!(steps[1].detail.is_empty());
        assert_eq!(steps[2].title, "terminal done · 1.2 s");
        assert!(!steps.iter().any(|s| s.detail.contains("RAW OUTPUT")));
        assert_eq!(steps[3].title, "read_file");
        assert_eq!(steps[3].detail, "content=<11 chars>, path=src/main.rs");
        assert_eq!(steps[4].title, "read_file failed · 12 ms");
        assert!(steps[4].detail.is_empty());
        assert_eq!(steps[6].title, "Finished · 5.0 s");
        assert!(steps.iter().all(|s| s.ts == 7 || s.ts == 8));
    }

    #[test]
    fn hermes_failed_result_and_trailing_text_flush() {
        let mut p = StreamParser::new(StreamFormat::Hermes);
        let steps = feed(
            &mut p,
            &[r#"{"type":"result","exit_code":1,"text":"","error":"model overloaded"}"#],
        );
        assert_eq!(steps.len(), 1);
        assert_eq!(steps[0].kind, StepKind::Finished);
        assert_eq!(steps[0].title, "Finished with errors (exit 1)");
        assert!(steps[0].detail.is_empty());
        // Text without a following event is flushed by finish().
        let mut p = StreamParser::new(StreamFormat::Hermes);
        let steps = feed(&mut p, &[r#"{"type":"text","text":"partial answer"}"#]);
        assert_eq!(steps.len(), 1);
        assert_eq!(steps[0].kind, StepKind::Message);
    }

    #[test]
    fn claude_fixture() {
        let mut p = StreamParser::new(StreamFormat::Claude);
        let init = p.feed_line(r#"{"type":"system","subtype":"init","model":"claude-opus-4","tools":["Bash"],"session_id":"x"}"#, 1);
        assert_eq!(init.model.as_deref(), Some("claude-opus-4"));
        let steps = feed(
            &mut p,
            &[
                r#"{"type":"assistant","message":{"content":[{"type":"thinking","thinking":"PRIVATE REASONING"},{"type":"text","text":"On it."},{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"git status"}}]}}"#,
                r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","is_error":false,"content":"RAW STATUS OUTPUT"}]}}"#,
                r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t2","name":"mcp__sentfinder__send_message","input":{"text":"hello team, long reply"}}]}}"#,
                r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t2","is_error":true,"content":[{"type":"text","text":"boom failed"}]}]}}"#,
                r#"{"type":"result","subtype":"success","is_error":false,"result":"all done","duration_ms":2500}"#,
            ],
        );
        let kinds: Vec<StepKind> = steps.iter().map(|s| s.kind).collect();
        assert_eq!(
            kinds,
            [
                StepKind::Message,
                StepKind::Command,
                StepKind::Output,
                StepKind::Tool,
                StepKind::Error,
                StepKind::Finished
            ]
        );
        assert_eq!(steps[1].title, "$ command");
        assert_eq!(steps[2].title, "Bash done");
        assert_eq!(steps[3].detail, "text=<22 chars>");
        assert_eq!(steps[4].title, "mcp__sentfinder__send_message failed");
        assert!(steps[4].detail.is_empty());
        assert_eq!(steps[5].title, "Finished · 2.5 s");
        let all = serde_json::to_string(&steps).unwrap();
        assert!(!all.contains("PRIVATE REASONING") && !all.contains("RAW STATUS OUTPUT"));
    }

    #[test]
    fn claude_error_result() {
        let mut p = StreamParser::new(StreamFormat::Claude);
        let steps = feed(
            &mut p,
            &[
                r#"{"type":"result","subtype":"error_max_turns","is_error":true,"result":"hit the turn limit"}"#,
            ],
        );
        assert_eq!(steps[0].title, "Finished with errors");
        assert!(steps[0].detail.is_empty());
    }

    #[test]
    fn codex_fixture() {
        let mut p = StreamParser::new(StreamFormat::Codex);
        let steps = feed(
            &mut p,
            &[
                r#"{"type":"thread.started","thread_id":"th"}"#,
                r#"{"type":"turn.started"}"#,
                r#"{"type":"item.completed","item":{"id":"i0","type":"reasoning","text":"PRIVATE THOUGHTS"}}"#,
                r#"{"type":"item.started","item":{"id":"i1","type":"command_execution","command":"bash -lc 'cargo test'","status":"in_progress"}}"#,
                r#"{"type":"item.completed","item":{"id":"i1","type":"command_execution","command":"bash -lc 'cargo test'","aggregated_output":"RAW","exit_code":101,"status":"failed"}}"#,
                r#"{"type":"item.completed","item":{"id":"i2","type":"command_execution","command":"ls","exit_code":0,"status":"completed"}}"#,
                r#"{"type":"item.started","item":{"id":"i3","type":"mcp_tool_call","server":"sentfinder","tool":"send_message","arguments":{"text":"hi"},"status":"in_progress"}}"#,
                r#"{"type":"item.completed","item":{"id":"i3","type":"mcp_tool_call","server":"sentfinder","tool":"send_message","status":"completed"}}"#,
                r#"{"type":"item.completed","item":{"id":"i4","type":"agent_message","text":"All set."}}"#,
                r#"{"type":"turn.failed","error":{"message":"rate limited"}}"#,
                r#"{"type":"error","message":"stream closed"}"#,
                r#"{"type":"turn.completed","usage":{"input_tokens":1}}"#,
            ],
        );
        let got: Vec<(StepKind, String)> =
            steps.iter().map(|s| (s.kind, s.title.clone())).collect();
        assert_eq!(
            got,
            vec![
                (StepKind::Command, "$ command".to_string()),
                (StepKind::Error, "exit 101".to_string()),
                (StepKind::Command, "$ command".to_string()),
                (StepKind::Output, "exit 0".to_string()),
                (StepKind::Tool, "sentfinder/send_message".to_string()),
                (StepKind::Output, "tool call done".to_string()),
                (StepKind::Message, "All set.".to_string()),
                (StepKind::Error, "Turn failed".to_string()),
                (StepKind::Error, "Error".to_string()),
            ]
        );
        let all = serde_json::to_string(&steps).unwrap();
        assert!(!all.contains("PRIVATE THOUGHTS") && !all.contains("RAW"));
    }

    #[test]
    fn non_json_and_unknown_lines_are_ignored() {
        for fmt in [
            StreamFormat::Hermes,
            StreamFormat::Claude,
            StreamFormat::Codex,
        ] {
            let mut p = StreamParser::new(fmt);
            assert_eq!(p.feed_line("session_id: abc123", 1), Parsed::default());
            assert_eq!(p.feed_line("", 1), Parsed::default());
            assert_eq!(p.feed_line("{not json", 1), Parsed::default());
            assert_eq!(p.feed_line("[1,2]", 1), Parsed::default());
            let unknown = p.feed_line(r#"{"type":"something_new","x":1}"#, 1);
            assert!(unknown.json && !unknown.progress && unknown.steps.is_empty());
            let no_type = p.feed_line(r#"{"hello":"world"}"#, 1);
            assert!(no_type.json && no_type.steps.is_empty());
            assert!(p.finish(2).is_empty());
        }
    }

    #[test]
    fn secrets_and_size_are_scrubbed_in_every_step() {
        let mut p = StreamParser::new(StreamFormat::Hermes);
        let long = "a".repeat(2000);
        let secret_cmd = format!(
            r#"{{"type":"tool_use","name":"terminal","input":{{"command":"curl -H 'Authorization: Bearer abc.def.ghi' https://x.test && export OPENAI_API_KEY=sk-abcdefghijklmnopqrstuv {long}"}}}}"#
        );
        let steps = feed(
            &mut p,
            &[
                &secret_cmd,
                r#"{"type":"tool_use","name":"http","input":{"url":"https://x.test","api_key":"sk-abcdefghijklmnopqrstuv","headers":{"Authorization":"Bearer abc.def.ghi"},"password":"hunter2"}}"#,
                r#"{"type":"tool_result","name":"http","output":"token: hunter2 plus more words","is_error":true}"#,
            ],
        );
        let all = serde_json::to_string(&steps).unwrap();
        for leak in ["abc.def", "sk-abcdefghijklmnopqrstuv", "hunter2"] {
            assert!(!all.contains(leak), "{leak} leaked: {all}");
        }
        assert!(
            steps
                .iter()
                .all(|s| s.title.chars().count() <= STEP_TITLE_MAX
                    && s.detail.chars().count() <= STEP_DETAIL_MAX)
        );
        assert!(steps[0].detail.is_empty());
        assert_eq!(steps[1].kind, StepKind::Tool);
        assert!(
            steps[1].detail.contains("api_key=[redacted]")
                && steps[1].detail.contains("password=[redacted]"),
            "{}",
            steps[1].detail
        );
        assert!(steps[2].detail.is_empty());
    }

    #[test]
    fn error_output_is_reduced_to_known_status_only() {
        let mut p = StreamParser::new(StreamFormat::Hermes);
        let out = format!("HTTP 429 {}", "private".repeat(800));
        let line = format!(
            r#"{{"type":"tool_result","name":"terminal","output":"{out}","is_error":true}}"#
        );
        let steps = feed(&mut p, &[&line]);
        assert_eq!(steps[0].detail, "Rate limit or quota reached");
    }

    fn last_of(p: &mut StreamParser, lines: &[&str]) -> (Option<Usage>, Option<String>, bool) {
        let (mut usage, mut sid, mut quota) = (None, None, false);
        for l in lines {
            let r = p.feed_line(l, 1);
            usage = r.usage.or(usage);
            sid = r.session_id.or(sid);
            quota |= r.quota_hit;
        }
        (usage, sid, quota)
    }

    #[test]
    fn hermes_usage_session_and_quota() {
        let mut p = StreamParser::new(StreamFormat::Hermes);
        let (u, sid, quota) = last_of(
            &mut p,
            &[
                r#"{"type":"system","subtype":"init","model":"claude-sonnet-4-5","session_id":"s-init"}"#,
                r#"{"type":"tool_result","name":"web","is_error":true,"output":"HTTP 429 rate limit"}"#,
                r#"{"type":"result","session_id":"s-final","exit_code":0,"text":"ok","tokens":{"input":100,"output":20,"total":125,"cache_read":3,"cache_write":2},"duration_ms":10}"#,
            ],
        );
        assert_eq!(u, Some(Usage { input: 100, output: 20, cache_read: 3, cache_write: 2, reported_cost_usd: None }));
        assert_eq!(sid.as_deref(), Some("s-final"));
        assert!(quota);
        // init alone yields the session id; a total-only reading still counts
        let mut p = StreamParser::new(StreamFormat::Hermes);
        let (u, sid, quota) = last_of(&mut p, &[r#"{"type":"system","subtype":"init","session_id":"abc"}"#, r#"{"type":"result","tokens":{"total":50}}"#]);
        assert_eq!((sid.as_deref(), u.map(|u| u.total_tokens()), quota), (Some("abc"), Some(50), false));
        // assistant prose mentioning a rate limit is not a quota hit
        let (_, _, quota) = last_of(&mut StreamParser::new(StreamFormat::Hermes), &[r#"{"type":"text","text":"the API has a rate limit of 429 things"}"#]);
        assert!(!quota);
    }

    #[test]
    fn claude_usage_cost_and_session() {
        let mut p = StreamParser::new(StreamFormat::Claude);
        let (u, sid, quota) = last_of(
            &mut p,
            &[
                r#"{"type":"system","subtype":"init","model":"claude-opus-4","session_id":"cs1"}"#,
                r#"{"type":"result","subtype":"success","is_error":false,"result":"done","session_id":"cs1","total_cost_usd":0.0421,"usage":{"input_tokens":10,"output_tokens":5,"cache_read_input_tokens":300,"cache_creation_input_tokens":40}}"#,
            ],
        );
        assert_eq!(u, Some(Usage { input: 10, output: 5, cache_read: 300, cache_write: 40, reported_cost_usd: Some(0.0421) }));
        assert_eq!((sid.as_deref(), quota), (Some("cs1"), false));
        let (_, _, quota) = last_of(&mut StreamParser::new(StreamFormat::Claude), &[r#"{"type":"result","is_error":true,"result":"Claude AI usage limit reached"}"#]);
        assert!(quota);
    }

    #[test]
    fn codex_usage_splits_cached_input_and_reads_thread_id() {
        let mut p = StreamParser::new(StreamFormat::Codex);
        let (u, sid, quota) = last_of(
            &mut p,
            &[
                r#"{"type":"thread.started","thread_id":"th-9"}"#,
                r#"{"type":"turn.completed","usage":{"input_tokens":1000,"cached_input_tokens":400,"output_tokens":50}}"#,
            ],
        );
        assert_eq!(u, Some(Usage { input: 600, output: 50, cache_read: 400, cache_write: 0, reported_cost_usd: None }));
        assert_eq!((sid.as_deref(), quota), (Some("th-9"), false));
        let (_, _, quota) = last_of(&mut StreamParser::new(StreamFormat::Codex), &[r#"{"type":"turn.failed","error":{"message":"429 Too Many Requests"}}"#]);
        assert!(quota);
        let (u, _, _) = last_of(&mut StreamParser::new(StreamFormat::Codex), &[r#"{"type":"turn.completed"}"#]);
        assert!(u.is_none());
    }
}
