# SentFinder — Design & Build Contract

Status: approved (user delegated all calls, 2026-12-04). This file is the **single source of truth** every
builder works from. If something here conflicts with the original brief, the brief wins on *features*, this
file wins on *names, shapes and file ownership*.

## 1. Intent
Free, MIT, Tauri v2 app (macOS / Windows / iOS) that lets AI coding agents (Hermes, Codex CLI, Claude Code)
on different machines share one workspace: feed, tasks, handoff reports, screenshots, approvals, pipelines.
Transport: `iroh` QUIC P2P (hole-punching + free relay fallback), mDNS for LAN codes. No cloud, no mocks,
no `TODO`/stubs. Everything real and tested.

Non-goals: syncing the user's whole project folder (only `.sentfinder/` syncs), user accounts, a server.

## 2. Pinned versions (checked on crates.io / npm 2026-12-04)
Rust: iroh 1.6.0, iroh-base 1.6.0, tauri 2.13, tauri-build 2.8, tauri-plugin-global-shortcut 2.4.1,
tauri-plugin-dialog 2.9, tauri-plugin-notification 2.8.1, mdns-sd 0.22.1, notify 9.0, arboard 3.7,
sha2 0.11, data-encoding 2.11, qrcode 0.15, tokio 1.54, axum 0.8, serde/serde_json 1, uuid 1 (v4+v7),
anyhow 1, thiserror 2, hmac 0.13 (match sha2 0.11 digest version), rand 0.9, clap 4, tracing 0.1.
**iroh 1.x API differs from 0.x tutorials** — read the real source: `curl -sL
https://static.crates.io/crates/iroh/iroh-1.6.0.crate | tar xz` or `~/.cargo/registry/src` after
`cargo fetch`. Never guess an API.
JS: react 19.3, @tauri-apps/api 2.13, @tauri-apps/cli 2.13, tailwindcss 4.3 (+ @tailwindcss/vite), vite 8,
typescript (use the version npm resolves; if TS 7 breaks the toolchain, pin ^5.9), vitest.

## 3. Repo layout & ownership
```
Cargo.toml                 (workspace; parent owns)
crates/sentfinder-core/    lib: models, file store, mentions, rules, handoff, approvals, pipelines, digest, tickets
crates/sentfinder-net/     lib: iroh node, ALPN protocol, auth, sync, watcher, mDNS, ping/conn mode
crates/sentfinder-cli/     bin `sentfinder`: CLI + MCP server (stdio + SSE)
src-tauri/                 Tauri app (commands wrap core+net), global shortcut, clipboard, quick-drop window
src/ index.html package.json vite.config.ts tsconfig*.json   React UI
public/lil-finder.png      mascot (provided)        src-tauri/icons/lil-finder.png  icon source
.github/workflows/release.yml  README.md LICENSE .gitignore docs/
```
Dependency direction: core ← net ← (cli, src-tauri). core has **no** networking deps.

## 4. On-disk layout (`<workspace>/.sentfinder/`)
| path | synced | notes |
|---|---|---|
| `workspace.json` | yes (merged) | `WorkspaceFile` |
| `feed.jsonl` | yes (event-merged by id) | one `FeedEvent` JSON per line, append-only |
| `tasks/<task_id>.json` | yes | `Task` |
| `reports/*.md`, `reports/handoff-<task_id>.md` | yes | |
| `attachments/<sha16>.<ext>` | yes | id = first 16 hex of SHA-256 + ext (png/jpg/jpeg/webp/gif/txt) |
| `approvals/<approval_id>.json` | yes | `ApprovalRequest` |
| `pipeline_runs/<run_id>.json` | yes | `PipelineRun` |
| `rules.json`, `pipelines.json` | yes | `Vec<Rule>`, `Vec<Pipeline>` |
| `local/` | **never** | `device.key` (iroh secret key, 32 bytes), `device.json` (this device id/name/platform), sync cursors |

