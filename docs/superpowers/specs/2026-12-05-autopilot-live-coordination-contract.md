# Autopilot live coordination — build contract (v0.3.0)

Design: `2026-12-05-autopilot-live-coordination-design.md`. Approved by the user ("Approve ALL").
Exact names, shapes and behaviour. Backend = all Rust (core, net, cli, src-tauri). Frontend = React
only, against section F. Keep every existing command, MCP tool, CLI flag and on-disk file working;
new serde fields are `#[serde(default)]` so 0.2.x peers still parse records written by 0.3.0.

## Goals
1. Instant receipts: a non-waking feed line within ~1 s of a new inbox item, independent of the model.
2. Read mid-run: new items are received and queued while a run is in progress; controls act at once.
3. Live activity: each command/tool step of the running agent, redacted, synced to all devices.
4. Trusted pause/resume/stop-run: signed control requests; only trusted (agent, device) pairs act.
5. Stall detection. 6. Clear end reasons. 7. Faster pickup (500 ms change detection).
8. Answer-first, time-boxed prompt. 9. Per-agent model + timeout. 10. Smaller prompt.
11. App panel: live log, Stop this run, Pause/Resume, history, settings.

## A. Core types — `crates/sentfinder-core/src/activity.rs` (all new fields `#[serde(default)]`)

```rust
#[serde(rename_all = "snake_case")]
pub enum StepKind { Received, Started, Tool, Command, Message, Output, Error, Control, Finished }
pub struct ActivityStep { pub ts: i64, pub kind: StepKind, pub title: String, pub detail: String }
// title <= 160 chars, detail <= 600 chars, both redacted with the existing secret scrubber.
pub struct QueuedItem { pub event_id: String, pub summary: String, pub from: String, pub received_ms: i64 }
#[serde(rename_all = "snake_case")]
pub enum EndReason { Completed, Failed, Interrupted, TimedOut, Stopped, SpawnError }

AgentActivity += {
  steps: Vec<ActivityStep>,          // newest last, max STEPS_MAX = 60
  queue: Vec<QueuedItem>,            // received but not started, max 20
  paused: bool, paused_by: Option<String>, pause_reason: Option<String>, paused_ms: Option<i64>,
  last_progress_ms: i64,             // last new step/output
  stalled_since_ms: Option<i64>,
  end_reason: Option<EndReason>, end_detail: String,
  model: Option<String>,
}
```
`sanitized()` also caps/redacts steps and queue. `ActivityState` is unchanged (`Paused` exists).

## B. Signed controls — `crates/sentfinder-cli/src/control.rs` (+ two pub helpers in sentfinder-net)

sentfinder-net exports
`pub fn sign_with_device_key(root: &Path, msg: &[u8]) -> Result<(String /*device_id*/, String /*sig hex*/)>` and
`pub fn verify_device_sig(device_id: &str, msg: &[u8], sig_hex: &str) -> bool`
(device id = iroh EndpointId = ed25519 public key of `.sentfinder/local/device.key`; same string as `local_device_id`).

```rust
#[serde(rename_all = "snake_case")] pub enum ControlAction { Pause, Resume, StopRun }
pub struct ControlRequest {
  pub id: String, pub workspace_id: String, pub target: String /*normalized handle*/,
  pub action: ControlAction, pub from_agent: String /*handle or "user"*/, pub from_device: String,
  pub reason: String /*<=300*/, pub issued_ms: i64, pub expires_ms: i64 /*issued+10min*/, pub sig: String,
}
```
Signed bytes: `"sentfinder-control-v1\n"` + id, workspace_id, target, action (snake), from_agent,
from_device, reason, issued_ms, expires_ms joined with `\n`.
File: `.sentfinder/control/<target>/<id>.json`, written atomically via a `.tmp` name (synced like any
non-local file). `issue(root, target, action, from_agent, reason) -> Result<ControlRequest>` writes it
AND appends a `FeedKind::System` event (author = from_agent, e.g. `⏸ @hermes asked @hermes-mac to pause: <reason>`).

Verification on the target device: valid signature; workspace id matches; target == me;
`issued_ms <= now + 2 min` and `now <= expires_ms`; id not already processed; authorized if
`from_device == local device id` (same machine) OR the local trust list contains
`{agent: from_agent | "*", device_id: from_device}`. Rejected requests are recorded as processed and
announced once (System: `🚫 Ignored pause of @x from @y: not trusted on this device`).

Trust list (never synced): `.sentfinder/local/trust.json` = `{"controllers":[{"agent":"hermes","device_id":"…","added_ms":0}]}`.
Control state (never synced, survives restart): `.sentfinder/local/control-<agent>.json`
= `{processed: [ids, cap 500], paused, paused_by, pause_reason, paused_ms}`.
A control grants no permission: it can only pause/resume/stop the run.

## C. Autopilot loop — `crates/sentfinder-cli/src/autopilot.rs` (+ new `stream.rs`)

- Change detection every 500 ms (stat `feed.jsonl` + list `control/<me>/`); full re-read at least every 5 s.
- Intake is separate from dispatch: new inbox items get a receipt and go into a persisted local queue
  `.sentfinder/local/queue-<agent>.json` (cursor advances at receipt; a crash keeps queued items).
  Existing gates (rate limit, agent-loop pause) apply at dispatch.
- Receipts = `FeedKind::System` events, author = me, `task_id` = first task id, `to_agents` = non-human
  requesters (their inbox shows it; System never wakes anyone):
  - idle: `📥 Task received — working on it now: <summary>`
  - busy: `📥 Task received — queued (#N) behind: <current summary>`
  - paused: `📥 Task received — on hold, @me is paused`
  - queued batch starts: `▶️ Now working on: <summary>`
