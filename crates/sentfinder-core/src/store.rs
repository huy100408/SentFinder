use anyhow::{anyhow, Context, Result};
use rand::RngCore;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use uuid::Uuid;

use crate::approval::requires_approval;
use crate::digest::build_digest;
use crate::handoff::render_handoff;
use crate::mention::parse_mentions;
use crate::merge::merge_workspace;
use crate::digest::LilFinderDigest;
use crate::model::*;
use crate::rules::evaluate_rules;
use crate::ticket::generate_lan_code;
use crate::util::{
    atomic_write, attachment_ext_ok, is_image_ext, is_synced_path, now_ms, sha256_hex,
    validate_rel_path,
};

pub struct NewTask {
    pub title: String,
    pub description: String,
    pub assigned_to: String,
    pub created_by: String,
    pub attachments: Vec<String>,
    pub action: Option<GatedAction>,
    pub requester_device_id: String,
}

pub struct ApprovalInput {
    pub requested_by: String,
    pub requester_device_id: String,
    pub target_agent: String,
    pub target_device_id: Option<String>,
    pub action: GatedAction,
    pub task_id: Option<String>,
}

pub struct Store {
    root: PathBuf,
    inner: Mutex<Inner>,
}

struct Inner {}

fn unbound_task_audience(task: &Task) -> Vec<String> {
    if task.assigned_device_id.is_some() {
        vec![]
    } else {
        vec![task.assigned_to.clone()]
    }
}

fn device_task_matches(event: &FeedEvent, task: &Task, agent: &str, device_id: &str) -> bool {
    event.task_id.as_deref() == Some(task.id.as_str())
        && task.assigned_to.eq_ignore_ascii_case(agent)
        && task.assigned_device_id.as_deref() == Some(device_id)
        && task.created_at == event.ts
        && task.created_by == event.author
        && task.title == event.text
        && task.approval_id.is_none()
        && task.pipeline_run_id.is_none()
        && matches!(task.status, TaskStatus::Todo | TaskStatus::InProgress)
}

impl Store {
    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn sf_dir(&self) -> PathBuf {
        self.root.join(".sentfinder")
    }

    pub fn create_empty_layout(root: &Path) -> Result<()> {
        let sf = root.join(".sentfinder");
        for d in [
            "tasks",
            "reports",
            "attachments",
            "approvals",
            "pipeline_runs",
            "local",
        ] {
            fs::create_dir_all(sf.join(d))?;
        }
        if !sf.join("feed.jsonl").exists() {
            fs::write(sf.join("feed.jsonl"), b"")?;
        }
        // rules.json / pipelines.json are intentionally NOT created here: a freshly joining
        // client must not offer empty (and newer) copies that would overwrite the host's.
        Ok(())
    }

    /// Adopt a workspace received from a host during a join: create the layout and write the
    /// host's `workspace.json` verbatim (no local defaults that could leak back to the host).
    pub fn adopt(root: impl AsRef<Path>, ws: &WorkspaceFile) -> Result<Store> {
        let root = root.as_ref().to_path_buf();
        Self::create_empty_layout(&root)?;
        let store = Store {
            root,
            inner: Mutex::new(Inner {}),
        };
        let ws_path = store.sf().join("workspace.json");
        if ws_path.exists() {
            store.write_rel("workspace.json", &serde_json::to_vec_pretty(ws)?)?;
        } else {
            store.write_json("workspace.json", ws)?;
        }
        Ok(store)
    }

    pub fn init(root: impl AsRef<Path>, name: impl Into<String>, host: Device) -> Result<Store> {
        let root = root.as_ref().to_path_buf();
        Self::create_empty_layout(&root)?;
        let now = now_ms();
        let mut token_bytes = [0u8; 16];
        rand::rng().fill_bytes(&mut token_bytes);
        let auth_token = hex::encode(token_bytes);
        let mut host = host;
        host.is_host = true;
        host.last_seen_timestamp = now;
        host.connection = ConnectionMode::Local;
        let ws = WorkspaceFile {
            version: 1,
            id: Uuid::new_v4().to_string(),
            name: name.into(),
            created_at: now,
            host_device_id: host.id.clone(),
            auth_token,
            lan_code: generate_lan_code(),
            devices: vec![host],
            agents: vec![],
            security: Security::default(),
        };
        let store = Store {
            root,
            inner: Mutex::new(Inner {}),
        };
        store.write_json("workspace.json", &ws)?;
        let sf = store.sf();
        if !sf.join("rules.json").exists() {
            atomic_write(&sf.join("rules.json"), b"[]")?;
        }
        if !sf.join("pipelines.json").exists() {
            atomic_write(&sf.join("pipelines.json"), b"[]")?;
        }
        Ok(store)
    }