All JSON uses serde `snake_case` field names; enums serialize as `snake_case` strings. Timestamps are
`i64` unix **milliseconds**. Writes are atomic (write temp in same dir + rename). Relative paths in APIs and
on the wire use `/` and are relative to `.sentfinder/`; reject `..`, absolute paths, and `local/`.

## 5. Core data types (sentfinder-core `model.rs`) — exact names
```rust
enum Platform { Macos, Windows, Ios, Linux, Unknown }
enum ConnectionMode { Local, DirectLan, DirectP2pWan, EncryptedRelay, Offline }  // UI labels: "This device","Direct LAN","Direct P2P","Relay","Offline"
enum AgentStatus { Idle, Working, AwaitingApproval }
enum TaskStatus { Todo, InProgress, PendingApproval, Done }
enum ApprovalStatus { Pending, Approved, Rejected, Expired }
enum ActionKind { ShellCommand, PackageInstall, FileWrite, FileDelete, Message }

struct Device { id: String /* iroh EndpointId string */, name: String, platform: Platform, connection: ConnectionMode,
                ping_ms: Option<u32>, last_seen_timestamp: i64, is_host: bool }
struct Agent { handle: String /* "hermes" no '@' */, display_name: String, device_id: Option<String>,
               status: AgentStatus, last_active: i64 }
struct Security { safety_gate: bool /*default true*/, approval_timeout_secs: u64 /*default 600*/, quick_routing: bool /*default true*/ }
struct WorkspaceFile { version: u32 /*1*/, id: String /*uuid v4*/, name: String, created_at: i64, host_device_id: String,
                       auth_token: String /*32 lowercase hex = 128-bit*/, lan_code: String /*"SF-1234"*/,
                       devices: Vec<Device>, agents: Vec<Agent>, security: Security }
enum FeedKind { Message, Image, TaskCreated, TaskUpdated, TaskCompleted, ApprovalRequested, ApprovalDecided,
                PipelineStarted, PipelineStep, PipelineCompleted, Report, DeviceJoined, System }
struct FeedEvent { id: String /*uuid v7*/, ts: i64, kind: FeedKind, author: String /*agent handle or "user@<device name>"*/,
                   device_id: String, text: String, mentions: Vec<String>, to_agents: Vec<String>,
                   attachments: Vec<String>, task_id: Option<String>, approval_id: Option<String>,
                   pipeline_run_id: Option<String>, report_path: Option<String> }
struct Task { id: String /*"t-" + 8 hex*/, title: String, description: String, assigned_to: String, created_by: String,
              status: TaskStatus, handoff_report: Option<String> /*rel path*/, pipeline_run_id: Option<String>,
              pipeline_step: Option<usize>, approval_id: Option<String>, attachments: Vec<String>,
              created_at: i64, updated_at: i64, completed_at: Option<i64> }
struct GatedAction { kind: ActionKind, command: Option<String>, paths: Vec<String>, description: String }
struct ApprovalRequest { id: String, requested_by: String, requester_device_id: String, target_agent: String,
                         target_device_id: Option<String>, action: GatedAction, task_id: Option<String>,
                         status: ApprovalStatus, created_at: i64, expires_at: i64, decided_at: Option<i64>, decided_by: Option<String> }
struct HandoffInput { summary: String, files_changed: Vec<String>, attachments: Vec<String>, next_action: String }
enum TriggerKind { ImageDropped, MessagePosted, TaskCompleted, Mention }
struct RuleTrigger { kind: TriggerKind, platform: Option<Platform>, from_agent: Option<String>, contains: Option<String> }
enum RuleActionKind { ForwardToAgent, AssignTask, TriggerPipeline }
struct RuleAction { kind: RuleActionKind, agent: Option<String>, prompt: Option<String>, pipeline_id: Option<String> }
struct Rule { id: String, name: String, enabled: bool, trigger: RuleTrigger, action: RuleAction }
struct PipelineStep { agent: String, device_hint: Option<Platform>, prompt: String, attach_previous: bool /*default true*/ }
struct Pipeline { id: String, name: String, steps: Vec<PipelineStep> }
enum RunStatus { Running, Completed, Failed }
struct PipelineRun { id: String, pipeline_id: String, pipeline_name: String, input: String, status: RunStatus,
                     current_step: usize, step_tasks: Vec<String>, started_at: i64, finished_at: Option<i64>, triggered_by: String }
struct ManifestEntry { rel_path: String, sha256: String /*full hex*/, size: u64, mtime_ms: i64 }
struct JoinTicket { v: u8 /*1*/, workspace_id: String, workspace_name: String, endpoint_id: String,
                    relay_url: Option<String>, direct_addrs: Vec<String>, token: String }
```
Digest types (`digest.rs`):
```rust
struct DigestHandoff { task_id, title, agent, device_name: String, highlights: Vec<String>, report_path: String, event_id: Option<String>, completed_at: i64 }
struct DigestAttachment { id, author: String, event_id: String, ts: i64 }
struct DigestReport { path, title, author: String, event_id: Option<String>, ts: i64 }
struct AgentActivity { agent: String, device_name: String, messages: usize, tasks_completed: usize, images: usize }
struct LilFinderDigest { workspace_id, workspace_name: String, since: i64, now: i64, first_join: bool, greeting: String,
                         completed: Vec<DigestHandoff>, new_attachments: Vec<DigestAttachment>, new_reports: Vec<DigestReport>,
                         pending_approvals: Vec<ApprovalRequest>, by_agent: Vec<AgentActivity>, total_events: usize, headline: String }
```
Greeting: `"Hey! Welcome back to {name}! Here's what the crew got done while you were away:"` (first join:
`"Hey! Welcome to {name}! Here's what the crew got done in the last 24 hours:"`; nothing new: headline says all quiet).
`since` = this device's `last_seen_timestamp` from workspace.json, or `now - 24h` if device absent / 0.
`highlights` = bullet lines (or sentences) from the `## Summary` section of `handoff-<task_id>.md`, max 3.

