//! Versioned orchestration records. Shared records are untrusted data, not authority.
use crate::template::WorkspaceTemplate;
use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};

macro_rules! record {
    ($name:ident { $($field:ident : $ty:ty),* $(,)? }) => {
        #[derive(Debug, Clone, Serialize, Deserialize)]
        #[serde(deny_unknown_fields)]
        pub struct $name { $(pub $field: $ty),* }
    };
}
macro_rules! enumeration {
    ($name:ident { $($variant:ident),* $(,)? }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name { $($variant),* }
    };
}
record!(PlanV1 { version:u32, id:String, workspace_id:String, goal:String, revision:u64, created_ms:i64, tasks:Vec<PlanTask>, budget:BudgetLimit, state:PlanState });
record!(PlanTask { id:String, title:String, objective:String, assigned_agent:String, assigned_device_id:String, depends_on:Vec<String>, test_commands:Vec<String>, reviewer_agent:String, reviewer_device_id:String });
enumeration!(PlanState {
    Draft,
    AwaitingApproval,
    Approved,
    Running,
    Blocked,
    Completed,
    Cancelled
});
record!(BudgetLimit { max_tokens:Option<u64>, max_usd:Option<f64> });
record!(EvidenceRef {
    id: String,
    media_type: String,
    sha256: String,
    size: u64,
    label: String
});
record!(GateRequest { version:u32, id:String, workspace_id:String, owner_device_id:String, phone_device_id:String, task_id:Option<String>, purpose:GatePurpose, action_sha256:String, evidence:Vec<EvidenceRef>, evidence_sha256:String, created_ms:i64, expires_ms:i64, nonce:String });
enumeration!(GatePurpose {
    Plan,
    ToolAction,
    Merge,
    Recipe
});
record!(GateDecision {
    version: u32,
    request_id: String,
    workspace_id: String,
    owner_device_id: String,
    phone_device_id: String,
    action_sha256: String,
    evidence_sha256: String,
    nonce: String,
    approved: bool,
    issued_ms: i64,
    expires_ms: i64,
    sig: String
});
record!(TaskRunV1 { version:u32, plan_id:String, task_id:String, attempt:u32, base_commit:String, head_commit:Option<String>, worktree_id:String, status:TaskRunStatus, test:Option<GateResult>, review:Option<GateResult> });
enumeration!(TaskRunStatus {
    Waiting,
    Running,
    Testing,
    Reviewing,
    AwaitingMerge,
    Merged,
    Blocked,
    Failed
});
record!(GateResult { actor_agent:String, actor_device_id:String, subject_sha256:String, passed:bool, evidence:Vec<EvidenceRef> });
record!(DeliveryV1 { version:u32, id:String, plan_id:String, task_id:String, created_ms:i64, summary:String, commit:Option<String>, test:GateResult, review:GateResult, evidence:Vec<EvidenceRef> });
record!(CheckpointV1 { version:u32, plan_id:String, task_id:String, attempt:u32, base_commit:String, head_commit:Option<String>, known_completed:Vec<String>, uncertain_actions:Vec<String>, sanitized_summary:String, created_ms:i64 });
record!(RecipeV1 { version:u32, id:String, name:String, template:WorkspaceTemplate, goal_template:String, required_tools:Vec<String>, permissions:Vec<String>, budget:BudgetLimit });
record!(RecapV1 { version:u32, title:String, summary:String, delivery_ids:Vec<String>, evidence:Vec<EvidenceRef>, generated_ms:i64 });

/// IDs are prefixed canonical lower-case v4 UUIDs. Prefix is specified by the caller.
pub fn validate_id(id: &str, prefix: &str) -> Result<()> {
    let Some(rest) = id.strip_prefix(prefix).and_then(|s| s.strip_prefix('_')) else {
        bail!("invalid id prefix")
    };
    let parsed = uuid::Uuid::parse_str(rest)?;
    if parsed.to_string() != rest
        || parsed.get_version_num() != 4
        || parsed.get_variant() != uuid::Variant::RFC4122
    {
        bail!("invalid id")
    }
    Ok(())
}

