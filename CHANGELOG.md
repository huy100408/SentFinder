# Changelog

## 0.5.1 — Notarized macOS builds and a rebuilt iPhone app

- **macOS builds are signed and notarized.** The app, the DMG and *Install SentFinder* carry a Developer ID signature and Apple's notarization ticket, so macOS just asks once whether to open them instead of blocking them. The `sentfinder` CLI binaries are signed and notarized too.
- **New iPhone companion UI.** A native-style tab bar with badges, page transitions and spring animations like the desktop app, a Messages-style feed, a swipe-down About sheet, and light and dark themes.

## 0.5.0 — Crew hub, worktrees and Away mode

- **Crew hub:** Turn a goal into an editable plan. Nothing starts until you approve it, and a run uses only the approved snapshot of the plan, so later edits do not change work in progress.
- **Crew recipes:** Start from Bug fixer, PR reviewer, Release crew, UI builder or Overnight test crew. Preview each recipe's tools, permissions and budget first. A recipe creates a draft only; it never starts agents by itself.
- **Isolated task worktrees:** Each task runs in its own git worktree. Checks run as argv commands with a scrubbed environment (no shell). You confirm an independent review, and accepted work merges with `merge --no-ff`. SentFinder never force-pushes or pushes.
- **Finished-work inbox:** Review finished tasks with their evidence in one place. Claims from another device are shown as "Unverified (from peer)" until checked locally.
- **Proof-of-work recap:** Export or share a recap of what was done. Privacy defaults apply, so sensitive details are left out unless you include them.
- **Usage-limit rescue:** When an agent hits a usage limit, SentFinder saves a checkpoint and marks the task blocked. After you reconcile the state and approve a new attempt, work continues from the checkpoint. Earlier steps are not replayed.
- **Connect wizard and pairing:** A guided wizard, CLI discovery and phone pairing show a fingerprint to compare before the devices trust each other.
- **Phone approvals:** The phone shows the exact action and its evidence. Decisions are signed and single-use, so they cannot be replayed.
- **Away mode for Claude Code:** A two-process `PreToolUse` hook sends sensitive actions, including builds and tests, to your phone for approval. It fails closed: if the hook or the phone is unreachable, the action is denied. Other runners are refused in Away mode.
- **Copy and selection:** Content can be selected and copied again; interface chrome (buttons, headers) stays non-selectable.

### Limitations

- Away mode is a permission gate, not an OS sandbox. It does not contain a process that is already running.
- The phone app must be open to receive an approval. There is no background push notification.
- Away mode supports Claude Code only; Hermes and Codex CLI are refused.
- Worktree merges are local. SentFinder does not push, force-push or rewrite history.

## 0.4.0 — Statistics, schedules and iPhone companion

- **Statistics:** See workspace activity, agent health, run outcomes, reply times, and token and cost totals in a new tab or with `sentfinder stats`. Costs are labeled as estimates when they use the editable price list. Daily limits hold new runs when recorded spend or tokens reach the budget.
- **Live coordination:** Send a steering note to a running agent. Supported CLIs can resume the same session after a step boundary; otherwise the note is queued. Authorize stall rules on the source device to hand off work to an explicitly trusted agent/device pair. Automatic handoff requires v0.4.0 on the recipient device. Active pipeline steps keep their original assignment.
- **Scheduled tasks:** Create recurring messages or tasks with cron previews. A schedule runs only after it is approved on its designated device. MCP callers can create drafts but cannot approve or run them.
- **Approvals and replay:** Review approvals from desktop notifications, with inline actions on Windows. Open a run's timeline, copy or save a redacted Markdown replay, or share it with the workspace.
- **File and clipboard handoff:** Send files to agents or share text and images between verified devices. Automatic receiving is opt-in. Clipboard transfers are encrypted to the chosen device and take priority over bulk data. Sending a file over 16 MiB to another device requires an active v0.4.0 sync route in the app; smaller drops can sync later.
- **Lil Finder and templates:** Opt into spoken daily or run summaries with Fish Audio, or reuse a setup through workspace templates. Imported templates do not grant trust or silently start agents.
- **iPhone companion:** Join a workspace, see the feed and activity, send messages, review approvals and statistics, and issue signed agent controls. The unsigned IPA is for sideloading and must be signed with your own Apple ID. No agent execution or APNs push notifications on the phone.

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