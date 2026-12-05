//! File drop + shared clipboard (v0.4.0 §5).
//!
//! * **Drop**: a file (or a folder, zipped) is streamed into `.sentfinder/attachments/` without
//!   holding it in memory, described by a synced `drops/<id>.json` manifest (original name, size,
//!   sha-256, target agent) and announced by a normal feed message addressed to the agent. The
//!   device that runs the agent's autopilot copies the file to `<workspace>/inbox/<agent>/<name>`
//!   ([`deliver_pending`]).
//! Clipboard envelopes are authenticated and encrypted by sentfinder-net.
//!
//! Everything here is plain `std` I/O so it can be tested without the app.

use crate::model::{FeedEvent, FeedKind};
use crate::store::Store;
use crate::util::{atomic_write, checked_parent, is_link, now_ms, portable_component};
use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;
use std::sync::{Mutex, OnceLock};
use std::time::UNIX_EPOCH;

/// Above this a drop asks for confirmation (500 MB).
pub const WARN_BYTES: u64 = 500 * 1024 * 1024;
/// Hard limit for one drop (4 GB).
pub const MAX_BYTES: u64 = 4 * 1024 * 1024 * 1024;
/// Files larger than this are streamed (never fully in memory) between peers; sentfinder-net
/// uses the same number.
pub const STREAM_THRESHOLD: u64 = 64 * 1024 * 1024;
/// A clipboard message (the JSON file) may not be larger than this (10 MB).
pub const CLIPBOARD_MAX_BYTES: usize = 10 * 1024 * 1024;
/// A clipboard message older than this is ignored (2 minutes).
pub const CLIPBOARD_MAX_AGE_MS: i64 = 2 * 60 * 1000;
/// Clipboard files of any target older than this are removed by every device.
pub const MAX_MANIFEST_BYTES: usize = 128 * 1024;
const MAX_FILES: usize = 64;
const DROP_AGE_MS: i64 = 7 * 24 * 60 * 60 * 1000;
/// Zip archives are written without Zip64: stay safely below 4 GiB.
const ZIP_MAX_BYTES: u64 = u32::MAX as u64 - 4 * 1024 * 1024;
const MAX_ZIP_ENTRIES: usize = 60_000;
const COPY_BUF: usize = 1024 * 1024;

pub fn format_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut v = bytes as f64;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if v >= 100.0 { format!("{v:.0} {}", UNITS[u]) } else { format!("{v:.1} {}", UNITS[u]) }
}

// ---------------------------------------------------------------------------------------------
// Hashing

/// Streaming sha-256 of a file: `(hex digest, byte length)`. Never reads the whole file at once.
pub fn sha256_file(path: &Path) -> std::io::Result<(String, u64)> {
    let mut f = fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; COPY_BUF];
    let mut total = 0u64;
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        total += n as u64;
    }
    Ok((hex::encode(h.finalize()), total))
}

type ShaCache = Mutex<HashMap<PathBuf, (u64, u128, String)>>;

fn sha_cache() -> &'static ShaCache {
    static C: OnceLock<ShaCache> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

/// [`sha256_file`] remembered per (path, size, mtime): re-hashing a multi-GB attachment on every
/// peer handshake would stall sync.
pub fn cached_sha256_file(path: &Path) -> std::io::Result<(String, u64)> {
    let meta = fs::metadata(path)?;
    if meta.len() < 1024 * 1024 {
        // Small files (JSON state) change in place with identical size/mtime on coarse clocks.
        return sha256_file(path);
    }
    let mtime = mtime_ns(&meta);
    let key = path.to_path_buf();
    if let Some((len, m, sha)) = sha_cache().lock().unwrap_or_else(|e| e.into_inner()).get(&key)
        && *len == meta.len()
        && *m == mtime
    {
        return Ok((sha.clone(), *len));
    }
    let (sha, len) = sha256_file(path)?;
    cache_file_hash(key, len, mtime, sha.clone());
    Ok((sha, len))
}

fn mtime_ns(meta: &fs::Metadata) -> u128 {
    meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos()).unwrap_or(0)
}

fn cache_file_hash(path: PathBuf, len: u64, mtime: u128, sha: String) {
    let mut c = sha_cache().lock().unwrap_or_else(|e| e.into_inner());
    if c.len() > 4096 {
        c.clear();
    }
    c.insert(path, (len, mtime, sha));
}

// ---------------------------------------------------------------------------------------------
// Names

/// A file name that is safe on Windows, macOS and Linux: no directories, no control or reserved
/// characters, no reserved device names, at most 120 bytes (extension kept). Never empty.
pub fn sanitize_file_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = last
        .chars()
        .filter(|c| !c.is_control())
        .map(|c| if matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*') { '_' } else { c })
        .collect();
    let cleaned = cleaned.trim().trim_end_matches(['.', ' ']).to_string();
    let mut out = if cleaned.is_empty() { "file".to_string() } else { cleaned };
    if !portable_component(&out) { out.insert(0, '_'); }
    if out.len() > 120 {
        let (stem, ext) = match out.rfind('.') {
            Some(i) if i > 0 && out.len() - i <= 16 => (out[..i].to_string(), out[i..].to_string()),
            _ => (out.clone(), String::new()),
        };
        let keep = 120 - ext.len();
        let mut cut = keep.min(stem.len());
        while !stem.is_char_boundary(cut) {
            cut -= 1;
        }
        out = format!("{}{}", &stem[..cut], ext);
    }
    if !portable_component(&out) { out = "file".into(); }
    out
}

