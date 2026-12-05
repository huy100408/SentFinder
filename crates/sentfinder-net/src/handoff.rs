//! Device handoff envelopes. Files are workspace attachments; clipboard payloads are end-to-end
//! encrypted, so neither the host relay nor other members can read a clipboard intended for a peer.
use crate::{local_device_id, node::load_or_create_secret, verify_device_sig};
use anyhow::{Context, Result, bail};
use base64::{Engine, engine::general_purpose::STANDARD};
use curve25519_dalek::{edwards::CompressedEdwardsY, montgomery::MontgomeryPoint};
use iroh::{EndpointId, SecretKey};
use ring::{aead, hkdf, rand::{SecureRandom, SystemRandom}};
use sentfinder_core::{FeedEvent, Store, atomic_write, drop::{self, DropManifest, DropProgress, DropSettings, CLIPBOARD_MAX_AGE_MS, CLIPBOARD_MAX_BYTES}};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha512};
use std::{collections::HashMap, fs};
use uuid::Uuid;

const KEY_CONTEXT: &[u8] = b"sentfinder-clipboard-handoff-v1";
const MAX_PAYLOAD: usize = (CLIPBOARD_MAX_BYTES - 1024) / 4 * 3;
const PURGE_AGE_MS: i64 = 15 * 60_000;

pub fn valid_device_id(id: &str) -> bool {
    id.parse::<EndpointId>().is_ok_and(|k| k.to_string() == id)
}

pub fn send_files(store: &Store, agent: &str, paths: &[String], confirmed: bool,
    progress: &mut dyn FnMut(DropProgress)) -> Result<(FeedEvent, DropManifest)> {
    let key = load_or_create_secret(store.root())?;
    drop::send_files(store, "user", &key.public().to_string(), agent, paths, confirmed,
        |bytes| Ok(hex::encode(key.sign(bytes).to_bytes())), progress)
}

/// Send an addressed desktop drop using the current workspace connection, if it has one.
pub async fn send_files_on_route(
    store: std::sync::Arc<Store>, node: Option<crate::Node>, agent: String,
    paths: Vec<String>, confirmed: bool, mut progress: impl FnMut(DropProgress) + Send + 'static,
) -> Result<(FeedEvent, DropManifest)> {
    let rt = tokio::runtime::Handle::current();
    tokio::task::spawn_blocking(move || {
        let key = load_or_create_secret(store.root())?;
        let own = key.public().to_string();
        drop::send_files_checked(&store, "user", &own, &agent, &paths, confirmed,
            |bytes| Ok(hex::encode(key.sign(bytes).to_bytes())), &mut progress, |target, max_file_size| {
                if max_file_size <= crate::transfer::LEGACY_FILE_MAX_BYTES || target == Some(own.as_str()) {
                    return Ok(());
                }
                let target = target.context("Files larger than 16 MiB need an agent assigned to a device.")?;
                let node = node.context("Files larger than 16 MiB need an active SentFinder app sync connection. Start sync in the app or send smaller files.")?;
                rt.block_on(node.preflight_attachment_route(target, max_file_size))
            })
    }).await?
}

#[cfg(test)]
#[tokio::test]
async fn offline_oversized_drop_does_not_publish_any_payload_or_notice() -> Result<()> {
    use sentfinder_core::{ConnectionMode, Device, Platform};
    let dir = tempfile::tempdir()?;
    let remote_dir = tempfile::tempdir()?;
    let device = |root: &std::path::Path| -> Result<Device> {
        Ok(Device { id: local_device_id(root)?, name: "test device".into(), platform: Platform::Unknown,
            connection: ConnectionMode::Local, ping_ms: None, last_seen_timestamp: 0, is_host: false })
    };
    let store = std::sync::Arc::new(Store::init(dir.path(), "Test room", device(dir.path())?)?);
    let remote = device(remote_dir.path())?;
    store.upsert_device(remote.clone())?;
    store.ensure_agent("reviewer", None, Some(remote.id))?;
    let folder = dir.path().join("sample");
    std::fs::create_dir(&folder)?;
    // ZIP headers alone push this prepared payload over the old peer limit.
    std::fs::File::create(folder.join("data.bin"))?.set_len(crate::transfer::LEGACY_FILE_MAX_BYTES)?;
    let sent = send_files_on_route(store.clone(), None, "reviewer".into(),
        vec![folder.to_string_lossy().into_owned()], true, |_| {}).await;
    assert!(sent.unwrap_err().to_string().contains("16 MiB"));
    assert!(store.read_feed(None, None)?.is_empty());
    assert!(store.manifest()?.iter().all(|p| !p.rel_path.starts_with("attachments/") && !p.rel_path.starts_with("drops/")));
    let small = dir.path().join("small.txt");
    std::fs::write(&small, b"Small attachments can sync later.")?;
    let (notice, drop) = send_files_on_route(store.clone(), None, "reviewer".into(),
        vec![small.to_string_lossy().into_owned()], false, |_| {}).await?;
    assert_eq!(notice.attachments.len(), 1);
    assert_eq!(drop.files[0].name, "small.txt");
    assert_eq!(store.read_feed(None, None)?.len(), 1);
    Ok(())
}

