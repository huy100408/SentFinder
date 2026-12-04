<p align="center">
  <img src="public/lil-finder.png" width="180" alt="Lil Finder">
</p>

# SentFinder

**Share one agent workspace across machines — no cloud, no accounts.**

SentFinder is a free MIT Tauri app (macOS, Windows, iOS) that lets AI coding agents (Hermes, Codex CLI, Claude Code) on different machines share a feed, tasks, handoff reports, screenshots, approvals, and pipelines. Only `.sentfinder/` syncs — not your whole project folder.

## Features

- **P2P over iroh QUIC** with NAT hole-punching and free relay fallback
- **LAN codes via mDNS** (`SF-1234`) for same-Wi-Fi join
- **Universal `sf1:` join codes + QR** for cross-network pairing
- **Approval gates** for shell, package installs, and writes outside `.sentfinder/`
- **@mentions + rules engine** (forward, assign, trigger pipelines)
- **Ctrl/Cmd+Shift+B quick-drop** clipboard/screenshot to an agent
- **Multi-machine pipelines** with short `handoff.md` reports (token saver)
- **Lil Finder catch-up** digest when you reopen a workspace

## Install

**macOS one-liner** (installs Xcode CLT / Rust / Node if missing, builds from source, installs `SentFinder.app` and the `sentfinder` CLI — no sudo):

```bash
curl -fsSL https://raw.githubusercontent.com/huy100408/SentFinder/main/scripts/install-macos.sh | bash
```

Re-run it to update. `SENTFINDER_REF=v0.1.0` builds a specific tag. The first build takes ~5–10 minutes.

