# Security Policy

## Supported Versions

Security updates and patches are provided for the latest release series of **SentFinder** (macOS, Windows, and the unsigned iOS companion `.ipa`):

| Version | Supported          |
| ------- | ------------------ |
| 0.5.x   | :white_check_mark: |
| < 0.5.0 | :x:                |

> If you are running `0.4.x` or an older pre-release build, please upgrade to the latest `0.5.x` release before reporting a security issue.

---

## Security Architecture & Scope

SentFinder links AI coding agents across machines using **peer-to-peer (iroh QUIC) encryption**, **MCP tool execution**, **isolated git worktrees**, and **Human-in-the-Loop approvals**. We prioritize security reports affecting any of the following boundaries:

* **Peer Pairing & Transport:** Fingerprint verification bypasses in the connect wizard/CLI/QR pairing flow, join-code (`SF-xxxx` / `sf1:…`) spoofing, or iroh QUIC end-to-end encryption flaws
* **Signed Approvals & Away Mode:** Replay or forgery of signed, single-use phone approval decisions, or bypasses of the two-process Claude Code `PreToolUse` Away Mode hook (which must fail closed when the hook or phone is unreachable)
* **Task & Worktree Isolation:** Command-injection flaws in `argv` checks, environment scrubbing leaks, unauthorized writes outside `.sentfinder/` or assigned task `git worktree` directories, or unintended git pushes
* **Cross-Peer Trust & Prompt Injection:** Escalation of `"Unverified (from peer)"` claims, unauthorized pause/resume/stop control signals from untrusted peers, or prompt-injection vectors that bypass approval gates
* **Privacy & Secret Leakage:** Unintended exposure of live screen snapshots, clipboard sync data, Fish Audio keys, or sensitive details in exported proof-of-work recaps

### Non-Goals / Known Boundaries
* **Not an OS Sandbox:** SentFinder's Safety Gate and Away Mode enforce approval workflows and fail-closed hooks around agent actions, but they do not replace OS-level containerization or VM sandboxing for untrusted code.

---

## Reporting a Vulnerability

**Please do not report security vulnerabilities through public GitHub issues, pull requests, or discussions.**

Instead, report vulnerabilities privately using one of the following methods:

1. **GitHub Private Vulnerability Reporting (Preferred):** Open the [Security Advisories](https://github.com/huy100408/SentFinder/security/advisories) tab on this repository and click **"Report a vulnerability"**.
2. **Direct Email:** Send details to **huy73213@gmail.com** with the subject line `[SentFinder Security] <Brief Description>`.

### What to Include
To help reproduce and patch the issue quickly, please include:
* SentFinder version (e.g., `v0.5.0`) and operating systems involved (macOS, Windows, iOS)
* Connected agents or MCP setup (Claude Code, Codex CLI, Hermes)
* Step-by-step reproduction instructions or a minimal proof-of-concept
* Potential impact on local files, remote peers, or approval gates

### Response Timeline & Disclosure Process
* **Acknowledgment:** You will receive an initial response within **48–72 hours** confirming receipt of your report.
* **Triage & Updates:** We will investigate the report, provide status updates at least every **5 business days**, and confirm whether the vulnerability is accepted or declined with an explanation.
* **Fix & Credit:** For accepted vulnerabilities, we will publish a patch on the `0.5.x` release branch and coordinate public disclosure once a fix is released, crediting you in the release notes unless you prefer to remain anonymous.