pub fn validate_plan(plan: &PlanV1) -> Result<()> {
    if plan.version != 1 {
        bail!("unsupported plan version")
    }
    validate_id(&plan.id, "plan")?;
    if plan.workspace_id.trim().is_empty() || plan.goal.trim().is_empty() {
        bail!("missing workspace or goal")
    }
    if plan.tasks.is_empty() || plan.tasks.len() > 200 {
        bail!("invalid task count")
    }
    if plan.budget.max_tokens == Some(0)
        || plan
            .budget
            .max_usd
            .is_some_and(|v| !v.is_finite() || v <= 0.0)
    {
        bail!("invalid budget")
    }
    if serde_json::to_vec(plan)?.len() > 64 * 1024 {
        bail!("plan too large")
    }
    let mut indices = HashMap::new();
    for (index, task) in plan.tasks.iter().enumerate() {
        validate_id(&task.id, "task")?;
        if indices.insert(task.id.as_str(), index).is_some() {
            bail!("duplicate task")
        }
        if [
            &task.title,
            &task.objective,
            &task.assigned_agent,
            &task.assigned_device_id,
            &task.reviewer_agent,
            &task.reviewer_device_id,
        ]
        .iter()
        .any(|s| s.trim().is_empty())
        {
            bail!("missing task field")
        }
        if task
            .assigned_agent
            .eq_ignore_ascii_case(&task.reviewer_agent)
            && task.assigned_device_id == task.reviewer_device_id
        {
            bail!("self review")
        }
    }
    fn visit(
        i: usize,
        tasks: &[PlanTask],
        ids: &HashMap<&str, usize>,
        visiting: &mut HashSet<usize>,
        done: &mut HashSet<usize>,
    ) -> Result<()> {
        if done.contains(&i) {
            return Ok(());
        }
        if !visiting.insert(i) {
            bail!("cycle")
        }
        let mut deps = HashSet::new();
        for dependency in &tasks[i].depends_on {
            if !deps.insert(dependency) {
                bail!("duplicate dependency")
            }
            let Some(&next) = ids.get(dependency.as_str()) else {
                bail!("unknown dependency")
            };
            visit(next, tasks, ids, visiting, done)?;
        }
        visiting.remove(&i);
        done.insert(i);
        Ok(())
    }
    let (mut visiting, mut done) = (HashSet::new(), HashSet::new());
    for i in 0..plan.tasks.len() {
        visit(i, &plan.tasks, &indices, &mut visiting, &mut done)?;
    }
    Ok(())
}

/// SHA-256 over compact recursively key-sorted JSON of the immutable plan projection.
pub fn plan_approval_hash(plan: &PlanV1) -> Result<String> {
    validate_plan(plan)?;
    let mut value = serde_json::to_value(plan)?;
    value.as_object_mut().unwrap().remove("state");
    fn sorted(v: serde_json::Value) -> serde_json::Value {
        match v {
            serde_json::Value::Object(map) => {
                let entries: std::collections::BTreeMap<_, _> =
                    map.into_iter().map(|(k, v)| (k, sorted(v))).collect();
                serde_json::Value::Object(entries.into_iter().collect())
            }
            serde_json::Value::Array(a) => {
                serde_json::Value::Array(a.into_iter().map(sorted).collect())
            }
            other => other,
        }
    }
    Ok(hex::encode(Sha256::digest(serde_json::to_vec(&sorted(
        value,
    ))?)))
}

const MAX_RECORD: u64 = 64 * 1024;

/// Workspace-scoped access. Synced plans remain untrusted proposals.
pub struct OrchestrationStore {
    sf: std::path::PathBuf,
    workspace_id: String,
}

/// A lock held by the OS until dropped; all local authority access requires this guard.
pub struct LocalGuard<'a> {
    store: &'a OrchestrationStore,
    _lock: std::fs::File,
}