/// Folder name for an agent under the inbox: `@Hermes` → `hermes`.
pub fn agent_dir_name(agent: &str) -> String {
    let clean: String = agent
        .trim()
        .trim_start_matches('@')
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect();
    sanitize_file_name(if clean.is_empty() { "agent" } else { &clean })
}

fn attachment_ext(name: &str) -> String {
    let ext = Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ext.is_empty() || ext.len() > 8 || !ext.chars().all(|c| c.is_ascii_alphanumeric()) {
        "bin".into()
    } else {
        ext
    }
}

fn valid_id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 128 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

// ---------------------------------------------------------------------------------------------
// Settings

/// Per-device, per-workspace drop settings (`.sentfinder/local/drop.json`, never synced).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DropSettings {
    /// Workspace-relative directory; never an absolute path or hidden/config directory.
    #[serde(default = "default_inbox")]
    pub inbox_dir: String,
    #[serde(default)]
    pub accept_clipboard: bool,
    #[serde(default)]
    pub accept_files: bool,
    /// Device key fingerprints explicitly confirmed on this receiving device. No implicit trust.
    #[serde(default)]
    pub accept_from: Option<Vec<String>>,
}

fn default_inbox() -> String { "inbox".into() }

impl Default for DropSettings {
    fn default() -> Self {
        Self { inbox_dir: default_inbox(), accept_clipboard: false, accept_files: false, accept_from: None }
    }
}

impl DropSettings {
    pub fn validate(&self) -> Result<()> {
        let d = self.inbox_dir.trim();
        if d.len() > 160 || d.split('/').any(|p| !portable_component(p) || p.starts_with('.') || p.contains('~')) {
            bail!("choose a workspace-relative inbox folder using ordinary names (for example inbox or incoming/files)");
        }
        if self.accept_from.as_ref().is_some_and(|ids| ids.len() > 64 || ids.iter().any(|id| !valid_id(id))) {
            bail!("invalid trusted device list");
        }
        Ok(())
    }

    pub fn trusts(&self, sender: &str) -> bool {
        self.accept_from.as_ref().is_some_and(|ids| ids.iter().any(|id| id == sender))
    }
}

fn local_path(store: &Store, name: &str) -> PathBuf {
    store.sf_dir().join("local").join(name)
}

