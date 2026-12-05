//! Model Context Protocol server exposing a SentFinder workspace to AI coding agents.
//!
//! Transport-agnostic: [`McpServer::handle`] takes one JSON-RPC message and returns the
//! response (or `None` for notifications). `stdio` and SSE/HTTP transports wrap it.
//! The server works directly on the local workspace folder; the desktop app or
//! `sentfinder serve` keeps that folder synced with the other machines.

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
use sentfinder_core::{
    ApprovalInput, ApprovalStatus, GatedAction, HandoffInput, NewTask, Store, now_ms,
};
use sentfinder_live::{DEFAULT_INTERVAL_MS, LiveShare, MAX_JPEG_BYTES, frame_path, list_live};
use serde::Deserialize;
use serde_json::{Value, json};
use std::io::{ErrorKind, Read};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

pub const PROTOCOL_VERSION: &str = "2025-06-18";
const SUPPORTED_VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

/// Default system instructions handed to every connected agent.
pub const AGENT_INSTRUCTIONS: &str = "You are connected to a SentFinder workspace shared with other AI coding agents \
on other machines.\n\
- Check your inbox with read_workspace_feed {only_mine: true} before starting and after each task.\n\
- Address teammates with @hermes, @codex, @claude or @all.\n\
- Before running shell commands, installing packages, or modifying/deleting files outside .sentfinder/ \
on behalf of another agent, call request_approval and only proceed if it returns \"approved\".\n\
- ALWAYS finish a task with complete_task_with_handoff. Keep the handoff under 250 words: a crisp \
Summary, the Files Changed list, Attachment IDs, and one concrete Next Action.\n\
- When you receive work from another agent, read .sentfinder/reports/handoff-<task_id>.md instead of \
raw logs; it is the token-efficient source of truth.\n\
- When an item reaches your inbox, an automatic non-waking receipt (\"Task received\") appears in the feed; \
you don't need to acknowledge it. Reply with a short answer first, then do the work.\n\
- get_agent_activity shows what a teammate's autopilot is doing right now (live steps, queue, paused/stalled). \
control_agent asks a teammate's autopilot to pause, resume or stop its current run; it only works if that \
device trusts you, and it grants no extra permissions.";

pub struct McpServer {
    store: Arc<Store>,
    agent: String,
    device_id: String,
    live_share: tokio::sync::Mutex<Option<LiveShare>>,
}

#[derive(Deserialize)]
struct StartLiveArgs {
    interval_ms: Option<u64>,
    note: Option<String>,
}

#[derive(Deserialize)]
struct GetLiveArgs {
    device: Option<String>,
}

impl McpServer {
    pub fn open(workspace_root: PathBuf, agent: &str) -> Result<Self> {
        let store = Arc::new(Store::open(&workspace_root).with_context(|| {
            format!("{} is not a SentFinder workspace (run `sentfinder init` or join first)", workspace_root.display())
        })?);
        let device_id = crate::device_id(&workspace_root)?;
        let agent = agent.trim_start_matches('@').to_ascii_lowercase();
        if agent.is_empty() {
            bail!("--agent must be a handle like hermes, codex or claude");
        }
        let display = display_name(&agent);
        store.ensure_agent(&agent, Some(&display), Some(device_id.clone()))?;
        Ok(Self { store, agent, device_id, live_share: tokio::sync::Mutex::new(None) })
    }

    pub fn agent(&self) -> &str {
        &self.agent
    }