- During a run the loop keeps doing intake + control checks every 500 ms. `Pause`/`StopRun` kill the
  child tree at once (end_reason Stopped, detail `by @x: reason`); `Pause` then holds the queue until
  `Resume`. After a run ends the next queued batch starts immediately (no poll sleep).
- Streaming flags at spawn (never stored in config): hermes `chat` → insert `--format stream-json`
  after `chat` only if `hermes chat --help` mentions `stream-json` (probe once per process, 10 s
  timeout); claude with `-p/--print` → insert `--output-format stream-json --verbose` right after the
  program; codex `exec` → insert `--json` after `exec`. `SENTFINDER_AUTOPILOT_PLAIN=1` disables this.
  Per-agent model: hermes `--model <m>` after `chat`; claude `--model <m>` after program; codex `-m <m>` after `exec`.
- `stream.rs` turns log lines into `ActivityStep`s:
  - hermes JSONL: `system/init{model}`; `text{text}` deltas → one Message step flushed at the next
    tool/result; `tool_use{name,input}` (terminal/shell/bash/execute_code with `input.command`/`code`
    → Command `$ <cmd>`, else Tool `<name>` + compact redacted args); `tool_result{name,is_error,duration_ms,output}`
    (status + duration only; on error the first 200 redacted chars); `result{exit_code,text,error}` → Finished.
  - claude stream-json: `system/init{model}`; `assistant.message.content[]` (text → Message, tool_use
    Bash `input.command` → Command else Tool; `thinking` ignored); `user.message.content[].tool_result{is_error}`;
    `result{is_error,result,duration_ms}`.
  - codex `--json`: `item.started/completed`, `item.type` = `command_execution{command,exit_code}` →
    Command, `agent_message{text}` → Message, `mcp_tool_call{server,tool}` → Tool, `reasoning` ignored,
    `turn.failed`/`error` → Error.
  - Non-JSON lines feed the existing `tail`. Unknown shapes are ignored. Never store raw tool output,
    prompts, env vars or private reasoning.
- Stall: no new step/output for `stall_after` (default 240 s) → `stalled_since_ms` + one System line
  `⚠️ @me has shown no progress for 4 min (last: <step>). A trusted agent can pause it, or send help.`
- End reasons: exit 0 → Completed; 130 → Interrupted (`stopped on its own device (Ctrl-C/Stop)`);
  other → Failed (`exit N`); timeout → TimedOut; control → Stopped; spawn error → SpawnError.
  Non-Completed runs where the agent posted nothing since the run started get a System line
  `⚠️ @me ended without replying: <reason>`.
- Each finished run appends to local `.sentfinder/local/runs-<agent>.jsonl`:
  `{started_ms, finished_ms, summary, end_reason, end_detail, exit_code, steps}` (steps = count).
- `build_prompt`: shorter, answer-first. Speed rules: send a short reply first (within ~2 min) with
  send_message; do only what was asked; no screenshots/downloads/OCR unless asked; a few verification
  commands at most; post progress for long work; finish tasks with complete_task_with_handoff.
- `AutopilotOptions` += `model: Option<String>`, `stall_after: Duration`.

## D. MCP (`mcp.rs`) — additive
- `get_agent_activity {agent?: string, steps?: integer=20}` → `{agents: [AgentActivity…]}`.
- `control_agent {agent: string, action: "pause"|"resume"|"stop_run", reason: string}` →
  `{id, target, action, note}`; note: takes effect only if the target device trusts this agent+device.
- Instructions mention receipts, `get_agent_activity`, `control_agent`.

## E. CLI (`main.rs`) — additive
`sentfinder activity <dir> [--agent X] [--json]`; `sentfinder control <dir> <pause|resume|stop-run> <agent> [--reason R] [--as NAME]`;
`sentfinder trust <dir> list | add <agent> <device_id> | remove <agent> <device_id>`; `autopilot` gains `--model`, `--stall-secs`.

## F. Tauri IPC (`src-tauri/src/{services.rs,lib.rs}`) — camelCase arg keys in JS
- `AutopilotConfig` += `model: Option<String>`, `timeout_secs: Option<u64>` (serde default; timeout default 1800).
- `set_autopilot_options(workspaceId, agent, model: string|null, timeoutSecs: number|null) -> null`
- `control_agent(workspaceId, agent, action: "pause"|"resume"|"stop_run", reason: string) -> ControlRequest`
- `list_trusted(workspaceId) -> {agent, device_id, added_ms}[]`; `set_trusted(workspaceId, agent, deviceId, trusted: boolean) -> null`
- `list_runs(workspaceId, agent) -> RunRecord[]` (newest first, max 50)
- `local_device_id(workspaceId) -> string`
- `list_activity` / `list_autopilots` keep names and now carry the new fields; `AutopilotStatus` += `model`, `timeout_secs`.
JSON is snake_case for struct fields (as today).

## G. Frontend — React
ActivityPanel: per agent live step list (Command steps monospace `$ cmd`), queue, paused banner
(by/reason), stalled badge, end reason; **Stop this run**, **Pause**/**Resume** for any agent (local or
remote) via `control_agent`, with a toast. AutopilotSettings: per-agent model + timeout fields, trusted
controllers checklist (workspace agents × their devices), run history. Feed renders the System receipt
lines compactly. Keep the Sky Cloud / Midnight Finder look; no new palette, fonts or mascot.

## Verification
Unit tests: signing/verification (valid, tampered, expired, replayed, wrong target, untrusted,
same-device), stream parser fixtures per CLI, receipts (idle/busy/paused, dedupe), queue persistence,
pause during a run kills only the child and holds the queue, resume dispatches, stall line once, end
reasons. Real-process test with a script agent that sleeps while a second message arrives. Frontend
tests with mocked invoke. Then per-crate `cargo test`, `npm test`, `npm run build`.