pub fn load_settings(store: &Store) -> DropSettings {
    fs::read(local_path(store, "drop.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<DropSettings>(&b).ok())
        .filter(|s| s.validate().is_ok())
        .unwrap_or_default()
}

pub fn save_settings(store: &Store, s: &DropSettings) -> Result<DropSettings> {
    let mut s = s.clone();
    s.inbox_dir = s.inbox_dir.trim().to_string();
    s.validate()?;
    atomic_write(&local_path(store, "drop.json"), &serde_json::to_vec_pretty(&s)?)?;
    Ok(s)
}

/// Absolute inbox directory of `agent` on this device (not created).
pub fn inbox_dir_for(store: &Store, settings: &DropSettings, agent: &str) -> PathBuf {
    store.root().join(settings.inbox_dir.trim()).join(agent_dir_name(agent))
}

// ---------------------------------------------------------------------------------------------
// Planning + importing files

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanItem {
    pub path: String,
    pub name: String,
    pub is_dir: bool,
    /// File size, or total size of a folder's files.
    pub size: u64,
    /// Number of files (1 for a file).
    pub files: u32,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DropPlan {
    pub items: Vec<PlanItem>,
    pub total_bytes: u64,
    /// Set above [`WARN_BYTES`]: ask the user before sending.
    pub warn: Option<String>,
    /// Set when the drop must not be sent (too big, unreadable, empty).
    pub refuse: Option<String>,
}

fn walk_dir(dir: &Path, out: &mut Vec<(PathBuf, String, bool)>, prefix: &str) -> Result<()> {
    if prefix.len() > 512 || is_link(&fs::symlink_metadata(dir)?) { bail!("unsafe archive directory or nesting depth"); }
    let mut entries: Vec<_> = fs::read_dir(dir)
        .with_context(|| format!("cannot read folder {}", dir.display()))?
        .take(MAX_ZIP_ENTRIES + 1)
        .collect::<std::io::Result<Vec<_>>>()?;
    if entries.len() > MAX_ZIP_ENTRIES { bail!("too many archive entries"); }
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let p = e.path();
        let meta = fs::symlink_metadata(&p)?;
        if is_link(&meta) {
            continue;
        }
        let name = e.file_name().to_string_lossy().to_string();
        if !portable_component(&name) { bail!("folder contains a name that is unsafe to archive: {name}"); }
        let rel = format!("{prefix}{name}");
        if meta.is_dir() {
            out.push((p.clone(), format!("{rel}/"), true));
            if out.len() > MAX_ZIP_ENTRIES {
                bail!("the folder has too many files (limit {MAX_ZIP_ENTRIES})");
            }
            walk_dir(&p, out, &format!("{rel}/"))?;
        } else if meta.is_file() {
            out.push((p, rel, false));
            if out.len() > MAX_ZIP_ENTRIES {
                bail!("the folder has too many files (limit {MAX_ZIP_ENTRIES})");
            }
        }
    }
    Ok(())
}

fn dir_stats(dir: &Path) -> Result<(u64, u32)> {
    let mut entries = Vec::new();
    walk_dir(dir, &mut entries, "")?;
    let mut size = 0u64;
    let mut files = 0u32;
    for (p, _, is_dir) in entries {
        if !is_dir {
            size = size.saturating_add(fs::symlink_metadata(&p)?.len());
            files += 1;
        }
    }
    Ok((size, files))
}

/// Inspect what the user dropped: sizes, warnings and refusals. Pure read-only.
pub fn plan_paths(paths: &[String]) -> DropPlan {
    let mut items = Vec::new();
    for p in paths.iter().take(MAX_FILES + 1) {
        let path = Path::new(p);
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .map(sanitize_file_name)
            .unwrap_or_else(|| "file".into());
        let item = match fs::symlink_metadata(path) {
            Err(e) => PlanItem { path: p.clone(), name, is_dir: false, size: 0, files: 0, error: Some(format!("cannot read: {e}")) },
            Ok(m) if is_link(&m) => PlanItem { path: p.clone(), name, is_dir: false, size: 0, files: 0, error: Some("links cannot be sent".into()) },
            Ok(m) if m.is_dir() => match dir_stats(path) {
                Ok((size, files)) if files == 0 => PlanItem { path: p.clone(), name, is_dir: true, size, files, error: Some("the folder has no files".into()) },
                Ok((size, files)) => PlanItem { path: p.clone(), name, is_dir: true, size, files, error: None },
                Err(e) => PlanItem { path: p.clone(), name, is_dir: true, size: 0, files: 0, error: Some(format!("{e:#}")) },
            },
            Ok(m) if m.is_file() => PlanItem { path: p.clone(), name, is_dir: false, size: m.len(), files: 1, error: None },
            Ok(_) => PlanItem { path: p.clone(), name, is_dir: false, size: 0, files: 0, error: Some("not a regular file".into()) },
        };
        items.push(item);
    }
    build_plan(items)
}

/// Apply the size policy (warn above 500 MB, refuse above 4 GB) to inspected items.
pub fn build_plan(items: Vec<PlanItem>) -> DropPlan {
    let total = items.iter().fold(0u64, |acc, i| acc.saturating_add(i.size));
    let mut refuse = None;
    if items.is_empty() {
        refuse = Some("nothing to send".to_string());
    } else if items.len() > MAX_FILES {
        refuse = Some(format!("send at most {MAX_FILES} files or folders at once"));
    } else if let Some(bad) = items.iter().find(|i| i.error.is_some()) {
        refuse = Some(format!("{}: {}", bad.name, bad.error.clone().unwrap_or_default()));
    } else if total > MAX_BYTES {
        refuse = Some(format!(
            "{} is above the 4 GB limit for a drop — send it in smaller parts",
            format_size(total)
        ));
    } else if let Some(big) = items.iter().find(|i| i.is_dir && i.size > ZIP_MAX_BYTES) {
        refuse = Some(format!(
            "folder {} ({}) is too large to zip — the limit is 4 GB",
            big.name,
            format_size(big.size)
        ));
    }
    let warn = (refuse.is_none() && total > WARN_BYTES).then(|| {
        format!(
            "{} is a large drop (over 500 MB). It will take a while and use disk space on every device.",
            format_size(total)
        )
    });
    DropPlan { items, total_bytes: total, warn, refuse }
}

/// A file made available as an attachment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DropFile {
    /// Attachment id (`<hash16>.<ext>` in `.sentfinder/attachments/`).
    pub attachment: String,
    /// Original file name (a folder becomes `<folder>.zip`).
    pub name: String,
    pub size: u64,
    pub sha256: String,
    #[serde(default)]
    pub zipped: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DropProgress {
    pub name: String,
    /// "preparing" while copying / zipping into the workspace.
    pub phase: &'static str,
    pub done: u64,
    pub total: u64,
}

fn tmp_attachment(store: &Store) -> Result<NamedTempFile> {
    let path = store.sync_file_path("attachments/placeholder", true)?;
    Ok(tempfile::Builder::new().prefix("drop-").suffix(".tmp").tempfile_in(path.parent().expect("parent"))?)
}

fn finalize_attachment(store: &Store, tmp: NamedTempFile, sha: &str, size: u64, ext: &str) -> Result<String> {
    let id = format!("{}.{}", &sha[..16], ext);
    let dest = store.sync_file_path(&format!("attachments/{id}"), false)?;
    match tmp.persist_noclobber(&dest) {
        Ok(file) => {
            // The staging copy was already hashed. Do not block announcing newer workspace
            // events while the watcher re-hashes a multi-GiB file we just published.
            if size >= 1024 * 1024 && let Ok(m) = file.metadata() {
                if m.len() == size {
                    cache_file_hash(dest, size, mtime_ns(&m), sha.into());
                }
            }
            Ok(id)
        }
        Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists
            && sha256_file(&dest).is_ok_and(|(s, n)| s == sha && n == size) => Ok(id),
        Err(e) => Err(e.into()),
    }
}

struct PreparedDrop {
    tmp: NamedTempFile,
    name: String,
    size: u64,
    sha256: String,
    zipped: bool,
}

impl PreparedDrop {
    fn publish(self, store: &Store) -> Result<DropFile> {
        let ext = if self.zipped { "zip".into() } else { attachment_ext(&self.name) };
        let attachment = finalize_attachment(store, self.tmp, &self.sha256, self.size, &ext)?;
        Ok(DropFile { attachment, name: self.name, size: self.size, sha256: self.sha256, zipped: self.zipped })
    }
}

/// Copy `path` into the attachments store, streaming (constant memory) and hashing on the way.
pub fn import_file(store: &Store, path: &Path, progress: &mut dyn FnMut(DropProgress)) -> Result<DropFile> {
    prepare_file(store, path, progress)?.publish(store)
}

fn prepare_file(store: &Store, path: &Path, progress: &mut dyn FnMut(DropProgress)) -> Result<PreparedDrop> {
    let meta = fs::symlink_metadata(path).with_context(|| format!("cannot read {}", path.display()))?;
    if !meta.is_file() || is_link(&meta) {
        bail!("{} is not a file", path.display());
    }
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .map(sanitize_file_name)
        .unwrap_or_else(|| "file".into());
    if meta.len() > MAX_BYTES {
        bail!("{name} is {} — drops are limited to 4 GB", format_size(meta.len()));
    }
    let mut tmp = tmp_attachment(store)?;
    let result = (|| -> Result<(String, u64)> {
        let mut src = fs::File::open(path)?;
        let dst = tmp.as_file_mut();
        let mut h = Sha256::new();
        let mut buf = vec![0u8; COPY_BUF];
        let mut done = 0u64;
        let total = meta.len();
        loop {
            let n = src.read(&mut buf)?;
            if n == 0 {
                break;
            }
            done += n as u64;
            if done > MAX_BYTES { bail!("{name} grew beyond the 4 GB drop limit"); }
            h.update(&buf[..n]);
            dst.write_all(&buf[..n])?;
            progress(DropProgress { name: name.clone(), phase: "preparing", done, total: total.max(done) });
        }
        dst.sync_all()?;
        Ok((hex::encode(h.finalize()), done))
    })();
    let (sha, size) = result?;
    Ok(PreparedDrop { tmp, name, size, sha256: sha, zipped: false })
}

/// Zip a folder (stored, no compression) into the attachments store as `<folder>.zip`.
pub fn import_folder(store: &Store, dir: &Path, progress: &mut dyn FnMut(DropProgress)) -> Result<DropFile> {
    prepare_folder(store, dir, progress)?.publish(store)
}

fn prepare_folder(store: &Store, dir: &Path, progress: &mut dyn FnMut(DropProgress)) -> Result<PreparedDrop> {
    let folder = dir
        .file_name()
        .and_then(|n| n.to_str())
        .map(sanitize_file_name)
        .unwrap_or_else(|| "folder".into());
    let name = format!("{folder}.zip");
    let tmp = tmp_attachment(store)?;
    let mut report = |done: u64, total: u64| progress(DropProgress { name: name.clone(), phase: "preparing", done, total });
    let summary = zip_folder(dir, &folder, tmp.path(), &mut report)?;
    let (sha, size) = sha256_file(tmp.path())?;
    debug_assert_eq!(size, summary.archive_bytes);
    Ok(PreparedDrop { tmp, name, size, sha256: sha, zipped: true })
}

/// Import every dropped path. Enforces the 4 GB limit before copying anything.
pub fn import_paths(store: &Store, paths: &[String], progress: &mut dyn FnMut(DropProgress)) -> Result<Vec<DropFile>> {
    let plan = plan_paths(paths);
    let prepared = prepare_paths(store, &plan, progress)?;
    prepared.into_iter().map(|p| p.publish(store)).collect()
}

fn prepare_paths(store: &Store, plan: &DropPlan, progress: &mut dyn FnMut(DropProgress)) -> Result<Vec<PreparedDrop>> {
    if let Some(r) = &plan.refuse {
        bail!("{r}");
    }
    let mut out = Vec::new();
    let mut total = 0u64;
    for it in &plan.items {
        let p = Path::new(&it.path);
        let f = if it.is_dir { prepare_folder(store, p, progress)? } else { prepare_file(store, p, progress)? };
        total += f.size;
        if total > MAX_BYTES { bail!("prepared files exceed the 4 GB drop limit (including zip overhead)"); }
        out.push(f);
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// Zip (stored entries, no Zip64: archives stay below 4 GiB)

fn crc_table() -> &'static [u32; 256] {
    static T: OnceLock<[u32; 256]> = OnceLock::new();
    T.get_or_init(|| {
        let mut t = [0u32; 256];
        for (i, slot) in t.iter_mut().enumerate() {
            let mut c = i as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            }
            *slot = c;
        }
        t
    })
}

/// CRC-32 (IEEE), as used by zip.
pub fn crc32_update(mut crc: u32, data: &[u8]) -> u32 {
    let t = crc_table();
    crc = !crc;
    for &b in data {
        crc = t[((crc ^ b as u32) & 0xFF) as usize] ^ (crc >> 8);
    }
    !crc
}

#[derive(Debug, Clone, PartialEq)]
pub struct ZipSummary {
    pub files: u32,
    pub content_bytes: u64,
    pub archive_bytes: u64,
}

fn dos_datetime(t: std::time::SystemTime) -> (u16, u16) {
    use chrono::{Datelike, Timelike};
    let dt: chrono::DateTime<chrono::Utc> = t.into();
    let year = dt.year().clamp(1980, 2107) as u16;
    let date = ((year - 1980) << 9) | ((dt.month() as u16) << 5) | dt.day() as u16;
    let time = ((dt.hour() as u16) << 11) | ((dt.minute() as u16) << 5) | (dt.second() as u16 / 2);
    (time, date)
}

struct CentralEntry {
    name: Vec<u8>,
    crc: u32,
    size: u32,
    offset: u32,
    time: u16,
    date: u16,
    is_dir: bool,
}

/// Write `dir` to `out` as a zip whose entries are prefixed with `root_name/`. Streaming: each
/// file is copied in 1 MiB steps and the entry header is patched afterwards, so memory use is
/// constant. Symlinks are skipped. Fails above ~4 GB (no Zip64) or [`MAX_ZIP_ENTRIES`] entries.
pub fn zip_folder(
    dir: &Path,
    root_name: &str,
    out: &Path,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<ZipSummary> {
    if !portable_component(root_name) { bail!("unsafe zip root name"); }
    let mut entries = Vec::new();
    walk_dir(dir, &mut entries, &format!("{root_name}/"))?;
    let mut total = 0u64;
    let mut nfiles = 0u32;
    for (p, _, is_dir) in &entries {
        if !*is_dir {
            total = total.saturating_add(fs::symlink_metadata(p)?.len());
            nfiles += 1;
        }
    }
    if nfiles == 0 {
        bail!("the folder has no files");
    }
    if total > ZIP_MAX_BYTES {
        bail!("the folder is {} — folders above 4 GB cannot be zipped", format_size(total));
    }
    let mut w = BufWriter::with_capacity(COPY_BUF, fs::File::create(out)?);
    let mut central: Vec<CentralEntry> = Vec::new();
    let mut pos = 0u64;
    let mut done = 0u64;
    let mut buf = vec![0u8; COPY_BUF];
    // The folder entry itself.
    let mut all: Vec<(Option<PathBuf>, String, bool)> = vec![(None, format!("{root_name}/"), true)];
    all.extend(entries.into_iter().map(|(p, n, d)| (Some(p), n, d)));
    for (path, name, is_dir) in all {
        if pos > ZIP_MAX_BYTES + 1024 * 1024 {
            bail!("the folder is too large to zip (4 GB limit)");
        }
        let name_bytes = name.as_bytes().to_vec();
        let (time, date) = path
            .as_ref()
            .and_then(|p| fs::metadata(p).ok())
            .and_then(|m| m.modified().ok())
            .map(dos_datetime)
            .unwrap_or((0, 0x21));
        let header_pos = pos;
        // Local file header with zeroed crc/sizes; patched below.
        w.write_all(&0x0403_4b50u32.to_le_bytes())?;
        w.write_all(&20u16.to_le_bytes())?;
        w.write_all(&0x0800u16.to_le_bytes())?; // UTF-8 names
        w.write_all(&0u16.to_le_bytes())?; // stored
        w.write_all(&time.to_le_bytes())?;
        w.write_all(&date.to_le_bytes())?;
        w.write_all(&[0u8; 12])?;
        w.write_all(&(name_bytes.len() as u16).to_le_bytes())?;
        w.write_all(&0u16.to_le_bytes())?;
        w.write_all(&name_bytes)?;
        pos += 30 + name_bytes.len() as u64;
        let (mut crc, mut size) = (0u32, 0u64);
        if !is_dir {
            let p = path.as_ref().ok_or_else(|| anyhow!("missing path"))?;
            let m = fs::symlink_metadata(p)?;
            if !m.is_file() || is_link(&m) { bail!("archive source changed"); }
            let mut f = fs::File::open(p).with_context(|| format!("cannot read {}", p.display()))?;
            loop {
                let n = f.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                crc = crc32_update(crc, &buf[..n]);
                w.write_all(&buf[..n])?;
                size += n as u64;
                pos += n as u64;
                done += n as u64;
                if size > u32::MAX as u64 || pos > u32::MAX as u64 - 1024 * 1024 {
                    bail!("the folder is too large to zip (4 GB limit)");
                }
                progress(done, total.max(done));
            }
            // Patch crc + sizes into the header.
            let end = w.stream_position()?;
            w.seek(SeekFrom::Start(header_pos + 14))?;
            w.write_all(&crc.to_le_bytes())?;
            w.write_all(&(size as u32).to_le_bytes())?;
            w.write_all(&(size as u32).to_le_bytes())?;
            w.seek(SeekFrom::Start(end))?;
        }
        central.push(CentralEntry { name: name_bytes, crc, size: size as u32, offset: header_pos as u32, time, date, is_dir });
    }
    let cd_start = pos;
    let footer_size = central.iter().map(|e| 46 + e.name.len() as u64).sum::<u64>() + 22;
    if pos + footer_size >= u32::MAX as u64 { bail!("ZIP32 archive exceeds size limit"); }
    for e in &central {
        w.write_all(&0x0201_4b50u32.to_le_bytes())?;
        w.write_all(&20u16.to_le_bytes())?; // made by
        w.write_all(&20u16.to_le_bytes())?; // needed
        w.write_all(&0x0800u16.to_le_bytes())?;
        w.write_all(&0u16.to_le_bytes())?;
        w.write_all(&e.time.to_le_bytes())?;
        w.write_all(&e.date.to_le_bytes())?;
        w.write_all(&e.crc.to_le_bytes())?;
        w.write_all(&e.size.to_le_bytes())?;
        w.write_all(&e.size.to_le_bytes())?;
        w.write_all(&(e.name.len() as u16).to_le_bytes())?;
        w.write_all(&0u16.to_le_bytes())?; // extra
        w.write_all(&0u16.to_le_bytes())?; // comment
        w.write_all(&0u16.to_le_bytes())?; // disk
        w.write_all(&0u16.to_le_bytes())?; // internal attrs
        w.write_all(&(if e.is_dir { 0x10u32 } else { 0 }).to_le_bytes())?;
        w.write_all(&e.offset.to_le_bytes())?;
        w.write_all(&e.name)?;
        pos += 46 + e.name.len() as u64;
    }
    let cd_size = pos - cd_start;
    w.write_all(&0x0605_4b50u32.to_le_bytes())?;
    w.write_all(&0u16.to_le_bytes())?;
    w.write_all(&0u16.to_le_bytes())?;
    w.write_all(&(central.len() as u16).to_le_bytes())?;
    w.write_all(&(central.len() as u16).to_le_bytes())?;
    w.write_all(&(cd_size as u32).to_le_bytes())?;
    w.write_all(&(cd_start as u32).to_le_bytes())?;
    w.write_all(&0u16.to_le_bytes())?;
    pos += 22;
    w.flush()?;
    w.get_ref().sync_all()?;
    Ok(ZipSummary { files: nfiles, content_bytes: total, archive_bytes: pos })
}


// Signed workspace drops. The key is supplied by sentfinder-net (core never reads device keys).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DropManifest {
    pub id: String,
    pub agent: String,
    pub from_device: String,
    #[serde(default)]
    pub workspace_id: String,
    #[serde(default)]
    pub to_device: String,
    pub created_ms: i64,
    pub files: Vec<DropFile>,
    #[serde(default)]
    pub sig: String,
}

impl DropManifest {
    fn signing_bytes(&self) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(&("sentfinder-drop-v1", &self.id, &self.workspace_id, &self.from_device,
            &self.to_device, &self.agent, self.created_ms, &self.files))?)
    }
}