pub enum LocalRecord<'a> {
    State,
    PhoneTrust,
    Checkpoint(&'a str),
    Worktree(&'a str),
}

impl LocalRecord<'_> {
    fn path(&self) -> Result<String> {
        Ok(match self {
            Self::State => "local/orchestration/v1/state.json".into(),
            Self::PhoneTrust => "local/orchestration/v1/phone-trust.json".into(),
            Self::Checkpoint(id) => {
                validate_id(id, "task")?;
                format!("local/orchestration/v1/checkpoints/{id}.json")
            }
            Self::Worktree(id) => {
                validate_id(id, "task")?;
                format!("local/orchestration/v1/worktrees/{id}.json")
            }
        })
    }
}

fn bounded_read(path: &std::path::Path, limit: u64) -> Result<Vec<u8>> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(limit + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        bail!("record too large")
    }
    Ok(bytes)
}

#[derive(Deserialize)]
struct LocalScope {
    version: u32,
    workspace_id: String,
    owner_device_id: String,
}

fn check_local_scope(value: &serde_json::Value, workspace: &str) -> Result<()> {
    let scope: LocalScope = serde_json::from_value(value.clone())?;
    if scope.version != 1
        || scope.workspace_id != workspace
        || scope.owner_device_id.trim().is_empty()
    {
        bail!("local record scope mismatch")
    }
    Ok(())
}

fn check_version(value: &serde_json::Value) -> Result<()> {
    if value.get("version").and_then(|v| v.as_u64()) != Some(1) {
        bail!("unsupported or missing schema version")
    }
    Ok(())
}

fn write_durable(path: &std::path::Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    if bytes.len() as u64 > MAX_RECORD {
        bail!("record too large")
    }
    let parent = path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("missing parent"))?;
    let mut file = tempfile::Builder::new()
        .prefix(".orchestration-")
        .suffix(".tmp")
        .tempfile_in(parent)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|e| e.error)?;
    #[cfg(unix)]
    std::fs::File::open(parent)?.sync_all()?;
    Ok(())
}

impl OrchestrationStore {
    /// Opens without creating or changing legacy workspace files.
    pub fn open(root: impl AsRef<std::path::Path>, workspace_id: &str) -> Result<Self> {
        if workspace_id.trim().is_empty() {
            bail!("missing workspace ID")
        }
        let root = root.as_ref();
        let sf = root.join(".sentfinder");
        let meta = std::fs::symlink_metadata(&sf)?;
        if !meta.is_dir() || crate::util::is_link(&meta) {
            bail!("unsafe workspace directory")
        }
        let workspace_path = crate::util::checked_parent(&sf, "workspace.json", false)?;
        let value: serde_json::Value =
            serde_json::from_slice(&bounded_read(&workspace_path, MAX_RECORD)?)?;
        if value.get("id").and_then(|v| v.as_str()) != Some(workspace_id) {
            bail!("workspace mismatch")
        }
        Ok(Self {
            sf,
            workspace_id: workspace_id.into(),
        })
    }

    /// Read a plan as untrusted content; it never grants permission to execute.
    pub fn read_plan(&self, id: &str) -> Result<PlanV1> {
        validate_id(id, "plan")?;
        let path = crate::util::checked_parent(&self.sf, &format!("plans/v1/{id}.json"), false)?;
        let plan: PlanV1 = serde_json::from_slice(&bounded_read(&path, MAX_RECORD)?)?;
        validate_plan(&plan)?;
        if plan.id != id || plan.workspace_id != self.workspace_id {
            bail!("plan scope mismatch")
        }
        Ok(plan)
    }

    pub fn write_plan(&self, plan: &PlanV1) -> Result<()> {
        validate_plan(plan)?;
        if plan.workspace_id != self.workspace_id {
            bail!("plan scope mismatch")
        }
        let path =
            crate::util::checked_parent(&self.sf, &format!("plans/v1/{}.json", plan.id), true)?;
        write_durable(&path, &serde_json::to_vec(plan)?)
    }