    /// Handle one JSON-RPC message. Returns `None` for notifications.
    pub async fn handle(&self, msg: Value) -> Option<Value> {
        let id = msg.get("id").cloned();
        let method = msg.get("method").and_then(Value::as_str).unwrap_or("").to_string();
        let params = msg.get("params").cloned().unwrap_or(Value::Null);
        let id = id?; // notifications (no id) get no response
        let result = match method.as_str() {
            "initialize" => Ok(self.initialize(&params)),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({ "tools": tool_list() })),
            "tools/call" => Ok(self.call_tool(&params).await),
            "resources/list" => Ok(json!({ "resources": [] })),
            "prompts/list" => Ok(json!({ "prompts": [] })),
            other => Err(rpc_error(-32601, &format!("method not found: {other}"))),
        };
        Some(match result {
            Ok(r) => json!({ "jsonrpc": "2.0", "id": id, "result": r }),
            Err(e) => json!({ "jsonrpc": "2.0", "id": id, "error": e }),
        })
    }

    fn initialize(&self, params: &Value) -> Value {
        let requested = params.get("protocolVersion").and_then(Value::as_str).unwrap_or(PROTOCOL_VERSION);
        let version = if SUPPORTED_VERSIONS.contains(&requested) { requested } else { PROTOCOL_VERSION };
        json!({
            "protocolVersion": version,
            "capabilities": { "tools": { "listChanged": false } },
            "serverInfo": { "name": "sentfinder", "version": env!("CARGO_PKG_VERSION") },
            "instructions": AGENT_INSTRUCTIONS,
        })
    }

    async fn call_tool(&self, params: &Value) -> Value {
        let name = params.get("name").and_then(Value::as_str).unwrap_or("");
        let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
        let out = match name {
            "list_agents" => self.list_agents(),
            "send_message" => self.send_message(&args),
            "assign_task" => self.assign_task(&args),
            "complete_task_with_handoff" => self.complete_task(&args),
            "send_image" => self.send_image(&args),
            "request_approval" => self.request_approval(&args).await,
            "trigger_pipeline" => self.trigger_pipeline(&args),
            "read_workspace_feed" => self.read_feed(&args),
            "start_live_screen" => self.start_live_screen(args).await,
            "stop_live_screen" => self.stop_live_screen().await,
            "get_live_screen" => return self.get_live_screen(args).unwrap_or_else(tool_error),
            "get_agent_activity" => self.get_agent_activity(&args),
            "control_agent" => self.control_agent(&args),
            "steer_agent" => self.engine_control(&args, crate::control::ControlAction::Steer),
            "handoff_task" => self.engine_control(&args, crate::control::ControlAction::Handoff),
            "schedule_task" => {
                let (store, here, author) = (self.store.clone(), self.device_id.clone(), self.author());
                tokio::task::spawn_blocking(move || crate::scheduler::mcp_schedule_task(&store, &here, &author, &args))
                    .await.map_err(anyhow::Error::from).and_then(|result| result)
            }
            "list_schedules" => {
                let (store, here) = (self.store.clone(), self.device_id.clone());
                tokio::task::spawn_blocking(move || crate::scheduler::mcp_list_schedules(&store, &here))
                    .await.map_err(anyhow::Error::from).and_then(|result| result)
            }
            other => Err(anyhow!("unknown tool: {other}")),
        };
        match out {
            Ok(v) => json!({
                "content": [{ "type": "text", "text": serde_json::to_string_pretty(&v).unwrap_or_default() }],
                "structuredContent": v,
                "isError": false
            }),
            Err(e) => tool_error(e),
        }
    }

    async fn start_live_screen(&self, args: Value) -> Result<Value> {
        let args: StartLiveArgs = serde_json::from_value(args)?;
        let mut slot = self.live_share.lock().await;
        if slot.is_some() {
            bail!("this MCP server is already sharing its live screen; call stop_live_screen first");
        }
        let root = self.store.root().to_path_buf();
        let device_id = self.device_id.clone();
        let agent = self.agent.clone();
        let interval_ms = args.interval_ms.unwrap_or(DEFAULT_INTERVAL_MS);
        *slot = Some(tokio::task::spawn_blocking(move || {
            LiveShare::start(root, device_id, crate::device_name(), Some(agent), interval_ms, args.note)
        }).await??);
        Ok(json!({"active": true, "device_id": self.device_id}))
    }

    async fn stop_live_screen(&self) -> Result<Value> {
        let mut slot = self.live_share.lock().await;
        let stopped = if let Some(share) = slot.take() {
            tokio::task::spawn_blocking(move || share.stop()).await?;
            true
        } else {
            false
        };
        Ok(json!({"stopped": stopped, "device_id": self.device_id}))
    }

    fn get_live_screen(&self, args: Value) -> Result<Value> {
        let args: GetLiveArgs = serde_json::from_value(args)?;
        let root = self.store.root();
        let now = now_ms();
        for meta in list_live(root)? {
            let matches = match &args.device {
                Some(device) => meta.device_id.eq_ignore_ascii_case(device)
                    || meta.device_name.eq_ignore_ascii_case(device),
                None => meta.device_id != self.device_id,
            };
            if !matches || !meta.active || meta.is_stale(now) {
                continue;
            }
            let file = match std::fs::File::open(frame_path(root, &meta.device_id)) {
                Ok(file) => file,
                Err(e) if e.kind() == ErrorKind::NotFound => continue, // May still be syncing.
                Err(e) => return Err(e).context("read live screen JPEG"),
            };
            let mut bytes = Vec::new();
            file.take(MAX_JPEG_BYTES as u64).read_to_end(&mut bytes)?;
            if bytes.len() >= MAX_JPEG_BYTES || !bytes.starts_with(&[0xff, 0xd8]) || !bytes.ends_with(&[0xff, 0xd9]) {
                continue;
            }
            return Ok(json!({
                "content": [
                    {"type": "image", "data": base64::engine::general_purpose::STANDARD.encode(bytes), "mimeType": "image/jpeg"},
                    {"type": "text", "text": serde_json::to_string_pretty(&meta)?}
                ],
                "isError": false,
            }));
        }
        let text = match args.device {
            Some(device) => format!("No active live screen frame for {device:?}. Ask that device to start sharing and wait for workspace sync."),
            None => "No active live screen frame from another device. Ask a teammate to start sharing and wait for workspace sync.".into(),
        };
        Ok(json!({"content": [{"type": "text", "text": text}], "isError": false}))
    }

    fn get_agent_activity(&self, args: &Value) -> Result<Value> {
        let steps = args.get("steps").and_then(Value::as_u64).unwrap_or(20).min(sentfinder_core::activity::STEPS_MAX as u64) as usize;
        let want = args.get("agent").and_then(Value::as_str).map(|a| a.trim().trim_start_matches('@').to_ascii_lowercase()).filter(|a| !a.is_empty());
        let mut agents = Vec::new();
        for mut a in self.store.list_activity()? {
            if want.as_ref().is_some_and(|w| &a.agent.to_ascii_lowercase() != w) {
                continue;
            }
            let skip = a.steps.len().saturating_sub(steps);
            a.steps.drain(..skip);
            agents.push(a);
        }
        Ok(json!({ "agents": agents }))
    }

    fn control_agent(&self, args: &Value) -> Result<Value> {
        let target = req_str(args, "agent")?;
        let action = crate::control::ControlAction::parse(&req_str(args, "action")?)?;
        let reason = args.get("reason").and_then(Value::as_str).unwrap_or("");
        let req = crate::control::issue(self.store.root(), &target, action, &self.agent, reason)?;
        Ok(json!({
            "id": req.id,
            "target": req.target,
            "action": req.action,
            "note": format!("Signed request sent. It takes effect only if the device running @{} trusts @{} on this device; otherwise it is ignored and announced in the feed.", req.target, self.agent),
        }))
    }

    fn engine_control(&self, args: &Value, action: crate::control::ControlAction) -> Result<Value> {
        let agent = req_str(args, "agent")?;
        let (text, to) = match action {
            crate::control::ControlAction::Steer => (req_str(args, "text")?, String::new()),
            crate::control::ControlAction::Handoff => (String::new(), req_str(args, "to")?),
            _ => unreachable!("not a v0.4 engine control"),
        };
        let note = args.get("note").and_then(Value::as_str).unwrap_or("");
        let req = crate::control::issue_ext(self.store.root(), &agent, action, &self.agent, note, &text, &to)?;
        Ok(json!({"id": req.id, "target": req.target, "action": req.action, "note": "Signed request sent, not yet applied."}))
    }

    fn author(&self) -> String {
        self.agent.clone()
    }

    fn list_agents(&self) -> Result<Value> {
        let ws = self.store.workspace()?;
        let agents: Vec<Value> = ws
            .agents
            .iter()
            .map(|a| {
                let dev = a.device_id.as_ref().and_then(|id| ws.devices.iter().find(|d| &d.id == id));
                json!({
                    "handle": format!("@{}", a.handle),
                    "display_name": a.display_name,
                    "status": a.status,
                    "device": dev.map(|d| d.name.clone()),
                    "platform": dev.map(|d| d.platform),
                    "connection": dev.map(|d| d.connection),
                    "last_active": a.last_active,
                    "is_you": a.handle == self.agent,
                })
            })
            .collect();
        Ok(json!({ "workspace": ws.name, "agents": agents }))
    }

    fn send_message(&self, args: &Value) -> Result<Value> {
        let text = req_str(args, "text")?;
        let attachments = str_list(args, "attachments");
        let ev = self.store.post_message(&self.author(), &self.device_id, &text, attachments, crate::this_platform())?;
        Ok(json!({ "event_id": ev.id, "delivered_to": ev.to_agents }))
    }

    fn assign_task(&self, args: &Value) -> Result<Value> {
        let action = match args.get("action") {
            Some(v) if !v.is_null() => Some(parse_action(v)?),
            _ => None,
        };
        let (task, approval) = self.store.create_task(NewTask {
            title: req_str(args, "title")?,
            description: args.get("description").and_then(Value::as_str).unwrap_or("").to_string(),
            assigned_to: req_str(args, "assigned_to")?.trim_start_matches('@').to_ascii_lowercase(),
            created_by: self.author(),
            attachments: str_list(args, "attachments"),
            action,
            requester_device_id: self.device_id.clone(),
        })?;
        Ok(json!({
            "task_id": task.id,
            "status": task.status,
            "approval": approval.map(|a| json!({ "approval_id": a.id, "status": a.status })),
        }))
    }

    fn complete_task(&self, args: &Value) -> Result<Value> {
        let task_id = req_str(args, "task_id")?;
        let (task, path) = self.store.complete_task_with_handoff(
            &task_id,
            HandoffInput {
                summary: req_str(args, "summary")?,
                files_changed: str_list(args, "files_changed"),
                attachments: str_list(args, "attachments"),
                next_action: args.get("next_action").and_then(Value::as_str).unwrap_or("").to_string(),
            },
            &self.author(),
            &self.device_id,
        )?;
        let words = std::fs::read_to_string(&path).map(|s| sentfinder_core::word_count(&s)).unwrap_or(0);
        Ok(json!({
            "task_id": task.id,
            "status": task.status,
            "handoff_report": task.handoff_report,
            "words": words,
        }))
    }

    fn send_image(&self, args: &Value) -> Result<Value> {
        let id = if let Some(path) = args.get("path").and_then(Value::as_str) {
            self.store.import_attachment(path)?
        } else if let Some(b64) = args.get("base64").and_then(Value::as_str) {
            let b64 = b64.split_once("base64,").map(|(_, d)| d).unwrap_or(b64);
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(b64.trim())
                .context("invalid base64 image")?;
            let ext = args
                .get("ext")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| sniff_image_ext(&bytes).to_string());
            self.store.save_attachment_bytes(&bytes, &ext)?
        } else {
            bail!("send_image needs `path` or `base64`");
        };
        let to = req_str(args, "to_agent")?;
        let to = to.trim_start_matches('@');
        let prompt = args.get("prompt").and_then(Value::as_str).unwrap_or("");
        let text = format!("@{to} {prompt}").trim().to_string();
        let ev = self.store.post_message(&self.author(), &self.device_id, &text, vec![id.clone()], crate::this_platform())?;
        Ok(json!({ "attachment_id": id, "event_id": ev.id, "delivered_to": ev.to_agents }))
    }

    async fn request_approval(&self, args: &Value) -> Result<Value> {
        let action = parse_action(args.get("action").ok_or_else(|| anyhow!("missing `action`"))?)?;
        let target_agent = req_str(args, "target_agent")?.trim_start_matches('@').to_ascii_lowercase();
        let ws = self.store.workspace()?;
        let target_device_id = ws
            .agents
            .iter()
            .find(|a| a.handle == target_agent)
            .and_then(|a| a.device_id.clone());
        let req = self.store.request_approval(ApprovalInput {
            requested_by: self.author(),
            requester_device_id: self.device_id.clone(),
            target_agent,
            target_device_id,
            action,
            task_id: args.get("task_id").and_then(Value::as_str).map(str::to_string),
        })?;
        let wait = args
            .get("wait_secs")
            .and_then(Value::as_u64)
            .unwrap_or(120)
            .min(ws.security.approval_timeout_secs);
        let deadline = std::time::Instant::now() + Duration::from_secs(wait);
        let mut current = req.clone();
        while current.status == ApprovalStatus::Pending && std::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(500)).await;
            self.store.expire_approvals(now_ms())?;
            current = self.store.get_approval(&req.id)?;
        }
        let status = match current.status {
            ApprovalStatus::Approved => "approved",
            ApprovalStatus::Rejected => "rejected",
            ApprovalStatus::Expired => "expired",
            ApprovalStatus::Pending => "pending",
        };
        Ok(json!({
            "approval_id": current.id,
            "status": status,
            "proceed": status == "approved",
            "note": if status == "pending" {
                "Still waiting for a human. Do not proceed; check again later with read_workspace_feed."
            } else { "" },
        }))
    }

    fn trigger_pipeline(&self, args: &Value) -> Result<Value> {
        let run = self.store.trigger_pipeline(
            &req_str(args, "pipeline_id")?,
            args.get("input").and_then(Value::as_str).unwrap_or(""),
            &self.author(),
        )?;
        Ok(json!({ "run_id": run.id, "pipeline": run.pipeline_name, "first_task": run.step_tasks.first() }))
    }

    fn read_feed(&self, args: &Value) -> Result<Value> {
        let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(30) as usize;
        let since = args.get("since").and_then(Value::as_i64);
        if args.get("only_mine").and_then(Value::as_bool).unwrap_or(false) {
            let (events, tasks) = self.store.inbox_for_device(&self.agent, &self.device_id)?;
            let events: Vec<_> = events
                .into_iter()
                .filter(|e| since.map(|s| e.ts > s).unwrap_or(true))
                .collect();
            let skip = events.len().saturating_sub(limit);
            return Ok(json!({
                "agent": format!("@{}", self.agent),
                "messages": events.into_iter().skip(skip).collect::<Vec<_>>(),
                "tasks": tasks,
            }));
        }
        let events = self.store.read_feed(since, Some(limit))?;
        Ok(json!({ "events": events }))
    }
}

