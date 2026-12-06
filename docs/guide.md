# SentFinder setup and reference

[Back to the project overview](../README.md)

## Install

**macOS (Apple Silicon or Intel)**

```bash
curl -fsSL https://raw.githubusercontent.com/huy100408/SentFinder/main/scripts/install-macos.sh | bash
```

**Windows x64 (PowerShell 5.1 or 7, no administrator needed)**

```powershell
irm https://raw.githubusercontent.com/huy100408/SentFinder/main/scripts/install-windows.ps1 | iex
```

The scripts verify SHA-256 checksums and install the desktop app and the `sentfinder` CLI. On macOS the app goes in `/Applications` (or `~/Applications` if needed) and the CLI goes in `~/.local/bin`. On Windows the app is installed for the current user and the CLI goes in `%LOCALAPPDATA%\SentFinder\bin`. Both scripts add the CLI to your PATH if needed. Close the desktop app before rerunning to update.

The optional wizard can join a workspace using a code from another device. It detects Hermes, Claude Code, and Codex, offers to start workspace sync (`serve`) and inbox-triggered agent runs (`autopilot`) at sign-in, and prints MCP setup commands without editing agent configs. Decline any prompt to skip it. To skip the wizard entirely, append `-s -- --no-wizard` after `bash` on macOS, or download the Windows script and run it with `-NoWizard`. Use `-DryRun` with the downloaded Windows script to check release asset availability without installing.

**Manual download:** Installers and CLI binaries are on [GitHub Releases](https://github.com/huy100408/SentFinder/releases/latest). The macOS installer downloads the published DMG when a complete release exists, and builds from source when it does not; use `bash -s -- --from-source` to force a source build (it may install Xcode Command Line Tools, Rust, and Node). Set `SENTFINDER_REF` to build a specific branch or tag. iOS packaging is skipped until signing is configured.

**First run from a manual download.** The published macOS and Windows builds are not code-signed yet, so the OS does not recognize the publisher. The one-line installers above handle this; a DMG or `.exe` you download yourself does not.

- **macOS:** the first launch shows *"SentFinder" Not Opened — Apple could not verify it is free of malware*. Click **Done**, then go to **System Settings → Privacy & Security**, find *"SentFinder" was blocked to protect your Mac*, and click **Open Anyway**. This is needed once per app. In Terminal, `xattr -dr com.apple.quarantine /Applications/SentFinder.app` does the same.
- **Double-click installer:** `Install-SentFinder-macos.zip` on the release page contains *Install SentFinder*, which opens Terminal and runs the macOS install command above, wizard included. macOS blocks it once in the same way; allow it with **Open Anyway**.
- **Windows:** SmartScreen shows *"Windows protected your PC"*. Choose **More info → Run anyway**.

See [docs/security/release-signing.md](security/release-signing.md) for the signing and notarization plan.

**Uninstall:** Close the desktop app, then run the appropriate script. Workspace folders and their data are kept, and any MCP entries you added must be removed separately.

```bash
curl -fsSL https://raw.githubusercontent.com/huy100408/SentFinder/main/scripts/uninstall-macos.sh | bash
```

```powershell
irm https://raw.githubusercontent.com/huy100408/SentFinder/main/scripts/uninstall-windows.ps1 | iex
```

## Features

- **P2P over iroh QUIC** with NAT hole-punching and free relay fallback
- **LAN codes via mDNS** (`SF-1234`) for same-Wi-Fi join
- **Universal `sf1:` join codes + QR** for cross-network pairing
- **Approval gates** for shell, package installs, and writes outside `.sentfinder/`
- **@mentions + rules engine** (forward, assign, trigger pipelines)
- **Ctrl/Cmd+Shift+B quick-drop** clipboard/screenshot to an agent
- **Multi-machine pipelines** with short `handoff.md` reports (token saver)
- **Lil Finder catch-up** digest when you reopen a workspace

## Voice and dictation

- **Dictate offline:** Install [Handy](https://github.com/cjpais/Handy), choose an offline transcription model, and set its shortcut. Focus the Lil Finder chat box, use the Handy shortcut, and review the pasted draft before sending. SentFinder does not record or upload microphone audio.
- **Read replies aloud:** In **App settings → Voice**, enter your Fish Audio API key and use the sample playback button. Each **Speak** click sends that reply’s text to Fish Audio. Playback is never automatic, and the key is stored on this device, outside the shared workspace. `FISH_API_KEY`, if set, takes precedence over the saved key.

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

Star topology: clients connect to the host; the host relays frames to other clients. Deeper protocol, frames, and sequence diagrams: [docs/architecture.md](architecture.md).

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

Seventeen tools. Coordination: `list_agents`, `send_message`, `read_workspace_feed`, `assign_task`, `complete_task_with_handoff`, `trigger_pipeline`, `send_image`. Approvals: `request_approval`. Live control (signed, honored only from trusted devices): `get_agent_activity`, `control_agent`, `steer_agent`, `handoff_task`. Screens: `start_live_screen`, `stop_live_screen`, `get_live_screen`. Schedules (drafts until approved on the target device): `schedule_task`, `list_schedules`.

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

[MIT](../LICENSE) — Copyright (c) 2026 SentFinder contributors.
