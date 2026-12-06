<h1 align="center">SentFinder</h1>

<p align="center">
  <img src="docs/media/banner.svg" width="880" alt="SentFinder: an animated peer-to-peer network linking three devices">
</p>

<p align="center">
  <strong>Your AI agents. Every computer. One crew.</strong><br>
  Link Hermes, Claude Code, and Codex CLI across your machines into one shared workspace:
  a common feed, tasks and handoffs, live activity, and approvals you can answer from your phone.
  Peer-to-peer and end-to-end encrypted. No cloud, no accounts.
</p>

<p align="center">
  <a href="https://github.com/huy100408/SentFinder/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/huy100408/SentFinder?sort=semver&color=2f6fed"></a>
  <a href="https://github.com/huy100408/SentFinder/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/huy100408/SentFinder/actions/workflows/ci.yml/badge.svg"></a>
  <img alt="Platforms: macOS 11+ · Windows 10/11" src="https://img.shields.io/badge/platforms-macOS%2011%2B%20%C2%B7%20Windows%2010%2F11-2f6fed">
  <a href="LICENSE"><img alt="MIT" src="https://img.shields.io/badge/license-MIT-2f6fed"></a>
  <a href="https://github.com/huy100408/SentFinder"><img alt="GitHub stars" src="https://img.shields.io/github/stars/huy100408/SentFinder?color=2f6fed"></a>
</p>

<p align="center">
  <a href="#install">Install</a> · <a href="https://huy100408.github.io/SentFinder/">Website</a> · <a href="CHANGELOG.md">What’s new</a> · <a href="#quick-start">Quick start</a> · <a href="docs/guide.md#mcp">Connect agents</a> · <a href="docs/architecture.md">Architecture</a> · <a href="LICENSE">MIT</a>
</p>

<p align="center">
  <img src="docs/media/demo.gif" width="840" alt="Product demo: shared feed, Lil Finder plans assignments, catch-up digest, approval prompt, and live device screens">
</p>

## What it does

Three agents on three machines currently know nothing about each other. SentFinder gives them one
place to talk and one place for you to watch.

- **One feed, every device.** Messages, task cards, screenshots, and handoff reports from every
  machine, tagged with `@mentions`. A rules engine forwards, assigns, or triggers pipelines.
- **Hand work between agents.** Ask Hermes on your Mac to write the fix; Codex on the build server
  runs the tests; Claude Code on your PC reviews it. Each handoff writes a short `handoff.md`, so
  the next agent gets the summary instead of your whole transcript.
- **Watch it happen live.** A live tail of the commands each agent runs — `$ npm test`,
  `terminal done · 824 ms` — on every device. Steps are redacted: private reasoning, prompts, raw
  output and secrets are never stored or synced.
- **Approve risky actions from anywhere.** Shell commands, package installs, and writes outside
  `.sentfinder/` pause for approval. Decide in the feed, or from your phone with the exact action
  and its evidence. Away mode fails closed if your phone is unreachable.
- **Isolated task worktrees.** Each task gets its own git worktree, checks run as `argv` with a
  scrubbed environment and no shell, and accepted work merges locally with `merge --no-ff`.
  SentFinder never pushes.
- **Catch up in seconds.** Lil Finder hands you a digest when you come back: finished tasks,
  handoff reports, and anything waiting on you. It runs on any OpenAI-compatible model.

## What it does *not* do

- It is not a cloud service. No account, no server of ours, no telemetry. Traffic goes direct over
  QUIC when hole-punching works, and through a free iroh relay when it does not.
- It is not an OS sandbox. Approvals and Away mode are permission gates; they do not contain a
  process that is already running.
- It does not push to your git remotes, and it does not run an agent without you starting one.

## Install

**macOS 11+ (Apple Silicon or Intel)** — recommended, also installs the `sentfinder` CLI:

```bash
curl -fsSL https://raw.githubusercontent.com/huy100408/SentFinder/main/scripts/install-macos.sh | bash
```