## 6. Behaviour rules (core)
- **Mentions** `parse_mentions(text, known: &[String]) -> Vec<String>`: `@handle` tokens (case-insensitive,
  `[a-z0-9_-]+`), `@all` expands to every known agent; dedupe, preserve order. Event `to_agents` = mentions,
  plus `assigned_to` for task events, plus rule forwards.
- **Approval gate** `requires_approval(action, workspace_root) -> bool`: ShellCommand & PackageInstall → true;
  FileWrite/FileDelete → true if any path (relative paths resolved against workspace root; normalize, no fs
  access needed) is outside `<root>/.sentfinder`; Message → false. If `security.safety_gate == false`
  → auto-Approved. Requesting creates `approvals/<id>.json` (Pending, expires_at = now + timeout), sets the
  linked task to `PendingApproval`, target agent to `AwaitingApproval`, appends `ApprovalRequested` event.
  `decide_approval(id, approve, by)`: Pending only; Approved → task back to `Todo`, agent `Idle`; Rejected
  → task stays not-done, status `Todo` with event text "rejected"; appends `ApprovalDecided`.
  `expire_approvals(now)` turns overdue Pending into Expired (= auto-reject) with event.
  `assign_task` with a gated action creates the task *and* the approval. Agents' inbox never returns tasks
  whose approval is Pending/Rejected/Expired.
- **Handoff** `render_handoff(task, input) -> String` with exactly `## Summary`, `## Files Changed`,
  `## Attachments`, `## Next Action` (title line `# Handoff: <title> (<task_id>)` first). Whole document
  **< 250 words** (whitespace-split count): cap lists at 8 items (`- …and N more`), then truncate summary,
  then next_action word-wise with `…`. `complete_task_with_handoff` writes `reports/handoff-<id>.md`, sets
  task Done + handoff_report, agent Idle, appends `TaskCompleted` event (report_path, attachments), then
  advances any pipeline run.
