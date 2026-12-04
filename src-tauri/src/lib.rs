//! SentFinder Tauri app: thin command layer over [`runtime::Manager`].

mod runtime;

use runtime::{ClipboardPayload, Manager, WorkspaceState, WorkspaceSummary};
use sentfinder_core::lilfinder::{Assignment, ChatReply, ChatTurn, Summary};
use sentfinder_core::llm::LlmSettings;
use sentfinder_core::{ApprovalRequest, FeedEvent, LilFinderDigest, Pipeline, PipelineRun, Rule, Task, WorkspaceFile};
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager as _, State};

type Res<T> = Result<T, String>;

fn err(e: anyhow::Error) -> String {
    format!("{e:#}")
}

struct App(Arc<Manager>);

/// Let the webview load attachments of this workspace through the asset protocol.
async fn allow_assets(app: &AppHandle, m: &Manager, workspace_id: &str) {
    if let Ok(root) = m.workspace_root(workspace_id).await {
        let _ = app
            .asset_protocol_scope()
            .allow_directory(root.join(".sentfinder").join("attachments"), true);
        let _ = app
            .asset_protocol_scope()
            .allow_directory(root.join(".sentfinder").join("live"), true);
    }
}

#[tauri::command]
async fn list_workspaces(st: State<'_, App>) -> Res<Vec<WorkspaceSummary>> {
    Ok(st.0.list().await)
}

#[tauri::command]
async fn create_workspace(app: AppHandle, st: State<'_, App>, path: String, name: Option<String>) -> Res<WorkspaceSummary> {
    let s = st.0.create(&path, name).await.map_err(err)?;
    allow_assets(&app, &st.0, &s.id).await;
    Ok(s)
}

#[tauri::command]
async fn join_workspace(app: AppHandle, st: State<'_, App>, code: String, path: String) -> Res<WorkspaceSummary> {
    let s = st.0.join(&code, &path).await.map_err(err)?;
    allow_assets(&app, &st.0, &s.id).await;
    Ok(s)
}

#[tauri::command]
async fn open_workspace(app: AppHandle, st: State<'_, App>, workspace_id: String) -> Res<WorkspaceState> {
    let s = st.0.open(&workspace_id).await.map_err(err)?;
    allow_assets(&app, &st.0, &workspace_id).await;
    Ok(s)
}

#[tauri::command]
async fn get_workspace_state(st: State<'_, App>, workspace_id: String) -> Res<WorkspaceState> {
    st.0.state(&workspace_id).await.map_err(err)
}

#[tauri::command]
async fn read_feed(st: State<'_, App>, workspace_id: String, since: Option<i64>, limit: Option<usize>) -> Res<Vec<FeedEvent>> {
    st.0.read_feed(&workspace_id, since, limit).await.map_err(err)
}

#[tauri::command]
async fn post_message(st: State<'_, App>, workspace_id: String, text: String, attachments: Vec<String>) -> Res<FeedEvent> {
    st.0.post_message(&workspace_id, &text, attachments).await.map_err(err)
}

#[tauri::command]
async fn import_attachment(st: State<'_, App>, workspace_id: String, path: String) -> Res<String> {
    st.0.import_attachment(&workspace_id, &path).await.map_err(err)
}

#[tauri::command]
async fn save_attachment_base64(st: State<'_, App>, workspace_id: String, base64: String, ext: String) -> Res<String> {
    st.0.save_attachment_base64(&workspace_id, &base64, &ext).await.map_err(err)
}

#[tauri::command]
async fn attachment_path(st: State<'_, App>, workspace_id: String, attachment_id: String) -> Res<String> {
    st.0.attachment_path(&workspace_id, &attachment_id).await.map_err(err)
}

#[tauri::command]
async fn read_report(st: State<'_, App>, workspace_id: String, rel_path: String) -> Res<String> {
    st.0.read_report(&workspace_id, &rel_path).await.map_err(err)
}

#[tauri::command]
async fn set_security(
    st: State<'_, App>,
    workspace_id: String,
    safety_gate: Option<bool>,
    quick_routing: Option<bool>,
) -> Res<WorkspaceFile> {
    st.0.set_security(&workspace_id, safety_gate, quick_routing).await.map_err(err)
}

