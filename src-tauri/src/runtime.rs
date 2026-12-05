//! Tauri-independent workspace manager: registry of known workspaces, their stores and P2P
//! nodes, and every operation the UI performs. `lib.rs` wraps these in `#[tauri::command]`s.

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
use sentfinder_core::{
    ApprovalRequest, ConnectionMode, Device, FeedEvent, JoinTicket, LilFinderDigest, Pipeline,
    PipelineRun, Platform, Rule, Store, Task, WorkspaceFile, now_ms,
};
use sentfinder_core::activity::AgentActivity;
use sentfinder_core::lilfinder::{self, Assignment, ChatReply, ChatTurn, Summary};
use sentfinder_core::locks::{self, LockGuard, LockHeld, LockOwner};
use sentfinder_core::llm::{self, LlmConfig, LlmSettings};
use sentfinder_net::{Node, NodeEvent, NodeOptions, RelayChoice};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;

pub type EmitFn = Arc<dyn Fn(&str, Value) + Send + Sync>;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Host,
    Client,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegistryEntry {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    pub role: Role,
}

#[derive(Debug, Clone, Serialize)]
pub struct WorkspaceSummary {
    pub id: String,
    pub name: String,
    pub path: String,
    pub role: Role,
    pub lan_code: String,
    pub join_code: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct WorkspaceState {
    pub summary: WorkspaceSummary,
    pub workspace: WorkspaceFile,
    pub tasks: Vec<Task>,
    pub approvals: Vec<ApprovalRequest>,
    pub pipelines: Vec<Pipeline>,
    pub runs: Vec<PipelineRun>,
    pub rules: Vec<Rule>,
    pub this_device_id: String,
    pub peers: Vec<Device>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ClipboardPayload {
    pub kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub png_base64: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// What this app's sync node for a workspace is doing.
#[derive(Debug, Clone, PartialEq)]
pub enum NodeState {
    /// Waiting for / building the node (clients retry until the host is reachable).
    Starting,
    Running,
    /// Another live process (usually `sentfinder serve`) already syncs this folder.
    External { pid: u32, owner: LockOwner },
    Error { message: String },
    /// Networking is turned off (tests).
    Disabled,
}

struct Runtime {
    entry: RegistryEntry,
    store: Arc<Store>,
    device_id: String,
    node: Option<Node>,
    join_code: String,
    node_state: NodeState,
    /// `serve.lock` while this app's node runs; released (file removed) on drop.
    #[allow(dead_code)]
    serve_lock: Option<LockGuard>,
    #[cfg(desktop)]
    scheduler: sentfinder_cli::scheduler::Runner,
}

/// Sync status of one workspace, for the startup screen and sidebar.
#[derive(Debug, Clone, Serialize)]
pub struct SyncStatus {
    pub workspace_id: String,
    pub name: String,
    pub path: String,
    /// "starting" | "running" | "external" | "error" | "offline"
    pub state: String,
    pub detail: String,
    pub external_pid: Option<u32>,
    /// "app" | "cli"
    pub external_owner: Option<LockOwner>,
    pub peers: usize,
    /// "Direct" | "Relay" when at least one peer is connected.
    pub connection: Option<String>,
    pub is_host: bool,
}

pub struct Manager {
    data_dir: PathBuf,
    networking: bool,
    emit: EmitFn,
    registry: std::sync::Mutex<Vec<RegistryEntry>>,
    runtimes: Mutex<HashMap<String, Runtime>>,
    #[cfg(desktop)]
    live: std::sync::Mutex<HashMap<String, sentfinder_live::LiveShare>>,
    /// Last activity record seen per (workspace id, agent), to emit `sf://activity` on change.
    activity_seen: std::sync::Mutex<HashMap<(String, String), AgentActivity>>,
    /// Workspaces whose activity baseline was taken.
    activity_ws: std::sync::Mutex<std::collections::HashSet<String>>,
    stopping: std::sync::atomic::AtomicBool,
}

/// A live screen share as the UI sees it.
#[cfg(desktop)]
#[derive(Debug, Clone, Serialize)]
pub struct LiveScreen {
    #[serde(flatten)]
    pub meta: sentfinder_live::LiveMeta,
    pub frame_path: String,
    pub stale: bool,
}

pub fn this_platform() -> Platform {
    if cfg!(target_os = "macos") {
        Platform::Macos
    } else if cfg!(target_os = "windows") {
        Platform::Windows
    } else if cfg!(target_os = "ios") {
        Platform::Ios
    } else if cfg!(target_os = "linux") {
        Platform::Linux
    } else {
        Platform::Unknown
    }
}

pub fn device_name() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| match this_platform() {
            Platform::Macos => "Mac".into(),
            Platform::Windows => "Windows PC".into(),
            Platform::Ios => "iPhone".into(),
            Platform::Linux => "Linux".into(),
            Platform::Unknown => "Device".into(),
        })
}

impl Manager {
    /// `networking = false` keeps everything local (used by tests).
    pub fn new(data_dir: PathBuf, networking: bool, emit: EmitFn) -> Arc<Manager> {
        let registry: Vec<RegistryEntry> = std::fs::read(data_dir.join("workspaces.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Arc::new(Manager {
            data_dir,
            networking,
            emit,
            registry: std::sync::Mutex::new(registry),
            runtimes: Mutex::new(HashMap::new()),
            #[cfg(desktop)]
            live: std::sync::Mutex::new(HashMap::new()),
            activity_seen: std::sync::Mutex::new(HashMap::new()),
            activity_ws: std::sync::Mutex::new(std::collections::HashSet::new()),
            stopping: std::sync::atomic::AtomicBool::new(false),
        })
    }

    fn options(&self) -> NodeOptions {
        NodeOptions {
            device_name: device_name(),
            platform: this_platform(),
            relay: RelayChoice::Default,
            enable_mdns: !cfg!(target_os = "ios"),
        }
    }