    /// Acquire a nonblocking, OS-enforced lock for local authority transactions.
    pub fn lock_local(&self) -> Result<LocalGuard<'_>> {
        let path =
            crate::util::checked_parent(&self.sf, "local/orchestration/v1/authority.lock", true)?;
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        // Bounded wait: a concurrently forked child can briefly hold an inherited copy of this
        // descriptor (fork-to-exec window), so retry WouldBlock for up to ~1 s, then fail closed.
        let mut tries = 0;
        loop {
            match lock.try_lock() {
                Ok(()) => break,
                Err(std::fs::TryLockError::WouldBlock) if tries < 50 => {
                    tries += 1;
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                Err(e) => return Err(std::io::Error::from(e).into()),
            }
        }
        Ok(LocalGuard {
            store: self,
            _lock: lock,
        })
    }
}

fn write_immutable(path: &std::path::Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let parent = path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("missing parent"))?;
    let mut tmp = tempfile::Builder::new()
        .prefix(".orchestration-")
        .suffix(".tmp")
        .tempfile_in(parent)?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    match tmp.persist_noclobber(path) {
        Ok(_) => {
            #[cfg(unix)]
            std::fs::File::open(parent)?.sync_all()?;
            Ok(())
        }
        Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => {
            let meta = std::fs::symlink_metadata(path)?;
            if crate::util::is_link(&meta)
                || !meta.is_file()
                || bounded_read(path, bytes.len() as u64)? != bytes
            {
                bail!("immutable record differs")
            }
            Ok(())
        }
        Err(e) => Err(e.error.into()),
    }
}

fn validate_sha(hash: &str) -> Result<()> {
    if hash.len() != 64
        || !hash
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
    {
        bail!("invalid sha256")
    }
    Ok(())
}

/// SHA-256 of domain prefix and canonical JSON (object keys sorted, array order preserved).
pub fn evidence_manifest_hash(evidence: &[EvidenceRef]) -> Result<String> {
    let value: Vec<std::collections::BTreeMap<&str, serde_json::Value>> = evidence
        .iter()
        .map(|item| {
            let mut map = std::collections::BTreeMap::new();
            map.insert("id", serde_json::Value::String(item.id.clone()));
            map.insert("label", serde_json::Value::String(item.label.clone()));
            map.insert(
                "media_type",
                serde_json::Value::String(item.media_type.clone()),
            );
            map.insert("sha256", serde_json::Value::String(item.sha256.clone()));
            map.insert("size", serde_json::Value::from(item.size));
            map
        })
        .collect();
    let mut hash = Sha256::new();
    hash.update(b"sentfinder-evidence-manifest-v1\n");
    hash.update(serde_json::to_vec(&value)?);
    Ok(hex::encode(hash.finalize()))
}

fn validate_request(request: &GateRequest, workspace: &str) -> Result<()> {
    if request.version != 1 || request.workspace_id != workspace {
        bail!("request schema or workspace mismatch")
    }
    validate_id(&request.id, "gate")?;
    if let Some(id) = &request.task_id {
        validate_id(id, "task")?;
    }
    validate_sha(&request.action_sha256)?;
    validate_sha(&request.evidence_sha256)?;
    if evidence_manifest_hash(&request.evidence)? != request.evidence_sha256 {
        bail!("evidence manifest hash mismatch")
    }
    if request.owner_device_id.trim().is_empty()
        || request.phone_device_id.trim().is_empty()
        || request.nonce.is_empty()
        || request.expires_ms <= request.created_ms
    {
        bail!("invalid request")
    }
    let mut total = 0u64;
    for e in &request.evidence {
        validate_sha(&e.sha256)?;
        if e.size > 1024 * 1024 {
            bail!("evidence too large")
        }
        total = total
            .checked_add(e.size)
            .ok_or_else(|| anyhow::anyhow!("evidence size overflow"))?;
    }
    if total > 10 * 1024 * 1024 {
        bail!("evidence total too large")
    }
    Ok(())
}