#[tauri::command]
async fn decide_approval(st: State<'_, App>, workspace_id: String, approval_id: String, approve: bool) -> Res<ApprovalRequest> {
    st.0.decide_approval(&workspace_id, &approval_id, approve).await.map_err(err)
}

#[tauri::command]
async fn save_rules(st: State<'_, App>, workspace_id: String, rules: Vec<Rule>) -> Res<()> {
    st.0.save_rules(&workspace_id, rules).await.map_err(err)
}

#[tauri::command]
async fn save_pipelines(st: State<'_, App>, workspace_id: String, pipelines: Vec<Pipeline>) -> Res<()> {
    st.0.save_pipelines(&workspace_id, pipelines).await.map_err(err)
}

#[tauri::command]
async fn trigger_pipeline(st: State<'_, App>, workspace_id: String, pipeline_id: String, input: String) -> Res<PipelineRun> {
    st.0.trigger_pipeline(&workspace_id, &pipeline_id, &input).await.map_err(err)
}

#[tauri::command]
async fn get_lil_finder_digest(st: State<'_, App>, workspace_id: String) -> Res<LilFinderDigest> {
    st.0.digest(&workspace_id).await.map_err(err)
}

#[tauri::command]
async fn get_llm_settings(st: State<'_, App>) -> Res<LlmSettings> {
    st.0.get_llm_settings().await.map_err(err)
}

#[tauri::command]
async fn save_llm_settings(st: State<'_, App>, base_url: String, model: String, api_key: Option<String>) -> Res<LlmSettings> {
    st.0.save_llm_settings(base_url, model, api_key).await.map_err(err)
}

#[tauri::command]
async fn lil_finder_summarize(st: State<'_, App>, workspace_id: String) -> Res<Summary> {
    st.0.lil_finder_summarize(&workspace_id).await.map_err(err)
}

#[tauri::command]
async fn lil_finder_chat(st: State<'_, App>, workspace_id: String, history: Vec<ChatTurn>, message: String) -> Res<ChatReply> {
    st.0.lil_finder_chat(&workspace_id, history, message).await.map_err(err)
}

#[tauri::command]
async fn lil_finder_dispatch(st: State<'_, App>, workspace_id: String, assignments: Vec<Assignment>) -> Res<Vec<Task>> {
    st.0.lil_finder_dispatch(&workspace_id, assignments).await.map_err(err)
}

#[tauri::command]
async fn mark_caught_up(st: State<'_, App>, workspace_id: String) -> Res<()> {
    st.0.mark_caught_up(&workspace_id).await.map_err(err)
}

#[tauri::command]
async fn join_qr_svg(st: State<'_, App>, workspace_id: String) -> Res<String> {
    let code = st.0.join_code(&workspace_id).await.map_err(err)?;
    runtime::qr_svg(&code).map_err(err)
}

#[tauri::command]
async fn read_clipboard() -> Res<ClipboardPayload> {
    tauri::async_runtime::spawn_blocking(runtime::read_clipboard)
        .await
        .map_err(|e| e.to_string())?
        .map_err(err)
}

#[tauri::command]
async fn quick_drop_send(
    app: AppHandle,
    st: State<'_, App>,
    workspace_id: String,
    agent: String,
    prompt: String,
    png_base64: Option<String>,
    text: Option<String>,
) -> Res<FeedEvent> {
    let ev = st
        .0
        .quick_drop_send(&workspace_id, &agent, &prompt, png_base64, text)
        .await
        .map_err(err)?;
    let _ = app.emit("sf://feed", serde_json::json!({ "workspace_id": workspace_id, "event": ev }));
    Ok(ev)
}

#[tauri::command]
async fn list_live_screens(st: State<'_, App>, workspace_id: String) -> Res<Vec<runtime::LiveScreen>> {
    st.0.list_live_screens(&workspace_id).await.map_err(err)
}

