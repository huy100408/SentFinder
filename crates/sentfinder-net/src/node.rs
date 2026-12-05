//! iroh QUIC P2P node for SentFinder.
//!
//! Topology: star. The host accepts connections on ALPN `sentfinder/1`; clients dial the host
//! using a [`JoinTicket`] and the host relays everything it receives to the other clients.
//!
//! Every peer has a single stream writer with separate lanes for frames, priority files and bulk.

use crate::auth::{compute_auth_hmac, random_nonce, verify_auth_hmac};
use crate::conn_mode::classify_addr;
use crate::frame::{CAP_ATTACHMENT_ROUTE, CAP_STREAMING_FILES, Frame, LOCAL_CAPABILITIES, read_frame, sha256_hex, write_frame};
use crate::transfer::{self, Incoming, OutgoingFile};
use crate::watcher::spawn_watcher;
use anyhow::{Context, Result, bail};
use iroh::address_lookup::{DnsAddressLookup, PkarrPublisher, PkarrResolver};
use iroh::endpoint::{Connection, RecvStream, SendStream, presets};
use iroh::protocol::{AcceptError, ProtocolHandler, Router};
use iroh::{Endpoint, EndpointAddr, EndpointId, RelayMap, RelayMode, SecretKey, TransportAddr};
use mdns_sd::ServiceDaemon;
use notify::RecommendedWatcher;
use sentfinder_core::{
    ApprovalRequest, ApprovalStatus, ConnectionMode, Device, FeedEvent, FeedKind, JoinTicket,
    ManifestEntry, Platform, Store, merge_workspace,
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::io::AsyncWrite;
use tokio::sync::{Mutex, broadcast, mpsc};
use tracing::{debug, info, warn};

pub const ALPN: &[u8] = b"sentfinder/1";
const SAVED_TICKET: &str = ".sentfinder/local/join_ticket.txt";

/// Which relay network the endpoint uses for NAT traversal coordination and fallback.
#[derive(Debug, Clone)]
pub enum RelayChoice {
    /// iroh's free public relays (production default).
    Default,
    /// A self-hosted relay reachable over HTTPS with a publicly trusted certificate.
    Custom(String),
    /// No relay: direct connections only (LAN / known addresses).
    Disabled,
    /// An in-process test relay (self-signed TLS) from `iroh::test_utils::run_relay_server`.
    /// Only available with the `test-utils` feature; never use in production.
    #[cfg(feature = "test-utils")]
    TestRelay(RelayMap),
}

#[derive(Debug, Clone)]
pub struct NodeOptions {
    pub device_name: String,
    pub platform: Platform,
    pub relay: RelayChoice,
    pub enable_mdns: bool,
}

#[derive(Debug, Clone)]
pub enum NodeEvent {
    FeedAppended(FeedEvent),
    FileSynced(String),
    PeersChanged(Vec<Device>),
    ApprovalRequested(ApprovalRequest),
}

struct PeerLink {
    device: Device,
    conn: Connection,
    capabilities: u64,
    tx: PeerTx,
}

enum Frames {
    Frame(Box<Frame>),
    CatchUp(VecDeque<FeedEvent>),
}

impl From<Frame> for Frames {
    fn from(frame: Frame) -> Self { Self::Frame(Box::new(frame)) }
}

struct PeerTx {
    frames: mpsc::Sender<Frames>,
    priority: mpsc::Sender<VecDeque<String>>,
    bulk: mpsc::Sender<VecDeque<String>>,
}

impl PeerLink {
    fn enqueue<T>(&self, lane: &mpsc::Sender<T>, item: T) {
        if matches!(lane.try_send(item), Err(mpsc::error::TrySendError::Full(_))) {
            // Do not block other peers (or both reads of a bidirectional stream).
            // Reconnecting exchanges manifests to recover unsent persistent work.
            self.conn.close(0u32.into(), b"sync backlog exceeded");
        }
    }

    fn frame(&self, frame: Frame) { self.enqueue(&self.tx.frames, frame.into()); }

    fn file(&self, rel: String) {
        let lane = if transfer::priority_file(&rel) { &self.tx.priority } else { &self.tx.bulk };
        self.enqueue(lane, VecDeque::from([rel]));
    }

    fn wanted_files(&self, paths: impl Iterator<Item = String>) {
        // One bounded job per lane for each wire-sized Want, not one queue entry per path.
        let (urgent, bulk): (VecDeque<_>, VecDeque<_>) = paths.partition(|p| transfer::priority_file(p));
        if !urgent.is_empty() { self.enqueue(&self.tx.priority, urgent); }
        if !bulk.is_empty() { self.enqueue(&self.tx.bulk, bulk); }
    }
}

struct Inner {
    store: Arc<Store>,
    endpoint: Endpoint,
    router: Mutex<Option<Router>>,
    is_host: bool,
    events: broadcast::Sender<NodeEvent>,
    route_results: broadcast::Sender<(uuid::Uuid, Option<bool>)>,
    peers: Mutex<HashMap<String, PeerLink>>,
    /// rel_path -> sha256 last sent or received (SHA-256 dedup, prevents echo loops).
    /// Feed events are tracked as `feed:<id>`.
    known: Mutex<HashMap<String, String>>,
    shutdown: tokio::sync::Notify,
    stopped: AtomicBool,
    mdns: Mutex<Option<ServiceDaemon>>,
    watcher: Mutex<Option<RecommendedWatcher>>,
    opts: NodeOptions,
    host_ticket: Mutex<Option<JoinTicket>>,
}

/// A running SentFinder P2P node (host or client). Cheap to clone.
#[derive(Clone)]
pub struct Node {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for Node {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Node")
            .field("endpoint_id", &self.endpoint_id())
            .field("is_host", &self.inner.is_host)
            .finish()
    }
}

#[derive(Debug, Clone)]
struct HostHandler {
    node: Node,
}

impl ProtocolHandler for HostHandler {
    async fn accept(&self, connection: Connection) -> Result<(), AcceptError> {
        if let Err(e) = self.node.handle_incoming(connection).await {
            warn!("incoming connection failed: {e:#}");
        }
        Ok(())
    }
}

/// Result of the client side of the auth handshake.
struct ClientSession {
    conn: Connection,
    send: SendStream,
    recv: RecvStream,
    workspace: sentfinder_core::WorkspaceFile,
    capabilities: u64,
}

impl Node {
    /// Start hosting the workspace in `store`.
    pub async fn host(store: Arc<Store>, opts: NodeOptions) -> Result<Node> {
        let endpoint = build_endpoint(store.root(), &opts).await?;
        let node = Node::from_parts(store, endpoint, true, opts);
        let router = Router::builder(node.inner.endpoint.clone())
            .accept(ALPN, HostHandler { node: node.clone() })
            .spawn();
        *node.inner.router.lock().await = Some(router);
        node.register_self(true)?;
        node.start_background().await?;
        if node.inner.opts.enable_mdns {
            let t = node.ticket().await?;
            let ws = node.inner.store.workspace()?;
            // LAN joins keep address hints so they also work without internet or a relay.
            match crate::mdns::start_advertiser(&ws.lan_code, &t.encode_legacy()?) {
                Ok(d) => *node.inner.mdns.lock().await = Some(d),
                Err(e) => warn!("mdns advertise failed: {e:#}"),
            }
        }
        Ok(node)
    }

    /// Join a hosted workspace. Returns once authentication succeeded and the initial manifest
    /// exchange has started; files continue to stream in the background.
    pub async fn join(
        ticket: &JoinTicket,
        workspace_root: &Path,
        opts: NodeOptions,
    ) -> Result<(Node, Arc<Store>)> {
        Store::create_empty_layout(workspace_root)?;
        let endpoint = build_endpoint(workspace_root, &opts).await?;
        let me = Device {
            id: endpoint.id().to_string(),
            name: opts.device_name.clone(),
            platform: opts.platform,
            connection: ConnectionMode::Local,
            ping_ms: Some(0),
            last_seen_timestamp: 0,
            is_host: false,
        };
        let session = dial_and_auth(&endpoint, ticket, &me).await?;
        let ws_exists = workspace_root.join(".sentfinder/workspace.json").exists();
        let store = if ws_exists {
            let s = Store::open(workspace_root)?;
            let local = s.workspace()?;
            if local.id != session.workspace.id {
                bail!(
                    "folder already contains a different SentFinder workspace ({}); pick another folder",
                    local.name
                );
            }
            s
        } else {
            Store::adopt(workspace_root, &session.workspace)?
        };
        let store = Arc::new(store);
        // Preserve an sf1 ticket's address hints and compatibility with older hosts on reconnect.
        let saved = if ticket.v == 1 { ticket.encode_legacy()? } else { ticket.encode()? };
        std::fs::write(workspace_root.join(SAVED_TICKET), saved).context("save join ticket")?;
        let node = Node::from_parts(store.clone(), endpoint, false, opts);
        let mut reconnect_ticket = ticket.clone();
        reconnect_ticket.workspace_id.clone_from(&session.workspace.id);
        *node.inner.host_ticket.lock().await = Some(reconnect_ticket);
        node.seed_known_feed().await?;
        node.attach_client_session(session, ticket).await?;
        node.register_self(false)?;
        node.start_background().await?;
        node.spawn_reconnector();
        Ok((node, store))
    }

    /// The ticket saved by a previous successful [`Node::join`] in this folder, if any.
    pub fn saved_ticket(workspace_root: &Path) -> Option<JoinTicket> {
        let s = std::fs::read_to_string(workspace_root.join(SAVED_TICKET)).ok()?;
        JoinTicket::decode(s.trim()).ok()
    }

    fn from_parts(store: Arc<Store>, endpoint: Endpoint, is_host: bool, opts: NodeOptions) -> Node {
        let (events, _) = broadcast::channel(512);
        Node {
            inner: Arc::new(Inner {
                store,
                endpoint,
                router: Mutex::new(None),
                is_host,
                events,
                route_results: broadcast::channel(32).0,
                peers: Mutex::new(HashMap::new()),
                known: Mutex::new(HashMap::new()),
                shutdown: tokio::sync::Notify::new(),
                stopped: AtomicBool::new(false),
                mdns: Mutex::new(None),
                watcher: Mutex::new(None),
                opts,
                host_ticket: Mutex::new(None),
            }),
        }
    }

    pub fn store(&self) -> Arc<Store> {
        self.inner.store.clone()
    }

    pub fn is_host(&self) -> bool {
        self.inner.is_host
    }

    /// Record this device in workspace.json without disturbing its catch-up timestamp.
    fn register_self(&self, is_host: bool) -> Result<()> {
        let id = self.endpoint_id();
        let me = self.local_device(is_host);
        self.inner.store.update_workspace(|ws| {
            if is_host && ws.host_device_id != id {
                // The host record created by `Store::init` may carry a placeholder id.
                let old = ws.host_device_id.clone();
                ws.devices.retain(|d| d.id != old);
                ws.host_device_id = id.clone();
            }
            if let Some(d) = ws.devices.iter_mut().find(|d| d.id == id) {
                let seen = d.last_seen_timestamp;
                *d = me.clone();
                d.last_seen_timestamp = seen;
            } else {
                ws.devices.push(me.clone());
            }
        })?;
        Ok(())
    }

    pub fn endpoint_id(&self) -> String {
        self.inner.endpoint.id().to_string()
    }

    /// Invitation details. `encode` emits a short universal code; `encode_legacy` retains
    /// the workspace metadata and relay/direct addresses for offline LAN joins.
    pub async fn ticket(&self) -> Result<JoinTicket> {
        let ws = self.inner.store.workspace()?;
        if !matches!(self.inner.opts.relay, RelayChoice::Disabled) {
            let _ = tokio::time::timeout(Duration::from_secs(10), self.inner.endpoint.online()).await;
        }
        let addr = self.inner.endpoint.addr();
        let mut relay_url = None;
        let mut direct_addrs = Vec::new();
        for t in &addr.addrs {
            match t {
                TransportAddr::Relay(u) => relay_url = Some(u.to_string()),
                TransportAddr::Ip(sa) => direct_addrs.push(sa.to_string()),
                _ => {}
            }
        }
        if relay_url.is_none() {
            relay_url = configured_relay_url(&self.inner.opts.relay);
        }
        Ok(JoinTicket {
            v: 1,
            workspace_id: ws.id,
            workspace_name: ws.name,
            endpoint_id: self.endpoint_id(),
            relay_url,
            direct_addrs,
            token: ws.auth_token,
        })
    }

    pub fn subscribe(&self) -> broadcast::Receiver<NodeEvent> {
        self.inner.events.subscribe()
    }

    /// Currently connected peers as seen from this device (live connection mode + ping).
    pub async fn peers(&self) -> Vec<Device> {
        self.inner.peers.lock().await.values().map(|p| p.device.clone()).collect()
    }

    /// Check current authenticated hops before publishing a large addressed drop.
    /// This is a snapshot, not a delivery receipt; the writer rechecks each hop.
    /// Legacy-sized files retain their existing offline/catch-up behavior.
    pub async fn preflight_attachment_route(&self, target: &str, size: u64) -> Result<()> {
        if size > sentfinder_core::drop::MAX_BYTES {
            bail!("attachment exceeds the 4 GiB limit");
        }
        let legacy_limit = transfer::LEGACY_FILE_MAX_BYTES;
        if size <= legacy_limit || target == self.endpoint_id() {
            return Ok(());
        }
        if !crate::handoff::valid_device_id(target) {
            bail!("cannot verify the large attachment route: invalid target device");
        }
        let request = uuid::Uuid::now_v7();
        let mut results = self.inner.route_results.subscribe();
        {
            let peers = self.inner.peers.lock().await;
            let peer = if self.inner.is_host { peers.get(target) } else { peers.values().next() };
            let Some(peer) = peer.filter(|p| p.conn.close_reason().is_none()) else {
                bail!("cannot send this large attachment: target or workspace host is offline");
            };
            if peer.capabilities & CAP_STREAMING_FILES == 0 {
                bail!("a legacy peer on this route limits attachments to {legacy_limit} bytes (16 MiB)");
            }
            if self.inner.is_host || peer.conn.remote_id().to_string() == target {
                return Ok(());
            }
            if peer.capabilities & CAP_ATTACHMENT_ROUTE == 0 {
                bail!("cannot verify the large attachment route through this workspace host");
            }
            peer.frame(Frame::AttachmentRoute { request, target: target.into() });
        }
        let streaming = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let (id, streaming) = results.recv().await?;
                if id == request { return Ok::<_, broadcast::error::RecvError>(streaming); }
            }
        }).await.context("timed out checking the large attachment route")??;
        match streaming {
            Some(true) => Ok(()),
            Some(false) => bail!("a legacy target limits attachments to {legacy_limit} bytes (16 MiB)"),
            None => bail!("cannot send this large attachment: target is offline"),
        }
    }

    /// Push the given `.sentfinder`-relative paths to all peers now (the watcher also does this).
    pub async fn push_paths(&self, rel_paths: Vec<String>) -> Result<()> {
        self.on_local_change(rel_paths).await
    }

    pub async fn shutdown(&self) {
        self.inner.stopped.store(true, Ordering::SeqCst);
        self.inner.shutdown.notify_waiters();
        self.broadcast(Frame::Bye, None).await;
        self.inner.peers.lock().await.clear();
        self.inner.watcher.lock().await.take();
        if let Some(d) = self.inner.mdns.lock().await.take() {
            let _ = d.shutdown();
        }
        if let Some(r) = self.inner.router.lock().await.take() {
            let _ = r.shutdown().await;
        }
        self.inner.endpoint.close().await;
    }

    fn is_stopped(&self) -> bool {
        self.inner.stopped.load(Ordering::SeqCst)
    }

    async fn seed_known_feed(&self) -> Result<()> {
        let ids = self.inner.store.feed_ids()?;
        let mut known = self.inner.known.lock().await;
        for id in ids {
            known.insert(format!("feed:{id}"), id);
        }
        Ok(())
    }

    async fn start_background(&self) -> Result<()> {
        if self.inner.is_host {
            self.seed_known_feed().await?;
        }
        let (wtx, mut wrx) = mpsc::unbounded_channel();
        let watcher = spawn_watcher(self.inner.store.sf_dir(), wtx)?;
        *self.inner.watcher.lock().await = Some(watcher);

        let n = self.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = n.inner.shutdown.notified() => break,
                    some = wrx.recv() => match some {
                        Some(paths) => {
                            if let Err(e) = n.on_local_change(paths).await {
                                warn!("local change sync failed: {e:#}");
                            }
                        }
                        None => break,
                    }
                }
            }
        });

        let n = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(5));
            loop {
                tokio::select! {
                    _ = n.inner.shutdown.notified() => break,
                    _ = tick.tick() => {
                        n.broadcast(Frame::Ping { ts: now_ms() }, None).await;
                        if n.inner.is_host {
                            if let Err(e) = n.inner.store.expire_approvals(now_ms()) {
                                debug!("expire approvals: {e:#}");
                            }
                        }
                    }
                }
            }
        });
        Ok(())
    }

    /// Client: keep the link to the host alive, redialing with backoff after drops.
    fn spawn_reconnector(&self) {
        let n = self.clone();
        tokio::spawn(async move {
            let mut backoff = Duration::from_secs(2);
            loop {
                tokio::select! {
                    _ = n.inner.shutdown.notified() => break,
                    _ = tokio::time::sleep(backoff) => {}
                }
                if n.is_stopped() {
                    break;
                }
                if !n.inner.peers.lock().await.is_empty() {
                    backoff = Duration::from_secs(2);
                    continue;
                }
                let Some(ticket) = n.inner.host_ticket.lock().await.clone() else { break };
                let me = n.local_device(false);
                match dial_and_auth(&n.inner.endpoint, &ticket, &me).await {
                    Ok(session) => {
                        info!("reconnected to host {}", ticket.endpoint_id);
                        if let Err(e) = n.attach_client_session(session, &ticket).await {
                            warn!("reattach failed: {e:#}");
                        }
                        backoff = Duration::from_secs(2);
                    }
                    Err(e) => {
                        debug!("reconnect failed: {e:#}");
                        backoff = (backoff * 2).min(Duration::from_secs(30));
                    }
                }
            }
        });
    }

    async fn attach_client_session(&self, session: ClientSession, ticket: &JoinTicket) -> Result<()> {
        let ClientSession { conn, send, recv, workspace, capabilities } = session;
        let local = self.inner.store.workspace()?;
        let merged = merge_workspace(local, workspace, true);
        let ws = self.inner.store.update_workspace(|w| *w = merged)?;
        let mut device = ws
            .devices
            .into_iter()
            .find(|d| d.id == ticket.endpoint_id)
            .unwrap_or(Device {
                id: ticket.endpoint_id.clone(),
                name: ws.name,
                platform: Platform::Unknown,
                connection: ConnectionMode::EncryptedRelay,
                ping_ms: None,
                last_seen_timestamp: 0,
                is_host: true,
            });
        device.connection = self.mode_for(&conn).await;
        self.add_peer(ticket.endpoint_id.clone(), device, conn, send, recv, capabilities).await
    }

    /// Register a peer: spawn its writer + reader tasks and send our manifest.
    async fn add_peer(
        &self,
        peer_id: String,
        device: Device,
        conn: Connection,
        send: SendStream,
        recv: RecvStream,
        capabilities: u64,
    ) -> Result<()> {
        let entries = self.inner.store.manifest()?.into_iter()
            .filter(|entry| entry.size <= transfer::send_limit(&entry.rel_path, capabilities))
            .collect();
        let manifest = Frame::Manifest { entries, feed_ids: self.inner.store.feed_ids()? };
        let (tx, rx) = writer_channels();
        let peer = PeerLink { device, conn: conn.clone(), tx, capabilities };
        peer.frame(manifest);
        spawn_writer(send, rx, self.inner.store.clone(), &peer);
        let replaced = self.inner
            .peers
            .lock()
            .await
            .insert(peer_id.clone(), peer);
        if let Some(old) = replaced {
            old.conn.close(0u32.into(), b"replaced sync session");
        }
        self.emit_peers().await;
        let n = self.clone();
        tokio::spawn(async move {
            n.read_loop(peer_id, recv, conn).await;
        });
        Ok(())
    }

    async fn read_loop(&self, peer_id: String, mut recv: RecvStream, conn: Connection) {
        let mut incoming = Incoming::default();
        let mut got_manifest = false;

        loop {
            let frame = tokio::select! {
                _ = self.inner.shutdown.notified() => break,
                f = read_frame(&mut recv) => f,
            };
            match frame {
                Ok(Frame::Bye) => break,
                Ok(frame) => {
                    if matches!(&frame, Frame::Manifest { .. }) && std::mem::replace(&mut got_manifest, true) {
                        continue;
                    }
                    incoming.prune();
                    if let Err(e) = self.handle_frame(frame, &peer_id, &conn, &mut incoming).await {
                        warn!("frame from {peer_id}: {e:#}");
                    }
                }
                Err(e) => {
                    debug!("peer {peer_id} stream closed: {e:#}");
                    break;
                }
            }
        }
        let mut peers = self.inner.peers.lock().await;
        if peers.get(&peer_id).is_some_and(|p| p.conn.stable_id() == conn.stable_id()) {
            peers.remove(&peer_id);
        }
        drop(peers);
        self.emit_peers().await;
    }

    async fn send_to(&self, peer_id: &str, frame: Frame) {
        if let Some(p) = self.inner.peers.lock().await.get(peer_id) {
            p.frame(frame);
        }
    }

    async fn broadcast(&self, frame: Frame, except: Option<&str>) {
        for (id, p) in self.inner.peers.lock().await.iter() {
            if Some(id.as_str()) != except { p.frame(frame.clone()); }
        }
    }

    async fn broadcast_file(&self, rel: String, except: Option<&str>) {
        let peers = self.inner.peers.lock().await;
        for (id, p) in peers.iter() {
            if Some(id.as_str()) == except {
                continue;
            }
            p.file(rel.clone());
        }
    }

    async fn on_local_change(&self, rels: Vec<String>) -> Result<()> {
        for rel in rels {
            if rel.starts_with("local/") || rel == "local" {
                continue;
            }
            if rel == "feed.jsonl" {
                self.push_new_feed().await?;
                continue;
            }
            if !self.inner.store.is_synced_path(&rel) {
                continue;
            }
            if rel == "workspace.json" {
                let data = self.inner.store.read_rel(&rel)?;
                let sha = sha256_hex(&data);
                {
                    let mut known = self.inner.known.lock().await;
                    if known.get(&rel) == Some(&sha) { continue; }
                    known.insert(rel, sha);
                }
                let ws = serde_json::from_slice(&data)?;
                self.broadcast(Frame::WorkspaceUpdate { workspace: ws }, None).await;
                continue;
            }
            let Ok(path) = self.inner.store.sync_file_path(&rel, false) else { continue };
            let approval = rel.starts_with("approvals/") && rel.ends_with(".json");
            let probe = tokio::task::spawn_blocking(move || {
                let (sha, size) = sentfinder_core::drop::cached_sha256_file(&path)?;
                let bytes = if approval && size <= 256 * 1024 { std::fs::read(path).ok() } else { None };
                std::io::Result::Ok((sha, bytes))
            }).await?;
            let Ok((sha, approval_bytes)) = probe else { continue };
            {
                let mut known = self.inner.known.lock().await;
                if known.get(&rel) == Some(&sha) {
                    continue;
                }
                known.insert(rel.clone(), sha);
            }
            self.broadcast_file(rel, None).await;
            if let Some(bytes) = approval_bytes {
                self.maybe_emit_approval(&bytes);
            }
        }
        Ok(())
    }

    async fn push_new_feed(&self) -> Result<()> {
        for ev in self.inner.store.read_feed(None, None)? {
            let key = format!("feed:{}", ev.id);
            {
                let mut known = self.inner.known.lock().await;
                if known.contains_key(&key) {
                    continue;
                }
                known.insert(key, ev.id.clone());
            }
            self.broadcast(Frame::FeedAppend { event: ev.clone() }, None).await;
            let _ = self.inner.events.send(NodeEvent::FeedAppended(ev));
        }
        Ok(())
    }

    fn maybe_emit_approval(&self, bytes: &[u8]) {
        if let Ok(req) = serde_json::from_slice::<ApprovalRequest>(bytes) {
            let mine = req
                .target_device_id
                .as_deref()
                .map(|d| d == self.endpoint_id())
                .unwrap_or(true);
            if req.status == ApprovalStatus::Pending && mine {
                let _ = self.inner.events.send(NodeEvent::ApprovalRequested(req));
            }
        }
    }

    async fn handle_incoming(&self, conn: Connection) -> Result<()> {
        let (mut send, mut recv) = conn.accept_bi().await.context("accept bi")?;
        let hello = read_frame(&mut recv).await?;
        let Frame::Hello { workspace_id, device, capabilities, .. } = hello else {
            bail!("expected hello");
        };
        let ws = self.inner.store.workspace()?;
        // An empty workspace ID selects the short-code handshake. Neither the ID nor
        // the name is sent to an unauthenticated client; both arrive in Welcome.
        let short_code = workspace_id.is_empty();
        if !short_code && workspace_id != ws.id {
            write_frame(&mut send, &Frame::Denied { reason: "workspace mismatch".into() }).await?;
            let _ = send.finish();
            tokio::time::sleep(Duration::from_millis(200)).await;
            return Ok(());
        }
        let host_nonce = random_nonce();
        write_frame(&mut send, &Frame::Challenge { nonce: host_nonce.clone() }).await?;
        let Frame::Auth { hmac } = read_frame(&mut recv).await? else {
            bail!("expected auth");
        };
        let remote_id = conn.remote_id().to_string();
        let short_token;
        let token = if short_code {
            short_token = JoinTicket::short_auth_token(&ws.auth_token);
            &short_token
        } else {
            &ws.auth_token
        };
        if let Err(e) = verify_auth_hmac(token, &host_nonce, &remote_id, &hmac) {
            write_frame(&mut send, &Frame::Denied { reason: e.to_string() }).await?;
            let _ = send.finish();
            // Give the client a moment to read the denial before the connection drops.
            tokio::time::sleep(Duration::from_millis(200)).await;
            return Ok(());
        }
        let mut device = device;
        device.id = remote_id.clone();
        device.connection = self.mode_for(&conn).await;
        device.is_host = false;
        // Preserve the device's catch-up timestamp (0 on first join => last-24h digest).
        device.last_seen_timestamp = ws
            .devices
            .iter()
            .find(|d| d.id == remote_id)
            .map(|d| d.last_seen_timestamp)
            .unwrap_or(0);
        let first_time = !ws.devices.iter().any(|d| d.id == remote_id);
        self.inner.store.upsert_device(device.clone())?;
        let ws = self.inner.store.workspace()?;
        let capabilities = capabilities & LOCAL_CAPABILITIES;
        write_frame(&mut send, &Frame::Welcome { workspace: ws, capabilities }).await?;
        if first_time {
            let _ = self.inner.store.append_event(system_event(
                FeedKind::DeviceJoined,
                &self.endpoint_id(),
                format!("{} joined the workspace", device.name),
            ));
        }
        self.add_peer(remote_id, device, conn, send, recv, capabilities).await
    }

    async fn handle_frame(
        &self,
        frame: Frame,
        from: &str,
        conn: &Connection,
        incoming: &mut Incoming,
    ) -> Result<()> {
        match frame {
            Frame::Manifest { entries, feed_ids } => {
                let local = self.inner.store.manifest()?;
                let want = want_paths(&local, &entries);
                if !want.is_empty() {
                    self.send_to(from, Frame::Want { rel_paths: want }).await;
                }
                let theirs: HashSet<String> = feed_ids.into_iter().collect();
                let missing: VecDeque<_> = self.inner.store.read_feed(None, None)?.into_iter()
                    .filter(|ev| !theirs.contains(&ev.id)).collect();
                if !missing.is_empty() && let Some(peer) = self.inner.peers.lock().await.get(from) {
                    peer.enqueue(&peer.tx.frames, Frames::CatchUp(missing));
                }
            }
            Frame::Want { rel_paths } => {
                let peers = self.inner.peers.lock().await;
                let Some(peer) = peers.get(from) else { return Ok(()) };
                peer.wanted_files(rel_paths.into_iter().filter(|rel| {
                    rel != "workspace.json" && self.inner.store.is_synced_path(rel)
                }));
            }
            Frame::Chunk { rel_path, offset, data_b64 } => {
                incoming.chunk(&self.inner.store, rel_path, offset, &data_b64).await?;
            }
            Frame::ChunkEnd { rel_path, sha256 } => {
                match incoming.finish(&self.inner.store, &rel_path, &sha256).await {
                    Ok(tmp) => self.accept_file(rel_path, tmp, sha256, from).await?,
                    Err(e) => {
                        warn!("{e:#}");
                        self.send_to(from, Frame::Error { message: e.to_string() }).await;
                    }
                }
            }
            Frame::FeedAppend { event } => {
                let key = format!("feed:{}", event.id);
                self.inner.known.lock().await.insert(key, event.id.clone());
                if self.inner.store.append_event(event.clone())? {
                    if event.kind == FeedKind::ApprovalRequested {
                        if let Some(id) = &event.approval_id {
                            if let Ok(bytes) = self.inner.store.read_rel(&format!("approvals/{id}.json")) {
                                self.maybe_emit_approval(&bytes);
                            }
                        }
                    }
                    let _ = self.inner.events.send(NodeEvent::FeedAppended(event.clone()));
                    if self.inner.is_host {
                        self.broadcast(Frame::FeedAppend { event }, Some(from)).await;
                    }
                }
            }
            Frame::WorkspaceUpdate { workspace } => {
                // Host-authoritative fields only come from the host; device/agent lists merge.
                let remote_is_host = !self.inner.is_host;
                let local = self.inner.store.workspace()?;
                let merged = merge_workspace(local, workspace.clone(), remote_is_host);
                // If the merge equals what the peer sent, mark it known so the watcher does not
                // bounce an identical copy back; otherwise the watcher broadcasts the converged copy.
                if serde_json::to_value(&merged)? == serde_json::to_value(&workspace)? {
                    let bytes = serde_json::to_vec_pretty(&merged)?;
                    self.inner
                        .known
                        .lock()
                        .await
                        .insert("workspace.json".into(), sha256_hex(&bytes));
                }
                self.inner.store.update_workspace(|w| *w = merged)?;
            }
            Frame::Ping { ts } => self.send_to(from, Frame::Pong { ts }).await,
            Frame::Pong { ts } => {
                let rtt = (now_ms() - ts).max(0) as u32;
                let mode = self.mode_for(conn).await;
                let updated = {
                    let mut peers = self.inner.peers.lock().await;
                    peers.get_mut(from).map(|p| {
                        p.device.ping_ms = Some(rtt);
                        p.device.connection = mode;
                        p.device.clone()
                    })
                };
                if let Some(d) = updated {
                    // Only the host (the hub) records link quality in workspace.json: connection
                    // mode is relative to the observer.
                    if self.inner.is_host {
                        self.inner.store.update_workspace(|ws| {
                            if let Some(x) = ws.devices.iter_mut().find(|x| x.id == d.id) {
                                x.ping_ms = d.ping_ms;
                                x.connection = d.connection;
                            }
                        })?;
                    }
                    self.emit_peers().await;
                }
            }
            Frame::AttachmentRoute { request, target } if self.inner.is_host => {
                let peers = self.inner.peers.lock().await;
                if let Some(peer) = peers.get(from).filter(|p| p.conn.stable_id() == conn.stable_id()
                    && p.capabilities & CAP_ATTACHMENT_ROUTE != 0)
                {
                    let streaming = peers.get(&target).filter(|p| p.conn.close_reason().is_none())
                        .map(|p| p.capabilities & CAP_STREAMING_FILES != 0);
                    peer.frame(Frame::AttachmentRouteResult { request, streaming });
                }
            }
            Frame::AttachmentRouteResult { request, streaming } if !self.inner.is_host => {
                if self.inner.peers.lock().await.get(from).is_some_and(|p| p.conn.stable_id() == conn.stable_id()
                    && p.capabilities & CAP_ATTACHMENT_ROUTE != 0)
                {
                    let _ = self.inner.route_results.send((request, streaming));
                }
            }
            Frame::Error { message } => warn!("peer {from} reported: {message}"),
            Frame::Bye
            | Frame::AttachmentRoute { .. }
            | Frame::AttachmentRouteResult { .. }
            | Frame::Hello { .. }
            | Frame::Challenge { .. }
            | Frame::Auth { .. }
            | Frame::Welcome { .. }
            | Frame::Denied { .. } => {}
        }
        Ok(())
    }

    async fn accept_file(&self, path: String, tmp: tempfile::TempPath, sha: String, from: &str) -> Result<()> {
        let dest = self.inner.store.sync_file_path(&path, false)?;
        // Record before writing so the watcher event for this write is recognised as an echo.
        self.inner.known.lock().await.insert(path.clone(), sha);
        if let Err(e) = tmp.persist(&dest) {
            self.inner.known.lock().await.remove(&path);
            return Err(e.into());
        }
        let _ = self.inner.events.send(NodeEvent::FileSynced(path.clone()));
        if path.starts_with("approvals/") && path.ends_with(".json")
            && tokio::fs::metadata(&dest).await.is_ok_and(|m| m.len() <= 256 * 1024)
            && let Ok(bytes) = tokio::fs::read(&dest).await
        {
            self.maybe_emit_approval(&bytes);
        }
        if self.inner.is_host {
            self.broadcast_file(path, Some(from)).await;
        }
        Ok(())
    }

    async fn mode_for(&self, conn: &Connection) -> ConnectionMode {
        // Prefer an active direct path (LAN before WAN); fall back to relay only when no direct
        // path is in use. iroh may list the relay path as active alongside a hole-punched one.
        let mut best: Option<ConnectionMode> = None;
        if let Some(info) = self.inner.endpoint.remote_info(conn.remote_id()).await {
            for a in info.addrs() {
                if !matches!(a.usage(), iroh::endpoint::TransportAddrUsage::Active) {
                    continue;
                }
                let mode = match a.addr() {
                    TransportAddr::Ip(sa) => classify_addr(false, Some(sa.ip())),
                    TransportAddr::Relay(_) => classify_addr(true, None),
                    _ => continue,
                };
                best = Some(match (best, mode) {
                    (_, ConnectionMode::DirectLan) | (Some(ConnectionMode::DirectLan), _) => ConnectionMode::DirectLan,
                    (_, ConnectionMode::DirectP2pWan) | (Some(ConnectionMode::DirectP2pWan), _) => ConnectionMode::DirectP2pWan,
                    (_, m) => m,
                });
            }
        }
        best.unwrap_or(ConnectionMode::EncryptedRelay)
    }

    fn local_device(&self, is_host: bool) -> Device {
        Device {
            id: self.endpoint_id(),
            name: self.inner.opts.device_name.clone(),
            platform: self.inner.opts.platform,
            connection: ConnectionMode::Local,
            ping_ms: Some(0),
            last_seen_timestamp: 0,
            is_host,
        }
    }

    async fn emit_peers(&self) {
        let v = self.peers().await;
        let _ = self.inner.events.send(NodeEvent::PeersChanged(v));
    }
}