fn normalize_agent(agent: &str) -> Result<String> {
    let handle = agent.trim().trim_start_matches('@').to_ascii_lowercase();
    if !valid_id(&handle) || handle.len() > 64 || handle == "all" { bail!("pick one valid agent"); }
    Ok(handle)
}

pub fn delivery_device(store: &Store, agent: &str) -> Result<Option<String>> {
    let handle = normalize_agent(agent)?;
    if let Some(a) = store.read_activity(&handle)?
        && valid_id(&a.device_id)
    {
        return Ok(Some(a.device_id));
    }
    Ok(store.workspace()?.agents.into_iter().find(|a| a.handle.trim_start_matches('@').eq_ignore_ascii_case(&handle))
        .and_then(|a| a.device_id).filter(|d| valid_id(d)))
}

pub fn device_name(store: &Store, device_id: &str) -> Option<String> {
    store.workspace().ok()?.devices.into_iter().find(|d| d.id == device_id).map(|d| d.name)
}

pub fn send_files(
    store: &Store, author: &str, device_id: &str, agent: &str, paths: &[String], confirmed: bool,
    sign: impl FnOnce(&[u8]) -> Result<String>, progress: &mut dyn FnMut(DropProgress),
) -> Result<(FeedEvent, DropManifest)> {
    send_files_checked(store, author, device_id, agent, paths, confirmed, sign, progress, |_, _| Ok(()))
}