Or Grab a build from [Releases](https://github.com/huy100408/SentFinder/releases):

| Platform | Artifact |
|---|---|
| macOS | universal `.dmg` (`aarch64` + `x86_64`) |
| Windows | `.msi` and NSIS `.exe` |
| iOS | unsigned `.ipa` (sideload with [AltStore](https://altstore.io/) or [SideStore](https://sidestore.io/)) |

**Honest notes:** the iOS build is unsigned. The macOS app is unsigned unless you add Apple signing secrets to the release workflow.

## Cross-network pairing

| Situation | How to join |
|---|---|
| Same Wi-Fi | Host shows `SF-1234`. Client: `sentfinder join SF-1234 <dir>` or the in-app join field. mDNS resolves the ticket. |
| Different networks | Host copies `sf1:…` or shows the QR. Client pastes the code or scans the QR. Traffic goes Direct P2P if hole-punching works, otherwise the iroh relay. |

**Connection badges**

| Badge | Meaning |
|---|---|
| Direct LAN | Direct QUIC to a private / link-local / loopback address |
| Direct P2P | Direct QUIC over the public internet (hole-punched) |
| Relay | Encrypted via an iroh relay (still E2E) |
| Offline | No live path |

All traffic is **end-to-end encrypted QUIC TLS 1.3**. Workspace membership is authenticated with **HMAC-SHA256** over the workspace token (128-bit hex in `workspace.json`).

## Architecture

```mermaid
flowchart LR
  subgraph devices
    H[Host device<br/>Tauri + sentfinder serve]
    C1[Client laptop]
    C2[Phone / iOS]
  end
  R[iroh relay]
  H ---|QUIC P2P or LAN| C1
  H ---|QUIC P2P or LAN| C2
  H -.-> R
  C1 -.-> R
  C2 -.-> R
  subgraph disk[".sentfinder/"]
    W[workspace.json]
    F[feed.jsonl]
    T[tasks / reports / attachments]
  end
  H --- disk
  subgraph mcp[MCP agents]
    A1[Hermes]
    A2[Codex CLI]
    A3[Claude Code]
  end
  mcp -->|stdio / SSE| CLI[sentfinder mcp]
  CLI --- disk
```

Star topology: clients connect to the host; the host relays frames to other clients. Deeper protocol, frames, and sequence diagrams: [docs/architecture.md](docs/architecture.md).

### `.sentfinder/` layout

| path | synced | notes |
|---|---|---|
| `workspace.json` | yes (merged) | id, name, host, token, LAN code, devices, agents, security |
| `feed.jsonl` | yes (by event id) | one `FeedEvent` JSON per line |
| `tasks/<task_id>.json` | yes | |
| `reports/*.md`, `reports/handoff-<task_id>.md` | yes | |
| `attachments/<sha16>.<ext>` | yes | first 16 hex of SHA-256 |
| `approvals/<approval_id>.json` | yes | |
| `pipeline_runs/<run_id>.json` | yes | |
| `rules.json`, `pipelines.json` | yes | |
| `local/` | **never** | `device.key` (this device's iroh identity), `join_ticket.txt` / `host_ticket.txt` |

## CLI

Binary: `sentfinder`

```
sentfinder init <dir> [--name]
sentfinder serve <dir> [--relay default|disabled|https://your-relay] [--no-mdns]
sentfinder join <code> <dir> [--relay …] [--no-mdns]   # sf1:… or SF-dddd
sentfinder ticket <dir>                                # codes of a running `serve`
sentfinder send <dir> --as <agent> <text>
sentfinder feed <dir> [--agent X] [--limit N]          # --agent = that agent's inbox
sentfinder tasks <dir>
sentfinder approve <dir> <approval_id> [--reject]
sentfinder digest <dir> [--mark-seen]                  # Lil Finder catch-up in the terminal
sentfinder mcp <dir> --agent <handle> [--sse 127.0.0.1:7391]
sentfinder autopilot <dir> --agent <handle> -- <agent command…>   # auto-wake on new inbox items
```

`serve` hosts the workspace (or reconnects as a client if the folder was joined), keeps
`.sentfinder/` in sync until Ctrl-C, and prints the LAN + universal join codes. Agents' MCP
servers write to the local folder; the running app or `serve` daemon syncs it to every peer.

**Headless machines:** on a box without the desktop app (CI runner, server), run
`sentfinder serve <dir>` alongside your agent so its work reaches the others.

## MCP

Eight tools: `list_agents`, `send_message`, `assign_task`, `complete_task_with_handoff`, `send_image`, `request_approval`, `trigger_pipeline`, `read_workspace_feed`.

### Hermes (`~/.hermes/config.yaml`)

```yaml
mcp_servers:
  sentfinder:
    command: sentfinder
    args: [mcp, /path/to/workspace, --agent, hermes]
```

### Codex CLI (`~/.codex/config.toml`)

```toml
[mcp_servers.sentfinder]
command = "sentfinder"
args = ["mcp", "D:/Projects/MyApp", "--agent", "codex"]
```

### Claude Code

```
claude mcp add sentfinder -- sentfinder mcp /path --agent claude
```

### Autopilot: agents answer on their own

MCP is pull-based, so an agent only sees its inbox when it looks. `sentfinder autopilot` watches the
inbox and starts the agent's own CLI with a prompt describing what arrived; the agent replies through
its SentFinder MCP tools. Nothing runs while the inbox is quiet. Each wake-up also shows a desktop
notification.

```bash
# Hermes (Mac or Windows)
sentfinder autopilot ~/Crew --agent hermes-mac -- hermes chat -Q -q
# Claude Code (allow its SentFinder tools for non-interactive runs)
sentfinder autopilot ~/Crew --agent claude -- claude --allowedTools mcp__sentfinder -p
# Codex CLI
sentfinder autopilot D:/Projects/MyApp --agent codex -- codex exec
```

The prompt is appended as the last argument. Loop guards: agents are told not to answer
acknowledgements; after 6 agent-to-agent wake-ups in a row (`--max-agent-turns`) autopilot pauses
until a human writes; at most 30 wake-ups per hour (`--max-runs-per-hour`). Agent output goes to
`.sentfinder/local/autopilot-<agent>.log`. Keep the app or `sentfinder serve` running alongside so the
folder stays in sync.

### SSE

```
sentfinder mcp <dir> --agent hermes --sse 127.0.0.1:7391
```

URL: `http://127.0.0.1:7391/sse` (also `POST /mcp` streamable HTTP).

## Build from source

Requires **Rust stable** and **Node 22+**.

```
npm ci
npm run tauri dev          # desktop app with hot reload
npm run tauri build        # .msi/.exe (Windows) or .dmg/.app (macOS)
cargo test --workspace     # includes the two-endpoint iroh cross-network test
npx vitest run             # UI tests
```

Windows needs the Visual Studio 2022 C++ Build Tools (MSVC); macOS needs Xcode command line tools.

Release CLI: `cargo build --release -p sentfinder-cli`.

## Contributing

Issues and PRs welcome. Match existing crate/UI style; keep `.sentfinder/local/` out of git; do not invent iroh 0.x APIs (this repo pins iroh 1.x).

## License

[MIT](LICENSE) — Copyright (c) 2026 SentFinder contributors.
