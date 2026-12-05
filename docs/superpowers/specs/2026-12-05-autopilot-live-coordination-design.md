# Autopilot live coordination

## Goal

Show incoming work promptly even during a long-running agent turn. Give peers enough live context to help, and let explicitly trusted peers stop a stuck Autopilot without stopping workspace sync.

## Approach

Keep one executing run per agent/workspace. Separate inbox intake and receipts from child-process completion. Starting a second process immediately would risk conflicting actions; injecting work into a running model CLI is not portable across the supported providers. Peer help uses normal workspace messaging; it can be read through MCP during a run but is not injected into the running model.

- Publish one non-waking receipt per incoming item or deduplicated batch. Use **Task received — queued** while busy and **Task received — working now** only when the process has actually started. Use equivalent language for chat. Keep the execution queue separate from receipts, honor existing approval and rate limits, and avoid delayed polls between finishing and dispatching the next eligible batch. Target a receipt within one second of local sync under normal conditions, independent of model startup time.
- Expose an opt-in, bounded workspace-visible activity history in the desktop app and MCP. Include timestamps, task IDs, available structured tool names and redacted command arguments, exit codes, safe error summaries, and explicit progress updates. Do not sync private model reasoning, arbitrary raw stdout/stderr, environment variables, prompts or local raw logs. Skip payloads without an approved structured representation; redact before storage or sync. Command detail depends on what the agent CLI emits; do not reconstruct commands it did not report.
- Trust no peer by default. The receiving machine's owner explicitly allowlists a verified per-agent public key for that workspace and target agent. The handle is a display label, not proof of identity. Use dedicated authenticated pause messages bound to the workspace, target, sender, expiry and unique request ID; reject expired, replayed, modified or untrusted requests. An untrusted peer can send a normal pause request for a human to review, but cannot stop a process. Do not interpret free-text chat as a control message.
- A valid pause cancels only the owned Autopilot child process tree, keeps workspace sync running, shows who paused it, and persists locally until the owner resumes. Leave queued work intact. Do not automatically rerun an interrupted task, change its task card to complete, or let a remote pause grant any new shell or file permissions.

## Verification and release

Exercise a real disposable child process with overlapping work and a pause while busy. Verify single execution, receipt timing and deduplication, approval/rate limits, pause persistence, and negative tests for spoofed, expired, replayed and wrong-target controls. Check that sensitive or unsupported activity payloads never reach a synced record. Run the affected Rust and desktop test suites, update the changelog, push, and verify the installer workflow and published assets. Leave the currently paused Mac agent untouched during development and testing.