/// Before publishing anything, validate the exact routed device and largest prepared file
/// (including ZIP headers). A rejected route drops all staging files without syncing them.
pub fn send_files_checked(
    store: &Store, author: &str, device_id: &str, agent: &str, paths: &[String], confirmed: bool,
    sign: impl FnOnce(&[u8]) -> Result<String>, progress: &mut dyn FnMut(DropProgress),
    check_route: impl FnOnce(Option<&str>, u64) -> Result<()>,
) -> Result<(FeedEvent, DropManifest)> {
    let agent = normalize_agent(agent)?;
    let target = delivery_device(store, &agent)?;
    let ws = store.workspace()?;
    if target.is_none() && !ws.agents.iter().any(|a| a.handle.eq_ignore_ascii_case(&agent)) {
        bail!("agent is no longer registered");
    }
    let plan = plan_paths(paths);
    if let Some(ref msg) = plan.refuse { bail!("{msg}"); }
    if !confirmed && let Some(ref msg) = plan.warn { bail!("{msg} Confirm before sending."); }
    let prepared = prepare_paths(store, &plan, progress)?;
    check_route(target.as_deref(), prepared.iter().map(|p| p.size).max().unwrap_or(0))?;
    let files = prepared.into_iter().map(|p| p.publish(store)).collect::<Result<_>>()?;
    let mut m = DropManifest {
        id: uuid::Uuid::now_v7().to_string(), agent: agent.clone(), from_device: device_id.into(),
        workspace_id: ws.id, to_device: target.unwrap_or_default(), created_ms: now_ms(), files, sig: String::new(),
    };
    m.sig = sign(&m.signing_bytes()?)?;
    let rel = format!("drops/{}.json", m.id);
    let manifest_path = store.sync_file_path(&rel, true)?;
    let mut tmp = tempfile::Builder::new().suffix(".tmp").tempfile_in(manifest_path.parent().expect("parent"))?;
    serde_json::to_writer(&mut tmp, &m)?;
    tmp.as_file().sync_all()?;
    tmp.persist_noclobber(&manifest_path)?;
    // Address explicitly instead of parsing filenames as @mentions or triggering attachment rules.
    let files = m.files.iter().map(|f| format!("{} ({})", f.name, format_size(f.size))).collect::<Vec<_>>().join(", ");
    let location = if m.to_device.is_empty() {
        "No device is assigned to this agent; files remain workspace attachments.".into()
    } else {
        format!("Inbox delivery on {} requires its opt-in and trust. A receipt gives the local path when ready.",
            device_name(store, &m.to_device).map(|n| sanitize_file_name(&n)).unwrap_or_else(|| "the agent’s device".into()))
    };
    let e = file_notice(author, device_id, &agent, format!("📎 File drop for @{agent}: {files}. {location}"),
        m.files.iter().map(|f| f.attachment.clone()).collect());
    if let Err(e) = store.append_event(e.clone()) {
        let _ = fs::remove_file(manifest_path);
        return Err(e);
    }
    Ok((e, m))
}