    fn save_registry(&self) -> Result<()> {
        let reg = self.registry.lock().unwrap_or_else(|e| e.into_inner()).clone();
        std::fs::create_dir_all(&self.data_dir)?;
        sentfinder_core::atomic_write(
            &self.data_dir.join("workspaces.json"),
            &serde_json::to_vec_pretty(&reg)?,
        )
    }

    fn remember(&self, entry: RegistryEntry) -> Result<()> {
        {
            let mut reg = self.registry.lock().unwrap_or_else(|e| e.into_inner());
            reg.retain(|e| e.id != entry.id);
            reg.insert(0, entry);
        }
        self.save_registry()
    }

    /// Default folder for platforms without a folder picker (iOS sandbox).
    pub fn default_workspace_dir(&self, name: &str) -> PathBuf {
        let safe: String = name
            .chars()
            .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '-' })
            .collect();
        self.data_dir.join("workspaces").join(if safe.is_empty() { "Workspace".into() } else { safe })
    }

    pub async fn list(&self) -> Vec<WorkspaceSummary> {
        let reg = self.registry.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let runtimes = self.runtimes.lock().await;
        reg.into_iter()
            .filter(|e| e.path.join(".sentfinder/workspace.json").exists())
            .map(|e| match runtimes.get(&e.id) {
                Some(rt) => summary_of(rt),
                None => {
                    let lan = Store::open(&e.path)
                        .and_then(|s| s.workspace())
                        .map(|w| w.lan_code)
                        .unwrap_or_default();
                    WorkspaceSummary {
                        id: e.id.clone(),
                        name: e.name.clone(),
                        path: e.path.display().to_string(),
                        role: e.role.clone(),
                        lan_code: lan,
                        join_code: String::new(),
                    }
                }
            })
            .collect()
    }

    /// Create (or re-open) a hosted workspace in `path`.
    pub async fn create(self: &Arc<Self>, path: &str, name: Option<String>) -> Result<WorkspaceSummary> {
        let name = name.filter(|n| !n.trim().is_empty());
        let root = if path.trim().is_empty() {
            self.default_workspace_dir(name.as_deref().unwrap_or("Workspace"))
        } else {
            PathBuf::from(path)
        };
        std::fs::create_dir_all(&root)?;
        let device_id = sentfinder_net::local_device_id(&root)?;
        let store = if root.join(".sentfinder/workspace.json").exists() {
            Store::open(&root)?
        } else {
            let name = name.unwrap_or_else(|| {
                root.file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_else(|| "Workspace".into())
            });
            Store::init(
                &root,
                name.as_str(),
                Device {
                    id: device_id.clone(),
                    name: device_name(),
                    platform: this_platform(),
                    connection: ConnectionMode::Local,
                    ping_ms: Some(0),
                    last_seen_timestamp: 0,
                    is_host: true,
                },
            )?
        };
        let ws = store.workspace()?;
        let role = if ws.host_device_id == device_id || Node::saved_ticket(&root).is_none() {
            Role::Host
        } else {
            Role::Client
        };
        let entry = RegistryEntry { id: ws.id.clone(), name: ws.name.clone(), path: root, role };
        self.remember(entry.clone())?;
        self.start(entry).await
    }

    /// Join with an `sf2-`/`sf1:` universal code or an `SF-1234` LAN code into `path`.
    pub async fn join(self: &Arc<Self>, code: &str, path: &str) -> Result<WorkspaceSummary> {
        if !self.networking {
            bail!("networking is disabled");
        }
        let code = code.trim();
        let ticket = if JoinTicket::is_universal_code(code) {
            JoinTicket::decode(code)?
        } else if code.to_ascii_uppercase().starts_with("SF-") {
            sentfinder_net::resolve_lan_code(code, Duration::from_secs(8))
                .await
                .with_context(|| format!("couldn't find {code} on this network — use the sf2- join code instead"))?
        } else {
            bail!("that doesn't look like a SentFinder code (sf2-… or SF-1234)");
        };
        let root = if path.trim().is_empty() {
            // Short sf2 codes carry no name; it arrives after authentication.
            let name = if ticket.workspace_name.trim().is_empty() {
                format!("Joined-{}", ticket.endpoint_id.chars().take(6).collect::<String>())
            } else {
                ticket.workspace_name.clone()
            };
            self.default_workspace_dir(&name)
        } else {
            PathBuf::from(path)
        };
        std::fs::create_dir_all(&root)?;
        if let Some(rt) = self.runtimes.lock().await.remove(&ticket.workspace_id) {
            #[cfg(desktop)]
            drop(rt.scheduler);
            if let Some(n) = rt.node {
                n.shutdown().await;
            }
        }
        let serve_lock = self.take_serve_lock(&root).await?;
        let (node, store) = Node::join(&ticket, &root, self.options()).await?;
        let device_id = node.endpoint_id();
        let ws = store.workspace()?;
        let entry = RegistryEntry { id: ws.id.clone(), name: ws.name.clone(), path: root, role: Role::Client };
        self.remember(entry.clone())?;
        let join_code = ticket.encode()?;
        let rt = Runtime {
            #[cfg(desktop)]
            scheduler: sentfinder_cli::scheduler::spawn(entry.path.clone()),
            entry,
            store,
            device_id,
            node: Some(node.clone()),
            join_code,
            node_state: NodeState::Running,
            serve_lock: Some(serve_lock),
        };
        let summary = summary_of(&rt);
        self.runtimes.lock().await.insert(ws.id.clone(), rt);
        self.forward_events(ws.id.clone(), node);
        Ok(summary)
    }

    /// Ensure a registered workspace is loaded; networking starts in the background.
    async fn start(self: &Arc<Self>, entry: RegistryEntry) -> Result<WorkspaceSummary> {
        if let Some(rt) = self.runtimes.lock().await.get(&entry.id) {
            return Ok(summary_of(rt));
        }
        let store = Arc::new(Store::open(&entry.path)?);
        let device_id = sentfinder_net::local_device_id(&entry.path)?;
        let join_code = match entry.role {
            Role::Client => Node::saved_ticket(&entry.path).and_then(|t| t.encode().ok()).unwrap_or_default(),
            Role::Host => String::new(),
        };
        let node_state = if self.networking { NodeState::Starting } else { NodeState::Disabled };
        let mut runtimes = self.runtimes.lock().await;
        if let Some(rt) = runtimes.get(&entry.id) {
            return Ok(summary_of(rt));
        }
        let rt = Runtime {
            #[cfg(desktop)]
            scheduler: sentfinder_cli::scheduler::spawn(entry.path.clone()),
            entry: entry.clone(), store, device_id, node: None, join_code, node_state, serve_lock: None,
        };
        let summary = summary_of(&rt);
        runtimes.insert(entry.id.clone(), rt);
        drop(runtimes);
        if self.networking {
            let me = self.clone();
            tokio::spawn(async move { me.connect_loop(entry).await });
        }
        Ok(summary)
    }

    /// Take `serve.lock` for this folder (off the async threads: acquiring may briefly wait).
    async fn take_serve_lock(&self, root: &std::path::Path) -> Result<LockGuard> {
        let path = locks::serve_lock_path(root);
        let r = tokio::task::spawn_blocking(move || locks::try_acquire(&path, LockOwner::App)).await?;
        r.map_err(|e| match e.downcast_ref::<LockHeld>() {
            Some(held) => anyhow!("{held} — stop it, or use \"Take over\" in SentFinder"),
            None => e,
        })
    }

    async fn set_node_state(&self, id: &str, state: NodeState) {
        let changed = match self.runtimes.lock().await.get_mut(id) {
            Some(rt) if rt.node_state != state => {
                rt.node_state = state;
                true
            }
            _ => false,
        };
        if changed {
            (self.emit)("sf://services", json!({}));
        }
    }

    /// Start the P2P node; clients retry until the host is reachable. While another process
    /// (e.g. `sentfinder serve`) holds `serve.lock` this only watches the lock, and starts the
    /// node as soon as that process is gone.
    async fn connect_loop(self: Arc<Self>, entry: RegistryEntry) {
        let mut delay = Duration::from_secs(3);
        loop {
            if self.stopping.load(std::sync::atomic::Ordering::SeqCst) {
                return;
            }
            let store = match self.runtimes.lock().await.get(&entry.id) {
                Some(rt) if rt.node.is_none() => rt.store.clone(),
                _ => return, // already connected or workspace closed
            };
            let path = locks::serve_lock_path(&entry.path);
            let acquired = tokio::task::spawn_blocking(move || locks::try_acquire(&path, LockOwner::App)).await;
            let guard = match acquired {
                Ok(Ok(g)) => g,
                Ok(Err(e)) => {
                    let state = match e.downcast_ref::<LockHeld>() {
                        Some(h) => NodeState::External { pid: h.info.pid, owner: h.info.owner },
                        None => NodeState::Error { message: format!("{e:#}") },
                    };
                    self.set_node_state(&entry.id, state).await;
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    continue;
                }
                Err(_) => return,
            };
            self.set_node_state(&entry.id, NodeState::Starting).await;
            let result: Result<(Node, String)> = async {
                match entry.role {
                    Role::Host => {
                        let node = Node::host(store, self.options()).await?;
                        let code = node.ticket().await?.encode()?;
                        Ok((node, code))
                    }
                    Role::Client => {
                        let ticket = Node::saved_ticket(&entry.path)
                            .ok_or_else(|| anyhow!("no saved join ticket"))?;
                        let (node, _) = Node::join(&ticket, &entry.path, self.options()).await?;
                        Ok((node, ticket.encode()?))
                    }
                }
            }
            .await;
            match result {
                Ok((node, code)) => {
                    {
                        let mut rts = self.runtimes.lock().await;
                        match rts.get_mut(&entry.id) {
                            Some(rt) => {
                                rt.node = Some(node.clone());
                                rt.join_code = code;
                                rt.serve_lock = Some(guard);
                                rt.node_state = NodeState::Running;
                            }
                            None => {
                                drop(rts);
                                node.shutdown().await; // workspace was closed meanwhile
                                return;
                            }
                        }
                    }
                    self.forward_events(entry.id.clone(), node);
                    (self.emit)("sf://state", json!({ "workspace_id": entry.id }));
                    (self.emit)("sf://services", json!({}));
                    return;
                }
                Err(e) => {
                    drop(guard);
                    self.set_node_state(&entry.id, NodeState::Error { message: format!("{e:#}") }).await;
                    tracing::warn!("workspace {} offline: {e:#}; retrying in {delay:?}", entry.name);
                    tokio::time::sleep(delay).await;
                    delay = (delay * 2).min(Duration::from_secs(60));
                }
            }
        }
    }

    fn forward_events(&self, workspace_id: String, node: Node) {
        let emit = self.emit.clone();
        let mut rx = node.subscribe();
        tokio::spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(NodeEvent::FeedAppended(event)) => {
                        emit("sf://feed", json!({ "workspace_id": workspace_id, "event": event }));
                        emit("sf://state", json!({ "workspace_id": workspace_id }));
                    }
                    Ok(NodeEvent::FileSynced(path)) => {
                        if path.starts_with("live/") {
                            emit("sf://live", json!({ "workspace_id": workspace_id }));
                        } else if path.starts_with("activity/") {
                            // `sf://activity` comes from the activity poller (single source of truth).
                        } else {
                            emit("sf://state", json!({ "workspace_id": workspace_id }));
                        }
                    }
                    Ok(NodeEvent::PeersChanged(devices)) => {
                        emit("sf://peers", json!({ "workspace_id": workspace_id, "devices": devices }))
                    }
                    Ok(NodeEvent::ApprovalRequested(approval)) => {
                        emit("sf://approval", json!({ "workspace_id": workspace_id, "approval": approval }))
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                }
            }
        });
    }

    /// Load every registered workspace (called at app launch).
    pub async fn start_all(self: &Arc<Self>) {
        let reg = self.registry.lock().unwrap_or_else(|e| e.into_inner()).clone();
        for e in reg {
            if e.path.join(".sentfinder/workspace.json").exists() {
                if let Err(err) = self.start(e.clone()).await {
                    tracing::warn!("could not open {}: {err:#}", e.path.display());
                }
            }
        }
    }

    pub async fn open(self: &Arc<Self>, id: &str) -> Result<WorkspaceState> {
        let entry = self
            .registry
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|e| e.id == id)
            .cloned()
            .ok_or_else(|| anyhow!("unknown workspace {id}"))?;
        self.start(entry.clone()).await?;
        self.remember(entry)?; // most-recent first
        self.state(id).await
    }

    async fn handle(&self, id: &str) -> Result<(Arc<Store>, String, Option<Node>)> {
        let rts = self.runtimes.lock().await;
        let rt = rts.get(id).ok_or_else(|| anyhow!("workspace {id} is not open"))?;
        Ok((rt.store.clone(), rt.device_id.clone(), rt.node.clone()))
    }

    pub async fn workspace_root(&self, id: &str) -> Result<PathBuf> {
        Ok(self.handle(id).await?.0.root().to_path_buf())
    }

    pub async fn state(&self, id: &str) -> Result<WorkspaceState> {
        let (store, device_id, node) = self.handle(id).await?;
        let summary = summary_of(self.runtimes.lock().await.get(id).ok_or_else(|| anyhow!("closed"))?);
        Ok(WorkspaceState {
            summary,
            workspace: store.workspace()?,
            tasks: store.list_tasks()?,
            approvals: store.list_approvals()?,
            pipelines: store.load_pipelines()?,
            runs: store.list_runs()?,
            rules: store.load_rules()?,
            this_device_id: device_id,
            peers: match node {
                Some(n) => n.peers().await,
                None => vec![],
            },
        })
    }

    fn user(&self) -> String {
        format!("user@{}", device_name())
    }

    fn changed(&self, id: &str) {
        (self.emit)("sf://state", json!({ "workspace_id": id }));
    }

    pub async fn read_feed(&self, id: &str, since: Option<i64>, limit: Option<usize>) -> Result<Vec<FeedEvent>> {
        self.handle(id).await?.0.read_feed(since, limit)
    }

    pub async fn post_message(&self, id: &str, text: &str, attachments: Vec<String>) -> Result<FeedEvent> {
        let (store, dev, _) = self.handle(id).await?;
        let ev = store.post_message(&self.user(), &dev, text, attachments, this_platform())?;
        self.changed(id);
        Ok(ev)
    }

    pub async fn import_attachment(&self, id: &str, path: &str) -> Result<String> {
        self.handle(id).await?.0.import_attachment(path)
    }

    pub async fn save_attachment_base64(&self, id: &str, b64: &str, ext: &str) -> Result<String> {
        let b64 = b64.split_once("base64,").map(|(_, d)| d).unwrap_or(b64);
        let bytes = base64::engine::general_purpose::STANDARD.decode(b64.trim()).context("invalid base64")?;
        self.handle(id).await?.0.save_attachment_bytes(&bytes, ext)
    }

    pub async fn attachment_path(&self, id: &str, attachment_id: &str) -> Result<String> {
        Ok(self.handle(id).await?.0.attachment_path(attachment_id)?.display().to_string())
    }

    pub async fn read_report(&self, id: &str, rel: &str) -> Result<String> {
        let rel = rel.trim_start_matches(".sentfinder/");
        let bytes = self.handle(id).await?.0.read_rel(rel)?;
        Ok(String::from_utf8_lossy(&bytes).to_string())
    }

    pub async fn set_security(&self, id: &str, safety_gate: Option<bool>, quick_routing: Option<bool>) -> Result<WorkspaceFile> {
        let ws = self.handle(id).await?.0.update_workspace(|w| {
            if let Some(g) = safety_gate {
                w.security.safety_gate = g;
            }
            if let Some(q) = quick_routing {
                w.security.quick_routing = q;
            }
        })?;
        self.changed(id);
        Ok(ws)
    }

    pub async fn decide_approval(&self, id: &str, approval_id: &str, approve: bool) -> Result<ApprovalRequest> {
        let a = self.handle(id).await?.0.decide_approval(approval_id, approve, &self.user())?;
        self.changed(id);
        Ok(a)
    }

    pub async fn save_rules(&self, id: &str, rules: Vec<Rule>) -> Result<()> {
        self.handle(id).await?.0.save_rules(&rules)?;
        self.changed(id);
        Ok(())
    }

    pub async fn save_pipelines(&self, id: &str, pipelines: Vec<Pipeline>) -> Result<()> {
        self.handle(id).await?.0.save_pipelines(&pipelines)?;
        self.changed(id);
        Ok(())
    }

    pub async fn trigger_pipeline(&self, id: &str, pipeline_id: &str, input: &str) -> Result<PipelineRun> {
        let run = self.handle(id).await?.0.trigger_pipeline(pipeline_id, input, &self.user())?;
        self.changed(id);
        Ok(run)
    }

    pub async fn digest(&self, id: &str) -> Result<LilFinderDigest> {
        let (store, dev, _) = self.handle(id).await?;
        store.get_lil_finder_digest(&dev, now_ms())
    }

    pub async fn get_llm_settings(&self) -> Result<LlmSettings> {
        Ok(tokio::task::spawn_blocking(llm::get_settings).await?)
    }

    pub async fn save_llm_settings(&self, base_url: String, model: String, api_key: Option<String>, fallback_model: Option<String>) -> Result<LlmSettings> {
        tokio::task::spawn_blocking(move || llm::save_settings(&base_url, &model, api_key, fallback_model)).await?
    }

    pub async fn lil_finder_summarize(&self, id: &str) -> Result<Summary> {
        let (store, dev, _) = self.handle(id).await?;
        tokio::task::spawn_blocking(move || {
            let config = LlmConfig::load();
            lilfinder::summarize(&store, &dev, now_ms(), config.as_ref())
        }).await?
    }

    pub async fn lil_finder_chat(&self, id: &str, history: Vec<ChatTurn>, message: String) -> Result<ChatReply> {
        let (store, dev, node) = self.handle(id).await?;
        let peers = match node {
            Some(node) => node.peers().await,
            None => vec![],
        };
        tokio::task::spawn_blocking(move || {
            let config = LlmConfig::load().context("Set an LLM API key in Settings to chat with Lil Finder")?;
            lilfinder::chat(&store, &dev, &peers, history, message, &config)
        }).await?
    }

    pub async fn lil_finder_dispatch(&self, id: &str, assignments: Vec<Assignment>) -> Result<Vec<Task>> {
        let (store, dev, _) = self.handle(id).await?;
        let author = self.user();
        let has_assignments = !assignments.is_empty();
        let result = tokio::task::spawn_blocking(move || {
            lilfinder::dispatch(&store, &dev, &author, this_platform(), assignments)
        }).await?;
        // A Store error can occur after a task is written, so prompt the UI to refresh either way.
        if has_assignments {
            self.changed(id);
        }
        result
    }

    pub async fn mark_caught_up(&self, id: &str) -> Result<()> {
        let (store, dev, _) = self.handle(id).await?;
        // Make sure this device has a record to stamp (e.g. a client that never pinged yet).
        let ws = store.workspace()?;
        if !ws.devices.iter().any(|d| d.id == dev) {
            store.upsert_device(Device {
                id: dev.clone(),
                name: device_name(),
                platform: this_platform(),
                connection: ConnectionMode::Local,
                ping_ms: Some(0),
                last_seen_timestamp: 0,
                is_host: false,
            })?;
        }
        store.mark_seen(&dev, now_ms())?;
        self.changed(id);
        Ok(())
    }

    pub async fn join_code(&self, id: &str) -> Result<String> {
        let rts = self.runtimes.lock().await;
        let rt = rts.get(id).ok_or_else(|| anyhow!("workspace {id} is not open"))?;
        if rt.join_code.is_empty() {
            // Another process (`sentfinder serve`) hosts it: it wrote the code next to the lock.
            if matches!(rt.node_state, NodeState::External { .. })
                && let Ok(t) = std::fs::read_to_string(rt.entry.path.join(".sentfinder/local/host_ticket.txt"))
                && !t.trim().is_empty()
            {
                return Ok(t.trim().to_string());
            }
            bail!("still connecting to the P2P network — the join code appears in a moment");
        }
        Ok(rt.join_code.clone())
    }

    /// Quick-Drop: save the clipboard image (if any) and dispatch it to `agent`.
    pub async fn quick_drop_send(
        &self,
        id: &str,
        agent: &str,
        prompt: &str,
        png_base64: Option<String>,
        text: Option<String>,
    ) -> Result<FeedEvent> {
        let mut attachments = vec![];
        if let Some(b64) = png_base64.filter(|s| !s.is_empty()) {
            attachments.push(self.save_attachment_base64(id, &b64, "png").await?);
        }
        let agent = agent.trim().trim_start_matches('@');
        if agent.is_empty() {
            bail!("pick an agent");
        }
        let mut body = format!("@{agent} {}", prompt.trim()).trim().to_string();
        if let Some(t) = text.filter(|t| !t.trim().is_empty()) {
            body.push_str("\n\n");
            body.push_str(t.trim());
        }
        self.post_message(id, &body, attachments).await
    }

    /// Live screen shares in a workspace (this device's and peers').
    #[cfg(desktop)]
    pub async fn list_live_screens(&self, id: &str) -> Result<Vec<LiveScreen>> {
        let root = self.workspace_root(id).await?;
        let now = now_ms();
        let metas = tokio::task::spawn_blocking({
            let root = root.clone();
            move || sentfinder_live::list_live(&root)
        })
        .await??;
        Ok(metas
            .into_iter()
            .map(|meta| LiveScreen {
                frame_path: sentfinder_live::frame_path(&root, &meta.device_id).display().to_string(),
                stale: !meta.active || meta.is_stale(now),
                meta,
            })
            .collect())
    }

    /// Start sharing this device's primary screen into the workspace.
    #[cfg(desktop)]
    pub async fn start_live_share(&self, id: &str, interval_ms: Option<u64>, note: Option<String>) -> Result<()> {
        if self.live.lock().unwrap_or_else(|e| e.into_inner()).contains_key(id) {
            return Ok(());
        }
        let (root, store, device_id) = {
            let rts = self.runtimes.lock().await;
            let rt = rts.get(id).ok_or_else(|| anyhow!("workspace not open"))?;
            (rt.entry.path.clone(), rt.store.clone(), rt.device_id.clone())
        };
        let name = device_name();
        let interval = interval_ms.unwrap_or(sentfinder_live::DEFAULT_INTERVAL_MS).clamp(500, 10_000);
        let share = tokio::task::spawn_blocking({
            let (root, device_id, name) = (root.clone(), device_id.clone(), name.clone());
            move || sentfinder_live::LiveShare::start(root, device_id, name, None, interval, note)
        })
        .await??;
        self.live.lock().unwrap_or_else(|e| e.into_inner()).insert(id.to_string(), share);
        let ev = store.post_message(&self.user(), &device_id, &format!("🔴 {name} is sharing its screen live"), vec![], this_platform())?;
        (self.emit)("sf://feed", json!({ "workspace_id": id, "event": ev }));
        (self.emit)("sf://live", json!({ "workspace_id": id }));
        Ok(())
    }

    /// Stop this device's share (no-op when not sharing).
    #[cfg(desktop)]
    pub async fn stop_live_share(&self, id: &str) -> Result<()> {
        let share = self.live.lock().unwrap_or_else(|e| e.into_inner()).remove(id);
        let Some(share) = share else { return Ok(()) };
        tokio::task::spawn_blocking(move || share.stop()).await?;
        let (store, device_id) = {
            let rts = self.runtimes.lock().await;
            let rt = rts.get(id).ok_or_else(|| anyhow!("workspace not open"))?;
            (rt.store.clone(), rt.device_id.clone())
        };
        let ev = store.post_message(&self.user(), &device_id, &format!("{} stopped sharing its screen", device_name()), vec![], this_platform())?;
        (self.emit)("sf://feed", json!({ "workspace_id": id, "event": ev }));
        (self.emit)("sf://live", json!({ "workspace_id": id }));
        Ok(())
    }

    /// Sync status of every registered workspace.
    pub async fn sync_status(&self) -> Vec<SyncStatus> {
        let reg = self.registry.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let mut snap = Vec::new();
        {
            let rts = self.runtimes.lock().await;
            for e in reg.into_iter().filter(|e| e.path.join(".sentfinder/workspace.json").exists()) {
                let rt = rts.get(&e.id).map(|rt| (rt.node_state.clone(), rt.node.clone()));
                snap.push((e, rt));
            }
        }
        let mut out = Vec::new();
        for (e, rt) in snap {
            let mut st = SyncStatus {
                workspace_id: e.id.clone(),
                name: e.name.clone(),
                path: e.path.display().to_string(),
                state: "starting".into(),
                detail: String::new(),
                external_pid: None,
                external_owner: None,
                peers: 0,
                connection: None,
                is_host: e.role == Role::Host,
            };
            match rt {
                None => {
                    st.state = "error".into();
                    st.detail = "workspace is not loaded".into();
                }
                Some((NodeState::Starting, _)) => {
                    st.detail = if st.is_host { "Starting the sync node…".into() } else { "Connecting to the host…".into() };
                }
                Some((NodeState::Disabled, _)) => {
                    st.state = "offline".into();
                    st.detail = "Networking is off".into();
                }
                Some((NodeState::Error { message }, _)) => {
                    st.state = "error".into();
                    st.detail = message;
                }
                Some((NodeState::External { pid, owner }, _)) => {
                    st.state = "external".into();
                    st.detail = format!("Already syncing in {} (pid {pid})", owner.label());
                    st.external_pid = Some(pid);
                    st.external_owner = Some(owner);
                }
                Some((NodeState::Running, node)) => {
                    st.state = "running".into();
                    let peers = match node {
                        Some(n) => n.peers().await,
                        None => vec![],
                    };
                    st.peers = peers.len();
                    st.connection = connection_label(&peers);
                    st.detail = match (st.peers, &st.connection) {
                        (0, _) => if st.is_host { "Hosting — waiting for devices".into() } else { "Connected — host offline, reconnecting".into() },
                        (n, Some(c)) => format!("{n} device{} connected · {c}", if n == 1 { "" } else { "s" }),
                        (n, None) => format!("{n} device{} connected", if n == 1 { "" } else { "s" }),
                    };
                }
            }
            out.push(st);
        }
        out
    }

    /// Stop the external process syncing this workspace so the app's node can start.
    #[cfg(desktop)]
    pub async fn take_over_serve(&self, id: &str) -> Result<()> {
        let root = {
            let rts = self.runtimes.lock().await;
            let rt = rts.get(id).ok_or_else(|| anyhow!("workspace {id} is not open"))?;
            if rt.node.is_some() {
                return Ok(()); // already running in this app
            }
            rt.entry.path.clone()
        };
        let path = locks::serve_lock_path(&root);
        tokio::task::spawn_blocking(move || locks::take_over(&path, Duration::from_secs(10))).await??;
        (self.emit)("sf://services", json!({}));
        Ok(())
    }

    /// Activity records (this device's agents and synced peers') of a workspace.
    pub async fn list_activity(&self, id: &str) -> Result<Vec<AgentActivity>> {
        let (store, _, _) = self.handle(id).await?;
        tokio::task::spawn_blocking(move || store.list_activity()).await?
    }

    /// Compare activity records with the last poll and emit `sf://activity`
    /// (`{workspace_id, activity}`) for every new or changed one. The first poll of a workspace
    /// only records the baseline.
    pub async fn poll_activity(&self) {
        let ids: Vec<(String, Arc<Store>)> =
            self.runtimes.lock().await.iter().map(|(id, rt)| (id.clone(), rt.store.clone())).collect();
        for (id, store) in ids {
            let Ok(Ok(list)) = tokio::task::spawn_blocking(move || store.list_activity()).await else { continue };
            let mut changed = Vec::new();
            {
                let mut seen = self.activity_seen.lock().unwrap_or_else(|e| e.into_inner());
                let first = self.activity_ws.lock().unwrap_or_else(|e| e.into_inner()).insert(id.clone());
                for a in list {
                    let key = (id.clone(), a.agent.clone());
                    if seen.get(&key) != Some(&a) {
                        seen.insert(key, a.clone());
                        if !first {
                            changed.push(a);
                        }
                    }
                }
            }
            for a in changed {
                (self.emit)("sf://activity", json!({ "workspace_id": id, "activity": a }));
            }
        }
    }

    /// Poll `.sentfinder/activity/` of every open workspace once a second until shutdown.
    /// Covers local writes (in-app and CLI autopilots) and files synced from peers.
    pub fn spawn_activity_poller(self: &Arc<Self>) {
        let me = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(1));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            while !me.stopping.load(std::sync::atomic::Ordering::SeqCst) {
                tick.tick().await;
                me.poll_activity().await;
            }
        });
    }

    /// This device's id in a workspace (used to bind in-app agents to this device).
    pub async fn device_id_of(&self, id: &str) -> Result<String> {
        Ok(self.handle(id).await?.1)
    }

    pub async fn store_of(&self, id: &str) -> Result<Arc<Store>> {
        Ok(self.handle(id).await?.0)
    }

    pub(crate) async fn drop_route(&self, id: &str) -> Result<(Arc<Store>, Option<Node>)> {
        let (store, _, node) = self.handle(id).await?;
        Ok((store, node))
    }

    pub async fn shutdown(&self) {
        self.stopping.store(true, std::sync::atomic::Ordering::SeqCst);
        #[cfg(desktop)]
        let shares: Vec<_> = self.live.lock().unwrap_or_else(|e| e.into_inner()).drain().map(|(_, s)| s).collect();
        #[cfg(desktop)]
        for s in shares {
            let _ = tokio::task::spawn_blocking(move || s.stop()).await;
        }
        let mut rts = self.runtimes.lock().await;
        for (_, rt) in rts.drain() {
            #[cfg(desktop)]
            drop(rt.scheduler);
            if let Some(n) = rt.node {
                n.shutdown().await;
            }
        }
    }
}

