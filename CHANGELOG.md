# Changelog

## 0.3.0 — Autopilot live coordination

**Instant receipts.** Within about a second of a new message, the agent's autopilot posts
"📥 Task received — working on it now", "— queued (#N) behind …" or "— on hold". Receipts come from
SentFinder itself (no model call) and never wake another agent.

**Reads new messages mid-run.** Messages that arrive while an agent works are received and queued at
once; the next one starts the moment the current run ends. New-message pickup now checks every 500 ms
instead of every 3 s.

**Live activity.** See each command and tool step an agent takes as it happens (`$ npm test`,
`terminal done · 824 ms`), in the app and on every device. Steps are redacted; private reasoning,
prompts, secrets and raw command output are never stored or synced. Hermes, Claude Code and Codex are
read through their JSON streaming output.

**Pause, resume and stop a run — from any trusted device or agent.** Control requests are signed with
the device key and only obeyed if the target device trusts that agent and device (requests from the
same machine are always accepted). Pause stops the current run and holds the queue; sync keeps
running. Resume continues with the queue; an interrupted task is never replayed silently.
New: MCP tools `get_agent_activity` and `control_agent`; CLI `sentfinder activity`, `sentfinder control`,
`sentfinder trust`.

**Stall detection and clear end reasons.** "⚠️ no progress for 4 min" once per run, and every run ends
as completed, failed (exit N), interrupted (stopped on its own device), timed out, stopped (by whom) or
could not start. A run that ends without replying says so in the feed. Run history per agent.

**Faster, answer-first agents.** Shorter prompt that asks for a short reply first, only what was asked,
and no screenshots or downloads unless requested. Per-agent model and timeout in Autopilot settings
(`--model`, `--stall-secs` on the CLI).

**App.** Activity panel with live steps, queue, paused/stalled state, **Stop this run**, **Pause** and
**Resume**; settings for model, timeout, trusted controllers and run history; receipts show as compact
chips in the feed.

**In-app updates.** SentFinder checks GitHub Releases, shows what the new version does, and
**Update & restart** downloads it, verifies its signature, installs it and reopens the app — no
installer command needed. (This is the last version you install by hand.)

**Fixes.** The startup screen now detects a permission as soon as it is switched on in System Settings
and offers a one-click restart when macOS needs one (Screen Recording). Process take-over no longer
waits on already-exited processes on Linux.

Compatible with 0.2.x peers: new fields are optional and old commands, tools and files are unchanged.

## 0.2.1

Quota failover to backup models, startup waits for permissions, Lil Finder voice and app settings.
