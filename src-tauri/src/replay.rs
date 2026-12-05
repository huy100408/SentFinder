//! Tauri commands for run replay: read the per-run step log, export it as redacted Markdown,
//! save it to a file, or share it into the workspace feed. The logic lives in
//! `sentfinder_core::replay`; this file only resolves the workspace and talks to the UI.

use std::path::PathBuf;

use sentfinder_core::replay::{self, RunLog};
use sentfinder_core::FeedEvent;
use serde_json::json;
use tauri::{AppHandle, Emitter, State};

use crate::{err, App, Res};

async fn load(st: &App, workspace_id: &str, agent: &str, started_ms: i64) -> Res<(PathBuf, String, RunLog)> {
    let agent = replay::normalize_agent(agent).map_err(err)?;
    let root = st.0.workspace_root(workspace_id).await.map_err(err)?;
    let (r, a) = (root.clone(), agent.clone());
    let log = tokio::task::spawn_blocking(move || replay::load_run_log(&r, &a, started_ms))
        .await
        .map_err(|e| e.to_string())?
        .map_err(err)?;
    Ok((root, agent, log))
}

/// The full step log of one finished run on this device (`{record, steps}`).
#[tauri::command]
pub async fn get_run_log(st: State<'_, App>, workspace_id: String, agent: String, started_ms: i64) -> Res<RunLog> {
    Ok(load(&st, &workspace_id, &agent, started_ms).await?.2)
}

/// Redacted Markdown of a run (no raw command output).
#[tauri::command]
pub async fn run_markdown(st: State<'_, App>, workspace_id: String, agent: String, started_ms: i64) -> Res<String> {
    let (_, agent, log) = load(&st, &workspace_id, &agent, started_ms).await?;
    Ok(replay::render_markdown(&agent, &log))
}

/// Ask where to save the Markdown and write it. Returns the chosen path, or `null` when cancelled.
#[tauri::command]
pub async fn save_run_markdown(app: AppHandle, st: State<'_, App>, workspace_id: String, agent: String, started_ms: i64) -> Res<Option<String>> {
    let (_, agent, log) = load(&st, &workspace_id, &agent, started_ms).await?;
    let md = replay::render_markdown(&agent, &log);
    #[cfg(desktop)]
    {
        use tauri_plugin_dialog::DialogExt;
        let name = format!("run-replay-{agent}-{started_ms}.md");
        let picked = tauri::async_runtime::spawn_blocking(move || app.dialog().file().set_file_name(name).add_filter("Markdown", &["md"]).blocking_save_file())
            .await
            .map_err(|e| e.to_string())?;
        let Some(path) = picked else { return Ok(None) };
        let path = path.into_path().map_err(|e| e.to_string())?;
        std::fs::write(&path, md).map_err(|e| format!("could not write {}: {e}", path.display()))?;
        Ok(Some(path.display().to_string()))
    }
    #[cfg(not(desktop))]
    {
        let _ = (app, md);
        Err("Saving files is only available on desktop".into())
    }
}

/// Post `📼 Run replay: @agent — <summary>` with the redacted Markdown attached.
#[tauri::command]
pub async fn share_run(app: AppHandle, st: State<'_, App>, workspace_id: String, agent: String, started_ms: i64, expected_markdown: Option<String>) -> Res<FeedEvent> {
    let (_, agent, log) = load(&st, &workspace_id, &agent, started_ms).await?;
    if expected_markdown.is_some_and(|preview| preview != replay::render_markdown(&agent, &log)) {
        return Err("The replay changed. Preview it again before sharing.".into());
    }
    let store = st.0.store_of(&workspace_id).await.map_err(err)?;
    let device_id = st.0.device_id_of(&workspace_id).await.map_err(err)?;
    let author = format!("user@{}", crate::runtime::device_name());
    let ev = tokio::task::spawn_blocking(move || replay::share_to_workspace(&store, &author, &device_id, &agent, &log))
        .await
        .map_err(|e| e.to_string())?
        .map_err(err)?;
    let _ = app.emit("sf://feed", json!({ "workspace_id": workspace_id, "event": ev }));
    let _ = app.emit("sf://state", json!({ "workspace_id": workspace_id }));
    Ok(ev)
}

/// Read only content-addressed Markdown replay attachments. Never accept a path from the feed.
#[tauri::command]
pub async fn read_shared_run(st: State<'_, App>, workspace_id: String, attachment_id: String) -> Res<String> {
    let store = st.0.store_of(&workspace_id).await.map_err(err)?;
    tokio::task::spawn_blocking(move || replay::read_shared_run(&store, &attachment_id))
        .await.map_err(|e| e.to_string())?.map_err(err)
}