#[derive(Default)]
struct FileLane {
    paths: VecDeque<String>,
    active: Option<OutgoingFile>,
}

impl FileLane {
    async fn step<W: AsyncWrite + Unpin>(
        &mut self, send: &mut W, store: &Store, capabilities: u64,
        rx: &mut mpsc::Receiver<VecDeque<String>>,
    ) -> Result<bool> {
        if self.active.is_none() {
            if self.paths.is_empty() {
                self.paths = rx.try_recv().unwrap_or_default();
            }
            let Some(path) = self.paths.pop_front() else { return Ok(false) };
            match OutgoingFile::open(store, path, capabilities).await {
                Ok(file) => self.active = Some(file),
                Err(e) => {
                    debug!("file not sent: {e:#}");
                    return Ok(true);
                }
            }
        }
        let file = self.active.as_mut().expect("opened");
        let frame = match file.next_frame().await {
            Ok(frame) => frame,
            Err(e) if !file.started() => {
                debug!("file not sent: {e:#}");
                self.active = None;
                return Ok(true);
            }
            // Neither protocol version has an abort frame. Closing the stream
            // drops the receiver's partial before we can retry the same path.
            Err(e) => return Err(e),
        };
        let done = matches!(frame, Frame::ChunkEnd { .. });
        write_frame(send, &frame).await?;
        if done { self.active = None; }
        Ok(true)
    }
}