pub fn deliver_files(store: &Store, settings: &DropSettings, now: i64) -> Result<Vec<drop::Delivery>> {
    drop::deliver_pending(store, &local_device_id(store.root())?, settings, now, verify_device_sig)
}

#[derive(Debug, PartialEq)]
pub enum Clipboard {
    Text(String),
    Png(Vec<u8>),
}

#[derive(Debug, Deserialize, Serialize)]
struct Envelope {
    id: Uuid,
    workspace_id: String,
    from: String,
    to: String,
    created_ms: i64,
    ephemeral: [u8; 32],
    ciphertext: String,
    sig: String,
}

impl Envelope {
    fn header(&self) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(&("sentfinder-clipboard-v1", self.id, &self.workspace_id, &self.from, &self.to,
            self.created_ms, &self.ephemeral))?)
    }

    fn signed(&self, header: &[u8]) -> Vec<u8> {
        // Header is a canonical JSON tuple. The ciphertext encoding cannot contain a newline.
        let mut bytes = Vec::with_capacity(header.len() + 1 + self.ciphertext.len());
        bytes.extend_from_slice(header);
        bytes.push(b'\n');
        bytes.extend_from_slice(self.ciphertext.as_bytes());
        bytes
    }
}

fn cipher(shared: [u8; 32], header: &[u8]) -> Result<aead::LessSafeKey> {
    if shared == [0; 32] { bail!("invalid clipboard public key"); }
    let salt = hkdf::Salt::new(hkdf::HKDF_SHA256, KEY_CONTEXT);
    let context = [header];
    let prk = salt.extract(&shared);
    let key = prk.expand(&context, &aead::CHACHA20_POLY1305)
        .map_err(|_| anyhow::anyhow!("clipboard key derivation failed"))?;
    Ok(aead::LessSafeKey::new(key.try_into().map_err(|_| anyhow::anyhow!("invalid clipboard key"))?))
}

fn nonce() -> aead::Nonce {
    // The ephemeral X25519 secret is generated anew for each envelope, and HKDF also binds its UUID.
    aead::Nonce::assume_unique_for_key([0; 12])
}

fn seal(key: &SecretKey, workspace_id: String, target: EndpointId, value: Clipboard, now: i64) -> Result<Envelope> {
    let (kind, mut bytes) = match value { Clipboard::Text(t) => (1, t.into_bytes()), Clipboard::Png(p) => (2, p) };
    if bytes.is_empty() { bail!("the clipboard is empty"); }
    if bytes.len() >= MAX_PAYLOAD { bail!("clipboard exceeds the 10 MB envelope limit"); }
    bytes.insert(0, kind);
    let point = CompressedEdwardsY(*target.as_bytes()).decompress().context("invalid recipient key")?;
    if point.is_small_order() || !point.is_torsion_free() { bail!("invalid recipient key"); }
    let mut secret = [0; 32];
    SystemRandom::new().fill(&mut secret).map_err(|_| anyhow::anyhow!("secure random unavailable"))?;
    let mut e = Envelope { id: Uuid::now_v7(), workspace_id, from: key.public().to_string(), to: target.to_string(),
        created_ms: now, ephemeral: MontgomeryPoint::mul_base_clamped(secret).to_bytes(), ciphertext: String::new(), sig: String::new() };
    let header = e.header()?;
    let shared = point.to_montgomery().mul_clamped(secret).to_bytes();
    cipher(shared, &header)?.seal_in_place_append_tag(nonce(), aead::Aad::from(&header), &mut bytes)
        .map_err(|_| anyhow::anyhow!("clipboard encryption failed"))?;
    e.ciphertext = STANDARD.encode(bytes);
    e.sig = hex::encode(key.sign(&e.signed(&header)).to_bytes());
    Ok(e)
}

fn open(key: &SecretKey, e: &Envelope) -> Result<Clipboard> {
    let header = e.header()?;
    if !valid_device_id(&e.from) || e.sig.len() != 128 || !verify_device_sig(&e.from, &e.signed(&header), &e.sig) {
        bail!("invalid clipboard signature");
    }
    let expanded = Sha512::digest(key.to_bytes());
    let scalar = expanded[..32].try_into().expect("SHA-512 prefix");
    let shared = MontgomeryPoint(e.ephemeral).mul_clamped(scalar).to_bytes();
    let mut ciphertext = STANDARD.decode(&e.ciphertext)?;
    let plain = cipher(shared, &header)?.open_in_place(nonce(), aead::Aad::from(&header), &mut ciphertext)
        .map_err(|_| anyhow::anyhow!("clipboard decryption failed"))?;
    match plain.split_first() {
        Some((1, b)) if !b.is_empty() && b.len() < MAX_PAYLOAD => Ok(Clipboard::Text(std::str::from_utf8(b)?.to_owned())),
        Some((2, b)) if b.starts_with(b"\x89PNG\r\n\x1a\n") && b.len() < MAX_PAYLOAD => Ok(Clipboard::Png(b.to_vec())),
        _ => bail!("invalid clipboard content"),
    }
}