    pub fn open(root: impl AsRef<Path>) -> Result<Store> {
        let root = root.as_ref().to_path_buf();
        let ws_path = root.join(".sentfinder").join("workspace.json");
        if !ws_path.exists() {
            return Err(anyhow!(
                "not a sentfinder workspace: missing workspace.json"
            ));
        }
        Self::create_empty_layout(&root)?;
        Ok(Store {
            root,
            inner: Mutex::new(Inner {}),
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn sf(&self) -> PathBuf {
        self.sf_dir()
    }

    fn write_json<T: serde::Serialize>(&self, rel: &str, val: &T) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(val)?;
        let path = self.sf().join(rel);
        // Skip no-op writes: unchanged content must not touch mtime or wake file watchers
        // (prevents sync echo loops between peers).
        if fs::read(&path).map(|old| old == bytes).unwrap_or(false) {
            return Ok(());
        }
        atomic_write(&path, &bytes)
    }

    fn read_json<T: serde::de::DeserializeOwned>(&self, rel: &str) -> Result<T> {
        let path = self.sf().join(rel);
        let bytes = fs::read(&path).with_context(|| format!("read {rel}"))?;
        Ok(serde_json::from_slice(&bytes)?)
    }

    pub fn workspace(&self) -> Result<WorkspaceFile> {
        let _g = self.lock();
        self.read_json("workspace.json")
    }

    pub fn update_workspace<F>(&self, f: F) -> Result<WorkspaceFile>
    where
        F: FnOnce(&mut WorkspaceFile),
    {
        let _g = self.lock();
        let mut ws: WorkspaceFile = self.read_json("workspace.json")?;
        f(&mut ws);
        self.write_json("workspace.json", &ws)?;
        Ok(ws)
    }

    pub fn upsert_device(&self, device: Device) -> Result<()> {
        self.update_workspace(|ws| {
            if let Some(d) = ws.devices.iter_mut().find(|d| d.id == device.id) {
                *d = device;
            } else {
                ws.devices.push(device);
            }
        })?;
        Ok(())
    }

    pub fn touch_device_seen(&self, device_id: &str, now: i64) -> Result<()> {
        self.update_workspace(|ws| {
            if let Some(d) = ws.devices.iter_mut().find(|d| d.id == device_id) {
                d.last_seen_timestamp = now;
            }
        })?;
        Ok(())
    }

    pub fn set_agent_status(&self, handle: &str, status: AgentStatus) -> Result<()> {
        let now = now_ms();
        self.update_workspace(|ws| {
            if let Some(a) = ws.agents.iter_mut().find(|a| {
                a.handle
                    .eq_ignore_ascii_case(handle.trim_start_matches('@'))
            }) {
                a.status = status;
                a.last_active = now;
            }
        })?;
        Ok(())
    }

    pub fn ensure_agent(
        &self,
        handle: &str,
        display_name: Option<&str>,
        device_id: Option<String>,
    ) -> Result<Agent> {
        let handle = handle.trim_start_matches('@').to_string();
        let now = now_ms();
        let mut out = None;
        self.update_workspace(|ws| {
            if let Some(a) = ws
                .agents
                .iter_mut()
                .find(|a| a.handle.eq_ignore_ascii_case(&handle))
            {
                if let Some(d) = device_id.clone() {
                    a.device_id = Some(d);
                }
                a.last_active = now;
                out = Some(a.clone());
            } else {
                let ag = Agent {
                    handle: handle.clone(),
                    display_name: display_name.unwrap_or(&handle).to_string(),
                    device_id: device_id.clone(),
                    status: AgentStatus::Idle,
                    last_active: now,
                };
                ws.agents.push(ag.clone());
                out = Some(ag);
            }
        })?;
        out.ok_or_else(|| anyhow!("ensure_agent failed"))
    }

    fn new_event_id() -> String {
        Uuid::now_v7().to_string()
    }

    fn new_task_id() -> String {
        let mut b = [0u8; 4];
        rand::rng().fill_bytes(&mut b);
        format!("t-{}", hex::encode(b))
    }

    pub fn feed_ids(&self) -> Result<Vec<String>> {
        let _g = self.lock();
        self.feed_ids_unlocked()
    }

    fn feed_ids_unlocked(&self) -> Result<Vec<String>> {
        let path = self.sf().join("feed.jsonl");
        let f = fs::File::open(&path)?;
        let mut ids = Vec::new();
        for line in BufReader::new(f).lines() {
            let line = line?;
            if line.trim().is_empty() {
                continue;
            }
            if let Ok(ev) = serde_json::from_str::<FeedEvent>(&line) {
                ids.push(ev.id);
            }
        }
        Ok(ids)
    }

    pub fn read_feed(&self, since: Option<i64>, limit: Option<usize>) -> Result<Vec<FeedEvent>> {
        let _g = self.lock();
        self.read_feed_unlocked(since, limit)
    }

    fn read_feed_unlocked(
        &self,
        since: Option<i64>,
        limit: Option<usize>,
    ) -> Result<Vec<FeedEvent>> {
        let path = self.sf().join("feed.jsonl");
        let f = fs::File::open(&path)?;
        let mut out = Vec::new();
        for line in BufReader::new(f).lines() {
            let line = line?;
            if line.trim().is_empty() {
                continue;
            }
            let ev: FeedEvent = match serde_json::from_str(&line) {
                Ok(e) => e,
                Err(_) => continue,
            };
            if let Some(s) = since {
                if ev.ts <= s {
                    continue;
                }
            }
            out.push(ev);
        }
        if let Some(n) = limit {
            if out.len() > n {
                let skip = out.len() - n;
                out = out.split_off(skip);
            }
        }
        Ok(out)
    }

    pub fn append_event(&self, event: FeedEvent) -> Result<bool> {
        let _g = self.lock();
        self.append_event_unlocked(event)
    }

    fn append_event_unlocked(&self, event: FeedEvent) -> Result<bool> {
        let ids: HashSet<String> = self.feed_ids_unlocked()?.into_iter().collect();
        if ids.contains(&event.id) {
            return Ok(false);
        }
        let path = self.sf().join("feed.jsonl");
        let mut f = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)?;
        let mut line = serde_json::to_vec(&event)?;
        line.push(b'\n');
        f.write_all(&line)?;
        f.flush()?;
        Ok(true)
    }

    fn apply_rules_unlocked(&self, event: &FeedEvent) -> Result<()> {
        let ws: WorkspaceFile = self.read_json("workspace.json")?;
        if !ws.security.quick_routing {
            return Ok(());
        }
        let rules = self.load_rules_unlocked()?;
        let platform = ws
            .devices
            .iter()
            .find(|d| d.id == event.device_id)
            .map(|d| d.platform)
            .unwrap_or(Platform::Unknown);
        let actions = evaluate_rules(&rules, event, platform);
        for act in actions {
            match act.kind {
                RuleActionKind::ForwardToAgent => {
                    if let Some(agent) = act.agent {
                        let text = act.prompt.unwrap_or_else(|| event.text.clone());
                        let fwd = FeedEvent {
                            id: Self::new_event_id(),
                            ts: now_ms(),
                            kind: FeedKind::Message,
                            author: "system".into(),
                            device_id: event.device_id.clone(),
                            text,
                            mentions: vec![agent.clone()],
                            to_agents: vec![agent],
                            attachments: event.attachments.clone(),
                            task_id: event.task_id.clone(),
                            approval_id: None,
                            pipeline_run_id: None,
                            report_path: None,
                        };
                        let _ = self.append_event_unlocked(fwd)?;
                    }
                }
                RuleActionKind::AssignTask => {
                    let agent = act.agent.unwrap_or_else(|| "hermes".into());
                    let desc = act.prompt.unwrap_or_else(|| event.text.clone());
                    let _ = self.create_task_unlocked(
                        NewTask {
                            title: desc.chars().take(80).collect(),
                            description: event.text.clone(),
                            assigned_to: agent,
                            created_by: event.author.clone(),
                            attachments: event.attachments.clone(),
                            action: None,
                            requester_device_id: event.device_id.clone(),
                        },
                        None,
                    )?;
                }
                RuleActionKind::TriggerPipeline => {
                    if let Some(pid) = act.pipeline_id {
                        let _ = self.trigger_pipeline_unlocked(&pid, &event.text, &event.author)?;
                    }
                }
            }
        }
        Ok(())
    }

    pub fn post_message(
        &self,
        author: &str,
        device_id: &str,
        text: &str,
        attachments: Vec<String>,
        _platform: Platform,
    ) -> Result<FeedEvent> {
        let _g = self.lock();
        let known = self
            .read_json::<WorkspaceFile>("workspace.json")?
            .agents
            .iter()
            .map(|a| a.handle.clone())
            .collect::<Vec<_>>();
        let mentions = parse_mentions(text, &known);
        let image_like = !attachments.is_empty()
            && attachments.iter().all(|a| {
                let ext = a.rsplit('.').next().unwrap_or("");
                is_image_ext(ext)
            });
        // Spec: a post whose attachments are all images is an Image event (drives the
        // ImageDropped rule trigger); everything else is a Message.
        let kind = if image_like { FeedKind::Image } else { FeedKind::Message };
        let ev = FeedEvent {
            id: Self::new_event_id(),
            ts: now_ms(),
            kind,
            author: author.to_string(),
            device_id: device_id.to_string(),
            text: text.to_string(),
            mentions: mentions.clone(),
            to_agents: mentions,
            attachments,
            task_id: None,
            approval_id: None,
            pipeline_run_id: None,
            report_path: None,
        };
        self.append_event_unlocked(ev.clone())?;
        self.apply_rules_unlocked(&ev)?;
        Ok(ev)
    }

    pub fn save_attachment_bytes(&self, bytes: &[u8], ext: &str) -> Result<String> {
        let _g = self.lock();
        self.save_attachment_bytes_unlocked(bytes, ext)
    }

    fn save_attachment_bytes_unlocked(&self, bytes: &[u8], ext: &str) -> Result<String> {
        let ext = ext.trim_start_matches('.').to_ascii_lowercase();
        if !attachment_ext_ok(&ext) {
            return Err(anyhow!("unsupported attachment extension: {ext}"));
        }
        let hash = sha256_hex(bytes);
        let id = format!("{}.{}", &hash[..16], ext);
        let path = self.sf().join("attachments").join(&id);
        if !path.exists() {
            atomic_write(&path, bytes)?;
        }
        Ok(id)
    }

    pub fn import_attachment(&self, path: impl AsRef<Path>) -> Result<String> {
        let path = path.as_ref();
        let bytes = fs::read(path)?;
        let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("txt");
        self.save_attachment_bytes(&bytes, ext)
    }

    pub fn attachment_path(&self, id: &str) -> Result<PathBuf> {
        let id = id.strip_prefix("attachments/").unwrap_or(id);
        if !crate::util::portable_component(id) {
            return Err(anyhow!("invalid attachment id"));
        }
        self.sync_file_path(&format!("attachments/{id}"), false)
    }

    fn write_task_unlocked(&self, task: &Task) -> Result<()> {
        self.write_json(&format!("tasks/{}.json", task.id), task)
    }

    fn read_task_unlocked(&self, id: &str) -> Result<Task> {
        self.read_json(&format!("tasks/{id}.json"))
    }

    pub fn get_task(&self, id: &str) -> Result<Task> {
        let _g = self.lock();
        self.read_task_unlocked(id)
    }

    pub fn list_tasks(&self) -> Result<Vec<Task>> {
        let _g = self.lock();
        self.list_tasks_unlocked()
    }

    fn list_tasks_unlocked(&self) -> Result<Vec<Task>> {
        let dir = self.sf().join("tasks");
        let mut out = Vec::new();
        if dir.exists() {
            for e in fs::read_dir(dir)? {
                let e = e?;
                if e.path().extension().and_then(|s| s.to_str()) == Some("json") {
                    if let Ok(t) = serde_json::from_slice::<Task>(&fs::read(e.path())?) {
                        out.push(t);
                    }
                }
            }
        }
        out.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        Ok(out)
    }

    pub fn update_task_status(&self, id: &str, status: TaskStatus) -> Result<Task> {
        let _g = self.lock();
        let mut t = self.read_task_unlocked(id)?;
        t.status = status;
        t.updated_at = now_ms();
        if status == TaskStatus::Done {
            t.completed_at = Some(t.updated_at);
        }
        self.write_task_unlocked(&t)?;
        let ev = FeedEvent {
            id: Self::new_event_id(),
            ts: t.updated_at,
            kind: FeedKind::TaskUpdated,
            author: t.assigned_to.clone(),
            device_id: String::new(),
            text: format!("task {} -> {:?}", t.id, status),
            mentions: vec![],
            to_agents: unbound_task_audience(&t),
            attachments: vec![],
            task_id: Some(t.id.clone()),
            approval_id: t.approval_id.clone(),
            pipeline_run_id: t.pipeline_run_id.clone(),
            report_path: None,
        };
        self.append_event_unlocked(ev)?;
        Ok(t)
    }

    pub fn create_task(&self, new: NewTask) -> Result<(Task, Option<ApprovalRequest>)> {
        let _g = self.lock();
        self.create_task_unlocked(new, None)
    }

    /// Store a handoff for a previously verified agent/device pair. The caller verifies
    /// the destination; the mutable workspace agent roster is not proof of device identity.
    /// Handoffs carry context, not an approval action with a legacy handle-only notification.
    pub fn create_device_task(
        &self,
        mut new: NewTask,
        target_device_id: &str,
    ) -> Result<(Task, Option<ApprovalRequest>)> {
        let agent = new.assigned_to.trim().trim_start_matches('@');
        let invalid =
            |s: &str| s.is_empty() || s.chars().any(|c| c.is_whitespace() || c.is_control());
        if invalid(agent) || invalid(target_device_id) {
            return Err(anyhow!("a valid handoff agent and device id are required"));
        }
        if new.action.is_some() {
            return Err(anyhow!("a device-bound handoff cannot include an approval action"));
        }
        new.assigned_to = agent.to_string();
        let _g = self.lock();
        self.create_task_unlocked(new, Some(target_device_id))
    }

    fn create_task_unlocked(
        &self,
        new: NewTask,
        target_device_id: Option<&str>,
    ) -> Result<(Task, Option<ApprovalRequest>)> {
        let now = now_ms();
        let id = Self::new_task_id();
        let mut task = Task {
            id: id.clone(),
            title: new.title,
            description: new.description,
            assigned_to: new.assigned_to.trim_start_matches('@').to_string(),
            assigned_device_id: target_device_id.map(str::to_string),
            created_by: new.created_by.clone(),
            status: TaskStatus::Todo,
            handoff_report: None,
            pipeline_run_id: None,
            pipeline_step: None,
            approval_id: None,
            attachments: new.attachments,
            created_at: now,
            updated_at: now,
            completed_at: None,
        };
        if target_device_id.is_none() {
            let _ = self.ensure_agent_unlocked(&task.assigned_to, None, None);
        }
        let mut approval = None;
        if let Some(action) = new.action {
            let ws: WorkspaceFile = self.read_json("workspace.json")?;
            let need = ws.security.safety_gate && requires_approval(&action, &self.root);
            if need {
                let appr = self.request_approval_unlocked(ApprovalInput {
                    requested_by: new.created_by.clone(),
                    requester_device_id: new.requester_device_id.clone(),
                    target_agent: task.assigned_to.clone(),
                    target_device_id: None,
                    action,
                    task_id: Some(task.id.clone()),
                })?;
                task.status = TaskStatus::PendingApproval;
                task.approval_id = Some(appr.id.clone());
                approval = Some(appr);
            } else if !ws.security.safety_gate {
                // auto-approved: still record as approved request for audit
                let mut appr = self.request_approval_unlocked(ApprovalInput {
                    requested_by: new.created_by.clone(),
                    requester_device_id: new.requester_device_id.clone(),
                    target_agent: task.assigned_to.clone(),
                    target_device_id: None,
                    action,
                    task_id: Some(task.id.clone()),
                })?;
                appr.status = ApprovalStatus::Approved;
                appr.decided_at = Some(now);
                appr.decided_by = Some("auto".into());
                self.write_json(&format!("approvals/{}.json", appr.id), &appr)?;
                task.approval_id = Some(appr.id.clone());
                approval = Some(appr);
            }
        }
        self.write_task_unlocked(&task)?;
        let audience = unbound_task_audience(&task);
        let ev = FeedEvent {
            id: match target_device_id {
                Some(device) => FeedEvent::device_task_created_id(&task.id, &task.assigned_to, device),
                None => Self::new_event_id(),
            },
            ts: now,
            kind: FeedKind::TaskCreated,
            author: new.created_by,
            device_id: new.requester_device_id,
            text: task.title.clone(),
            mentions: audience.clone(),
            to_agents: audience,
            attachments: task.attachments.clone(),
            task_id: Some(task.id.clone()),
            approval_id: task.approval_id.clone(),
            pipeline_run_id: None,
            report_path: None,
        };
        self.append_event_unlocked(ev)?;
        Ok((task, approval))
    }

    fn ensure_agent_unlocked(
        &self,
        handle: &str,
        display_name: Option<&str>,
        device_id: Option<String>,
    ) -> Result<Agent> {
        let handle = handle.trim_start_matches('@').to_string();
        let now = now_ms();
        let mut ws: WorkspaceFile = self.read_json("workspace.json")?;
        if let Some(a) = ws
            .agents
            .iter_mut()
            .find(|a| a.handle.eq_ignore_ascii_case(&handle))
        {
            if let Some(d) = device_id {
                a.device_id = Some(d);
            }
            a.last_active = now;
            let clone = a.clone();
            self.write_json("workspace.json", &ws)?;
            return Ok(clone);
        }
        let ag = Agent {
            handle: handle.clone(),
            display_name: display_name.unwrap_or(&handle).to_string(),
            device_id,
            status: AgentStatus::Idle,
            last_active: now,
        };
        ws.agents.push(ag.clone());
        self.write_json("workspace.json", &ws)?;
        Ok(ag)
    }

    pub fn inbox(&self, agent: &str) -> Result<(Vec<FeedEvent>, Vec<Task>)> {
        self.inbox_for(agent, None)
    }

    /// Handle-only inbox items plus handoffs addressed to this exact local device and agent.
    pub fn inbox_for_device(&self, agent: &str, device_id: &str) -> Result<(Vec<FeedEvent>, Vec<Task>)> {
        self.inbox_for(agent, Some(device_id))
    }

    /// Re-check a device-bound event against its current persisted task before dispatch.
    /// Missing, unreadable, mismatched and completed tasks do not yield an automatic wake.
    pub fn device_task_for_event(
        &self,
        event: &FeedEvent,
        agent: &str,
        device_id: &str,
    ) -> Result<Option<Task>> {
        if !event.targets_device_task(agent, device_id) {
            return Ok(None);
        }
        let Some(id) = event
            .task_id
            .as_deref()
            .filter(|id| crate::util::portable_component(id))
        else {
            return Ok(None);
        };
        let agent = agent.trim().trim_start_matches('@');
        let _g = self.lock();
        Ok(self
            .read_task_unlocked(id)
            .ok()
            .filter(|task| device_task_matches(event, task, agent, device_id)))
    }

    fn inbox_for(
        &self,
        agent: &str,
        device_id: Option<&str>,
    ) -> Result<(Vec<FeedEvent>, Vec<Task>)> {
        let _g = self.lock();
        let agent = agent.trim_start_matches('@').to_ascii_lowercase();
        let events = self.read_feed_unlocked(None, None)?;
        let tasks = self.list_tasks_unlocked()?;
        let tasks_by_id: HashMap<&str, &Task> = tasks.iter().map(|t| (t.id.as_str(), t)).collect();
        let feed: Vec<FeedEvent> = events
            .into_iter()
            .filter(|e| {
                let task = e.task_id.as_deref().and_then(|id| tasks_by_id.get(id));
                if e.is_device_task_created() {
                    return device_id.is_some_and(|device| {
                        e.targets_device_task(&agent, device)
                            && task.is_some_and(|task| device_task_matches(e, task, &agent, device))
                    });
                }
                if e.kind == FeedKind::TaskCreated
                    && task.is_some_and(|t| t.assigned_device_id.is_some())
                {
                    return false;
                }
                e.to_agents.iter().any(|a| a.eq_ignore_ascii_case(&agent))
                    || e.mentions.iter().any(|a| a.eq_ignore_ascii_case(&agent))
            })
            .collect();
        let mut actionable = Vec::new();
        for t in tasks {
            if !t.assigned_to.eq_ignore_ascii_case(&agent) {
                continue;
            }
            if t.assigned_device_id.is_some() && t.assigned_device_id.as_deref() != device_id {
                continue;
            }
            if t.status == TaskStatus::Done {
                continue;
            }
            if let Some(aid) = &t.approval_id {
                if let Ok(a) = self.read_json::<ApprovalRequest>(&format!("approvals/{aid}.json")) {
                    if a.status != ApprovalStatus::Approved {
                        continue;
                    }
                }
            }
            actionable.push(t);
        }
        Ok((feed, actionable))
    }

    pub fn complete_task_with_handoff(
        &self,
        task_id: &str,
        input: HandoffInput,
        author: &str,
        device_id: &str,
    ) -> Result<(Task, PathBuf)> {
        let _g = self.lock();
        let mut task = self.read_task_unlocked(task_id)?;
        let md = render_handoff(&task, &input);
        let rel = format!("reports/handoff-{}.md", task.id);
        atomic_write(&self.sf().join(&rel), md.as_bytes())?;
        let now = now_ms();
        task.status = TaskStatus::Done;
        task.handoff_report = Some(rel.clone());
        task.updated_at = now;
        task.completed_at = Some(now);
        if !input.attachments.is_empty() {
            task.attachments = input.attachments.clone();
        }
        self.write_task_unlocked(&task)?;
        let _ = self.set_agent_status_unlocked(&task.assigned_to, AgentStatus::Idle);
        let ev = FeedEvent {
            id: Self::new_event_id(),
            ts: now,
            kind: FeedKind::TaskCompleted,
            author: author.to_string(),
            device_id: device_id.to_string(),
            text: task.title.clone(),
            mentions: vec![],
            to_agents: unbound_task_audience(&task),
            attachments: input.attachments.clone(),
            task_id: Some(task.id.clone()),
            approval_id: task.approval_id.clone(),
            pipeline_run_id: task.pipeline_run_id.clone(),
            report_path: Some(rel.clone()),
        };
        self.append_event_unlocked(ev.clone())?;
        self.advance_pipeline_unlocked(&task, &input)?;
        Ok((task, self.sf().join(&rel)))
    }

    fn set_agent_status_unlocked(&self, handle: &str, status: AgentStatus) -> Result<()> {
        let now = now_ms();
        let mut ws: WorkspaceFile = self.read_json("workspace.json")?;
        if let Some(a) = ws.agents.iter_mut().find(|a| {
            a.handle
                .eq_ignore_ascii_case(handle.trim_start_matches('@'))
        }) {
            a.status = status;
            a.last_active = now;
            self.write_json("workspace.json", &ws)?;
        }
        Ok(())
    }

    fn advance_pipeline_unlocked(&self, completed: &Task, input: &HandoffInput) -> Result<()> {
        let Some(run_id) = &completed.pipeline_run_id else {
            return Ok(());
        };
        let mut run: PipelineRun = self.read_json(&format!("pipeline_runs/{run_id}.json"))?;
        if run.status != RunStatus::Running {
            return Ok(());
        }
        let pipelines = self.load_pipelines_unlocked()?;
        let Some(pipe) = pipelines.iter().find(|p| p.id == run.pipeline_id) else {
            return Ok(());
        };
        let step_idx = completed.pipeline_step.unwrap_or(run.current_step);
        let next_idx = step_idx + 1;
        if next_idx >= pipe.steps.len() {
            run.status = RunStatus::Completed;
            run.finished_at = Some(now_ms());
            run.current_step = step_idx;
            self.write_json(&format!("pipeline_runs/{}.json", run.id), &run)?;
            let ev = FeedEvent {
                id: Self::new_event_id(),
                ts: now_ms(),
                kind: FeedKind::PipelineCompleted,
                author: completed.assigned_to.clone(),
                device_id: String::new(),
                text: input.summary.clone(),
                mentions: vec![],
                to_agents: vec![],
                attachments: input.attachments.clone(),
                task_id: Some(completed.id.clone()),
                approval_id: None,
                pipeline_run_id: Some(run.id.clone()),
                report_path: completed.handoff_report.clone(),
            };
            self.append_event_unlocked(ev)?;
            return Ok(());
        }
        let step = &pipe.steps[next_idx];
        let mut desc = step.prompt.clone();
        if step.attach_previous {
            if let Some(prev) = &completed.handoff_report {
                desc.push_str(&format!("\n\nPrevious step handoff: .sentfinder/{prev}"));
            }
            if !input.attachments.is_empty() {
                desc.push_str(&format!(
                    "\nAttachment IDs: {}",
                    input.attachments.join(", ")
                ));
            }
        }
        let now = now_ms();
        let task_id = Self::new_task_id();
        let next_task = Task {
            id: task_id.clone(),
            title: format!("{} step {}", pipe.name, next_idx + 1),
            description: desc,
            assigned_to: step.agent.trim_start_matches('@').to_string(),
            assigned_device_id: None,
            created_by: run.triggered_by.clone(),
            status: TaskStatus::Todo,
            handoff_report: None,
            pipeline_run_id: Some(run.id.clone()),
            pipeline_step: Some(next_idx),
            approval_id: None,
            attachments: if step.attach_previous {
                input.attachments.clone()
            } else {
                vec![]
            },
            created_at: now,
            updated_at: now,
            completed_at: None,
        };
        let _ = self.ensure_agent_unlocked(&next_task.assigned_to, None, None);
        self.write_task_unlocked(&next_task)?;
        run.current_step = next_idx;
        run.step_tasks.push(next_task.id.clone());
        self.write_json(&format!("pipeline_runs/{}.json", run.id), &run)?;
        let ev = FeedEvent {
            id: Self::new_event_id(),
            ts: now,
            kind: FeedKind::PipelineStep,
            author: run.triggered_by.clone(),
            device_id: String::new(),
            text: next_task.title.clone(),
            mentions: vec![next_task.assigned_to.clone()],
            to_agents: vec![next_task.assigned_to.clone()],
            attachments: next_task.attachments.clone(),
            task_id: Some(next_task.id.clone()),
            approval_id: None,
            pipeline_run_id: Some(run.id.clone()),
            report_path: None,
        };
        self.append_event_unlocked(ev)?;
        let created = FeedEvent {
            id: Self::new_event_id(),
            ts: now,
            kind: FeedKind::TaskCreated,
            author: run.triggered_by.clone(),
            device_id: String::new(),
            text: next_task.title.clone(),
            mentions: vec![next_task.assigned_to.clone()],
            to_agents: vec![next_task.assigned_to.clone()],
            attachments: next_task.attachments.clone(),
            task_id: Some(next_task.id.clone()),
            approval_id: None,
            pipeline_run_id: Some(run.id.clone()),
            report_path: None,
        };
        self.append_event_unlocked(created)?;
        Ok(())
    }

    pub fn request_approval(&self, input: ApprovalInput) -> Result<ApprovalRequest> {
        let _g = self.lock();
        // An approval decision is a handle-only wake on older peers. Standalone approvals
        // still work; they cannot become an alternate automatic route for a bound handoff.
        if let Some(id) = input.task_id.as_deref()
            && self.read_task_unlocked(id).is_ok_and(|task| task.assigned_device_id.is_some())
        {
            return Err(anyhow!("request approval separately from a device-bound handoff"));
        }
        self.request_approval_unlocked(input)
    }

    fn request_approval_unlocked(&self, input: ApprovalInput) -> Result<ApprovalRequest> {
        let now = now_ms();
        let ws: WorkspaceFile = self.read_json("workspace.json")?;
        let timeout_ms = (ws.security.approval_timeout_secs as i64).saturating_mul(1000);
        let id = Uuid::new_v4().to_string();
        let appr = ApprovalRequest {
            id: id.clone(),
            requested_by: input.requested_by.clone(),
            requester_device_id: input.requester_device_id.clone(),
            target_agent: input.target_agent.trim_start_matches('@').to_string(),
            target_device_id: input.target_device_id.clone(),
            action: input.action,
            task_id: input.task_id.clone(),
            status: ApprovalStatus::Pending,
            created_at: now,
            expires_at: now + timeout_ms,
            decided_at: None,
            decided_by: None,
        };
        self.write_json(&format!("approvals/{id}.json"), &appr)?;
        if let Some(tid) = &input.task_id {
            if let Ok(mut t) = self.read_task_unlocked(tid) {
                t.status = TaskStatus::PendingApproval;
                t.approval_id = Some(id.clone());
                t.updated_at = now;
                self.write_task_unlocked(&t)?;
            }
        }
        let _ = self.set_agent_status_unlocked(&appr.target_agent, AgentStatus::AwaitingApproval);
        let ev = FeedEvent {
            id: Self::new_event_id(),
            ts: now,
            kind: FeedKind::ApprovalRequested,
            author: input.requested_by,
            device_id: input.requester_device_id,
            text: appr.action.description.clone(),
            mentions: vec![appr.target_agent.clone()],
            to_agents: vec![appr.target_agent.clone()],
            attachments: vec![],
            task_id: appr.task_id.clone(),
            approval_id: Some(id.clone()),
            pipeline_run_id: None,
            report_path: None,
        };
        self.append_event_unlocked(ev)?;
        Ok(appr)
    }

    pub fn decide_approval(&self, id: &str, approve: bool, by: &str) -> Result<ApprovalRequest> {
        let _g = self.lock();
        let mut appr: ApprovalRequest = self.read_json(&format!("approvals/{id}.json"))?;
        if appr.status != ApprovalStatus::Pending {
            return Err(anyhow!("approval {id} is not pending"));
        }
        let now = now_ms();
        appr.status = if approve {
            ApprovalStatus::Approved
        } else {
            ApprovalStatus::Rejected
        };
        appr.decided_at = Some(now);
        appr.decided_by = Some(by.to_string());
        self.write_json(&format!("approvals/{id}.json"), &appr)?;
        if let Some(tid) = &appr.task_id {
            if let Ok(mut t) = self.read_task_unlocked(tid) {
                t.status = TaskStatus::Todo;
                t.updated_at = now;
                self.write_task_unlocked(&t)?;
            }
        }
        let agent_status = if approve {
            AgentStatus::Idle
        } else {
            AgentStatus::Idle
        };
        let _ = self.set_agent_status_unlocked(&appr.target_agent, agent_status);
        let text = if approve { "approved" } else { "rejected" };
        let ev = FeedEvent {
            id: Self::new_event_id(),
            ts: now,
            kind: FeedKind::ApprovalDecided,
            author: by.to_string(),
            device_id: String::new(),
            text: text.to_string(),
            mentions: vec![appr.target_agent.clone()],
            to_agents: vec![appr.target_agent.clone()],
            attachments: vec![],
            task_id: appr.task_id.clone(),
            approval_id: Some(id.to_string()),
            pipeline_run_id: None,
            report_path: None,
        };
        self.append_event_unlocked(ev)?;
        Ok(appr)
    }

    pub fn expire_approvals(&self, now: i64) -> Result<Vec<ApprovalRequest>> {
        let _g = self.lock();
        let mut expired = Vec::new();
        let dir = self.sf().join("approvals");
        if !dir.exists() {
            return Ok(expired);
        }
        let mut files = Vec::new();
        for e in fs::read_dir(&dir)? {
            let e = e?;
            if e.path().extension().and_then(|s| s.to_str()) == Some("json") {
                files.push(e.path());
            }
        }
        for p in files {
            let mut appr: ApprovalRequest = match serde_json::from_slice(&fs::read(&p)?) {
                Ok(a) => a,
                Err(_) => continue,
            };
            if appr.status == ApprovalStatus::Pending && appr.expires_at <= now {
                appr.status = ApprovalStatus::Expired;
                appr.decided_at = Some(now);
                self.write_json(&format!("approvals/{}.json", appr.id), &appr)?;
                if let Some(tid) = &appr.task_id {
                    if let Ok(mut t) = self.read_task_unlocked(tid) {
                        t.status = TaskStatus::Todo;
                        t.updated_at = now;
                        self.write_task_unlocked(&t)?;
                    }
                }
                let _ = self.set_agent_status_unlocked(&appr.target_agent, AgentStatus::Idle);
                let ev = FeedEvent {
                    id: Self::new_event_id(),
                    ts: now,
                    kind: FeedKind::ApprovalDecided,
                    author: "system".into(),
                    device_id: String::new(),
                    text: "expired".into(),
                    mentions: vec![appr.target_agent.clone()],
                    to_agents: vec![appr.target_agent.clone()],
                    attachments: vec![],
                    task_id: appr.task_id.clone(),
                    approval_id: Some(appr.id.clone()),
                    pipeline_run_id: None,
                    report_path: None,
                };
                self.append_event_unlocked(ev)?;
                expired.push(appr);
            }
        }
        Ok(expired)
    }

    pub fn list_approvals(&self) -> Result<Vec<ApprovalRequest>> {
        let _g = self.lock();
        let dir = self.sf().join("approvals");
        let mut out = Vec::new();
        if dir.exists() {
            for e in fs::read_dir(dir)? {
                let e = e?;
                if e.path().extension().and_then(|s| s.to_str()) == Some("json") {
                    if let Ok(a) = serde_json::from_slice::<ApprovalRequest>(&fs::read(e.path())?) {
                        out.push(a);
                    }
                }
            }
        }
        Ok(out)
    }

    pub fn get_approval(&self, id: &str) -> Result<ApprovalRequest> {
        let _g = self.lock();
        self.read_json(&format!("approvals/{id}.json"))
    }

    pub fn load_rules(&self) -> Result<Vec<Rule>> {
        let _g = self.lock();
        self.load_rules_unlocked()
    }
    fn load_rules_unlocked(&self) -> Result<Vec<Rule>> {
        let p = self.sf().join("rules.json");
        if !p.exists() {
            return Ok(vec![]);
        }
        Ok(serde_json::from_slice(&fs::read(p)?)?)
    }
    pub fn save_rules(&self, rules: &[Rule]) -> Result<()> {
        let _g = self.lock();
        self.write_json("rules.json", &rules)
    }

    pub fn load_pipelines(&self) -> Result<Vec<Pipeline>> {
        let _g = self.lock();
        self.load_pipelines_unlocked()
    }
    fn load_pipelines_unlocked(&self) -> Result<Vec<Pipeline>> {
        let p = self.sf().join("pipelines.json");
        if !p.exists() {
            return Ok(vec![]);
        }
        Ok(serde_json::from_slice(&fs::read(p)?)?)
    }
    pub fn save_pipelines(&self, pipelines: &[Pipeline]) -> Result<()> {
        let _g = self.lock();
        self.write_json("pipelines.json", &pipelines)
    }

    pub fn trigger_pipeline(
        &self,
        pipeline_id: &str,
        input: &str,
        by: &str,
    ) -> Result<PipelineRun> {
        let _g = self.lock();
        self.trigger_pipeline_unlocked(pipeline_id, input, by)
    }

    fn trigger_pipeline_unlocked(
        &self,
        pipeline_id: &str,
        input: &str,
        by: &str,
    ) -> Result<PipelineRun> {
        let pipes = self.load_pipelines_unlocked()?;
        let pipe = pipes
            .iter()
            .find(|p| p.id == pipeline_id)
            .ok_or_else(|| anyhow!("unknown pipeline {pipeline_id}"))?
            .clone();
        if pipe.steps.is_empty() {
            return Err(anyhow!("pipeline has no steps"));
        }
        let now = now_ms();
        let run_id = Uuid::new_v4().to_string();
        let step0 = &pipe.steps[0];
        let desc = format!("{}\n\nInput: {input}", step0.prompt);
        let task_id = Self::new_task_id();
        let task = Task {
            id: task_id.clone(),
            title: format!("{} step 1", pipe.name),
            description: desc,
            assigned_to: step0.agent.trim_start_matches('@').to_string(),
            assigned_device_id: None,
            created_by: by.to_string(),
            status: TaskStatus::Todo,
            handoff_report: None,
            pipeline_run_id: Some(run_id.clone()),
            pipeline_step: Some(0),
            approval_id: None,
            attachments: vec![],
            created_at: now,
            updated_at: now,
            completed_at: None,
        };
        let _ = self.ensure_agent_unlocked(&task.assigned_to, None, None);
        self.write_task_unlocked(&task)?;
        let run = PipelineRun {
            id: run_id.clone(),
            pipeline_id: pipe.id.clone(),
            pipeline_name: pipe.name.clone(),
            input: input.to_string(),
            status: RunStatus::Running,
            current_step: 0,
            step_tasks: vec![task.id.clone()],
            started_at: now,
            finished_at: None,
            triggered_by: by.to_string(),
        };
        self.write_json(&format!("pipeline_runs/{run_id}.json"), &run)?;
        let ev = FeedEvent {
            id: Self::new_event_id(),
            ts: now,
            kind: FeedKind::PipelineStarted,
            author: by.to_string(),
            device_id: String::new(),
            text: pipe.name.clone(),
            mentions: vec![task.assigned_to.clone()],
            to_agents: vec![task.assigned_to.clone()],
            attachments: vec![],
            task_id: Some(task.id.clone()),
            approval_id: None,
            pipeline_run_id: Some(run_id.clone()),
            report_path: None,
        };
        self.append_event_unlocked(ev)?;
        let created = FeedEvent {
            id: Self::new_event_id(),
            ts: now,
            kind: FeedKind::TaskCreated,
            author: by.to_string(),
            device_id: String::new(),
            text: task.title.clone(),
            mentions: vec![task.assigned_to.clone()],
            to_agents: vec![task.assigned_to.clone()],
            attachments: vec![],
            task_id: Some(task.id.clone()),
            approval_id: None,
            pipeline_run_id: Some(run_id),
            report_path: None,
        };
        self.append_event_unlocked(created)?;
        Ok(run)
    }

    pub fn list_runs(&self) -> Result<Vec<PipelineRun>> {
        let _g = self.lock();
        let dir = self.sf().join("pipeline_runs");
        let mut out = Vec::new();
        if dir.exists() {
            for e in fs::read_dir(dir)? {
                let e = e?;
                if e.path().extension().and_then(|s| s.to_str()) == Some("json") {
                    if let Ok(r) = serde_json::from_slice::<PipelineRun>(&fs::read(e.path())?) {
                        out.push(r);
                    }
                }
            }
        }
        Ok(out)
    }

    pub fn get_lil_finder_digest(&self, device_id: &str, now: i64) -> Result<LilFinderDigest> {
        let _g = self.lock();
        let ws: WorkspaceFile = self.read_json("workspace.json")?;
        let events = self.read_feed_unlocked(None, None)?;
        let pending = {
            let dir = self.sf().join("approvals");
            let mut v = Vec::new();
            if dir.exists() {
                for e in fs::read_dir(dir)? {
                    let e = e?;
                    if let Ok(a) = serde_json::from_slice::<ApprovalRequest>(&fs::read(e.path())?) {
                        v.push(a);
                    }
                }
            }
            v
        };
        let sf = self.sf();
        Ok(build_digest(&ws, device_id, now, &events, pending, |rel| {
            fs::read_to_string(sf.join(rel)).ok()
        }))
    }

    pub fn mark_seen(&self, device_id: &str, now: i64) -> Result<()> {
        self.touch_device_seen(device_id, now)
    }

    pub fn manifest(&self) -> Result<Vec<ManifestEntry>> {
        let _g = self.lock();
        let sf = self.sf();
        let mut entries = Vec::new();
        self.walk_manifest(&sf, &sf, &mut entries)?;
        Ok(entries)
    }

    fn walk_manifest(&self, sf: &Path, dir: &Path, out: &mut Vec<ManifestEntry>) -> Result<()> {
        if !dir.exists() {
            return Ok(());
        }
        for e in fs::read_dir(dir)? {
            let e = e?;
            let p = e.path();
            let rel = p
                .strip_prefix(sf)
                .unwrap_or(&p)
                .to_string_lossy()
                .replace('\\', "/");
            if rel == "local" || rel.starts_with("local/") {
                continue;
            }
            let meta = fs::symlink_metadata(&p)?;
            if crate::util::is_link(&meta) {
                continue;
            }
            if meta.is_dir() {
                self.walk_manifest(sf, &p, out)?;
                continue;
            }
            if rel == "feed.jsonl" {
                continue;
            }
            if !meta.is_file() || !is_synced_path(&rel) {
                continue;
            }
            // Streaming + cached hash: attachments can be multi-GB and must not be read into memory.
            let (sha256, size) = crate::drop::cached_sha256_file(&p)?;
            let mtime_ms = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0);
            out.push(ManifestEntry {
                rel_path: rel,
                sha256,
                size,
                mtime_ms,
            });
        }
        Ok(())
    }

