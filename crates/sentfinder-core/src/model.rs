use serde::{Deserialize, Serialize};

fn default_true() -> bool {
    true
}

fn default_timeout() -> u64 {
    600
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Platform {
    Macos,
    Windows,
    Ios,
    Linux,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionMode {
    Local,
    DirectLan,
    DirectP2pWan,
    EncryptedRelay,
    Offline,
}

impl ConnectionMode {
    pub fn ui_label(self) -> &'static str {
        match self {
            ConnectionMode::Local => "This device",
            ConnectionMode::DirectLan => "Direct LAN",
            ConnectionMode::DirectP2pWan => "Direct P2P",
            ConnectionMode::EncryptedRelay => "Relay",
            ConnectionMode::Offline => "Offline",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentStatus {
    Idle,
    Working,
    AwaitingApproval,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Todo,
    InProgress,
    PendingApproval,
    Done,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalStatus {
    Pending,
    Approved,
    Rejected,
    Expired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionKind {
    ShellCommand,
    PackageInstall,
    FileWrite,
    FileDelete,
    Message,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub platform: Platform,
    pub connection: ConnectionMode,
    pub ping_ms: Option<u32>,
    pub last_seen_timestamp: i64,
    pub is_host: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Agent {
    pub handle: String,
    pub display_name: String,
    pub device_id: Option<String>,
    pub status: AgentStatus,
    pub last_active: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Security {
    #[serde(default = "default_true")]
    pub safety_gate: bool,
    #[serde(default = "default_timeout")]
    pub approval_timeout_secs: u64,
    #[serde(default = "default_true")]
    pub quick_routing: bool,
}

impl Default for Security {
    fn default() -> Self {
        Self {
            safety_gate: true,
            approval_timeout_secs: 600,
            quick_routing: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkspaceFile {
    pub version: u32,
    pub id: String,
    pub name: String,
    pub created_at: i64,
    pub host_device_id: String,
    pub auth_token: String,
    pub lan_code: String,
    pub devices: Vec<Device>,
    pub agents: Vec<Agent>,
    pub security: Security,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FeedKind {
    Message,
    Image,
    TaskCreated,
    TaskUpdated,
    TaskCompleted,
    ApprovalRequested,
    ApprovalDecided,
    PipelineStarted,
    PipelineStep,
    PipelineCompleted,
    Report,
    DeviceJoined,
    System,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FeedEvent {
    pub id: String,
    pub ts: i64,
    pub kind: FeedKind,
    pub author: String,
    pub device_id: String,
    pub text: String,
    pub mentions: Vec<String>,
    pub to_agents: Vec<String>,
    pub attachments: Vec<String>,
    pub task_id: Option<String>,
    pub approval_id: Option<String>,
    pub pipeline_run_id: Option<String>,
    pub report_path: Option<String>,
}

const DEVICE_TASK_CREATED_PREFIX: &str = "device-task-created-";

impl FeedEvent {
    /// Marks the version-compatible route; `device_id` remains the sender's device.
    pub fn is_device_task_created(&self) -> bool {
        self.kind == FeedKind::TaskCreated && self.id.starts_with(DEVICE_TASK_CREATED_PREFIX)
    }

    /// Check the address before the task file arrives. This does not authenticate the
    /// sender or authorize dispatch: the task record must also agree with the event.
    pub fn targets_device_task(&self, agent: &str, device_id: &str) -> bool {
        self.is_device_task_created()
            && !device_id.is_empty()
            && self.mentions.is_empty()
            && self.to_agents.is_empty()
            && self.approval_id.is_none()
            && self.pipeline_run_id.is_none()
            && self.report_path.is_none()
            && self
                .task_id
                .as_ref()
                .is_some_and(|id| self.id == Self::device_task_created_id(id, agent, device_id))
    }

    pub(crate) fn device_task_created_id(task_id: &str, agent: &str, device_id: &str) -> String {
        let agent = agent.trim().trim_start_matches('@').to_ascii_lowercase();
        // Encode each address component separately. The existing string event ID is
        // round-tripped by legacy peers (unlike new fields on their FeedEvent struct).
        let address =
            serde_json::to_vec(&(task_id, agent, device_id)).expect("serializing strings");
        format!(
            "{DEVICE_TASK_CREATED_PREFIX}{}",
            crate::util::sha256_hex(&address)
        )
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Task {
    pub id: String,
    pub title: String,
    pub description: String,
    pub assigned_to: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assigned_device_id: Option<String>,
    pub created_by: String,
    pub status: TaskStatus,
    pub handoff_report: Option<String>,
    pub pipeline_run_id: Option<String>,
    pub pipeline_step: Option<usize>,
    pub approval_id: Option<String>,
    pub attachments: Vec<String>,
    pub created_at: i64,
    pub updated_at: i64,
    pub completed_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GatedAction {
    pub kind: ActionKind,
    pub command: Option<String>,
    pub paths: Vec<String>,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ApprovalRequest {
    pub id: String,
    pub requested_by: String,
    pub requester_device_id: String,
    pub target_agent: String,
    pub target_device_id: Option<String>,
    pub action: GatedAction,
    pub task_id: Option<String>,
    pub status: ApprovalStatus,
    pub created_at: i64,
    pub expires_at: i64,
    pub decided_at: Option<i64>,
    pub decided_by: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HandoffInput {
    pub summary: String,
    pub files_changed: Vec<String>,
    pub attachments: Vec<String>,
    pub next_action: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TriggerKind {
    ImageDropped,
    MessagePosted,
    TaskCompleted,
    Mention,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuleTrigger {
    pub kind: TriggerKind,
    pub platform: Option<Platform>,
    pub from_agent: Option<String>,
    pub contains: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleActionKind {
    ForwardToAgent,
    AssignTask,
    TriggerPipeline,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuleAction {
    pub kind: RuleActionKind,
    pub agent: Option<String>,
    pub prompt: Option<String>,
    pub pipeline_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rule {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub trigger: RuleTrigger,
    pub action: RuleAction,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PipelineStep {
    pub agent: String,
    pub device_hint: Option<Platform>,
    pub prompt: String,
    #[serde(default = "default_true")]
    pub attach_previous: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pipeline {
    pub id: String,
    pub name: String,
    pub steps: Vec<PipelineStep>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    Running,
    Completed,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PipelineRun {
    pub id: String,
    pub pipeline_id: String,
    pub pipeline_name: String,
    pub input: String,
    pub status: RunStatus,
    pub current_step: usize,
    pub step_tasks: Vec<String>,
    pub started_at: i64,
    pub finished_at: Option<i64>,
    pub triggered_by: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ManifestEntry {
    pub rel_path: String,
    pub sha256: String,
    pub size: u64,
    pub mtime_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JoinTicket {
    pub v: u8,
    pub workspace_id: String,
    pub workspace_name: String,
    pub endpoint_id: String,
    pub relay_url: Option<String>,
    pub direct_addrs: Vec<String>,
    pub token: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn security_defaults() {
        let s = Security::default();
        assert!(s.safety_gate);
        assert_eq!(s.approval_timeout_secs, 600);
        assert!(s.quick_routing);
        let parsed: Security = serde_json::from_str("{}").unwrap();
        assert_eq!(parsed, s);
    }

    #[test]
    fn enums_snake_case() {
        assert_eq!(
            serde_json::to_string(&Platform::Macos).unwrap(),
            "\"macos\""
        );
        assert_eq!(
            serde_json::to_string(&FeedKind::TaskCreated).unwrap(),
            "\"task_created\""
        );
        assert_eq!(
            serde_json::to_string(&ActionKind::ShellCommand).unwrap(),
            "\"shell_command\""
        );
    }

    #[test]
    fn device_task_wire_address_is_exact_without_legacy_handle_wake() {
        let wire = serde_json::json!({
            "id": "device-task-created-6d48d3dfda694bf3b1b44b6659afaf2185ab25e63288e9ee4dde72ab26e49352",
            "ts": 123,
            "kind": "task_created",
            "author": "user",
            "device_id": "sender-device",
            "text": "Review @hermes",
            "mentions": [],
            "to_agents": [],
            "attachments": [],
            "task_id": "t-deadbeef",
            "approval_id": null,
            "pipeline_run_id": null,
            "report_path": null,
        });
        let event: FeedEvent = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(serde_json::to_value(&event).unwrap(), wire);
        assert!(event.targets_device_task("@Hermes", "right-device"));
        assert!(!event.targets_device_task("hermes", "sender-device"));
        assert!(!event.targets_device_task("other", "right-device"));
        assert!(event.mentions.is_empty() && event.to_agents.is_empty());
    }

    #[test]
    fn pipeline_step_attach_previous_default() {
        let s: PipelineStep =
            serde_json::from_str(r#"{"agent":"hermes","device_hint":null,"prompt":"go"}"#).unwrap();
        assert!(s.attach_previous);
    }

    #[test]
    fn connection_mode_labels() {
        assert_eq!(ConnectionMode::Local.ui_label(), "This device");
        assert_eq!(ConnectionMode::DirectLan.ui_label(), "Direct LAN");
        assert_eq!(ConnectionMode::DirectP2pWan.ui_label(), "Direct P2P");
        assert_eq!(ConnectionMode::EncryptedRelay.ui_label(), "Relay");
        assert_eq!(ConnectionMode::Offline.ui_label(), "Offline");
    }
}