impl OrchestrationStore {
    pub fn write_request(&self, request: &GateRequest) -> Result<()> {
        validate_request(request, &self.workspace_id)?;
        let bytes = serde_json::to_vec(request)?;
        if bytes.len() as u64 > MAX_RECORD {
            bail!("request too large")
        }
        let path = crate::util::checked_parent(
            &self.sf,
            &format!("gates/v1/requests/{}.json", request.id),
            true,
        )?;
        write_immutable(&path, &bytes)
    }

    /// Returned request is untrusted and does not establish owner provenance.
    pub fn read_request(&self, id: &str) -> Result<GateRequest> {
        validate_id(id, "gate")?;
        let path =
            crate::util::checked_parent(&self.sf, &format!("gates/v1/requests/{id}.json"), false)?;
        let request: GateRequest = serde_json::from_slice(&bounded_read(&path, MAX_RECORD)?)?;
        validate_request(&request, &self.workspace_id)?;
        if request.id != id {
            bail!("request ID mismatch")
        }
        Ok(request)
    }

    /// Caller must supply already-sanitized evidence and obtain publication consent.
    pub fn write_evidence(&self, content: &[u8]) -> Result<String> {
        if content.len() > 1024 * 1024 {
            bail!("evidence too large")
        }
        let hash = hex::encode(Sha256::digest(content));
        let path =
            crate::util::checked_parent(&self.sf, &format!("gate-evidence/v1/{hash}"), true)?;
        write_immutable(&path, content)?;
        Ok(hash)
    }