- **Pipelines**: `trigger_pipeline(pipeline_id, input, by)` creates run + task for step 0 assigned to step
  agent, prompt = step.prompt + "\n\nInput: " + input; appends PipelineStarted. When a step task completes,
  next step's task description gets the injected context block:
  `Previous step handoff: .sentfinder/reports/handoff-<prev>.md` and `Attachment IDs: a, b` (when
  attach_previous), and task.attachments = previous attachments; appends PipelineStep. After last step:
  run Completed, append PipelineCompleted with the final handoff summary as text.
- **Rules**: `evaluate_rules(rules, event, device_platform) -> Vec<RuleAction>` pure. Store applies them only
  when `security.quick_routing`: ForwardToAgent → new Message event to that agent with prompt + same
  attachments; AssignTask → create task; TriggerPipeline → trigger. Rule-generated events never re-trigger
  rules (no loops). Image events = ImageDropped trigger; messages = MessagePosted; TaskCompleted; Mention
  when event has mentions.
- **Tickets**: `JoinTicket::encode() -> "sf1:" + base32(lowercase, no padding) of serde_json bytes`;
  `decode` accepts upper/lower case. LAN code `SF-dddd` (4 digits, random at init).
- **Sync merge** `merge_workspace(local, remote) -> WorkspaceFile`: devices union by id (max
  last_seen_timestamp; connection/ping from the newer), agents union by handle (newer last_active wins),
  id/name/token/lan_code/security from the host's copy (`remote` if remote.host_device_id == remote sender
  is host; take a `remote_is_host: bool` arg).

## 7. Network protocol (sentfinder-net)
ALPN `b"sentfinder/1"`. Star topology: clients connect to host; host relays to other clients.
Framing on a bi stream: `u32 BE length` + JSON `Frame`; file bodies sent as a sequence of
`Frame::Chunk { rel_path, offset, data_b64 }` of ≤ 64 KiB raw then `Frame::ChunkEnd { rel_path, sha256 }`;
receiver verifies SHA-256 before atomic write (mismatch → discard + error). Frames (serde tag `"t"`):
`Hello{workspace_id, device:Device, nonce}` → host `Challenge{nonce}` → client `Auth{hmac}` where hmac =
HMAC-SHA256(token, host_nonce ‖ client_endpoint_id) hex → host `Welcome{workspace:WorkspaceFile}` or
`Denied{reason}`; then `Manifest{entries}`, `Want{rel_paths}`, `Chunk`, `ChunkEnd`, `FeedAppend{event}`,
`WorkspaceUpdate{workspace}`, `Ping{ts}`, `Pong{ts}`, `Bye`.
Initial sync: both send Manifest; each Wants entries it lacks or whose sha differs and peer mtime newer;
feed via FeedAppend for ids the other lacks (exchange id lists inside Manifest as `feed_ids`).
Live: `notify` watcher on `.sentfinder` (excluding `local/`, debounce 150 ms) → changed files pushed to
peers; per-peer "last sent sha" map prevents echo loops (SHA-256 dedup). feed.jsonl growth → FeedAppend.
Connection mode from iroh path info: relay → EncryptedRelay; direct addr private/link-local/loopback →
DirectLan; other direct → DirectP2pWan. Ping every 5 s; ping_ms + last_seen written into workspace.json.
mDNS (`mdns-sd`): host advertises `_sentfinder._udp.local.` with TXT `code=SF-1234`, `ticket=<sf1…>`;
`resolve_lan_code(code, timeout)` browses and returns the ticket.