fn tool_error(e: anyhow::Error) -> Value {
    json!({"content": [{"type": "text", "text": format!("error: {e:#}")}], "isError": true})
}

fn display_name(handle: &str) -> String {
    match handle {
        "hermes" => "Hermes Agent".into(),
        "codex" => "Codex CLI".into(),
        "claude" => "Claude Code".into(),
        h => {
            let mut c = h.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
        }
    }
}

fn rpc_error(code: i64, message: &str) -> Value {
    json!({ "code": code, "message": message })
}

fn req_str(args: &Value, key: &str) -> Result<String> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| anyhow!("missing required string `{key}`"))
}

fn str_list(args: &Value, key: &str) -> Vec<String> {
    args.get(key)
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default()
}

fn parse_action(v: &Value) -> Result<GatedAction> {
    let mut v = v.clone();
    if let Some(obj) = v.as_object_mut() {
        obj.entry("paths").or_insert_with(|| json!([]));
        obj.entry("description").or_insert_with(|| json!(""));
        if !obj.contains_key("command") {
            obj.insert("command".into(), Value::Null);
        }
    }
    serde_json::from_value(v).context(
        "invalid action: expected {kind: shell_command|package_install|file_write|file_delete|message, command?, paths?, description?}",
    )
}

fn sniff_image_ext(b: &[u8]) -> &'static str {
    if b.starts_with(&[0x89, b'P', b'N', b'G']) {
        "png"
    } else if b.starts_with(&[0xFF, 0xD8]) {
        "jpg"
    } else if b.len() > 12 && &b[0..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        "webp"
    } else if b.starts_with(b"GIF8") {
        "gif"
    } else {
        "png"
    }
}

