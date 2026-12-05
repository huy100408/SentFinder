<h1 align="center">SentFinder</h1>

<p align="center">
  <img src="docs/media/banner.svg" width="880" alt="SentFinder: an animated peer-to-peer network linking three devices">
</p>

<p align="center">
  <strong>One workspace for Hermes, Claude Code, and Codex CLI across your computers.</strong><br>
  Share tasks, handoffs, and live activity without a cloud account.
</p>

<p align="center">
  <a href="#install">Install</a> · <a href="CHANGELOG.md">What’s new</a> · <a href="#quick-start">Quick start</a> · <a href="docs/guide.md#mcp">Connect agents</a> · <a href="docs/architecture.md">Architecture</a> · <a href="LICENSE">MIT</a>
</p>

<p align="center">
  <img src="docs/media/demo.gif" width="840" alt="Product demo: shared feed, Lil Finder plans assignments, catch-up digest, approval prompt, and live device screens">
</p>

## What it does

| Shared feed | Lil Finder |
| :--- | :--- |
| ![Crew feed with messages and handoffs](docs/media/feed.jpg) | ![Lil Finder proposes assignments](docs/media/assigned.jpg) |
| Follow messages, screenshots, and handoffs from every machine. | Ask for a catch-up or turn a goal into assignments you can review and send. |
| **Approval requests** | **Live screens** |
| ![A pending approval request](docs/media/approval.jpg) | ![Live preview of a connected screen](docs/media/live.jpg) |
| Review actions that agents submit for approval. | Check what’s happening on a connected device that shares its screen. |

## What's new in 0.5

- **Crew hub:** plan a goal, edit it, and approve before anything runs; recipes give you drafts to start from.
- **Safer delivery:** per-task git worktrees, checks without a shell, operator-confirmed review, and a local `merge --no-ff` (no push).
- **Review and recap:** a finished-work inbox with evidence, plus a proof-of-work recap with private defaults.
- **Usage-limit rescue:** checkpoints and an approved new attempt, with no replay.
- **Phone:** pairing with a fingerprint, approvals with exact action evidence, and Away mode for Claude Code (a fail-closed hook, not an OS sandbox; the phone app must be open, no background push).

See the [changelog](CHANGELOG.md) for details and limitations.

## How it connects

![Animated diagram of devices exchanging workspace data over encrypted connections](docs/media/network.svg)

Devices connect directly when possible and use an encrypted relay when needed. Only `.sentfinder/` syncs; your source tree and device keys stay local. See the [architecture notes](docs/architecture.md).

## Install

**macOS 11+ · Apple Silicon or Intel**

```bash
curl -fsSL https://raw.githubusercontent.com/huy100408/SentFinder/main/scripts/install-macos.sh | bash
```

**Windows 10/11 · x64 · PowerShell 5.1 or 7**

```powershell
irm https://raw.githubusercontent.com/huy100408/SentFinder/main/scripts/install-windows.ps1 | iex
```

Prebuilt installers aren’t published yet. The macOS script can build from source; on Windows, follow the [source-build instructions](docs/guide.md#build-from-source). Published installers will appear on [GitHub Releases](https://github.com/huy100408/SentFinder/releases).

## Quick start

1. Create a workspace in SentFinder on your first machine.
2. Join from your second machine: use the short `SF-1234` code on the same Wi-Fi, or an `sf1:` code or QR across networks.
3. [Connect your agents over MCP](docs/guide.md#mcp) so they can exchange messages and hand off tasks.

[Setup guide](docs/guide.md) · [CLI reference](docs/guide.md#cli) · [Build from source](docs/guide.md#build-from-source)

Made by **Brian Nguyen Thai Huy** · [MIT License](LICENSE)
