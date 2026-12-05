//! `sentfinder stats <dir> [--days N] [--json]` — the same numbers as the app's Statistics tab.

use anyhow::Result;
use sentfinder_core::stats::{compute_stats, render_text, StatsOptions};
use sentfinder_core::{now_ms, Store};
use std::path::Path;

/// Compute and print the report without changing the workspace.
pub fn run(dir: &Path, days: u32, json: bool) -> Result<()> {
    let store = Store::open(dir)?;
    let mut opts = StatsOptions::new(days, now_ms());
    // The existing helper creates a key when it can't find one. A stats read should not do that.
    if std::fs::metadata(dir.join(".sentfinder/local/device.key")).is_ok_and(|m| m.is_file() && m.len() == 32) {
        opts.local_device_id = crate::device_id(dir).ok();
    }
    let report = compute_stats(&store, &opts)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        print!("{}", render_text(&report));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sentfinder_core::{ConnectionMode, Device, Platform};

    #[test]
    fn stats_command_runs_on_a_fresh_workspace() {
        let dir = tempfile::tempdir().unwrap();
        let host = Device { id: "d1".into(), name: "Desk".into(), platform: Platform::Windows, connection: ConnectionMode::Local, ping_ms: None, last_seen_timestamp: now_ms(), is_host: true };
        let store = Store::init(dir.path(), "t", host).unwrap();
        store.post_message("alice", "d1", "hello @hermes", vec![], Platform::Windows).unwrap();
        run(dir.path(), 7, false).unwrap();
        run(dir.path(), 30, true).unwrap();
        assert!(!dir.path().join(".sentfinder/local/device.key").exists());
        assert!(!dir.path().join(".sentfinder/local/uptime.json").exists());
        assert!(run(&dir.path().join("missing"), 7, true).is_err());
        let report = compute_stats(&store, &StatsOptions::new(7, now_ms())).unwrap();
        assert_eq!(report.totals.messages, 1);
        assert_eq!(report.top_senders[0].who, "alice");
    }
}