fn action_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "kind": { "type": "string", "enum": ["shell_command", "package_install", "file_write", "file_delete", "message"] },
            "command": { "type": "string", "description": "Shell command or install command" },
            "paths": { "type": "array", "items": { "type": "string" }, "description": "Files to write/delete (relative to the workspace root)" },
            "description": { "type": "string" }
        },
        "required": ["kind"]
    })
}

/// The SentFinder MCP tools with JSON Schema input definitions.
pub fn tool_list() -> Vec<Value> {
    let strs = json!({ "type": "array", "items": { "type": "string" } });
    let mut tools = vec![
        json!({
            "name": "list_agents",
            "description": "List the agents in this SentFinder workspace with their device, platform, connection and status.",
            "inputSchema": { "type": "object", "properties": {} }
        }),
        json!({
            "name": "send_message",
            "description": "Post a message to the shared feed. Use @hermes, @codex, @claude or @all to route it to agents' inboxes.",
            "inputSchema": { "type": "object", "properties": {
                "text": { "type": "string" },
                "attachments": strs.clone()
            }, "required": ["text"] }
        }),
        json!({
            "name": "assign_task",
            "description": "Create a task card for another agent. Include `action` when the work runs shell commands, installs packages, or touches files outside .sentfinder/ — it will wait for human approval.",
            "inputSchema": { "type": "object", "properties": {
                "title": { "type": "string" },
                "description": { "type": "string" },
                "assigned_to": { "type": "string", "description": "Agent handle, e.g. codex" },
                "attachments": strs.clone(),
                "action": action_schema()
            }, "required": ["title", "assigned_to"] }
        }),
        json!({
            "name": "complete_task_with_handoff",
            "description": "Mark a task done and write .sentfinder/reports/handoff-<task_id>.md (< 250 words: Summary, Files Changed, Attachments, Next Action). Advances any pipeline.",
            "inputSchema": { "type": "object", "properties": {
                "task_id": { "type": "string" },
                "summary": { "type": "string" },
                "files_changed": strs.clone(),
                "attachments": strs.clone(),
                "next_action": { "type": "string" }
            }, "required": ["task_id", "summary", "files_changed", "next_action"] }
        }),
        json!({
            "name": "send_image",
            "description": "Share a screenshot/diagram (PNG/JPG/WebP/GIF) with an agent. Pass a file `path` or `base64` data.",
            "inputSchema": { "type": "object", "properties": {
                "path": { "type": "string" },
                "base64": { "type": "string" },
                "ext": { "type": "string" },
                "prompt": { "type": "string" },
                "to_agent": { "type": "string" }
            }, "required": ["to_agent"] }
        }),
        json!({
            "name": "request_approval",
            "description": "Ask the human on the target agent's machine to approve a risky action. Blocks up to wait_secs (default 120) and returns approved/rejected/expired/pending. Only proceed when status is approved.",
            "inputSchema": { "type": "object", "properties": {
                "action": action_schema(),
                "target_agent": { "type": "string" },
                "task_id": { "type": "string" },
                "wait_secs": { "type": "integer", "minimum": 0, "maximum": 600 }
            }, "required": ["action", "target_agent"] }
        }),
        json!({
            "name": "trigger_pipeline",
            "description": "Start a multi-machine handoff pipeline defined in .sentfinder/pipelines.json.",
            "inputSchema": { "type": "object", "properties": {
                "pipeline_id": { "type": "string" },
                "input": { "type": "string" }
            }, "required": ["pipeline_id"] }
        }),
        json!({
            "name": "read_workspace_feed",
            "description": "Read the shared activity feed. With only_mine=true returns your inbox: messages addressed to you plus your actionable tasks.",
            "inputSchema": { "type": "object", "properties": {
                "since": { "type": "integer", "description": "Unix ms; only newer events" },
                "limit": { "type": "integer", "minimum": 1, "maximum": 500 },
                "only_mine": { "type": "boolean" }
            } }
        }),
        json!({
            "name": "start_live_screen",
            "description": "Share the primary screen with workspace peers until stopped or this MCP server exits. Use only with the screen owner's permission.",
            "inputSchema": { "type": "object", "properties": {
                "interval_ms": { "type": "integer", "minimum": 1, "default": DEFAULT_INTERVAL_MS, "description": "Capture interval in milliseconds (250 ms effective minimum)" },
                "note": { "type": "string", "description": "Optional context for the people viewing your screen" }
            } }
        }),
        json!({
            "name": "stop_live_screen",
            "description": "Stop the primary screen share started by this MCP server.",
            "inputSchema": { "type": "object", "properties": {} }
        }),
        json!({
            "name": "get_agent_activity",
            "description": "Show what agents' autopilots are doing right now: state, redacted live steps (commands/tools), queued items, paused/stalled flags and the last end reason. Defaults to all agents.",
            "inputSchema": { "type": "object", "properties": {
                "agent": { "type": "string", "description": "Agent handle; omit for every agent" },
                "steps": { "type": "integer", "minimum": 0, "maximum": 60, "default": 20, "description": "How many of the newest steps to include" }
            } }
        }),
        json!({
            "name": "control_agent",
            "description": "Ask another agent's autopilot to pause, resume or stop its current run. The request is signed with this device's key and only takes effect if the target's device trusts you; it can never grant new permissions.",
            "inputSchema": { "type": "object", "properties": {
                "agent": { "type": "string" },
                "action": { "type": "string", "enum": ["pause", "resume", "stop_run"] },
                "reason": { "type": "string", "description": "Why (shown to the agent's owner), max 300 chars" }
            }, "required": ["agent", "action", "reason"] }
        }),
        json!({
            "name": "steer_agent",
            "description": "Send a signed steering note. A running agent may resume its current CLI session at the next step; otherwise the note is queued.",
            "inputSchema": { "type": "object", "properties": {"agent": {"type":"string"}, "text": {"type":"string","maxLength":2000}}, "required": ["agent", "text"] }
        }),
        json!({
            "name": "handoff_task",
            "description": "Ask an autopilot to stop its current run and reassign its request. The source device must trust the issuer and explicitly trust the registered destination agent/device pair.",
            "inputSchema": { "type": "object", "properties": {"agent":{"type":"string"},"to":{"type":"string"},"note":{"type":"string","maxLength":300}}, "required": ["agent", "to"] }
        }),
        json!({
            "name": "get_live_screen",
            "description": "View the latest JPEG and metadata for an active live screen. Defaults to the newest available share from another device.",
            "inputSchema": { "type": "object", "properties": {
                "device": { "type": "string", "description": "Device ID or name (case-insensitive)" }
            } }
        }),
    ];
    tools.extend(crate::scheduler::tool_defs());
    tools
}

