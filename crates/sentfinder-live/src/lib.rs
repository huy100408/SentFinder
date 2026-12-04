//! Capture the primary desktop and publish its latest frame to a SentFinder workspace.

mod capture;

use anyhow::{Context, Result, ensure};
use capture::{Signature, capture_image, encode_jpeg};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub use capture::{MAX_JPEG_BYTES, capture_jpeg};

pub const DEFAULT_INTERVAL_MS: u64 = 1500;
const MIN_INTERVAL_MS: u64 = 250; // Leave room for the sync watcher's 150ms debounce.
const HEARTBEAT: Duration = Duration::from_secs(3);
const STALE_MS: i64 = 10_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveMeta {
    pub device_id: String,
    pub device_name: String,
    pub agent: Option<String>,
    pub started_ms: i64,
    pub updated_ms: i64,
    pub active: bool,
    pub width: u32,
    pub height: u32,
    pub seq: u64,
    pub note: Option<String>,
}

impl LiveMeta {
    /// A share stops being fresh after 10 seconds without a frame or heartbeat.
    pub fn is_stale(&self, now_ms: i64) -> bool {
        now_ms.saturating_sub(self.updated_ms) > STALE_MS
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

fn live_dir(root: &Path) -> PathBuf {
    root.join(".sentfinder/live")
}

fn valid_device_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

/// Path to the current JPEG. Use a trusted workspace device ID or one from [`list_live`].
pub fn frame_path(root: &Path, device_id: &str) -> PathBuf {
    live_dir(root).join(format!("{device_id}.jpg"))
}

/// Return well-formed metadata (including inactive or stale entries), newest first.
pub fn list_live(root: &Path) -> Result<Vec<LiveMeta>> {
    let entries = match fs::read_dir(live_dir(root)) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e).context("open the workspace live directory"),
    };
    let mut metas = Vec::new();
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if path.extension().and_then(|s| s.to_str()) != Some("json")
            || !valid_device_id(stem)
            || !entry.file_type()?.is_file()
        {
            continue;
        }
        // Sync can briefly replace the file, and one bad peer entry must not hide others.
        if let Ok(bytes) = fs::read(&path)
            && let Ok(meta) = serde_json::from_slice::<LiveMeta>(&bytes)
            && meta.device_id == stem
        {
            metas.push(meta);
        }
    }
    metas.sort_unstable_by(|a, b| {
        b.updated_ms
            .cmp(&a.updated_ms)
            .then_with(|| a.device_id.cmp(&b.device_id))
    });
    Ok(metas)
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path.parent().context("live path has no parent directory")?;
    fs::create_dir_all(dir)?;
    // The watcher ignores `.tmp.`, and the initial sync manifest excludes `.tmp` suffixes.
    let mut tmp = tempfile::Builder::new()
        .prefix("live.tmp.")
        .suffix(".tmp")
        .tempfile_in(dir)?;
    tmp.write_all(bytes)?;
    tmp.persist(path)
        .with_context(|| format!("replace {}", path.display()))?;
    Ok(())
}

fn write_meta(root: &Path, meta: &LiveMeta) -> Result<()> {
    write_atomic(
        &frame_path(root, &meta.device_id).with_extension("json"),
        &serde_json::to_vec(meta)?,
    )
}

fn lock_publisher(root: &Path, device_id: &str) -> Result<File> {
    let dir = root.join(".sentfinder/local");
    fs::create_dir_all(&dir)?;
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join(format!("live-{device_id}.lock")))?;
    lock.try_lock().context(
        "cannot acquire live screen lock (a share may already be running on this device)",
    )?;
    Ok(lock)
}

/// Owns the capture worker. Stopping or dropping it publishes `active: false`.
pub struct LiveShare {
    stop: Option<Sender<()>>,
    worker: Option<JoinHandle<()>>,
}

