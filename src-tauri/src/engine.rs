//! Signed steering/handoff IPC and the workspace's stall rules.

use crate::{App, Res, err};
use sentfinder_cli::control::{self, ControlAction, ControlRequest};
use sentfinder_core::usage::{self, HandoffRule};
use tauri::State;

#[tauri::command]
pub async fn steer_agent(st: State<'_, App>, workspace_id: String, agent: String, text: String) -> Res<ControlRequest> {
    let root = st.0.workspace_root(&workspace_id).await.map_err(err)?;
    tokio::task::spawn_blocking(move || control::issue_ext(&root, &agent, ControlAction::Steer, "user", "", &text, ""))
        .await.map_err(|e| e.to_string())?.map_err(err)
}

#[tauri::command]
pub async fn handoff_task(st: State<'_, App>, workspace_id: String, agent: String, to: String, note: Option<String>) -> Res<()> {
    let root = st.0.workspace_root(&workspace_id).await.map_err(err)?;
    tokio::task::spawn_blocking(move || {
        control::issue_ext(&root, &agent, ControlAction::Handoff, "user", note.as_deref().unwrap_or(""), "", &to).map(|_| ())
    }).await.map_err(|e| e.to_string())?.map_err(err)
}

#[tauri::command]
pub async fn get_handoff(st: State<'_, App>, workspace_id: String) -> Res<Vec<HandoffRule>> {
    let root = st.0.workspace_root(&workspace_id).await.map_err(err)?;
    tokio::task::spawn_blocking(move || usage::load_handoff_rules(&root)).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn set_handoff(st: State<'_, App>, workspace_id: String, rules: Vec<HandoffRule>, local_agent: Option<String>) -> Res<()> {
    let root = st.0.workspace_root(&workspace_id).await.map_err(err)?;
    tokio::task::spawn_blocking(move || control::configure_handoff_rules(&root, &rules, local_agent.as_deref()))
        .await.map_err(|e| e.to_string())?.map_err(err)
}