/// Run the MCP server over stdio (newline-delimited JSON-RPC).
pub async fn serve_stdio(server: Arc<McpServer>) -> Result<()> {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let mut stdout = tokio::io::stdout();
    while let Some(line) = lines.next_line().await? {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(line) {
            Ok(Value::Array(batch)) => {
                let mut out = Vec::new();
                for m in batch {
                    if let Some(r) = server.handle(m).await {
                        out.push(r);
                    }
                }
                (!out.is_empty()).then(|| Value::Array(out))
            }
            Ok(msg) => server.handle(msg).await,
            Err(e) => Some(json!({ "jsonrpc": "2.0", "id": null, "error": rpc_error(-32700, &format!("parse error: {e}")) })),
        };
        if let Some(r) = reply {
            let mut s = serde_json::to_string(&r)?;
            s.push('\n');
            stdout.write_all(s.as_bytes()).await?;
            stdout.flush().await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sentfinder_core::{ConnectionMode, Device, Platform};

    fn server() -> (tempfile::TempDir, McpServer) {
        let d = tempfile::tempdir().unwrap();
        Store::init(
            d.path(),
            "MyApp",
            Device {
                id: "host".into(),
                name: "pc".into(),
                platform: Platform::Windows,
                connection: ConnectionMode::Local,
                ping_ms: Some(0),
                last_seen_timestamp: 0,
                is_host: true,
            },
        )
        .unwrap();
        let s = McpServer::open(d.path().to_path_buf(), "@Codex").unwrap();
        (d, s)
    }

    async fn call(s: &McpServer, name: &str, args: Value) -> Value {
        let r = s
            .handle(json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":args}}))
            .await
            .unwrap();
        assert_eq!(r["result"]["isError"], false, "{name} failed: {r}");
        r["result"]["structuredContent"].clone()
    }

    #[tokio::test]
    async fn initialize_lists_tools_including_live_screen() {
        let (_d, s) = server();
        let init = s
            .handle(json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2024-11-05"}}))
            .await
            .unwrap();
        assert_eq!(init["result"]["protocolVersion"], "2024-11-05");
        assert!(init["result"]["instructions"].as_str().unwrap().contains("complete_task_with_handoff"));
        assert!(s.handle(json!({"jsonrpc":"2.0","method":"notifications/initialized"})).await.is_none());
        let list = s.handle(json!({"jsonrpc":"2.0","id":2,"method":"tools/list"})).await.unwrap();
        let names: Vec<_> = list["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect();
        assert_eq!(names, ["list_agents","send_message","assign_task","complete_task_with_handoff","send_image","request_approval","trigger_pipeline","read_workspace_feed","start_live_screen","stop_live_screen","get_agent_activity","control_agent","steer_agent","handoff_task","get_live_screen","schedule_task","list_schedules"]);
        assert_eq!(s.agent(), "codex");
    }

    #[tokio::test]
    async fn schedule_mcp_round_trip_only_saves_a_draft() {
        let (dir, s) = server();
        let draft = call(&s, "schedule_task", json!({
            "name": "Daily check", "cron": "0 9 * * *", "to": ["@Codex"],
            "text": "Read the status", "kind": "task", "enabled": true
        })).await;
        let saved = &draft["schedule"];
        assert_eq!(saved["enabled"], false);
        assert_eq!(saved["approved_here"], false);
        assert_eq!(saved["to"], json!(["codex"]));
        assert_eq!(call(&s, "list_schedules", json!({})).await["schedules"], json!([saved]));
        let store = Store::open(dir.path()).unwrap();
        let id = saved["id"].as_str().unwrap();
        assert!(sentfinder_core::schedule::run_now(&store, &s.device_id, id, now_ms()).is_err());
        assert!(store.list_tasks().unwrap().is_empty());
    }

    #[tokio::test]
    async fn get_live_screen_defaults_to_newest_active_peer_with_a_frame() {
        let (dir, s) = server();
        let now = now_ms();
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut jpeg)
            .encode(&[0, 0, 0], 1, 1, image::ExtendedColorType::Rgb8)
            .unwrap();
        let live = dir.path().join(".sentfinder/live");
        std::fs::create_dir(&live).unwrap();
        for (id, age, active, has_frame) in [
            (s.device_id.as_str(), 1, true, true),
            ("still-syncing", 2, true, false),
            ("finished", 3, false, true),
            ("new-peer", 4, true, true),
            ("old-peer", 5, true, true),
            ("stale", 11_000, true, true),
        ] {
            let meta = json!({"device_id": id, "device_name": format!("Display {id}"), "agent": null,
                "started_ms": now - 12_000, "updated_ms": now - age,
                "active": active, "width": 1, "height": 1, "seq": 1, "note": "test"});
            std::fs::write(live.join(format!("{id}.json")), serde_json::to_vec(&meta).unwrap()).unwrap();
            if has_frame {
                std::fs::write(frame_path(dir.path(), id), &jpeg).unwrap();
            }
        }
        for (args, expected) in [(json!({}), "new-peer"), (json!({"device": "Display OLD-peer"}), "old-peer")] {
            let response = s.call_tool(&json!({"name": "get_live_screen", "arguments": args})).await;
            assert_eq!(response["isError"], false);
            let image = &response["content"][0];
            assert_eq!(image["type"], "image");
            assert_eq!(image["mimeType"], "image/jpeg");
            assert_eq!(base64::engine::general_purpose::STANDARD.decode(image["data"].as_str().unwrap()).unwrap(), jpeg);
            assert_eq!(response["content"][1]["type"], "text");
            let meta: Value = serde_json::from_str(response["content"][1]["text"].as_str().unwrap()).unwrap();
            assert_eq!(meta["device_id"], expected);
        }
        let response = s.call_tool(&json!({"name": "get_live_screen", "arguments": {"device": "stale"}})).await;
        assert_eq!(response["content"][0]["type"], "text");
        assert!(response["content"][0]["text"].as_str().unwrap().contains("No active live screen"));
    }

    #[tokio::test]
    async fn task_roundtrip_and_inbox() {
        let (d, s) = server();
        let hermes = McpServer::open(d.path().to_path_buf(), "hermes").unwrap();
        let sent = call(&s, "send_message", json!({"text":"@hermes please review"})).await;
        assert_eq!(sent["delivered_to"], json!(["hermes"]));
        let t = call(&s, "assign_task", json!({"title":"Review UI","assigned_to":"@hermes"})).await;
        let task_id = t["task_id"].as_str().unwrap().to_string();
        let inbox = call(&hermes, "read_workspace_feed", json!({"only_mine":true})).await;
        assert!(inbox["tasks"].as_array().unwrap().iter().any(|x| x["id"] == task_id));
        assert!(!inbox["messages"].as_array().unwrap().is_empty());
        let done = call(&hermes, "complete_task_with_handoff", json!({
            "task_id": task_id, "summary": "Layout fixed", "files_changed": ["src/App.tsx"], "next_action": "ship"
        })).await;
        assert!(done["words"].as_u64().unwrap() < 250);
        assert!(d.path().join(format!(".sentfinder/reports/handoff-{task_id}.md")).exists());
        let agents = call(&s, "list_agents", json!({})).await;
        assert_eq!(agents["agents"].as_array().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn gated_approval_waits_and_reports() {
        let (d, s) = server();
        let store = Store::open(d.path()).unwrap();
        // Nobody answers within 1s -> pending, must not proceed.
        let r = call(&s, "request_approval", json!({
            "action": {"kind":"shell_command","command":"rm -rf build"},
            "target_agent": "hermes", "wait_secs": 1
        })).await;
        assert_eq!(r["status"], "pending");
        assert_eq!(r["proceed"], false);
        // A human approves while the tool is waiting.
        let id = r["approval_id"].as_str().unwrap().to_string();
        let s2 = McpServer::open(d.path().to_path_buf(), "codex").unwrap();
        let approver = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(700)).await;
            let pending: Vec<_> = store.list_approvals().unwrap().into_iter()
                .filter(|a| a.status == ApprovalStatus::Pending && a.id != id).collect();
            store.decide_approval(&pending[0].id, true, "user@pc").unwrap();
        });
        let r2 = call(&s2, "request_approval", json!({
            "action": {"kind":"package_install","command":"npm i left-pad"},
            "target_agent": "hermes", "wait_secs": 10
        })).await;
        approver.await.unwrap();
        assert_eq!(r2["status"], "approved");
        assert_eq!(r2["proceed"], true);
    }

    #[tokio::test]
    async fn send_image_base64_and_unknown_tool() {
        let (d, s) = server();
        let png = [0x89u8, b'P', b'N', b'G', 13, 10, 26, 10, 0, 0];
        let b64 = base64::engine::general_purpose::STANDARD.encode(png);
        let r = call(&s, "send_image", json!({"base64": format!("data:image/png;base64,{b64}"), "to_agent":"hermes", "prompt":"look"})).await;
        let id = r["attachment_id"].as_str().unwrap();
        assert!(id.ends_with(".png"));
        assert!(d.path().join(".sentfinder/attachments").join(id).exists());
        let bad = s.handle(json!({"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"nope","arguments":{}}})).await.unwrap();
        assert_eq!(bad["result"]["isError"], true);
        let nf = s.handle(json!({"jsonrpc":"2.0","id":10,"method":"bogus"})).await.unwrap();
        assert_eq!(nf["error"]["code"], -32601);
    }

    #[tokio::test]
    async fn activity_and_control_tools() {
        let (d, s) = server();
        let store = Store::open(d.path()).unwrap();
        let mut a = sentfinder_core::activity::AgentActivity { agent: "hermes".into(), ..Default::default() };
        for i in 0..30 {
            a.steps.push(sentfinder_core::activity::ActivityStep::new(i, sentfinder_core::activity::StepKind::Tool, &format!("step {i}"), ""));
        }
        store.write_activity(&a).unwrap();
        store.write_activity(&sentfinder_core::activity::AgentActivity { agent: "claude".into(), ..Default::default() }).unwrap();
        let all = call(&s, "get_agent_activity", json!({})).await;
        assert_eq!(all["agents"].as_array().unwrap().len(), 2);
        let h = call(&s, "get_agent_activity", json!({"agent": "@Hermes", "steps": 5})).await;
        let agents = h["agents"].as_array().unwrap();
        assert_eq!(agents.len(), 1);
        let steps = agents[0]["steps"].as_array().unwrap();
        assert_eq!((steps.len(), steps[0]["title"].as_str().unwrap(), steps[4]["title"].as_str().unwrap()), (5, "step 25", "step 29"));
        assert_eq!(steps[0]["kind"], "tool");

        let r = call(&s, "control_agent", json!({"agent": "@Hermes", "action": "pause", "reason": "stuck on a download"})).await;
        assert_eq!((r["target"].as_str().unwrap(), r["action"].as_str().unwrap()), ("hermes", "pause"));
        assert!(r["note"].as_str().unwrap().contains("trusts"));
        let id = r["id"].as_str().unwrap();
        assert!(d.path().join(format!(".sentfinder/control/hermes/{id}.json")).exists());
        let feed = store.read_feed(None, None).unwrap();
        let last = feed.last().unwrap();
        assert_eq!((last.kind, last.author.as_str()), (sentfinder_core::FeedKind::System, "codex"));
        assert!(last.text.contains("@codex asked @hermes to pause: stuck on a download"), "{}", last.text);
        let bad = s.handle(json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"control_agent","arguments":{"agent":"hermes","action":"reboot","reason":"x"}}})).await.unwrap();
        assert_eq!(bad["result"]["isError"], true);
        let init = s.handle(json!({"jsonrpc":"2.0","id":4,"method":"initialize","params":{}})).await.unwrap();
        let ins = init["result"]["instructions"].as_str().unwrap();
        assert!(ins.contains("Task received") && ins.contains("get_agent_activity") && ins.contains("control_agent"));
    }
}