/// "Direct" when any peer link is a direct (LAN/P2P) path, "Relay" when all go through a relay.
fn connection_label(peers: &[Device]) -> Option<String> {
    if peers.is_empty() {
        return None;
    }
    let direct = peers.iter().any(|d| matches!(d.connection, ConnectionMode::DirectLan | ConnectionMode::DirectP2pWan));
    Some(if direct { "Direct" } else { "Relay" }.to_string())
}

fn summary_of(rt: &Runtime) -> WorkspaceSummary {
    let lan_code = rt.store.workspace().map(|w| w.lan_code).unwrap_or_default();
    WorkspaceSummary {
        id: rt.entry.id.clone(),
        name: rt.entry.name.clone(),
        path: rt.entry.path.display().to_string(),
        role: rt.entry.role.clone(),
        lan_code,
        join_code: rt.join_code.clone(),
    }
}

/// QR code (SVG) for a join code.
pub fn qr_svg(code: &str) -> Result<String> {
    use qrcode::render::svg;
    let qr = qrcode::QrCode::with_error_correction_level(code.as_bytes(), qrcode::EcLevel::M)
        .map_err(|e| anyhow!("qr: {e}"))?;
    Ok(qr
        .render::<svg::Color>()
        .min_dimensions(240, 240)
        .dark_color(svg::Color("#0A2540"))
        .light_color(svg::Color("#FFFFFF"))
        .build())
}