fn file_notice(author: &str, device: &str, agent: &str, text: String, attachments: Vec<String>) -> FeedEvent {
    FeedEvent {
        id: uuid::Uuid::now_v7().to_string(), ts: now_ms(), kind: FeedKind::System,
        author: author.into(), device_id: device.into(), text,
        mentions: vec![], to_agents: vec![agent.into()], attachments, task_id: None,
        approval_id: None, pipeline_run_id: None, report_path: None,
    }
}

/// Bounded read for synced records. Refuses a link, a device or a file larger than `max`.
pub fn read_bounded(path: &Path, max: usize) -> Result<Vec<u8>> {
    let m = fs::symlink_metadata(path)?;
    if !m.is_file() || is_link(&m) || m.len() > max as u64 { bail!("invalid or oversized record"); }
    let mut bytes = Vec::new();
    fs::File::open(path)?.take(max as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > max { bail!("oversized record"); }
    Ok(bytes)
}

pub fn read_manifest(store: &Store, id: &str) -> Option<DropManifest> {
    if !valid_id(id) { return None; }
    let p = store.sync_file_path(&format!("drops/{id}.json"), false).ok()?;
    let m: DropManifest = serde_json::from_slice(&read_bounded(&p, MAX_MANIFEST_BYTES).ok()?).ok()?;
    (m.id == id).then_some(m)
}

fn manifests(store: &Store) -> impl Iterator<Item = DropManifest> + '_ {
    let dir = store.sync_file_path("drops/placeholder", false).ok().and_then(|p| p.parent().map(Path::to_path_buf));
    dir.and_then(|p| fs::read_dir(p).ok()).into_iter().flatten().flatten().filter_map(|e| {
        let name = e.file_name();
        read_manifest(store, name.to_str()?.strip_suffix(".json")?)
    })
}

