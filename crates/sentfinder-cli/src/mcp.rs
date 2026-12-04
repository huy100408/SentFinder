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
use serde_json::{Value, json};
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
raw logs; it is the token-efficient source of truth.";

pub struct McpServer {
    store: Arc<Store>,
    agent: String,
    device_id: String,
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
        Ok(Self { store, agent, device_id })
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
            other => Err(anyhow!("unknown tool: {other}")),
        };
        match out {
            Ok(v) => json!({
                "content": [{ "type": "text", "text": serde_json::to_string_pretty(&v).unwrap_or_default() }],
                "structuredContent": v,
                "isError": false
            }),
            Err(e) => json!({
                "content": [{ "type": "text", "text": format!("error: {e:#}") }],
                "isError": true
            }),
        }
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
            let (events, tasks) = self.store.inbox(&self.agent)?;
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

/// The 8 SentFinder MCP tools with JSON Schema input definitions.
pub fn tool_list() -> Vec<Value> {
    let strs = json!({ "type": "array", "items": { "type": "string" } });
    vec![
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
    ]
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
    async fn initialize_lists_eight_tools() {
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
        assert_eq!(names, ["list_agents","send_message","assign_task","complete_task_with_handoff","send_image","request_approval","trigger_pipeline","read_workspace_feed"]);
        assert_eq!(s.agent(), "codex");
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
}