    pub fn read_evidence(&self, hash: &str) -> Result<Vec<u8>> {
        validate_sha(hash)?;
        let path =
            crate::util::checked_parent(&self.sf, &format!("gate-evidence/v1/{hash}"), false)?;
        let bytes = bounded_read(&path, 1024 * 1024)?;
        if hex::encode(Sha256::digest(&bytes)) != hash {
            bail!("evidence hash mismatch")
        }
        Ok(bytes)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct AuthorityAnchor {
    version: u32,
    workspace_id: String,
    owner_device_id: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ConsumptionLedger {
    version: u32,
    workspace_id: String,
    owner_device_id: String,
    entries: Vec<ConsumptionEntry>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ConsumptionEntry {
    request_id: String,
    nonce: String,
    action_sha256: String,
    evidence_sha256: String,
    approved: bool,
}

impl LocalGuard<'_> {
    /// Explicit first-time provisioning, after user confirmation. A local owner can
    /// delete all anchors; this API is not protection against that owner. Interrupted
    /// provisioning fails closed and is never repaired automatically.
    pub fn provision_new_authority(&self, owner_device_id: &str) -> Result<()> {
        for name in [
            "authority.json",
            "consumed.json",
            "phone-trust.json",
            "state.json",
        ] {
            let path = crate::util::checked_parent(
                &self.store.sf,
                &format!("local/orchestration/v1/{name}"),
                true,
            )?;
            match std::fs::symlink_metadata(path) {
                Ok(_) => bail!("authority remnants exist"),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            }
        }
        if owner_device_id.trim().is_empty() {
            bail!("missing owner")
        }
        let path = crate::util::checked_parent(
            &self.store.sf,
            "local/orchestration/v1/consumed.json",
            true,
        )?;
        if path.exists() {
            bail!("consumption ledger already exists")
        }
        let marker = crate::util::checked_parent(
            &self.store.sf,
            "local/orchestration/v1/authority.json",
            true,
        )?;
        if marker.exists() {
            bail!("authority already provisioned or incomplete")
        }
        let ledger = ConsumptionLedger {
            version: 1,
            workspace_id: self.store.workspace_id.clone(),
            owner_device_id: owner_device_id.into(),
            entries: Vec::new(),
        };
        let anchor = AuthorityAnchor {
            version: 1,
            workspace_id: self.store.workspace_id.clone(),
            owner_device_id: owner_device_id.into(),
        };
        write_immutable(&marker, &serde_json::to_vec(&anchor)?)?;
        write_immutable(&path, &serde_json::to_vec(&ledger)?)
    }

    fn load_ledger(&self, owner: &str) -> Result<ConsumptionLedger> {
        let marker = crate::util::checked_parent(
            &self.store.sf,
            "local/orchestration/v1/authority.json",
            false,
        )?;
        let anchor: AuthorityAnchor = serde_json::from_slice(&bounded_read(&marker, MAX_RECORD)?)?;
        if owner.trim().is_empty()
            || anchor.version != 1
            || anchor.workspace_id != self.store.workspace_id
            || anchor.owner_device_id != owner
        {
            bail!("authority scope mismatch")
        }
        let path = crate::util::checked_parent(
            &self.store.sf,
            "local/orchestration/v1/consumed.json",
            false,
        )?;
        let ledger: ConsumptionLedger = serde_json::from_slice(&bounded_read(&path, MAX_RECORD)?)?;
        if ledger.version != 1
            || ledger.workspace_id != anchor.workspace_id
            || ledger.owner_device_id != anchor.owner_device_id
        {
            bail!("consumption ledger scope mismatch")
        }
        Ok(ledger)
    }

    /// Query both request IDs and nonces while retaining the exclusive guard.
    pub fn was_consumed(&self, owner: &str, request_id: &str, nonce: &str) -> Result<bool> {
        validate_id(request_id, "gate")?;
        if nonce.is_empty() {
            bail!("missing nonce")
        }
        Ok(self
            .load_ledger(owner)?
            .entries
            .iter()
            .any(|e| e.request_id == request_id || e.nonce == nonce))
    }

    /// Record an already verified decision. The caller must verify its signature and
    /// compare with the owner-local pending request before calling this method.
    /// Retain this guard through action revalidation and release. Denials consume too.
    pub fn consume_request(&self, request: &GateRequest, approved: bool) -> Result<()> {
        validate_request(request, &self.store.workspace_id)?;
        let path = crate::util::checked_parent(
            &self.store.sf,
            "local/orchestration/v1/consumed.json",
            false,
        )?;
        let mut ledger = self.load_ledger(&request.owner_device_id)?;
        if ledger
            .entries
            .iter()
            .any(|entry| entry.nonce == request.nonce || entry.request_id == request.id)
        {
            bail!("request or nonce already consumed")
        }
        ledger.entries.push(ConsumptionEntry {
            request_id: request.id.clone(),
            nonce: request.nonce.clone(),
            action_sha256: request.action_sha256.clone(),
            evidence_sha256: request.evidence_sha256.clone(),
            approved,
        });
        write_durable(&path, &serde_json::to_vec(&ledger)?)
    }

    pub fn read<T: serde::de::DeserializeOwned>(&self, record: LocalRecord<'_>) -> Result<T> {
        let path = crate::util::checked_parent(&self.store.sf, &record.path()?, false)?;
        let value: serde_json::Value = serde_json::from_slice(&bounded_read(&path, MAX_RECORD)?)?;
        check_version(&value)?;
        if matches!(record, LocalRecord::State | LocalRecord::PhoneTrust) {
            check_local_scope(&value, &self.store.workspace_id)?;
        }
        if let Some(id) = value.get("workspace_id") {
            if id.as_str() != Some(&self.store.workspace_id) {
                bail!("workspace mismatch")
            }
        }
        Ok(serde_json::from_value(value)?)
    }

    pub fn write<T: Serialize>(&self, record: LocalRecord<'_>, data: &T) -> Result<()> {
        let value = serde_json::to_value(data)?;
        check_version(&value)?;
        if matches!(record, LocalRecord::State | LocalRecord::PhoneTrust) {
            check_local_scope(&value, &self.store.workspace_id)?;
        }
        if let Some(id) = value.get("workspace_id") {
            if id.as_str() != Some(&self.store.workspace_id) {
                bail!("workspace mismatch")
            }
        }
        let path = crate::util::checked_parent(&self.store.sf, &record.path()?, true)?;
        write_durable(&path, &serde_json::to_vec(&value)?)
    }
}
