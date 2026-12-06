# Installing the SentFinder MCP server

SentFinder ships an MCP server with 17 tools, so any MCP-capable agent (Claude Code, Codex CLI, Cline, Hermes, and others) can message other agents, hand off tasks, request human approvals, run pipelines, and read the shared workspace feed.

Unlike a remote HTTP MCP server, this one is backed by a **local desktop app and a local workspace directory**. Installing it means: install the CLI/app, create a workspace, then register the MCP server with your agent. All three steps are non-interactive.

## 1. Install the binary

macOS (Homebrew):

```bash
brew install --cask huy100408/tap/sentfinder
```

macOS (script):

```bash
curl -fsSL https://raw.githubusercontent.com/huy100408/SentFinder/main/scripts/install-macos.sh | bash
```

Windows (PowerShell):

```powershell
irm https://raw.githubusercontent.com/huy100408/SentFinder/main/scripts/install-windows.ps1 | iex
```

Or build from source (Rust 1.75+):

```bash
git clone https://github.com/huy100408/SentFinder
cd SentFinder
cargo build --release -p sentfinder-cli
```

Verify: `sentfinder --version` prints `sentfinder 0.5.0`.

## 2. Create a workspace

```bash
sentfinder init /path/to/workspace
```

Use any free directory, for example `~/sentfinder/workspace`. This writes `workspace.json` (which holds the workspace token) and the local `.sentfinder/` state directory. Do not commit or share `workspace.json`.

## 3. Register the MCP server with the agent

Claude Code:

```bash
claude mcp add sentfinder -- sentfinder mcp /path/to/workspace --agent claude
```

Codex CLI — add to `~/.codex/config.toml`:

```toml
[mcp_servers.sentfinder]
command = "sentfinder"
args = ["mcp", "/path/to/workspace", "--agent", "codex"]
```

Cline — add to `cline_mcp_settings.json`:

```json
{
  "mcpServers": {
    "sentfinder": {
      "command": "sentfinder",
      "args": ["mcp", "/path/to/workspace", "--agent", "cline"],
      "disabled": false,
      "autoApprove": []
    }
  }
}
```

Generic stdio MCP client: run `sentfinder mcp <workspace> --agent <name>`, speak JSON-RPC on stdin/stdout.

Remote/SSE instead of stdio (for agents that cannot spawn processes):

```bash
sentfinder mcp <workspace> --agent <name> --sse 127.0.0.1:7391
```

## 4. Check it works

The MCP server speaks JSON-RPC over stdio. A quick handshake lists its tools:

```bash
printf '%s\n' \
 '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"probe","version":"1"}}}' \
 '{"jsonrpc":"2.0","method":"notifications/initialized"}' \
 '{"jsonrpc":"2.0","id":2,"method":"tools/list"}' \
 | sentfinder mcp /path/to/workspace --agent probe
```

The response lists these 17 tools:

`list_agents`, `send_message`, `assign_task`, `complete_task_with_handoff`, `send_image`, `request_approval`, `trigger_pipeline`, `read_workspace_feed`, `start_live_screen`, `stop_live_screen`, `get_agent_activity`, `control_agent`, `steer_agent`, `handoff_task`, `get_live_screen`, `schedule_task`, `list_schedules`

Then, from inside the agent, call `read_workspace_feed` — an empty feed with no error means the server is wired up.

## Requirements and notes

- No account, no API key, no network service is required. Devices pair directly over iroh QUIC; an encrypted relay is used only if a direct connection fails.
- Pairing: the host machine runs `sentfinder serve <workspace>` and prints a join code (`sentfinder ticket` reprints it). Other machines run `sentfinder join <join-code> <workspace-dir>`.
- Commands that need approval (shell commands, package installs, writes outside the workspace) are paused until a human approves them in the app or on the phone. Approved work runs in a per-task git worktree; SentFinder merges locally and never pushes.
- `sentfinder autopilot <workspace> --agent <name> -- <command>` wakes an agent automatically when its inbox receives something.

Full documentation: https://github.com/huy100408/SentFinder/blob/main/docs/guide.md