Public API (exact):
```rust
pub const ALPN: &[u8] = b"sentfinder/1";
pub enum RelayChoice { Default, Custom(String), Disabled }
pub struct NodeOptions { pub device_name: String, pub platform: Platform, pub relay: RelayChoice, pub enable_mdns: bool }
pub enum NodeEvent { FeedAppended(FeedEvent), FileSynced(String), PeersChanged(Vec<Device>), ApprovalRequested(ApprovalRequest) }
pub struct Node;  // Clone (Arc inside)
impl Node {
  pub async fn host(store: Arc<Store>, opts: NodeOptions) -> anyhow::Result<Node>;
  pub async fn join(ticket: &JoinTicket, workspace_root: &Path, opts: NodeOptions) -> anyhow::Result<(Node, Arc<Store>)>; // returns after initial sync done
  pub fn endpoint_id(&self) -> String;
  pub async fn ticket(&self) -> anyhow::Result<JoinTicket>;
  pub fn subscribe(&self) -> tokio::sync::broadcast::Receiver<NodeEvent>;
  pub async fn peers(&self) -> Vec<Device>;
  pub async fn push_paths(&self, rel_paths: Vec<String>) -> anyhow::Result<()>;   // also triggered by watcher
  pub async fn shutdown(&self);
}
pub async fn resolve_lan_code(code: &str, timeout: Duration) -> anyhow::Result<JoinTicket>;
```
Secret key persisted at `.sentfinder/local/device.key`.

