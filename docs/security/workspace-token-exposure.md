# Workspace token exposure in git history

**Status:** fixed in the working tree; history purge and token rotation are still required.
**Severity:** high for any device that still hosts the affected workspace.

## What happened

The repository committed its own dogfooding workspace at `.sentfinder/`, which included
`.sentfinder/workspace.json`. That file contained the live workspace credential:

| Field | Value |
| --- | --- |
| workspace id | `2db0431f-7ec1-4862-add2-62356716fd50` |
| `auth_token` | `1f80c1f5…` (32 hex, 128-bit) |
| `lan_code` | `SF-4269` |

It entered history in `da218eb` and was tracked through `280ac71`. `.gitignore` only excluded
`.sentfinder/local/`, so the workspace root — the one directory that must never be public —
was committed.

## Why it matters

Workspace membership is proven with `HMAC-SHA256(auth_token, host_nonce ‖ client_endpoint_id)`
(see `docs/architecture.md`). Every input except the token is public: the workspace id travels in
`Hello`, the host nonce comes back in `Challenge`, and the joining client picks its own endpoint id.
With the token published, an attacker who can reach the host can compute a valid `Auth` frame.

The host also advertises `code=SF-4269` over mDNS on the local network, so a machine on the same
Wi-Fi can find the host and complete the handshake without ever seeing a join code. That is a
read/write sync of `feed.jsonl`, tasks, reports, and attachments — not just a read.

An attacker still needs to reach the host endpoint. A device on the same LAN, or one that has the
public `sf1:` ticket, satisfies that.

## Required remediation

### 1. Rotate the token (do this even if you think the workspace is dead)

Rotation is host-authoritative: `merge_workspace` takes `id`, `name`, `auth_token` and `lan_code`
from the host copy, so changing it on the host and letting peers sync is enough.

```bash
# On the host device only:
python3 - <<'PY'
import json, secrets, pathlib
p = pathlib.Path("<workspace>/.sentfinder/workspace.json")
d = json.loads(p.read_text())
d["auth_token"] = secrets.token_hex(16)   # was 1f80c1f5256c3857c8c76b790db20643
d["lan_code"] = f"SF-{secrets.randbelow(10000):04d}"
p.write_text(json.dumps(d, indent=2) + "\n")
PY
```

Then restart the host (`sentfinder serve <dir>`, or quit and reopen the desktop app). Every peer
re-syncs the new token from the host copy. Any device that no longer authenticates is holding the
old workspace, which is the expected outcome.

If the workspace is not worth keeping, delete `<workspace>/.sentfinder/` on every device and create
a fresh one.

### 2. Purge the objects from history

Rotation alone leaves the token recoverable from `git log`. Removing the path from `HEAD` is not
enough — `da218eb` and `280ac71` still carry the blob. Rewrite history before the repository gets
any reach:

```bash
pipx install git-filter-repo
git filter-repo --invert-paths --path .sentfinder/ --force
git push --force-with-lease --all
git push --force-with-lease --tags
```

Everyone with a clone must re-clone. If you would rather not rewrite history, treat the token as
permanently public — rotation (step 1) is then the whole fix, and step 2 only matters for
tidiness.

### 3. Keep it from happening again

`.gitignore` now ignores all of `.sentfinder/`. The `secret-scan` job in `.github/workflows/ci.yml`
fails the build if `.sentfinder/` is ever tracked again or if a literal 32-hex `auth_token` appears
in a tracked file. `docs/examples/workspace.example.json` shows the file shape without a real
credential.

## Timeline

- Committed: `da218eb` (workspace created), tracked through `280ac71`.
- Discovered and untracked: this change set.
- Token rotation and history purge: **outstanding — owner action.**