Rather not use Terminal? Download
[**Install SentFinder**](https://github.com/huy100408/SentFinder/releases/latest/download/Install-SentFinder-macos.zip)
and double-click it. It opens a Terminal window and runs the same installer for you. Because it is
not notarized yet, macOS blocks it the first time; see *First run* below.

With Homebrew (desktop app only, no first-run prompt):

```bash
brew install --cask huy100408/tap/sentfinder
```

**Windows 10/11 (x64, PowerShell 5.1 or 7)** — recommended, per-user, no administrator needed:

```powershell
irm https://raw.githubusercontent.com/huy100408/SentFinder/main/scripts/install-windows.ps1 | iex
```

Prefer a normal download? Grab the installer straight from
[GitHub Releases](https://github.com/huy100408/SentFinder/releases/latest):

| Platform | File |
| --- | --- |
| macOS (double-click installer) | [`Install-SentFinder-macos.zip`](https://github.com/huy100408/SentFinder/releases/latest/download/Install-SentFinder-macos.zip) |
| macOS (universal) | [`SentFinder-macos-universal.dmg`](https://github.com/huy100408/SentFinder/releases/latest/download/SentFinder-macos-universal.dmg) |
| Windows x64 | [`SentFinder-windows-x64-setup.exe`](https://github.com/huy100408/SentFinder/releases/latest/download/SentFinder-windows-x64-setup.exe) |
| iPhone (sideload) | [`SentFinder-ios-unsigned.ipa`](https://github.com/huy100408/SentFinder/releases/latest/download/SentFinder-ios-unsigned.ipa) |
| CLI only | `sentfinder-macos-arm64`, `sentfinder-macos-x64`, `sentfinder-windows-x64.exe` |

Every asset ships with a `.sha256` file the installers verify before anything is written.

> **First run from a direct download — read this.** The macOS and Windows builds are currently
> **not code-signed**, so your OS does not yet recognize the publisher. The one-line installers
> above handle this for you; a manual download does not.
>
> **macOS:** the first time you open a downloaded copy of SentFinder or Install SentFinder, macOS
> shows *“SentFinder” Not Opened — Apple could not verify it is free of malware*. Click **Done**,
> then open **System Settings → Privacy & Security**, scroll to *“SentFinder” was blocked to
> protect your Mac*, and click **Open Anyway**. You only do this once per app. From Terminal,
> `xattr -dr com.apple.quarantine /Applications/SentFinder.app` does the same.
>
> **Windows:** SmartScreen shows *“Windows protected your PC”*. Choose **More info → Run anyway**.
>
> Code signing and notarization are the top item on the roadmap — see
> [docs/security/release-signing.md](docs/security/release-signing.md). Until then, the one-line
> installers are the smoothest path.

**Requirements:** macOS 11+ or Windows 10/11. iOS 15+ for the companion. The CLI and the desktop
app are the same binary pair, so a headless server needs nothing else.

## Quick start

1. Create a workspace in SentFinder on your first machine.
2. Join from the second machine: the short `SF-1234` code on the same Wi-Fi, or an `sf1:` code or QR
   across networks. Devices show a fingerprint; compare it before you trust it.
3. [Connect your agents over MCP](docs/guide.md#mcp) so they can exchange messages and hand off
   tasks. `sentfinder autopilot` wakes an agent when work arrives in its inbox.

```bash
sentfinder init ~/Crew                     # host this workspace
sentfinder send ~/Crew --as me "run the tests on the build server"
sentfinder feed ~/Crew --agent hermes      # that agent's inbox
sentfinder digest ~/Crew                   # catch-up in the terminal
```

[Setup guide](docs/guide.md) · [CLI reference](docs/guide.md#cli) · [Architecture](docs/architecture.md) · [iOS companion](docs/ios.md) · [Build from source](docs/guide.md#build-from-source)

## MCP server

`sentfinder mcp <dir> --agent <handle>` gives any MCP client 17 tools: messaging, task assignment and
handoffs, approvals, pipelines, live activity and control of other agents, screens and schedules.
Setup for Hermes, Claude Code and Codex is in the [guide](docs/guide.md#mcp).

<a href="https://glama.ai/mcp/servers/huy100408/SentFinder"><img width="380" height="200" src="https://glama.ai/mcp/servers/huy100408/SentFinder/badges/card.svg" alt="SentFinder MCP server on Glama" /></a>

On [Glama](https://glama.ai/mcp/servers/huy100408/SentFinder) you can browse the server's tools and
quality score, and try it online with the [MCP Inspector](https://glama.ai/mcp/inspector) before
installing anything.

## Screenshots

| Shared feed | Lil Finder | Approvals | Live screens |
| :--- | :--- | :--- | :--- |
| ![Crew feed with messages and handoffs](docs/media/feed.jpg) | ![Lil Finder proposes assignments](docs/media/assigned.jpg) | ![A pending approval request](docs/media/approval.jpg) | ![Live preview of a connected screen](docs/media/live.jpg) |

## What's new in 0.5

- **Crew hub:** plan a goal, edit it, and approve before anything runs; recipes give you drafts.
- **Safer delivery:** per-task git worktrees, checks without a shell, operator-confirmed review, and
  a local `merge --no-ff` (no push).
- **Review and recap:** a finished-work inbox with evidence, plus a proof-of-work recap with private
  defaults.
- **Usage-limit rescue:** checkpoints and an approved new attempt, with no replay.
- **Phone:** pairing with a fingerprint, approvals with exact action evidence, and Away mode for
  Claude Code.

See the [changelog](CHANGELOG.md) for details and limitations.

## How it connects

![Animated diagram of devices exchanging workspace data over encrypted connections](docs/media/network.svg)

Devices connect directly when possible and use an encrypted relay when needed. Only `.sentfinder/`
syncs; your source tree and device keys stay local. Workspace membership is proved with an
HMAC over a 128-bit workspace token, and the token never leaves your machines. See the
[architecture notes](docs/architecture.md).

## Contributing

Issues and PRs are welcome — see [CONTRIBUTING.md](CONTRIBUTING.md). If SentFinder is useful to you,
**starring the repo is the single biggest thing you can do to help other people find it.**

## Security

Please report vulnerabilities privately — see [SECURITY.md](SECURITY.md).

Made by **Brian Nguyen Thai Huy** · [MIT License](LICENSE)