impl LiveShare {
    /// Publish the first frame before returning, then continue capture on a background thread.
    /// Intervals below 250ms are raised to 250ms to let the sync watcher flush updates.
    pub fn start(
        root: PathBuf,
        device_id: impl Into<String>,
        device_name: impl Into<String>,
        agent: Option<String>,
        interval_ms: u64,
        note: Option<String>,
    ) -> Result<Self> {
        let device_id = device_id.into();
        ensure!(valid_device_id(&device_id), "invalid live screen device ID");
        ensure!(interval_ms > 0, "live screen interval must be positive");
        let lock = lock_publisher(&root, &device_id)?;
        let initial = capture_image()?;
        let signature = Signature::from_image(&initial);
        let (jpeg, width, height) = encode_jpeg(initial, 1280)?;
        let frame = frame_path(&root, &device_id);
        write_atomic(&frame, &jpeg)?;
        let now = now_ms();
        let meta = LiveMeta {
            device_id,
            device_name: device_name.into(),
            agent,
            started_ms: now,
            updated_ms: now,
            active: true,
            width,
            height,
            seq: 1,
            note,
        };
        write_meta(&root, &meta)?;
        let mut publisher = Publisher {
            root,
            frame,
            meta,
            signature,
            _lock: lock,
        };
        let (stop, rx) = mpsc::channel();
        let interval = Duration::from_millis(interval_ms.max(MIN_INTERVAL_MS));
        let worker = thread::Builder::new()
            .name("sentfinder-live".into())
            .spawn(move || {
                let mut last_capture = Instant::now();
                let mut last_update = last_capture;
                let mut healthy = true;
                while matches!(
                    rx.recv_timeout(
                        interval
                            .saturating_sub(last_capture.elapsed())
                            .min(HEARTBEAT)
                    ),
                    Err(RecvTimeoutError::Timeout)
                ) {
                    let result = if last_capture.elapsed() >= interval {
                        let result = publisher.refresh(last_update.elapsed() >= HEARTBEAT);
                        last_capture = Instant::now();
                        healthy = result.is_ok();
                        result
                    } else if healthy && last_update.elapsed() >= HEARTBEAT {
                        publisher.heartbeat().map(|()| true)
                    } else {
                        Ok(false)
                    };
                    match result {
                        Ok(true) => last_update = Instant::now(),
                        Ok(false) => {}
                        Err(e) => tracing::warn!(error = %e, "live screen update failed"),
                    }
                }
            })?;
        Ok(Self {
            stop: Some(stop),
            worker: Some(worker),
        })
    }

    /// Stop capture and wait for the final metadata write.
    pub fn stop(self) {
        drop(self);
    }
}

impl Drop for LiveShare {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(worker) = self.worker.take()
            && worker.join().is_err()
        {
            tracing::warn!("live screen capture worker panicked");
        }
    }
}

struct Publisher {
    root: PathBuf,
    frame: PathBuf,
    meta: LiveMeta,
    signature: Signature,
    _lock: File,
}

impl Publisher {
    fn heartbeat(&mut self) -> Result<()> {
        self.meta.updated_ms = now_ms();
        write_meta(&self.root, &self.meta)
    }

    fn refresh(&mut self, heartbeat_due: bool) -> Result<bool> {
        let image = capture_image()?;
        let signature = Signature::from_image(&image);
        let changed = !self.signature.similar(&signature);
        if changed {
            let (jpeg, width, height) = encode_jpeg(image, 1280)?;
            write_atomic(&self.frame, &jpeg)?;
            self.meta.width = width;
            self.meta.height = height;
            self.meta.seq += 1;
        }
        if changed || heartbeat_due {
            self.heartbeat()?;
        }
        if changed {
            self.signature = signature;
        }
        Ok(changed || heartbeat_due)
    }
}

impl Drop for Publisher {
    fn drop(&mut self) {
        self.meta.active = false;
        if let Err(e) = self.heartbeat() {
            tracing::warn!(error = %e, "could not mark live screen inactive");
        }
    }
}

#[cfg(test)]
mod tests;
