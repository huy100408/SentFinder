use anyhow::Result;
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher as _};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc as tokio_mpsc;

/// Watch `.sentfinder` excluding `local/` and temp files from atomic writes.
pub fn spawn_watcher(
    sentfinder_dir: PathBuf,
    tx: tokio_mpsc::UnboundedSender<Vec<String>>,
) -> Result<RecommendedWatcher> {
    let (fs_tx, fs_rx) = mpsc::channel::<notify::Result<Event>>();
    let mut watcher = RecommendedWatcher::new(fs_tx, notify::Config::default())?;
    watcher.watch(&sentfinder_dir, RecursiveMode::Recursive)?;
    let debounce = Duration::from_millis(150);
    std::thread::spawn(move || {
        let mut pending: Vec<PathBuf> = Vec::new();
        let mut last = Instant::now();
        loop {
            let timeout = debounce.saturating_sub(last.elapsed());
            match fs_rx.recv_timeout(if pending.is_empty() {
                Duration::from_secs(60)
            } else {
                timeout.max(Duration::from_millis(10))
            }) {
                Ok(Ok(ev)) => {
                    for p in ev.paths {
                        if should_ignore(&sentfinder_dir, &p) {
                            continue;
                        }
                        pending.push(p);
                    }
                    last = Instant::now();
                }
                Ok(Err(_)) => {}
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if !pending.is_empty() && last.elapsed() >= debounce {
                        let rels = drain_rels(&sentfinder_dir, &mut pending);
                        if !rels.is_empty() {
                            let _ = tx.send(rels);
                        }
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
    });
    Ok(watcher)
}

fn should_ignore(root: &Path, p: &Path) -> bool {
    let Ok(rel) = p.strip_prefix(root) else {
        return true;
    };
    let s = rel.to_string_lossy().replace('\\', "/");
    if s.starts_with("local/") || s == "local" {
        return true;
    }
    if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
        if name.starts_with('.') || name.ends_with(".tmp") || name.ends_with('~') {
            return true;
        }
        if name.starts_with(".tmp") || name.contains(".tmp.") {
            return true;
        }
    }
    false
}

fn drain_rels(root: &Path, pending: &mut Vec<PathBuf>) -> Vec<String> {
    let mut out = Vec::new();
    for p in pending.drain(..) {
        if should_ignore(root, &p) {
            continue;
        }
        if let Ok(rel) = p.strip_prefix(root) {
            let s = rel.to_string_lossy().replace('\\', "/");
            if !s.is_empty() && !out.contains(&s) {
                out.push(s);
            }
        }
    }
    out
}