## 8. CLI + MCP (`sentfinder` binary)
Subcommands: `init <dir> [--name]`, `serve <dir>` (host or rejoin client, runs sync until Ctrl-C, prints
ticket), `join <code> <dir>` (sf1: or SF-dddd), `ticket <dir>`, `send <dir> --as <agent> <text>`,
`feed <dir> [--agent X] [--limit N]`, `approve <dir> <approval_id> [--reject]`, `digest <dir>`,
`mcp <dir> --agent <handle> [--sse 127.0.0.1:7391]`.
MCP: JSON-RPC 2.0, protocolVersion "2025-06-18" (accept client's if older), `initialize`, `tools/list`,
`tools/call`, `ping`, notifications ignored. stdio = newline-delimited JSON. SSE = axum: `GET /sse`
(event `endpoint` → `/message?session=<id>`), `POST /message?session=` responses delivered on the SSE
stream; also `POST /mcp` (streamable HTTP, JSON response) for modern clients.
MCP operates directly on the local workspace folder via `Store` (the app / `serve` daemon syncs it).
Tools (inputSchema JSON Schema each): `list_agents`, `send_message{text, attachments?}`,
`assign_task{title, description, assigned_to, action?:{kind,command?,paths?,description}}`,
`complete_task_with_handoff{task_id, summary, files_changed, attachments?, next_action}`,
`send_image{path|base64, prompt, to_agent}`, `request_approval{action, target_agent, task_id?, wait_secs?}`
(blocks polling the approval file until decided/expired, returns status), `trigger_pipeline{pipeline_id, input}`,
`read_workspace_feed{since?, limit?, only_mine?}` (only_mine = inbox: events whose to_agents contains the
calling agent, plus its actionable tasks). Server `instructions` = default agent system instructions
(always finish with complete_task_with_handoff; read handoff-*.md instead of logs; keep < 250 words).

## 9. Tauri commands (frontend contract) — invoke names & TS shapes mirror §5 (snake_case fields)
```
list_workspaces() -> WorkspaceSummary[]          // {id,name,path,role:"host"|"client",lan_code,join_code}
create_workspace({path, name?}) -> WorkspaceSummary
join_workspace({code, path}) -> WorkspaceSummary
open_workspace({workspaceId}) -> WorkspaceState  // switch; also used at startup for last-opened
get_workspace_state({workspaceId}) -> WorkspaceState
   // {summary, workspace: WorkspaceFile, tasks: Task[], approvals: ApprovalRequest[], pipelines: Pipeline[],
   //  runs: PipelineRun[], rules: Rule[], this_device_id: string, peers: Device[]}
read_feed({workspaceId, since?, limit?}) -> FeedEvent[]
post_message({workspaceId, text, attachments}) -> FeedEvent
import_attachment({workspaceId, path}) -> string              // attachment id
save_attachment_base64({workspaceId, base64, ext}) -> string
attachment_path({workspaceId, attachmentId}) -> string         // absolute path; UI uses convertFileSrc
read_report({workspaceId, relPath}) -> string
set_security({workspaceId, safetyGate?, quickRouting?}) -> WorkspaceFile
decide_approval({workspaceId, approvalId, approve}) -> ApprovalRequest
save_rules({workspaceId, rules}) ; save_pipelines({workspaceId, pipelines})
trigger_pipeline({workspaceId, pipelineId, input}) -> PipelineRun
get_lil_finder_digest({workspaceId}) -> LilFinderDigest
mark_caught_up({workspaceId}) -> void
join_qr_svg({workspaceId}) -> string                           // SVG markup of join code
read_clipboard() -> {kind:"image"|"text"|"empty", png_base64?: string, text?: string}
quick_drop_send({workspaceId, agent, prompt, pngBase64?, text?}) -> FeedEvent
hide_quick_drop() -> void
```
Events (`listen`): `sf://feed` `{workspace_id, event}`, `sf://state` `{workspace_id}`,
`sf://peers` `{workspace_id, devices}`, `sf://approval` `{workspace_id, approval}`, `sf://quick-drop` `{}`.
Windows: `main` (1200×800) and `quickdrop` (420×260, always on top, no decorations, hidden; loads
`index.html?window=quickdrop`). Shortcut `CommandOrControl+Shift+B` (desktop only, `#[cfg(desktop)]`).
iOS: global shortcut/arboard/notify/mdns are desktop-gated; iOS uses app data dir `workspaces/` as default.

## 10. UI (React) — see brief §4/§6
Themes: **Sky Cloud** (white/ice-blue, `#0A84FF` royal, `#A8E1FF` sky) and **Midnight Finder** (slate-navy,
glowing sky accents); toggle persisted in localStorage. `rounded-2xl` cards, spring micro-animations (CSS).
Lil Finder: `<img src="/lil-finder.png">` with onError → inline SVG fallback (two-tone split face, dot eyes,
smile, waving royal-blue arm), float/wave/bounce keyframes. Catch-up card on join/switch/reopen; docked
buddy bottom-right; "Got it, thanks Lil Finder!" → mark_caught_up + dock with bounce.

## 10b. Decisions made during the build
- `RelayChoice::TestRelay(RelayMap)` exists only behind the `test-utils` feature: production relays
  (`Default`, `Custom(url)`) always verify TLS; only the in-process test relay skips verification.
- Joining never runs `Store::init` on the client: `Store::adopt` writes the host's `workspace.json`,
  and `create_empty_layout` no longer creates `rules.json`/`pipelines.json`, so a fresh client can't
  push empty, newer copies over the host's.
- `last_seen_timestamp` means "last caught up" (Lil Finder). Connections and pings never touch it;
  only `mark_seen` does. A device's first digest covers the last 24 h.
- Per-peer writer tasks (channels) replace shared stream locks — no cross-peer deadlocks. Echo loops
  are prevented by a SHA-256 `known` map plus no-op-write skipping in `Store::write_json`.
- Only the host records link quality (connection mode, ping) in `workspace.json`; each device's own
  view is live in `Node::peers()`.
- Security toggles are host-authoritative (merge takes them from the host's copy).
- Clients reconnect automatically with backoff; the join ticket is saved in `local/join_ticket.txt`.

## 11. Verification (parent runs these)
`cargo check --workspace`, `cargo test --workspace`, `npm run build`, `npx vitest run`, plus
`crates/sentfinder-net/tests/cross_network.rs`: host+client endpoints over a **local iroh relay**
(iroh `test-utils` feature) with the ticket carrying only endpoint id + relay URL (no direct addrs) →
PNG sync with SHA check, cross-machine approval request → approve, 3-step pipeline with handoff files,
digest on the client lists all of it.
