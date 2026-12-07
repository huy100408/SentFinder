// Dev-only preview of the iPhone companion with a fake Tauri backend and a demo crew.
// Served by `npm run dev` at /preview/mobile.html?ui=mobile; not part of the app bundle
// (vite builds index.html only). Used to check the UI in a browser and to render App Store screenshots.
import type { AgentActivity, ApprovalRequest, FeedEvent, WorkspaceState } from "../src/lib/types";

const now = Date.now();
const min = 60_000;
const ME = "iphone-1";

const devices = [
  { id: "mac-1", name: "MacBook Air", platform: "macos", connection: "direct_lan", ping_ms: 4, last_seen_timestamp: now, is_host: true },
  { id: "win-1", name: "Windows laptop", platform: "windows", connection: "direct_lan", ping_ms: 9, last_seen_timestamp: now, is_host: false },
  { id: ME, name: "iPhone", platform: "ios", connection: "local", ping_ms: null, last_seen_timestamp: now, is_host: false },
];

const approvals: ApprovalRequest[] = [
  {
    id: "ap-1", requested_by: "codex", requester_device_id: "win-1", target_agent: "codex", target_device_id: "win-1",
    action: { kind: "shell_command", command: "npm install zod@3 --save", paths: [], description: "Install zod for request validation" },
    task_id: null, status: "pending", created_at: now - 2 * min, expires_at: now + 8 * min, decided_at: null, decided_by: null,
  },
  {
    id: "ap-2", requested_by: "claude", requester_device_id: "mac-1", target_agent: "claude", target_device_id: "mac-1",
    action: { kind: "write_outside_workspace", command: null, paths: ["~/.config/sentfinder/hooks.json"], description: "Update the Away mode hook config" },
    task_id: null, status: "pending", created_at: now - 1 * min, expires_at: now + 9 * min, decided_at: null, decided_by: null,
  },
] as unknown as ApprovalRequest[];

const ev = (id: string, minsAgo: number, author: string, device: string, text: string, kind = "message"): FeedEvent => ({
  id, ts: now - minsAgo * min, kind: kind as FeedEvent["kind"], author, device_id: device, text,
  mentions: [], to_agents: [], attachments: [], task_id: null, approval_id: null, pipeline_run_id: null, report_path: null,
});
const feed: FeedEvent[] = [
  ev("e1", 42, "you", ME, "@claude the login form throws on empty email. Can you fix it and have @codex check the Windows build?"),
  ev("e2", 41, "system", "mac-1", "Task created: Fix empty-email crash in LoginForm", "task_created"),
  ev("e3", 38, "claude", "mac-1", "On it. Reproduced: `validate()` assumes a string. Writing a failing test first."),
  ev("e4", 31, "claude", "mac-1", "Fixed in LoginForm.tsx and added 3 tests. All 214 pass on macOS."),
  ev("e5", 30, "claude", "mac-1", "@codex handoff: branch fix/empty-email, worktree ready. Please run the Windows build and the e2e suite."),
  ev("e6", 24, "codex", "win-1", "Pulled the handoff. Windows build is green; e2e needs zod — asking for approval to install it."),
  ev("e7", 6, "hermes", "mac-1", "Daily digest: 2 tasks done, 1 waiting on your approval, 0 failures."),
  ev("e8", 2, "codex", "win-1", "Waiting for approval: npm install zod@3"),
];

const activity: AgentActivity[] = [
  {
    agent: "claude", device_id: "mac-1", device_name: "MacBook Air", platform: "macos", state: "running",
    summary: "Updating the Away mode hook", from: [], task_ids: [], event_ids: [], started_ms: now - 9 * min, updated_ms: now,
    finished_ms: null, exit_code: null, runs_today: 4, tail: [], command: "claude", messages: 12, tasks_completed: 2, images: 0,
    steps: [
      { ts: now - 8 * min, kind: "read", title: "Read src/away/hook.ts", detail: "" },
      { ts: now - 6 * min, kind: "edit", title: "Edit hook.ts", detail: "fail closed when the phone is unreachable" },
      { ts: now - 3 * min, kind: "command", title: "Ran npm test -- away", detail: "18 passed" },
      { ts: now - 1 * min, kind: "approval", title: "Asked to write ~/.config/sentfinder/hooks.json", detail: "waiting" },
    ],
    queue: [{ event_id: "q1", summary: "Review PR #31 comments", from: "you", received_ms: now - 5 * min }],
  },
  {
    agent: "codex", device_id: "win-1", device_name: "Windows laptop", platform: "windows", state: "running",
    summary: "Running the e2e suite", from: [], task_ids: [], event_ids: [], started_ms: now - 20 * min, updated_ms: now,
    finished_ms: null, exit_code: null, runs_today: 3, tail: [], command: "codex", messages: 7, tasks_completed: 1, images: 0,
    steps: [
      { ts: now - 18 * min, kind: "command", title: "git worktree add fix/empty-email", detail: "" },
      { ts: now - 12 * min, kind: "command", title: "npm run build", detail: "ok in 41s" },
      { ts: now - 2 * min, kind: "approval", title: "Requested npm install zod@3", detail: "waiting" },
    ],
  },
  {
    agent: "hermes", device_id: "mac-1", device_name: "MacBook Air", platform: "macos", state: "idle",
    summary: "", from: [], task_ids: [], event_ids: [], started_ms: now - 60 * min, updated_ms: now - 6 * min,
    finished_ms: now - 6 * min, exit_code: 0, runs_today: 6, tail: [], command: "hermes", messages: 4, tasks_completed: 0, images: 0,
    paused: true,
  },
] as unknown as AgentActivity[];

