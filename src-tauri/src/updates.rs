//! In-app updates from GitHub Releases (`latest.json`, minisign-signed by the release workflow).
//!
//! `check_update` returns what the update brings (version + release notes) without downloading.
//! `install_update` downloads with progress events (`sf://update-progress`), verifies the
//! signature (done by the updater plugin), stops sync nodes and autopilots cleanly, installs, and
//! relaunches SentFinder. On Windows the NSIS installer runs passively and starts the new version.

use serde::Serialize;
use tauri::{AppHandle, Emitter};
use tauri_plugin_updater::UpdaterExt;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct UpdateInfo {
    pub current_version: String,
    pub version: String,
    /// Release notes (markdown) — "what this update does".
    pub notes: String,
    pub date: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct UpdateProgress {
    /// "downloading" | "installing" | "restarting"
    pub phase: &'static str,
    pub downloaded: u64,
    pub total: Option<u64>,
}

/// Keep only the notes for this release: the workflow publishes the CHANGELOG section, but guard
/// against very long bodies anyway.
pub fn trim_notes(body: Option<&str>) -> String {
    let s = body.unwrap_or("").trim();
    if s.chars().count() <= 6000 {
        return s.to_string();
    }
    let cut: String = s.chars().take(6000).collect();
    format!("{cut}…")
}

pub async fn check(app: &AppHandle) -> Result<Option<UpdateInfo>, String> {
    let updater = app.updater().map_err(|e| e.to_string())?;
    let update = updater.check().await.map_err(|e| e.to_string())?;
    Ok(update.map(|u| UpdateInfo {
        current_version: u.current_version.clone(),
        version: u.version.clone(),
        notes: trim_notes(u.body.as_deref()),
        date: u.date.map(|d| d.to_string()),
    }))
}

pub async fn install(app: &AppHandle, shutdown: impl std::future::Future<Output = ()>) -> Result<(), String> {
    let updater = app.updater().map_err(|e| e.to_string())?;
    let update = updater.check().await.map_err(|e| e.to_string())?.ok_or("SentFinder is already up to date")?;
    let emit = |p: UpdateProgress| {
        let _ = app.emit("sf://update-progress", p);
    };
    let mut downloaded = 0u64;
    let bytes = update
        .download(
            |chunk, total| {
                downloaded += chunk as u64;
                emit(UpdateProgress { phase: "downloading", downloaded, total });
            },
            || {},
        )
        .await
        .map_err(|e| format!("Download failed: {e}"))?;
    emit(UpdateProgress { phase: "installing", downloaded, total: Some(downloaded) });
    // Stop sync nodes and autopilot runs before files are replaced (Windows locks running exes).
    shutdown.await;
    update.install(bytes).map_err(|e| format!("Install failed: {e}"))?;
    emit(UpdateProgress { phase: "restarting", downloaded, total: Some(downloaded) });
    app.restart();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_are_kept_and_capped() {
        assert_eq!(trim_notes(None), "");
        assert_eq!(trim_notes(Some("  ## 0.3.0\n- x \n")), "## 0.3.0\n- x");
        let long = "a".repeat(7000);
        let t = trim_notes(Some(&long));
        assert!(t.ends_with('…') && t.chars().count() == 6001);
    }

    #[test]
    fn progress_json_shape() {
        let v = serde_json::to_value(UpdateProgress { phase: "downloading", downloaded: 5, total: Some(10) }).unwrap();
        assert_eq!(v, serde_json::json!({"phase":"downloading","downloaded":5,"total":10}));
    }
}