#[cfg(test)]
fn list_manifests(store: &Store) -> Vec<DropManifest> { manifests(store).collect() }

pub fn file_info(store: &Store, ids: &[String]) -> HashMap<String, DropFile> {
    let mut want: std::collections::HashSet<_> = ids.iter().map(String::as_str).collect();
    let mut out = HashMap::new();
    for m in manifests(store) {
        for f in m.files.into_iter().filter(valid_file) {
            if want.remove(f.attachment.as_str()) { out.insert(f.attachment.clone(), f); }
        }
        if want.is_empty() { break; }
    }
    out
}

fn valid_file(f: &DropFile) -> bool {
    f.size <= MAX_BYTES && f.sha256.len() == 64 && f.sha256.bytes().all(|x| x.is_ascii_hexdigit() && !x.is_ascii_uppercase())
        && f.attachment == format!("{}.{}", &f.sha256[..16], attachment_ext(&f.name))
        && f.name == sanitize_file_name(&f.name)
}

#[derive(Debug, Default, Deserialize, Serialize)]
struct DropState {
    first_seen_ms: i64,
    delivered: HashMap<String, i64>,
}

#[derive(Debug, Serialize)]
pub struct Delivery {
    pub drop_id: String,
    pub name: String,
    pub path: String,
}

fn copy_verified(store: &Store, file: &DropFile, inbox: &str) -> Result<PathBuf> {
    let src = store.sync_file_path(&format!("attachments/{}", file.attachment), false)?;
    let dest = checked_parent(store.root(), &format!("{inbox}/placeholder"), true)?;
    let dir = dest.parent().expect("validated inbox");
    let mut src = fs::File::open(src)?;
    let mut tmp = tempfile::Builder::new().suffix(".part").tempfile_in(dir)?;
    let mut left = file.size;
    let mut buf = vec![0; COPY_BUF];
    let mut sha = Sha256::new();
    while left > 0 {
        let cap = (left as usize).min(buf.len());
        let n = src.read(&mut buf[..cap])?;
        if n == 0 { bail!("attachment truncated"); }
        sha.update(&buf[..n]);
        tmp.write_all(&buf[..n])?;
        left -= n as u64;
    }
    if src.read(&mut buf[..1])? != 0 || hex::encode(sha.finalize()) != file.sha256 {
        bail!("attachment checksum or length mismatch");
    }
    tmp.as_file().sync_all()?;
    let (stem, ext) = file.name.rfind('.').filter(|&i| i > 0).map(|i| file.name.split_at(i)).unwrap_or((&file.name, ""));
    for n in 0..1000 {
        let name = if n == 0 { file.name.clone() } else { format!("{stem} ({n}){ext}") };
        let Ok(path) = checked_parent(store.root(), &format!("{inbox}/{name}"), false) else { continue };
        match tmp.persist_noclobber(&path) {
            Ok(_) => return Ok(path),
            Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => {
                tmp = e.file;
                if fs::symlink_metadata(&path).is_ok_and(|m| m.is_file() && !is_link(&m) && m.len() == file.size)
                    && sha256_file(&path).is_ok_and(|(sha, _)| sha == file.sha256) { return Ok(path); }
            }
            Err(e) => return Err(e.into()),
        }
    }
    bail!("inbox contains too many conflicting names")
}