    pub fn read_rel(&self, rel: &str) -> Result<Vec<u8>> {
        let rel = validate_rel_path(rel)?;
        Ok(fs::read(self.sf().join(rel))?)
    }

    pub fn write_rel(&self, rel: &str, bytes: &[u8]) -> Result<()> {
        let rel = validate_rel_path(rel)?;
        if rel == "feed.jsonl" {
            return Err(anyhow!("feed.jsonl must be appended via append_event"));
        }
        let _g = self.lock();
        if rel == "workspace.json" {
            let remote: WorkspaceFile = serde_json::from_slice(bytes)?;
            let local: WorkspaceFile = self.read_json("workspace.json")?;
            let remote_is_host = remote.host_device_id
                == remote
                    .devices
                    .iter()
                    .find(|d| d.is_host)
                    .map(|d| d.id.as_str())
                    .unwrap_or("");
            // Prefer explicit: remote claims to be the host copy if its host_device_id matches
            let remote_is_host = remote_is_host
                || remote.host_device_id != local.host_device_id && {
                    // if remote's host device is marked host
                    remote
                        .devices
                        .iter()
                        .any(|d| d.id == remote.host_device_id && d.is_host)
                };
            let merged = merge_workspace(local, remote, remote_is_host);
            return self.write_json("workspace.json", &merged);
        }
        atomic_write(&self.sf().join(&rel), bytes)
    }