const state = (): WorkspaceState => ({
  summary: { id: "crew", name: "Crew", path: "/crew", role: "client", lan_code: "", join_code: "" },
  workspace: {
    version: 1, id: "crew", name: "Crew", created_at: now - 9 * 86_400_000, host_device_id: "mac-1", auth_token: "preview", lan_code: "",
    devices,
    agents: [
      { handle: "claude", display_name: "Claude Code", device_id: "mac-1", status: "working", last_active: now },
      { handle: "codex", display_name: "Codex CLI", device_id: "win-1", status: "working", last_active: now },
      { handle: "hermes", display_name: "Hermes", device_id: "mac-1", status: "idle", last_active: now - 6 * min },
    ],
    security: { safety_gate: true, approval_timeout_secs: 600, quick_routing: false },
  },
  approvals, tasks: [], pipelines: [], runs: [], rules: [], this_device_id: ME, peers: devices,
}) as unknown as WorkspaceState;

const params = new URLSearchParams(location.search);
const joined = params.get("state") !== "join";
if (params.get("theme")) localStorage.setItem("sf.theme", params.get("theme")!);

let cb = 0;
async function invoke(cmd: string, args: Record<string, unknown> = {}): Promise<unknown> {
  await new Promise((r) => setTimeout(r, 30));
  switch (cmd) {
    case "list_workspaces": return joined ? [state().summary, { ...state().summary, id: "home", name: "Home lab" }] : [];
    case "open_workspace": case "get_workspace_state": return state();
    case "read_feed": return feed;
    case "list_activity": return activity;
    case "post_message": return ev(`m${Date.now()}`, 0, "you", ME, String(args.text));
    case "decide_approval": return { ...approvals.find((a) => a.id === args.approvalId)!, status: args.approve ? "approved" : "rejected" };
    case "pairing_phone_info": return { device_id: ME, fingerprint: "7F3A-91C2-D04E-55B8", trusted_owner: "mac-1" };
    case "gate_list": return [];
    case "get_stats": return {
      totals: { messages: 64, tasks_created: 11, tasks_done: 9, approvals: 14, approvals_approved: 12, runs: 38, completed: 35,
        failed: 3, tokens_in: 1_480_000, tokens_out: 212_000, cost_usd: 18.42, cost_estimated: true },
      per_day: [],
      agents: [
        { agent: "claude", device: "MacBook Air", online: true, runs: 19, success_rate: 0.95, failures: 1, tokens: 980_000, cost_usd: 11.2 },
        { agent: "codex", device: "Windows laptop", online: true, runs: 12, success_rate: 0.92, failures: 1, tokens: 560_000, cost_usd: 6.1 },
        { agent: "hermes", device: "MacBook Air", online: true, runs: 7, success_rate: 0.86, failures: 1, tokens: 152_000, cost_usd: 1.12 },
      ],
      top_senders: [{ who: "you", messages: 21 }],
    };
    case "steer_agent": case "control_agent": return null;
    case "plugin:event|listen": return ++cb;
    case "plugin:event|unlisten": return null;
    default: throw new Error(`Command ${cmd} not found`);
  }
}

Object.assign(window, {
  __TAURI_INTERNALS__: {
    invoke,
    transformCallback: () => ++cb,
    unregisterCallback: () => {},
    convertFileSrc: (p: string) => p,
    metadata: { currentWindow: { label: "main" }, currentWebview: { windowLabel: "main", label: "main" } },
  },
  __TAURI_EVENT_PLUGIN_INTERNALS__: { unregisterListener: () => {} },
});