pub fn send_clipboard(store: &Store, to: &str, value: Clipboard, now: i64) -> Result<()> {
    let key = load_or_create_secret(store.root())?;
    let ws = store.workspace()?;
    if !valid_device_id(to) || !ws.devices.iter().any(|d| d.id == to) || key.public().to_string() == to {
        bail!("pick another registered device and verify its key");
    }
    let e = seal(&key, ws.id, to.parse()?, value, now)?;
    let json = serde_json::to_vec(&e)?;
    if json.len() > CLIPBOARD_MAX_BYTES { bail!("clipboard exceeds the 10 MB envelope limit"); }
    let path = store.sync_file_path(&format!("clipboard/{}/{}.json", e.to, e.id), true)?;
    let mut tmp = tempfile::Builder::new().suffix(".tmp").tempfile_in(path.parent().expect("checked parent"))?;
    use std::io::Write;
    tmp.write_all(&json)?;
    tmp.as_file().sync_all()?;
    tmp.persist_noclobber(path)?;
    Ok(())
}

/// Consume a handoff at most once, even if an old host resends it. Scope this to one receiving
/// process per workspace (the desktop app is single-instance). Never log payload contents.
pub fn receive_clipboard(store: &Store, settings: &DropSettings, now: i64) -> Result<Option<(String, Clipboard)>> {
    if !settings.accept_clipboard || settings.accept_from.as_ref().is_none_or(Vec::is_empty) { return Ok(None); }
    let key = load_or_create_secret(store.root())?;
    let to = key.public().to_string();
    let ws = store.workspace()?;
    let Ok(dir) = store.sync_file_path(&format!("clipboard/{to}/placeholder"), false) else { return Ok(None) };
    let files = fs::read_dir(dir.parent().expect("checked parent"))?;
    let replay_path = store.sf_dir().join("local/clipboard_seen.json");
    let mut seen: HashMap<Uuid, i64> = match fs::symlink_metadata(&replay_path) {
        Ok(_) => serde_json::from_slice(&drop::read_bounded(&replay_path, 128 * 1024)?)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => HashMap::new(),
        Err(e) => return Err(e.into()),
    };
    seen.retain(|_, ts| now.saturating_sub(*ts) <= CLIPBOARD_MAX_AGE_MS);
    if seen.len() >= 1024 { bail!("clipboard receive rate limit exceeded"); }
    for entry in files.take(64).flatten() {
        let name = entry.file_name();
        let Some(filename) = name.to_str().and_then(|s| s.strip_suffix(".json")) else { continue };
        let Ok(id) = Uuid::parse_str(filename) else { continue };
        if id.to_string() != filename { continue; }
        let p = entry.path();
        let item = drop::read_bounded(&p, CLIPBOARD_MAX_BYTES).ok().and_then(|b| serde_json::from_slice::<Envelope>(&b).ok());
        let Some(e) = item.filter(|e| e.id == id && e.workspace_id == ws.id && e.to == to && e.from != to
            && e.created_ms.abs_diff(now) <= CLIPBOARD_MAX_AGE_MS as u64 && !seen.contains_key(&id) && settings.trusts(&e.from)) else {
            let _ = fs::remove_file(p);
            continue;
        };
        let Ok(clip) = open(&key, &e) else { let _ = fs::remove_file(p); continue };
        // Mark before handing off to the OS; a crash/OS clipboard error won't result in replay.
        seen.insert(id, e.created_ms);
        atomic_write(&replay_path, &serde_json::to_vec(&seen)?)?;
        let _ = fs::remove_file(p);
        return Ok(Some((e.from, clip)));
    }
    Ok(None)
}

/// Sync has no tombstone protocol. Each updated peer removes old ciphertext locally using mtime,
/// even for malformed envelopes and recipients this peer does not trust.
pub fn purge_clipboard(store: &Store, now: std::time::SystemTime) {
    let Ok(p) = store.sync_file_path("clipboard/placeholder", false) else { return };
    let Some(root) = p.parent() else { return };
    let Ok(dirs) = fs::read_dir(root) else { return };
    for d in dirs.flatten() {
        let name = d.file_name();
        let Some(id) = name.to_str().filter(|s| valid_device_id(s)) else { continue };
        let Ok(base) = store.sync_file_path(&format!("clipboard/{id}/placeholder"), false) else { continue };
        let Ok(files) = fs::read_dir(base.parent().expect("checked parent")) else { continue };
        for file in files.flatten() {
            if file.path().extension().is_some_and(|x| x == "json") && file.metadata().ok().and_then(|m| m.modified().ok())
                .and_then(|m| now.duration_since(m).ok()).is_some_and(|age| age.as_millis() > PURGE_AGE_MS as u128)
            { let _ = fs::remove_file(file.path()); }
        }
    }
}
