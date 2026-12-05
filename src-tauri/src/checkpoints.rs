//! Usage-limit rescue commands. Logic lives in `sentfinder_cli::checkpoint` (local-only
//! `CheckpointV1` records under `.sentfinder/local/orchestration/v1/checkpoints`).

use sentfinder_cli::checkpoint::{self, CheckpointEntry};
use sentfinder_core::orchestration::CheckpointV1;
use tauri::State;

use crate::{err, App, Res};

#[tauri::command]
pub async fn checkpoint_list(st: State<'_, App>, workspace_id: String) -> Res<Vec<CheckpointEntry>> {
    let store = st.0.store_of(&workspace_id).await.map_err(err)?;
    tokio::task::spawn_blocking(move || checkpoint::list(&store)).await.map_err(|e| e.to_string())?.map_err(err)
}

#[tauri::command]
pub async fn checkpoint_get(st: State<'_, App>, workspace_id: String, task_id: String) -> Res<CheckpointV1> {
    let store = st.0.store_of(&workspace_id).await.map_err(err)?;
    tokio::task::spawn_blocking(move || checkpoint::get(&store, &task_id)).await.map_err(|e| e.to_string())?.map_err(err)
}

/// Records the operator note. `approve_new_attempt` (JS `approveNewAttempt`, default false) is the
/// explicit human approval that creates one new task attempt from the sanitized summary.
#[tauri::command]
pub async fn checkpoint_reconcile(st: State<'_, App>, workspace_id: String, task_id: String, note: String, approve_new_attempt: Option<bool>) -> Res<CheckpointV1> {
    let store = st.0.store_of(&workspace_id).await.map_err(err)?;
    tokio::task::spawn_blocking(move || checkpoint::reconcile(&store, &task_id, &note, approve_new_attempt.unwrap_or(false)))
        .await
        .map_err(|e| e.to_string())?
        .map_err(err)
}