/// Read the system clipboard: image first (as PNG), then text.
#[cfg(desktop)]
pub fn read_clipboard() -> Result<ClipboardPayload> {
    let mut cb = arboard::Clipboard::new().map_err(|e| anyhow!("clipboard unavailable: {e}"))?;
    if let Ok(img) = cb.get_image() {
        let png = encode_png(img.width as u32, img.height as u32, &img.bytes)?;
        return Ok(ClipboardPayload {
            kind: "image",
            png_base64: Some(base64::engine::general_purpose::STANDARD.encode(png)),
            text: None,
        });
    }
    if let Ok(t) = cb.get_text() {
        if !t.trim().is_empty() {
            return Ok(ClipboardPayload { kind: "text", png_base64: None, text: Some(t) });
        }
    }
    Ok(ClipboardPayload { kind: "empty", png_base64: None, text: None })
}

#[cfg(mobile)]
pub fn read_clipboard() -> Result<ClipboardPayload> {
    Ok(ClipboardPayload { kind: "empty", png_base64: None, text: None })
}

/// Encode RGBA8 pixels as PNG.
#[cfg(desktop)]
pub fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>> {
    if rgba.len() != (width as usize) * (height as usize) * 4 {
        bail!("clipboard image has unexpected size");
    }
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, width, height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header()?;
        w.write_image_data(rgba)?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex as StdMutex;

    fn manager() -> (tempfile::TempDir, Arc<Manager>, Arc<StdMutex<Vec<String>>>) {
        let d = tempfile::tempdir().unwrap();
        let log = Arc::new(StdMutex::new(Vec::new()));
        let l2 = log.clone();
        let emit: EmitFn = Arc::new(move |name, _| l2.lock().unwrap().push(name.to_string()));
        let m = Manager::new(d.path().join("appdata"), false, emit);
        (d, m, log)
    }

    #[tokio::test]
    async fn create_post_digest_catch_up() {
        let (d, m, log) = manager();
        let root = d.path().join("MyApp");
        let s = m.create(root.to_str().unwrap(), None).await.unwrap();
        assert_eq!(s.name, "MyApp");
        assert_eq!(s.role, Role::Host);
        assert!(s.lan_code.starts_with("SF-"));
        assert_eq!(m.list().await.len(), 1);

        let png = encode_png(2, 1, &[255, 0, 0, 255, 0, 0, 255, 255]).unwrap();
        let b64 = base64::engine::general_purpose::STANDARD.encode(&png);
        let ev = m.quick_drop_send(&s.id, "@hermes", "Review this UI screenshot", Some(b64), None).await.unwrap();
        assert_eq!(ev.to_agents, vec!["hermes".to_string()]);
        assert_eq!(ev.attachments.len(), 1);
        let p = m.attachment_path(&s.id, &ev.attachments[0]).await.unwrap();
        assert_eq!(std::fs::read(p).unwrap(), png);

        let digest = m.digest(&s.id).await.unwrap();
        assert!(digest.greeting.contains("MyApp"));
        assert_eq!(digest.new_attachments.len(), 1);
        m.mark_caught_up(&s.id).await.unwrap();
        let after = m.digest(&s.id).await.unwrap();
        assert!(after.new_attachments.is_empty());

        let st = m.state(&s.id).await.unwrap();
        assert!(st.workspace.security.safety_gate);
        let ws = m.set_security(&s.id, Some(false), None).await.unwrap();
        assert!(!ws.security.safety_gate);
        assert!(log.lock().unwrap().iter().any(|e| e == "sf://state"));

        // Registry survives a restart; re-opening the same folder doesn't create a new workspace.
        let m2 = Manager::new(d.path().join("appdata"), false, Arc::new(|_, _| {}));
        assert_eq!(m2.list().await[0].id, s.id);
        let again = m2.create(root.to_str().unwrap(), Some("Other".into())).await.unwrap();
        assert_eq!(again.id, s.id);
        let st2 = m2.open(&s.id).await.unwrap();
        assert_eq!(st2.summary.name, "MyApp");
    }

    #[tokio::test]
    async fn activity_poller_emits_new_and_changed_records_but_not_the_baseline() {
        use sentfinder_core::activity::{ActivityState, AgentActivity};
        let d = tempfile::tempdir().unwrap();
        let events: Arc<StdMutex<Vec<(String, Value)>>> = Arc::new(StdMutex::new(Vec::new()));
        let e2 = events.clone();
        let emit: EmitFn = Arc::new(move |n, v| e2.lock().unwrap().push((n.to_string(), v)));
        let m = Manager::new(d.path().join("appdata"), false, emit);
        let root = d.path().join("W");
        let s = m.create(root.to_str().unwrap(), None).await.unwrap();
        let store = m.store_of(&s.id).await.unwrap();
        let act = |state, summary: &str| AgentActivity {
            agent: "hermes".into(),
            device_id: "d".into(),
            device_name: "Mac".into(),
            platform: "macos".into(),
            state,
            summary: summary.into(),
            command: "hermes".into(),
            ..Default::default()
        };
        let activity_events = || events.lock().unwrap().iter().filter(|(n, _)| n == "sf://activity").cloned().collect::<Vec<_>>();

        // Baseline with no files, then the first record appears: it must be announced.
        m.poll_activity().await;
        assert!(activity_events().is_empty());
        store.write_activity(&act(ActivityState::Running, "first")).unwrap();
        m.poll_activity().await;
        let ev = activity_events();
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0].1["workspace_id"], s.id.as_str());
        assert_eq!(ev[0].1["activity"]["agent"], "hermes");
        assert_eq!(ev[0].1["activity"]["state"], "running");
        // Unchanged → quiet. Changed → emitted again. A record synced in from a peer counts too.
        m.poll_activity().await;
        assert_eq!(activity_events().len(), 1);
        store.write_activity(&act(ActivityState::Done, "first")).unwrap();
        m.poll_activity().await;
        assert_eq!(activity_events().len(), 2);
        let peer = serde_json::to_vec(&AgentActivity { agent: "claude-win".into(), ..act(ActivityState::Waking, "peer") }).unwrap();
        store.write_rel("activity/claude-win.json", &peer).unwrap();
        m.poll_activity().await;
        let ev = activity_events();
        assert_eq!(ev.len(), 3);
        assert_eq!(ev[2].1["activity"]["agent"], "claude-win");
        assert_eq!(m.list_activity(&s.id).await.unwrap().len(), 2);
        m.shutdown().await;
    }

    #[tokio::test]
    async fn external_serve_lock_keeps_the_app_from_starting_a_second_node() {
        let d = tempfile::tempdir().unwrap();
        let events: Arc<StdMutex<Vec<String>>> = Arc::new(StdMutex::new(Vec::new()));
        let e2 = events.clone();
        let emit: EmitFn = Arc::new(move |n, _| e2.lock().unwrap().push(n.to_string()));
        // networking = true: the node loop runs, but the live foreign lock stops it before any
        // endpoint is created.
        let m = Manager::new(d.path().join("appdata"), true, emit);
        let root = d.path().join("W");
        std::fs::create_dir_all(root.join(".sentfinder/local")).unwrap();
        let mut ext = if cfg!(windows) {
            std::process::Command::new("ping").args(["-n", "120", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap()
        } else {
            std::process::Command::new("sleep").arg("120").spawn().unwrap()
        };
        let lock = serde_json::json!({ "pid": ext.id(), "owner": "cli", "started_ms": 1 });
        std::fs::write(root.join(".sentfinder/local/serve.lock"), lock.to_string()).unwrap();
        std::fs::write(root.join(".sentfinder/local/host_ticket.txt"), "sf2-EXTERNALTICKET\n").unwrap();

        let s = m.create(root.to_str().unwrap(), None).await.unwrap();
        let mut st = m.sync_status().await.remove(0);
        for _ in 0..50 {
            if st.state == "external" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
            st = m.sync_status().await.remove(0);
        }
        assert_eq!(st.state, "external", "{st:?}");
        assert_eq!(st.external_pid, Some(ext.id()));
        assert_eq!(st.external_owner, Some(LockOwner::Cli));
        assert!(st.detail.contains("sentfinder CLI"), "{}", st.detail);
        assert_eq!(st.workspace_id, s.id);
        assert!(events.lock().unwrap().iter().any(|n| n == "sf://services"));
        // The join code comes from the external host's ticket file; the app's lock is not taken.
        assert_eq!(m.join_code(&s.id).await.unwrap(), "sf2-EXTERNALTICKET");
        assert_eq!(locks::read_lock(&locks::serve_lock_path(&root)).unwrap().pid, ext.id());
        assert!(m.workspace_root(&s.id).await.is_ok());

        // Take over stops the foreign process; the lock is free for the app's node.
        m.take_over_serve(&s.id).await.unwrap();
        let _ = ext.wait();
        assert!(!locks::serve_lock_path(&root).exists() || locks::read_lock(&locks::serve_lock_path(&root)).is_some_and(|l| l.owner == LockOwner::App));
        m.shutdown().await;
    }

    #[tokio::test]
    async fn sync_status_without_networking_is_offline() {
        let (d, m, _log) = manager();
        let root = d.path().join("W");
        m.create(root.to_str().unwrap(), None).await.unwrap();
        let st = m.sync_status().await;
        assert_eq!(st.len(), 1);
        assert_eq!(st[0].state, "offline");
        assert!(st[0].is_host);
        let v = serde_json::to_value(&st[0]).unwrap();
        for k in ["workspace_id", "name", "path", "state", "detail", "external_pid", "external_owner", "peers", "connection", "is_host"] {
            assert!(v.get(k).is_some(), "{k}");
        }
    }

    #[test]
    fn qr_is_svg() {
        let svg = qr_svg("sf1:abcdefghijklmnopqrstuvwxyz234567").unwrap();
        assert!(svg.contains("<svg"));
    }

    #[test]
    fn png_size_checked() {
        assert!(encode_png(2, 2, &[0; 4]).is_err());
    }
}
