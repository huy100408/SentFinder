//! iOS companion: a sync peer, with no desktop services or process-control IPC.
use super::{allow_assets, err, App, Res};
use crate::runtime::{EmitFn, Manager, WorkspaceSummary};
use sentfinder_cli::control::{self, ControlAction, ControlRequest};
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager as _, State};

#[tauri::command]
async fn mobile_join(app: AppHandle, st: State<'_, App>, code: String) -> Res<WorkspaceSummary> {
    let summary = st.0.join(&code, "").await.map_err(err)?;
    allow_assets(&app, &st.0, &summary.id).await;
    Ok(summary)
}

/// Author is always the human on this device. The receiving runner verifies the signature,
/// freshness and trust against its own local allowlist before it applies the control.
#[tauri::command]
async fn control_agent(
    st: State<'_, App>, workspace_id: String, agent: String, action: String, reason: String,
) -> Res<ControlRequest> {
    let action = match action.as_str() {
        "pause" => ControlAction::Pause,
        "resume" => ControlAction::Resume,
        "stop_run" => ControlAction::StopRun,
        _ => return Err("Unsupported companion control".into()),
    };
    let root = st.0.workspace_root(&workspace_id).await.map_err(err)?;
    tauri::async_runtime::spawn_blocking(move || control::issue(&root, &agent, action, "user", &reason))
        .await
        .map_err(|e| e.to_string())?
        .map_err(err)
}

#[tauri::command]
async fn steer_agent(st: State<'_, App>, workspace_id: String, agent: String, text: String) -> Res<ControlRequest> {
    let root = st.0.workspace_root(&workspace_id).await.map_err(err)?;
    tauri::async_runtime::spawn_blocking(move || {
        control::issue_ext(&root, &agent, ControlAction::Steer, "user", "", &text, "")
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(err)
}

#[tauri::mobile_entry_point]
pub fn run() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::new("info,iroh=warn"))
        .try_init();

    tauri::Builder::default()
        .plugin(tauri_plugin_notification::init())
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            let handle = app.handle().clone();
            let emit: EmitFn = Arc::new(move |name, payload| {
                let _ = handle.emit(name, payload);
            });
            let manager = Manager::new(data_dir, true, emit);
            app.manage(App(manager.clone()));
            tauri::async_runtime::spawn(async move {
                manager.spawn_activity_poller();
                manager.start_all().await;
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            crate::list_workspaces,
            mobile_join,
            crate::open_workspace,
            crate::get_workspace_state,
            crate::read_feed,
            crate::post_message,
            crate::list_activity,
            crate::decide_approval,
            // Phone-safe signed gates: review + sign only. Owner-side consume/Away/pairing stay desktop.
            crate::gates::gate_list,
            crate::gates::gate_get,
            crate::gates::gate_decide,
            crate::gates::pairing_phone_info,
            crate::gates::pairing_trust_owner,
            control_agent,
            steer_agent,
            crate::stats::get_stats,
        ])
        .build(tauri::generate_context!())
        .expect("error while building SentFinder companion")
        .run(|app, event| {
            if matches!(event, tauri::RunEvent::Exit) && let Some(state) = app.try_state::<App>() {
                tauri::async_runtime::block_on(state.0.shutdown());
            }
        });
}