    pub fn is_synced_path(&self, rel: &str) -> bool {
        is_synced_path(rel)
    }

    /// Validated sync destination/source, excluding protected workspace state and link traversal.
    pub fn sync_file_path(&self, rel: &str, create_parent: bool) -> Result<PathBuf> {
        if !is_synced_path(rel) || rel.eq_ignore_ascii_case("workspace.json") || rel.contains('~') {
            return Err(anyhow!("invalid file transfer path"));
        }
        crate::util::checked_parent(&self.sf(), rel, create_parent)
    }

    /// Write (create or replace) an agent's synced activity record. Output is scrubbed and
    /// size-limited; identical content is not rewritten (so file watchers stay quiet).
    pub fn write_activity(&self, activity: &crate::activity::AgentActivity) -> Result<()> {
        let a = activity.clone().sanitized();
        let rel = format!("activity/{}", crate::activity::activity_file(&a.agent));
        let _g = self.lock();
        self.write_json(&rel, &a)
    }

    pub fn read_activity(&self, agent: &str) -> Result<Option<crate::activity::AgentActivity>> {
        let rel = format!("activity/{}", crate::activity::activity_file(agent));
        let _g = self.lock();
        match fs::read(self.sf().join(&rel)) {
            Ok(b) => Ok(serde_json::from_slice(&b).ok()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// Every agent's activity record (this device's and synced peers'), sorted by agent.
    /// Unreadable files are skipped.
    pub fn list_activity(&self) -> Result<Vec<crate::activity::AgentActivity>> {
        let _g = self.lock();
        let dir = self.sf().join("activity");
        let mut out = Vec::new();
        let rd = match fs::read_dir(&dir) {
            Ok(rd) => rd,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(out),
            Err(e) => return Err(e.into()),
        };
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) != Some("json") {
                continue;
            }
            if let Some(a) = fs::read(&p)
                .ok()
                .and_then(|b| serde_json::from_slice::<crate::activity::AgentActivity>(&b).ok())
                .filter(|a| !a.agent.is_empty())
            {
                out.push(a);
            }
        }
        out.sort_by(|a, b| a.agent.cmp(&b.agent));
        Ok(out)
    }
}
