# SentFinder architecture

Transport and on-disk contract for the MIT Tauri + iroh workspace. Names and shapes match the design spec.

## Topology

Star: **clients connect to the host**; the host relays frames to other clients. There is no central server. Relays are only used when direct QUIC fails.

ALPN: `sentfinder/1`.

## Framing

Each bidirectional stream message is:

```
u32 BE length | JSON Frame
```

File bodies are a sequence of `Chunk` frames (≤ 64 KiB raw payload, `data_b64`) then `ChunkEnd { rel_path, sha256 }`. The receiver verifies SHA-256 before an atomic write; mismatch → discard + error.

Relative paths on the wire are `/`-separated, relative to `.sentfinder/`. Reject `..`, absolute paths, and `local/`.

## Frames (serde tag `"t"`)

| Frame | Role |
|---|---|
| `Hello { workspace_id, device, nonce }` | client opens |
| `Challenge { nonce }` | host |
| `Auth { hmac }` | client HMAC-SHA256(token, host_nonce ‖ client_endpoint_id) as hex |
| `Welcome { workspace }` / `Denied { reason }` | host |
| `Manifest { entries, feed_ids }` | both, after auth |
| `Want { rel_paths }` | both |
| `Chunk` / `ChunkEnd` | file transfer |
| `FeedAppend { event }` | live + catch-up feed |
| `WorkspaceUpdate { workspace }` | merged workspace.json |
| `Ping { ts }` / `Pong { ts }` | RTT |
| `Bye` | shutdown |

## Auth handshake

```mermaid
sequenceDiagram
  participant C as Client
  participant H as Host
  C->>H: Hello(workspace_id, device, nonce)
  H->>C: Challenge(host_nonce)
  C->>H: Auth(HMAC-SHA256(token, host_nonce || client_endpoint_id))
  alt token matches workspace
    H->>C: Welcome(workspace)
  else
    H->>C: Denied(reason)
  end
```

The 128-bit workspace token lives in `workspace.json` (`auth_token`, 32 lowercase hex). Traffic is QUIC TLS 1.3; HMAC only proves workspace membership.

## Initial sync and live updates

1. Both sides send `Manifest` (file entries: rel_path, sha256, size, mtime_ms; plus `feed_ids`).
2. Each side `Want`s paths it lacks or whose sha differs **and** peer `mtime` is newer.
3. Feed: `FeedAppend` for event ids the other side does not have.
4. Live: `notify` watcher on `.sentfinder` excluding `local/`, debounce 150 ms → push changed files. Per-peer last-sent SHA-256 map prevents echo loops. `feed.jsonl` growth → `FeedAppend`.
5. Ping every 5 s; `ping_ms` and `last_seen_timestamp` written into `workspace.json`.

`merge_workspace(local, remote, remote_is_host)`: devices union by id (max last_seen; connection/ping from the newer), agents union by handle (newer last_active), id/name/token/lan_code/security from the host copy.

## Connection mode

From iroh path info:

| Mode | UI | Detection |
|---|---|---|
| `Local` | This device | self |
| `DirectLan` | Direct LAN | direct addr is private / link-local / loopback |
| `DirectP2pWan` | Direct P2P | other direct |
| `EncryptedRelay` | Relay | path uses relay |
| `Offline` | Offline | no path |

mDNS (`_sentfinder._udp.local.`): host TXT `code=SF-1234`, `ticket=<sf1…>`. `resolve_lan_code` browses and returns the ticket.

Join tickets: `sf1:` + lowercase unpadded base32 of `JoinTicket` JSON (`v=1`, workspace id/name, endpoint id, optional relay URL, direct addrs, token).

Secret key: `.sentfinder/local/device.key` (32 bytes). Never synced.

## Join + approval

```mermaid
sequenceDiagram
  participant U as User / UI
  participant C as Client Node
  participant H as Host Node
  participant S as Store
  U->>C: join(sf1 or SF-dddd)
  opt LAN code
    C->>C: mDNS resolve_lan_code
  end
  C->>H: Hello / Challenge / Auth
  H->>C: Welcome + Manifest
  C->>H: Manifest / Want / Chunks
  Note over C,H: initial sync complete
  participant A as Agent (MCP)
  A->>S: request_approval(shell / install / out-of-tree write)
  S->>S: approvals/id.json Pending, task PendingApproval
  S->>H: FeedAppend ApprovalRequested
  H->>C: FeedAppend
  U->>S: decide_approval(approve)
  S->>S: Approved, task Todo, agent Idle
  S->>H: FeedAppend ApprovalDecided
```

If `security.safety_gate` is false, gated actions auto-approve. Pending/Rejected/Expired tasks never appear in an agent's inbox. Overdue Pending → Expired (auto-reject).

## Pipeline

```mermaid
sequenceDiagram
  participant U as Trigger
  participant S as Store
  participant A0 as Agent step 0
  participant A1 as Agent step 1
  U->>S: trigger_pipeline(id, input)
  S->>S: PipelineRun Running + task step 0
  S-->>A0: task (prompt + Input)
  A0->>S: complete_task_with_handoff (< 250 words)
  S->>S: reports/handoff-*.md, task Done
  S-->>A1: next task + Previous step handoff path + attachments
  A1->>S: complete_task_with_handoff
  S->>S: run Completed, PipelineCompleted event
```

Each step may set `attach_previous` (default true). Handoff markdown is always `# Handoff: <title> (<task_id>)` then `## Summary`, `## Files Changed`, `## Attachments`, `## Next Action`.

## Node API (sentfinder-net)

`Node::host` / `Node::join` (join returns after initial sync), `ticket`, `subscribe` (`FeedAppended`, `FileSynced`, `PeersChanged`, `ApprovalRequested`), `peers`, `push_paths`, `shutdown`. `RelayChoice`: Default / Custom / Disabled.