struct WriterRx {
    frames: mpsc::Receiver<Frames>,
    priority: mpsc::Receiver<VecDeque<String>>,
    bulk: mpsc::Receiver<VecDeque<String>>,
}

fn writer_channels() -> (PeerTx, WriterRx) {
    let (frames, rx_frames) = mpsc::channel(256);
    let (priority, rx_priority) = mpsc::channel(128);
    let (bulk, rx_bulk) = mpsc::channel(128);
    (PeerTx { frames, priority, bulk }, WriterRx { frames: rx_frames, priority: rx_priority, bulk: rx_bulk })
}

async fn write_outbound<W: AsyncWrite + Unpin>(
    send: &mut W, mut rx: WriterRx, store: &Store, capabilities: u64,
) -> Result<()> {
    let mut priority = FileLane::default();
    let mut bulk = FileLane::default();
    let mut ready_frame = None;
    let mut catch_up = VecDeque::new();
    loop {
        let mut worked = false;
        match ready_frame.take().or_else(|| rx.frames.try_recv().ok()) {
            Some(Frames::Frame(frame)) => {
                write_frame(send, &frame).await?;
                if matches!(*frame, Frame::Bye) { return Ok(()); }
                worked = true;
            }
            Some(Frames::CatchUp(missing)) => catch_up = missing,
            None => {}
        }
        if let Some(event) = catch_up.pop_front() {
            write_frame(send, &Frame::FeedAppend { event }).await?;
            worked = true;
        }
        // Fixed rounds let priority work overtake queued bulk chunks, without
        // letting a continuous stream of priority jobs starve the active bulk file.
        // Each path is always in the same lane and each lane has one active file.
        worked |= priority.step(send, store, capabilities, &mut rx.priority).await?;
        worked |= bulk.step(send, store, capabilities, &mut rx.bulk).await?;
        if !worked {
            tokio::select! {
                biased;
                Some(frame) = rx.frames.recv() => ready_frame = Some(frame),
                Some(paths) = rx.priority.recv() => priority.paths = paths,
                Some(paths) = rx.bulk.recv() => bulk.paths = paths,
                else => return Ok(()),
            }
        }
    }
}