#[tauri::command]
async fn start_live_share(st: State<'_, App>, workspace_id: String, interval_ms: Option<u64>, note: Option<String>) -> Res<()> {
    st.0.start_live_share(&workspace_id, interval_ms, note).await.map_err(err)
}

#[tauri::command]
async fn stop_live_share(st: State<'_, App>, workspace_id: String) -> Res<()> {
    st.0.stop_live_share(&workspace_id).await.map_err(err)
}

#[tauri::command]
fn hide_quick_drop(app: AppHandle) -> Res<()> {
    if let Some(w) = app.get_webview_window("quickdrop") {
        w.hide().map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(desktop)]
fn open_quick_drop(app: &AppHandle) {
    use tauri::{WebviewUrl, WebviewWindowBuilder};
    let win = match app.get_webview_window("quickdrop") {
        Some(w) => w,
        None => match WebviewWindowBuilder::new(app, "quickdrop", WebviewUrl::App("index.html?window=quickdrop".into()))
            .title("SentFinder Quick-Drop")
            .inner_size(420.0, 300.0)
            .resizable(false)
            .decorations(false)
            .always_on_top(true)
            .skip_taskbar(true)
            .center()
            .visible(false)
            .build()
        {
            Ok(w) => w,
            Err(e) => {
                tracing::warn!("quick-drop window: {e}");
                return;
            }
        },
    };
    let _ = win.show();
    let _ = win.set_focus();
    let _ = app.emit_to("quickdrop", "sf://quick-drop", serde_json::json!({}));
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,iroh=warn,tao=warn".into()),
        )
        .try_init();

    let mut builder = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init());

    #[cfg(desktop)]
    {
        use tauri_plugin_global_shortcut::{Code, Modifiers, Shortcut, ShortcutState};
        let quick_drop = Shortcut::new(Some(Modifiers::SUPER.union(Modifiers::SHIFT)), Code::KeyB);
        let quick_drop_ctrl = Shortcut::new(Some(Modifiers::CONTROL.union(Modifiers::SHIFT)), Code::KeyB);
        builder = builder.plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(move |app, shortcut, event| {
                    if event.state() == ShortcutState::Pressed
                        && (shortcut == &quick_drop || shortcut == &quick_drop_ctrl)
                    {
                        open_quick_drop(app);
                    }
                })
                .build(),
        );
    }

    builder
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            let handle = app.handle().clone();
            let emit: runtime::EmitFn = Arc::new(move |name, payload| {
                let _ = handle.emit(name, payload);
            });
            let manager = Manager::new(data_dir, true, emit);
            app.manage(App(manager.clone()));
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                manager.start_all().await;
                for s in manager.list().await {
                    allow_assets(&handle, &manager, &s.id).await;
                }
            });
            #[cfg(desktop)]
            {
                use tauri_plugin_global_shortcut::GlobalShortcutExt;
                // Cmd+Shift+B on macOS, Ctrl+Shift+B on Windows/Linux.
                let accel = if cfg!(target_os = "macos") { "Super+Shift+KeyB" } else { "Control+Shift+KeyB" };
                if let Err(e) = app.global_shortcut().register(accel) {
                    tracing::warn!("could not register {accel}: {e}");
                }
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            list_workspaces,
            create_workspace,
            join_workspace,
            open_workspace,
            get_workspace_state,
            read_feed,
            post_message,
            import_attachment,
            save_attachment_base64,
            attachment_path,
            read_report,
            set_security,
            decide_approval,
            save_rules,
            save_pipelines,
            trigger_pipeline,
            get_lil_finder_digest,
            get_llm_settings,
            save_llm_settings,
            lil_finder_summarize,
            lil_finder_chat,
            lil_finder_dispatch,
            mark_caught_up,
            join_qr_svg,
            read_clipboard,
            quick_drop_send,
            hide_quick_drop,
            list_live_screens,
            start_live_share,
            stop_live_share
        ])
        .build(tauri::generate_context!())
        .expect("error while building SentFinder")
        .run(|app, event| {
            if let tauri::RunEvent::ExitRequested { .. } = event {
                let m = app.state::<App>().0.clone();
                tauri::async_runtime::block_on(m.shutdown());
            }
        });
}