/// Copy only from opted-in, authenticated senders. A receipt is informative and never wakes an agent.
pub fn deliver_pending(store: &Store, my_device: &str, settings: &DropSettings, now: i64,
    verify: impl Fn(&str, &[u8], &str) -> bool,
) -> Result<Vec<Delivery>> {
    if !settings.accept_files { return Ok(vec![]); }
    settings.validate()?;
    let ws = store.workspace()?;
    let path = local_path(store, "drop_delivery.json");
    let mut state: DropState = match fs::symlink_metadata(&path) {
        Ok(_) => serde_json::from_slice(&read_bounded(&path, 512 * 1024)?)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => DropState { first_seen_ms: now, ..Default::default() },
        Err(e) => return Err(e.into()),
    };
    state.delivered.retain(|_, ts| now.saturating_sub(*ts) <= DROP_AGE_MS);
    let mut out = Vec::new();
    let cutoff = state.first_seen_ms.saturating_sub(10 * 60_000).max(now.saturating_sub(DROP_AGE_MS));
    for m in manifests(store) {
        if out.len() >= MAX_FILES || state.delivered.len() >= 4096 { break; }
        if m.to_device != my_device || m.workspace_id != ws.id || !settings.trusts(&m.from_device)
            || m.created_ms < cutoff || m.created_ms > now.saturating_add(120_000)
            || state.delivered.contains_key(&m.id) || m.files.is_empty() || m.files.len() > MAX_FILES
            || m.files.iter().fold(0u64, |n, f| n.saturating_add(f.size)) > MAX_BYTES
            || !m.files.iter().all(valid_file) || m.sig.len() != 128
            || normalize_agent(&m.agent).as_deref().ok() != Some(m.agent.as_str())
            || !verify(&m.from_device, &m.signing_bytes()?, &m.sig)
            || delivery_device(store, &m.agent)?.as_deref() != Some(my_device)
        { continue; }
        if !m.files.iter().all(|f| store.sync_file_path(&format!("attachments/{}", f.attachment), false)
            .ok().and_then(|p| fs::symlink_metadata(p).ok()).is_some_and(|a| a.len() == f.size)) { continue; }
        let inbox = format!("{}/{}", settings.inbox_dir.trim(), agent_dir_name(&m.agent));
        let mut delivered = Vec::new();
        for f in &m.files {
            let Ok(dest) = copy_verified(store, f, &inbox) else { break };
            let name = dest.file_name().expect("file").to_string_lossy();
            delivered.push(Delivery { drop_id: m.id.clone(), name: name.into(), path: dest.display().to_string() });
        }
        if delivered.len() != m.files.len() { continue; }
        state.delivered.insert(m.id, m.created_ms);
        atomic_write(&path, &serde_json::to_vec(&state)?)?;
        let names = delivered.iter().map(|f| format!("{inbox}/{}", f.name)).collect::<Vec<_>>().join(", ");
        store.append_event(file_notice("sentfinder", my_device, &m.agent,
            format!("📥 Delivered for @{} (paths relative to its device’s workspace): {names}", m.agent), vec![]))?;
        out.extend(delivered);
    }
    if !path.exists() { atomic_write(&path, &serde_json::to_vec(&state)?)?; }
    Ok(out)
}

#[cfg(test)]
mod tests;