fn spawn_writer(mut send: SendStream, rx: WriterRx, store: Arc<Store>, peer: &PeerLink) {
    let (capabilities, conn) = (peer.capabilities, peer.conn.clone());
    tokio::spawn(async move {
        match write_outbound(&mut send, rx, &store, capabilities).await {
            Ok(()) => { let _ = send.finish(); }
            Err(e) => {
                debug!("peer writer stopped: {e:#}");
                conn.close(0u32.into(), b"sync write failed");
            }
        }
    });
}

async fn dial_and_auth(endpoint: &Endpoint, ticket: &JoinTicket, me: &Device) -> Result<ClientSession> {
    let eid: EndpointId = ticket.endpoint_id.parse().context("parse host endpoint id")?;
    let mut addrs: Vec<TransportAddr> = Vec::new();
    if let Some(r) = &ticket.relay_url {
        let url: iroh::RelayUrl = r.parse().context("ticket relay url")?;
        addrs.push(TransportAddr::Relay(url));
    }
    for a in &ticket.direct_addrs {
        if let Ok(sa) = a.parse() {
            addrs.push(TransportAddr::Ip(sa));
        }
    }
    let addr = EndpointAddr::from_parts(eid, addrs);
    let conn = tokio::time::timeout(Duration::from_secs(45), async {
        loop {
            match endpoint.connect(addr.clone(), ALPN).await {
                // A newly started host may not have published its relay info yet.
                Err(err) if addr.addrs.is_empty() => {
                    debug!("addressless dial to {eid} failed, retrying: {err:#}");
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
                result => break result,
            }
        }
    })
    .await
    .context("timed out dialing host")?
    .context("connect to host")?;
    let (mut send, mut recv) = conn.open_bi().await.context("open stream")?;
    write_frame(
        &mut send,
        &Frame::Hello {
            workspace_id: if ticket.v == 2 { String::new() } else { ticket.workspace_id.clone() },
            device: me.clone(),
            nonce: random_nonce(),
            capabilities: LOCAL_CAPABILITIES,
        },
    )
    .await?;
    let host_nonce = match read_frame(&mut recv).await? {
        Frame::Challenge { nonce } => nonce,
        Frame::Denied { reason } => bail!("host denied: {reason}"),
        other => bail!("expected challenge, got {other:?}"),
    };
    let hmac = compute_auth_hmac(&ticket.token, &host_nonce, &endpoint.id().to_string())?;
    write_frame(&mut send, &Frame::Auth { hmac }).await?;
    match read_frame(&mut recv).await? {
        Frame::Welcome { workspace, capabilities } => {
            if !ticket.workspace_id.is_empty() && workspace.id != ticket.workspace_id {
                bail!("host returned a different workspace");
            }
            Ok(ClientSession { conn, send, recv, workspace, capabilities: capabilities & LOCAL_CAPABILITIES })
        }
        Frame::Denied { reason } => bail!("host denied: {reason}"),
        other => bail!("expected welcome, got {other:?}"),
    }
}

async fn build_endpoint(root: &Path, opts: &NodeOptions) -> Result<Endpoint> {
    let secret = load_or_create_secret(root)?;
    let builder = Endpoint::builder(presets::Minimal)
        .secret_key(secret)
        .alpns(vec![ALPN.to_vec()]);
    let builder = match &opts.relay {
        RelayChoice::Default => builder.relay_mode(RelayMode::Default),
        RelayChoice::Disabled => builder.relay_mode(RelayMode::Disabled),
        RelayChoice::Custom(url) => {
            let relay_url: iroh::RelayUrl = url.parse().context("relay url")?;
            builder.relay_mode(RelayMode::Custom(RelayMap::from_iter([relay_url])))
        }
        #[cfg(feature = "test-utils")]
        RelayChoice::TestRelay(map) => builder
            .relay_mode(RelayMode::Custom(map.clone()))
            .ca_tls_config(iroh::tls::CaTlsConfig::insecure_skip_verify()),
    };
    let builder = match &opts.relay {
        // The n0 publisher sends only relay URLs by default, not LAN IP addresses.
        RelayChoice::Default | RelayChoice::Custom(_) => builder
            .address_lookup(PkarrPublisher::n0_dns())
            .address_lookup(DnsAddressLookup::n0_dns())
            .address_lookup(PkarrResolver::n0_dns()),
        // Offline LAN uses mDNS with embedded address hints. Keep private test relays local.
        _ => builder,
    };
    builder.bind().await.context("bind iroh endpoint")
}

fn configured_relay_url(relay: &RelayChoice) -> Option<String> {
    match relay {
        RelayChoice::Custom(u) => Some(u.clone()),
        #[cfg(feature = "test-utils")]
        RelayChoice::TestRelay(map) => map.urls::<Vec<_>>().first().map(|u| u.to_string()),
        _ => None,
    }
}

fn want_paths(local: &[ManifestEntry], remote: &[ManifestEntry]) -> Vec<String> {
    let map: HashMap<&str, &ManifestEntry> = local.iter().map(|e| (e.rel_path.as_str(), e)).collect();
    let mut want = Vec::new();
    for r in remote {
        if r.rel_path == "workspace.json" {
            continue; // merged via Welcome / WorkspaceUpdate, never copied
        }
        match map.get(r.rel_path.as_str()) {
            None => want.push(r.rel_path.clone()),
            Some(l) if l.sha256 != r.sha256 && r.mtime_ms > l.mtime_ms => want.push(r.rel_path.clone()),
            _ => {}
        }
    }
    want
}

fn system_event(kind: FeedKind, device_id: &str, text: String) -> FeedEvent {
    FeedEvent {
        id: uuid::Uuid::now_v7().to_string(),
        ts: now_ms(),
        kind,
        author: "sentfinder".into(),
        device_id: device_id.to_string(),
        text,
        mentions: vec![],
        to_agents: vec![],
        attachments: vec![],
        task_id: None,
        approval_id: None,
        pipeline_run_id: None,
        report_path: None,
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub(crate) fn load_or_create_secret(root: &Path) -> Result<SecretKey> {
    let path: PathBuf = root.join(".sentfinder/local/device.key");
    if let Ok(bytes) = std::fs::read(&path) {
        if bytes.len() == 32 {
            let mut arr = [0u8; 32];
            arr.copy_from_slice(&bytes);
            return Ok(SecretKey::from_bytes(&arr));
        }
    }
    let key = SecretKey::generate();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&path, key.to_bytes())?;
    Ok(key)
}

/// This device's stable id (iroh EndpointId) for the workspace at `root`, creating the device
/// key on first use. Lets offline tools (CLI, MCP server) attribute events to this device.
pub fn local_device_id(root: &Path) -> Result<String> {
    Ok(load_or_create_secret(root)?.public().to_string())
}

/// Sign `msg` with this workspace folder's device key. Returns `(device_id, signature_hex)`;
/// `device_id` is the iroh EndpointId (ed25519 public key) other devices verify against.
pub fn sign_with_device_key(root: &Path, msg: &[u8]) -> Result<(String, String)> {
    let key = load_or_create_secret(root)?;
    Ok((key.public().to_string(), hex::encode(key.sign(msg).to_bytes())))
}

/// Check an ed25519 signature made by [`sign_with_device_key`]: `device_id` is the signer's
/// EndpointId string. Any malformed input simply returns `false`.
pub fn verify_device_sig(device_id: &str, msg: &[u8], sig_hex: &str) -> bool {
    let Ok(public) = device_id.trim().parse::<EndpointId>() else { return false };
    let Ok(bytes) = hex::decode(sig_hex.trim()) else { return false };
    let Ok(sig) = iroh::Signature::try_from(bytes.as_slice()) else { return false };
    public.verify(msg, &sig).is_ok()
}

pub async fn resolve_lan_code(code: &str, timeout: Duration) -> Result<JoinTicket> {
    crate::mdns::resolve_lan_code(code, timeout).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(p: &str, sha: &str, m: i64) -> ManifestEntry {
        ManifestEntry { rel_path: p.into(), sha256: sha.into(), size: 1, mtime_ms: m }
    }

    #[test]
    fn device_signatures_roundtrip_and_reject_tampering() {
        let dir = std::env::temp_dir().join(format!("sf-sig-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (id, sig) = sign_with_device_key(&dir, b"hello").unwrap();
        assert_eq!(id, local_device_id(&dir).unwrap());
        assert!(verify_device_sig(&id, b"hello", &sig));
        assert!(!verify_device_sig(&id, b"hellO", &sig));
        let mut bad = sig.clone();
        bad.replace_range(0..2, if &sig[0..2] == "00" { "01" } else { "00" });
        assert!(!verify_device_sig(&id, b"hello", &bad));
        assert!(!verify_device_sig("not-a-key", b"hello", &sig));
        assert!(!verify_device_sig(&id, b"hello", "zz"));
        let other = std::env::temp_dir().join(format!("sf-sig2-{}", std::process::id()));
        std::fs::create_dir_all(&other).unwrap();
        let (other_id, _) = sign_with_device_key(&other, b"x").unwrap();
        assert!(!verify_device_sig(&other_id, b"hello", &sig));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&other);
    }

    #[test]
    fn want_paths_missing_and_newer_only() {
        let local = vec![e("a", "1", 10), e("b", "2", 50), e("c", "3", 10)];
        let remote = vec![
            e("a", "1", 99),
            e("b", "x", 20),
            e("c", "y", 30),
            e("d", "z", 1),
            e("workspace.json", "w", 99),
        ];
        assert_eq!(want_paths(&local, &remote), vec!["c".to_string(), "d".to_string()]);
    }

    fn test_workspace(root: &Path) -> Result<Arc<Store>> {
        Ok(Arc::new(Store::init(
            root,
            "Short-code test workspace",
            test_device("host"),
        )?))
    }

    fn test_device(name: &str) -> Device {
        Device {
            id: String::new(),
            name: name.into(),
            platform: Platform::Unknown,
            connection: ConnectionMode::Local,
            ping_ms: None,
            last_seen_timestamp: 0,
            is_host: false,
        }
    }

    fn test_options(name: &str, relay: RelayChoice) -> NodeOptions {
        NodeOptions {
            device_name: name.into(),
            platform: Platform::Unknown,
            relay,
            enable_mdns: false,
        }
    }

    #[tokio::test]
    async fn priority_frames_and_files_overtake_active_bulk_without_overlapping_its_path() -> Result<()> {
        use crate::frame::MAX_CHUNK_RAW;

        let dir = tempfile::tempdir()?;
        let store = test_workspace(dir.path())?;
        let (bulk, control, clipboard) = ("attachments/bulk.bin", "control/bot/a.json", "clipboard/device/a.json");
        let num_chunks = 12;
        std::fs::write(store.sync_file_path(bulk, true)?, vec![0; MAX_CHUNK_RAW * num_chunks])?;
        std::fs::write(store.sync_file_path(control, true)?, b"control fixture")?;
        std::fs::write(store.sync_file_path(clipboard, true)?, b"clipboard fixture")?;
        // One-frame-at-a-time backpressure; we enqueue urgent work only after
        // the raw receiver sees the first bulk chunk. No sleeps or timing race.
        let (mut writer, mut reader) = tokio::io::duplex(1024);
        let (tx, rx) = writer_channels();
        tx.bulk.try_send(VecDeque::from([bulk.into(), bulk.into()]))?;
        let task = tokio::spawn(async move { write_outbound(&mut writer, rx, &store, 0).await });
        tokio::time::timeout(Duration::from_secs(10), async {
            assert!(matches!(read_frame(&mut reader).await?, Frame::Chunk { rel_path, offset: 0, .. } if rel_path == bulk));
            let event = system_event(FeedKind::System, "test", "live feed fixture".into());
            assert!(tx.frames.try_send(Frame::FeedAppend { event }.into()).is_ok());
            for ts in 0..40 {
                assert!(tx.frames.try_send(Frame::Ping { ts }.into()).is_ok());
            }
            tx.priority.try_send(VecDeque::from([control.into(), clipboard.into()]))?;
            drop(tx);
            let (mut offset, mut ends, mut pings) = (MAX_CHUNK_RAW as u64, 0, 0);
            let mut urgent_finished = HashSet::new();
            let mut feed_seen = false;
            while ends < 2 {
                match read_frame(&mut reader).await? {
                    Frame::Ping { .. } => pings += 1,
                    Frame::FeedAppend { .. } => feed_seen = true,
                    Frame::Chunk { rel_path, offset: actual, .. } if rel_path == bulk => {
                        assert_eq!(actual, offset, "bulk path was interleaved with its duplicate");
                        offset += MAX_CHUNK_RAW as u64;
                    }
                    Frame::Chunk { rel_path, offset: 0, .. } if rel_path == control || rel_path == clipboard => {}
                    Frame::ChunkEnd { rel_path, .. } if rel_path == bulk => {
                        assert_eq!(offset, (num_chunks * MAX_CHUNK_RAW) as u64);
                        assert!(pings > 0 && pings < 40, "only one lane made progress");
                        assert!(feed_seen, "feed held until bulk finished");
                        assert!(urgent_finished.contains(control) && urgent_finished.contains(clipboard));
                        ends += 1;
                        offset = 0;
                    }
                    Frame::ChunkEnd { rel_path, .. } => { urgent_finished.insert(rel_path); }
                    other => bail!("unexpected fixture frame {other:?}"),
                }
            }
            Ok::<_, anyhow::Error>(())
        }).await??;
        task.await??;
        Ok(())
    }

    #[tokio::test]
    async fn missing_hello_capability_caps_host_live_and_explicit_want() -> Result<()> {
        tokio::time::timeout(Duration::from_secs(30), async {
            let dir = tempfile::tempdir()?;
            let store = test_workspace(dir.path())?;
            let host = Node::host(store.clone(), test_options("host", RelayChoice::Disabled)).await?;
            let large = "attachments/large.bin";
            let small = "attachments/small.bin";
            let live = "control/bot/sentinel.json";
            std::fs::File::create(store.sync_file_path(large, true)?)?.set_len(transfer::LEGACY_FILE_MAX_BYTES + 1)?;
            std::fs::write(store.sync_file_path(small, true)?, b"safe")?;
            let client = Endpoint::builder(presets::Minimal).relay_mode(RelayMode::Disabled).bind().await?;
            let conn = client.connect(host.inner.endpoint.addr(), ALPN).await?;
            let (mut send, mut recv) = conn.open_bi().await?;
            write_frame(&mut send, &Frame::Hello {
                workspace_id: store.workspace()?.id, device: test_device("v0.3 fixture"),
                nonce: "fixture".into(), capabilities: 0,
            }).await?;
            let Frame::Challenge { nonce } = read_frame(&mut recv).await? else { bail!("expected challenge") };
            let hmac = compute_auth_hmac(&store.workspace()?.auth_token, &nonce, &client.id().to_string())?;
            write_frame(&mut send, &Frame::Auth { hmac }).await?;
            assert!(matches!(read_frame(&mut recv).await?, Frame::Welcome { capabilities: 0, .. }));
            let Frame::Manifest { entries, .. } = read_frame(&mut recv).await? else { bail!("expected manifest") };
            assert!(entries.iter().any(|e| e.rel_path == small));
            assert!(entries.iter().all(|e| e.rel_path != large));
            write_frame(&mut send, &Frame::Want { rel_paths: vec![large.into(), small.into()] }).await?;
            loop {
                match read_frame(&mut recv).await? {
                    Frame::Chunk { rel_path, .. } => assert_eq!(rel_path, small),
                    Frame::ChunkEnd { rel_path, .. } => { assert_eq!(rel_path, small); break; }
                    _ => {}
                }
            }
            assert_eq!(host.inner.peers.lock().await[&client.id().to_string()].capabilities, 0);
            let capable_dir = tempfile::tempdir()?;
            let (capable, source) = Node::join(&host.ticket().await?, capable_dir.path(), test_options("capable guest", RelayChoice::Disabled)).await?;
            let oversize = transfer::LEGACY_FILE_MAX_BYTES + 1;
            assert!(host.preflight_attachment_route(&capable.endpoint_id(), oversize).await.is_ok());
            assert!(capable.preflight_attachment_route(&host.endpoint_id(), oversize).await.is_ok());
            assert!(capable.preflight_attachment_route(&client.id().to_string(), oversize).await.unwrap_err().to_string().contains("legacy"));
            let offline = SecretKey::generate().public().to_string();
            assert!(capable.preflight_attachment_route(&offline, oversize).await.unwrap_err().to_string().contains("offline"));
            assert!(capable.preflight_attachment_route(&offline, transfer::LEGACY_FILE_MAX_BYTES).await.is_ok());
            host.broadcast_file(large.into(), None).await;
            std::fs::write(store.sync_file_path(live, true)?, b"urgent")?;
            host.push_paths(vec![live.into()]).await?;
            loop {
                match read_frame(&mut recv).await? {
                    Frame::Chunk { rel_path, .. } => assert_ne!(rel_path, large),
                    Frame::ChunkEnd { rel_path, .. } if rel_path == live => break,
                    _ => {}
                }
            }

            let receiver_dir = tempfile::tempdir()?;
            let (receiver, receiver_store) = Node::join(&host.ticket().await?, receiver_dir.path(), test_options("capable target", RelayChoice::Disabled)).await?;
            assert!(capable.preflight_attachment_route(&receiver.endpoint_id(), oversize).await.is_ok());
            let mut received = receiver.subscribe();
            let (relayed, canary) = ("attachments/relayed.bin", "attachments/after-relay.bin");
            std::fs::File::create(source.sync_file_path(relayed, true)?)?.set_len(oversize)?;
            capable.push_paths(vec![relayed.into()]).await?;
            loop {
                if matches!(received.recv().await?, NodeEvent::FileSynced(path) if path == relayed) {
                    assert_eq!(std::fs::metadata(receiver_store.sync_file_path(relayed, false)?)?.len(), oversize);
                    break;
                }
            }
            // Queue this through the same lane only after the host forwarded the
            // oversized file. It marks the end of the legacy receiver's check.
            std::fs::write(source.sync_file_path(canary, true)?, b"after relayed file")?;
            capable.push_paths(vec![canary.into()]).await?;
            loop {
                match read_frame(&mut recv).await? {
                    Frame::Chunk { rel_path, .. } => assert_ne!(rel_path, relayed),
                    Frame::ChunkEnd { rel_path, .. } if rel_path == canary => break,
                    _ => {}
                }
            }
            receiver.shutdown().await;
            client.close().await;
            capable.shutdown().await;
            host.shutdown().await;
            Ok::<_, anyhow::Error>(())
        }).await?
    }

    #[tokio::test]
    async fn missing_welcome_capability_caps_outgoing_upload_to_old_host() -> Result<()> {
        tokio::time::timeout(Duration::from_secs(15), async {
            let dir = tempfile::tempdir()?;
            let store = test_workspace(dir.path())?;
            let workspace = store.workspace()?;
            let host = Endpoint::builder(presets::Minimal).alpns(vec![ALPN.to_vec()])
                .relay_mode(RelayMode::Disabled).bind().await?;
            let addr = host.addr();
            let ticket = JoinTicket {
                v: 1,
                workspace_id: workspace.id.clone(),
                workspace_name: workspace.name.clone(),
                endpoint_id: host.id().to_string(),
                direct_addrs: addr.addrs.iter().filter_map(|a| match a {
                    TransportAddr::Ip(a) => Some(a.to_string()), _ => None,
                }).collect(),
                relay_url: None,
                token: workspace.auth_token.clone(),
            };
            let client = Endpoint::builder(presets::Minimal).relay_mode(RelayMode::Disabled).bind().await?;
            let legacy_host = async {
                let conn = host.accept().await.context("host closed")?.await?;
                let (mut send, mut recv) = conn.accept_bi().await?;
                assert!(matches!(read_frame(&mut recv).await?, Frame::Hello { capabilities: LOCAL_CAPABILITIES, .. }));
                let nonce = random_nonce();
                write_frame(&mut send, &Frame::Challenge { nonce: nonce.clone() }).await?;
                let Frame::Auth { hmac } = read_frame(&mut recv).await? else { bail!("expected auth") };
                verify_auth_hmac(&workspace.auth_token, &nonce, &conn.remote_id().to_string(), &hmac)?;
                write_frame(&mut send, &Frame::Welcome { workspace, capabilities: 0 }).await?;
                Ok::<_, anyhow::Error>((conn, send, recv))
            };
            let me = test_device("new guest");
            let (session, (_legacy_conn, _legacy_send, mut legacy_recv)) = tokio::try_join!(
                dial_and_auth(&client, &ticket, &me), legacy_host,
            )?;
            assert_eq!(session.capabilities, 0);
            let large = "attachments/large.bin";
            let small = "attachments/small.bin";
            std::fs::File::create(store.sync_file_path(large, true)?)?.set_len(transfer::LEGACY_FILE_MAX_BYTES + 1)?;
            std::fs::write(store.sync_file_path(small, true)?, b"safe")?;
            let node = Node::from_parts(store, client.clone(), false, test_options("new guest", RelayChoice::Disabled));
            node.attach_client_session(session, &ticket).await?;
            assert!(matches!(read_frame(&mut legacy_recv).await?, Frame::Manifest { .. }));
            assert!(node.preflight_attachment_route(&ticket.endpoint_id, transfer::LEGACY_FILE_MAX_BYTES + 1)
                .await.unwrap_err().to_string().contains("legacy"));
            node.push_paths(vec![large.into(), small.into()]).await?;
            loop {
                match read_frame(&mut legacy_recv).await? {
                    Frame::Chunk { rel_path, .. } => assert_eq!(rel_path, small),
                    Frame::ChunkEnd { rel_path, .. } => { assert_eq!(rel_path, small); break; }
                    _ => {}
                }
            }
            node.shutdown().await;
            host.close().await;
            Ok::<_, anyhow::Error>(())
        }).await?
    }

    #[tokio::test]
    async fn short_code_authenticates_over_endpoint_lookup() -> Result<()> {
        use iroh::address_lookup::memory::MemoryLookup;

        let dir = tempfile::tempdir()?;
        let store = test_workspace(dir.path())?;
        let host = Node::host(store.clone(), test_options("host", RelayChoice::Disabled)).await?;
        let short = JoinTicket::decode(&host.ticket().await?.encode()?)?;
        assert!(short.direct_addrs.is_empty() && short.relay_url.is_none());
        assert!(short.workspace_id.is_empty());
        // Substitute only the address lookup service, not transport or auth. The dial path
        // receives no address hints, as it would when using real public discovery.
        let lookup = MemoryLookup::from_endpoint_info([host.inner.endpoint.addr()]);
        let client = Endpoint::builder(presets::Minimal)
            .relay_mode(RelayMode::Disabled)
            .address_lookup(lookup)
            .bind()
            .await?;
        let me = test_device("client");
        let mut wrong = short.clone();
        wrong.token.replace_range(..1, if wrong.token.starts_with('0') { "1" } else { "0" });
        let denied = dial_and_auth(&client, &wrong, &me)
            .await
            .err()
            .context("accepted wrong token")?;
        assert!(denied.to_string().contains("bad hmac"), "{denied:#}");
        let session = dial_and_auth(&client, &short, &me).await?;
        assert_eq!(session.workspace.id, store.workspace()?.id);
        assert_eq!(session.workspace.name, store.workspace()?.name);
        assert_eq!(session.capabilities, LOCAL_CAPABILITIES);
        drop(session);
        client.close().await;
        host.shutdown().await;
        Ok(())
    }

    #[tokio::test]
    #[ignore = "requires public iroh relay and n0 address lookup"]
    async fn short_code_joins_via_public_discovery() -> Result<()> {
        let host_dir = tempfile::tempdir()?;
        let client_dir = tempfile::tempdir()?;
        let store = test_workspace(host_dir.path())?;
        let host = Node::host(store.clone(), test_options("host", RelayChoice::Default)).await?;
        let code = host.ticket().await?.encode()?;
        assert_eq!(code.len(), 64);
        let ticket = JoinTicket::decode(&code)?;
        assert!(ticket.direct_addrs.is_empty() && ticket.relay_url.is_none());
        let (client, joined) = Node::join(
            &ticket,
            client_dir.path(),
            test_options("client", RelayChoice::Default),
        )
        .await?;
        let expected = store.workspace()?;
        let actual = joined.workspace()?;
        assert_eq!(actual.id, expected.id);
        assert_eq!(actual.name, expected.name);
        assert_eq!(
            Node::saved_ticket(client_dir.path())
                .context("missing saved code")?
                .encode()?,
            code
        );
        client.shutdown().await;
        host.shutdown().await;
        Ok(())
    }

    #[tokio::test]
    async fn secret_key_is_persisted() {
        let d = tempfile::tempdir().unwrap();
        let a = load_or_create_secret(d.path()).unwrap();
        let b = load_or_create_secret(d.path()).unwrap();
        assert_eq!(a.public(), b.public());
    }
}
