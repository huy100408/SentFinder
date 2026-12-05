//! SentFinder Tauri app: thin command layer over [`runtime::Manager`] and [`services::Services`].

#[cfg(desktop)]
mod permissions;
#[cfg(desktop)]
mod drop_handoff;
#[cfg(desktop)]
mod engine;
#[cfg(desktop)]
pub mod notify;
#[cfg(desktop)]
mod replay;
#[cfg(mobile)]
mod mobile;
#[cfg(mobile)]
pub use mobile::run;
mod runtime;
#[cfg(desktop)]
mod schedules;
#[cfg(desktop)]
mod services;
mod stats;
#[cfg(desktop)]
mod templates;
#[cfg(desktop)]
mod voice_summary;
#[cfg(desktop)]
mod updates;
#[cfg(desktop)]
mod orchestration;
#[cfg(desktop)]
mod recipes;
#[cfg(desktop)]
mod deliveries;
#[cfg(desktop)]
mod task_runs;
#[cfg(desktop)]
mod checkpoints;
#[cfg(desktop)]
mod recap;
mod gates;
#[cfg(desktop)]
mod pairing;

#[cfg(desktop)]
use permissions::Permission;
use runtime::{ClipboardPayload, Manager, SyncStatus, WorkspaceState, WorkspaceSummary};
#[cfg(desktop)]
use sentfinder_cli::autopilot::RunRecord;
#[cfg(desktop)]
use sentfinder_cli::control::{ControlRequest, TrustEntry};
use sentfinder_core::activity::AgentActivity;
use sentfinder_core::lilfinder::{Assignment, ChatReply, ChatTurn, Summary};
use sentfinder_core::llm::LlmSettings;
use sentfinder_core::{ApprovalRequest, FeedEvent, LilFinderDigest, Pipeline, PipelineRun, Rule, Task, WorkspaceFile};
#[cfg(desktop)]
use services::{AgentCli, AutopilotStatus, Services, StartupStatus};
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager as _, State};

type Res<T> = Result<T, String>;

fn err(e: anyhow::Error) -> String {
    format!("{e:#}")
}

struct App(Arc<Manager>);
#[cfg(desktop)]
struct Svc(Arc<Services>);

/// Let the webview load attachments of this workspace through the asset protocol.
async fn allow_assets(app: &AppHandle, m: &Manager, workspace_id: &str) {
    if let Ok(root) = m.workspace_root(workspace_id).await {
        let _ = app
            .asset_protocol_scope()
            .allow_directory(root.join(".sentfinder").join("attachments"), true);
        #[cfg(desktop)]
        let _ = app
            .asset_protocol_scope()
            .allow_directory(root.join(".sentfinder").join("live"), true);
    }
}

/// Called by `main` before the app starts: runs the one-shot permission probe if requested.
#[cfg(desktop)]
pub fn run_permission_probe_if_requested() -> bool {
    permissions::run_probe_if_requested()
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
async fn get_voice_settings() -> Res<sentfinder_core::voice::VoiceSettings> {
    tokio::task::spawn_blocking(sentfinder_core::voice::get_settings)
        .await.map_err(|_| "Could not read Voice settings.".to_owned())?.map_err(err)
}

#[tauri::command]
async fn set_voice_key(key: Option<String>) -> Res<sentfinder_core::voice::VoiceSettings> {
    tokio::task::spawn_blocking(move || sentfinder_core::voice::set_key(key))
        .await.map_err(|_| "Could not save Voice settings.".to_owned())?.map_err(err)
}

#[tauri::command]
async fn speak_finder_reply(text: String) -> Res<tauri::ipc::Response> {
    tokio::task::spawn_blocking(move || sentfinder_core::voice::speak(&text))
        .await.map_err(|_| "Could not generate speech.".to_owned())?
        .map(tauri::ipc::Response::new).map_err(err)
}

#[tauri::command]
async fn get_llm_settings(st: State<'_, App>) -> Res<LlmSettings> {
    st.0.get_llm_settings().await.map_err(err)
}

#[tauri::command]
async fn save_llm_settings(st: State<'_, App>, base_url: String, model: String, api_key: Option<String>, fallback_model: Option<String>) -> Res<LlmSettings> {
    st.0.save_llm_settings(base_url, model, api_key, fallback_model).await.map_err(err)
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

#[cfg(desktop)]
#[tauri::command]
async fn list_live_screens(st: State<'_, App>, workspace_id: String) -> Res<Vec<runtime::LiveScreen>> {
    st.0.list_live_screens(&workspace_id).await.map_err(err)
}

#[cfg(desktop)]
#[tauri::command]
async fn start_live_share(st: State<'_, App>, workspace_id: String, interval_ms: Option<u64>, note: Option<String>) -> Res<()> {
    st.0.start_live_share(&workspace_id, interval_ms, note).await.map_err(err)
}

#[cfg(desktop)]
#[tauri::command]
async fn stop_live_share(st: State<'_, App>, workspace_id: String) -> Res<()> {
    st.0.stop_live_share(&workspace_id).await.map_err(err)
}

#[tauri::command]
async fn list_activity(st: State<'_, App>, workspace_id: String) -> Res<Vec<AgentActivity>> {
    st.0.list_activity(&workspace_id).await.map_err(err)
}

#[tauri::command]
async fn sync_status(st: State<'_, App>) -> Res<Vec<SyncStatus>> {
    Ok(st.0.sync_status().await)
}

#[cfg(desktop)]
#[tauri::command]
async fn detect_agent_clis(svc: State<'_, Svc>) -> Res<Vec<AgentCli>> {
    let svc = svc.0.clone();
    tauri::async_runtime::spawn_blocking(move || svc.detect_agent_clis()).await.map_err(|e| e.to_string())
}

#[cfg(desktop)]
#[tauri::command]
async fn list_autopilots(svc: State<'_, Svc>, workspace_id: String) -> Res<Vec<AutopilotStatus>> {
    svc.0.list_autopilots(&workspace_id).await.map_err(err)
}

#[cfg(desktop)]
#[tauri::command]
async fn set_autopilot(
    svc: State<'_, Svc>,
    workspace_id: String,
    agent: String,
    command: Vec<String>,
    enabled: bool,
) -> Res<AutopilotStatus> {
    svc.0.set_autopilot(&workspace_id, &agent, command, enabled).await.map_err(err)
}

/// Set (or clear with null) the model and run timeout (seconds) of a configured autopilot.
#[cfg(desktop)]
#[tauri::command]
async fn set_autopilot_options(
    svc: State<'_, Svc>,
    workspace_id: String,
    agent: String,
    model: Option<String>,
    timeout_secs: Option<u64>,
) -> Res<()> {
    svc.0.set_autopilot_options(&workspace_id, &agent, model, timeout_secs).await.map_err(err)
}

/// Ask `agent`'s autopilot (any device) to `pause` | `resume` | `stop_run`; signed with this device's key.
#[cfg(desktop)]
#[tauri::command]
async fn control_agent(svc: State<'_, Svc>, workspace_id: String, agent: String, action: String, reason: String) -> Res<ControlRequest> {
    svc.0.control_agent(&workspace_id, &agent, &action, &reason).await.map_err(err)
}

#[cfg(desktop)]
#[tauri::command]
async fn list_trusted(svc: State<'_, Svc>, workspace_id: String) -> Res<Vec<TrustEntry>> {
    svc.0.list_trusted(&workspace_id).await.map_err(err)
}

#[cfg(desktop)]
#[tauri::command]
async fn set_trusted(svc: State<'_, Svc>, workspace_id: String, agent: String, device_id: String, trusted: bool) -> Res<()> {
    svc.0.set_trusted(&workspace_id, &agent, &device_id, trusted).await.map_err(err)
}

#[cfg(desktop)]
#[tauri::command]
async fn list_runs(svc: State<'_, Svc>, workspace_id: String, agent: String) -> Res<Vec<RunRecord>> {
    svc.0.list_runs(&workspace_id, &agent).await.map_err(err)
}

#[cfg(desktop)]
#[tauri::command]
async fn local_device_id(svc: State<'_, Svc>, workspace_id: String) -> Res<String> {
    svc.0.local_device_id(&workspace_id).await.map_err(err)
}

/// Relaunch the app (e.g. after granting Screen Recording, which only applies to a new process).
#[tauri::command]
fn restart_app(app: AppHandle) {
    app.restart();
}

#[cfg(desktop)]
#[tauri::command]
async fn remove_autopilot(svc: State<'_, Svc>, workspace_id: String, agent: String) -> Res<()> {
    svc.0.remove_autopilot(&workspace_id, &agent).await.map_err(err)
}

/// Terminate the external process (`sentfinder serve` / `sentfinder autopilot`) and run it in the app.
#[cfg(desktop)]
#[tauri::command]
async fn take_over(svc: State<'_, Svc>, workspace_id: String, what: String, agent: Option<String>) -> Res<()> {
    svc.0.take_over(&workspace_id, &what, agent).await.map_err(err)
}

#[cfg(desktop)]
#[tauri::command]
async fn startup_status(svc: State<'_, Svc>) -> Res<StartupStatus> {
    Ok(svc.0.startup_status().await)
}

/// Start everything (idempotent) and return the final status; progress arrives as `sf://startup`.
#[cfg(desktop)]
#[tauri::command]
async fn run_startup(svc: State<'_, Svc>) -> Res<StartupStatus> {
    Ok(svc.0.run_startup().await)
}

#[cfg(desktop)]
#[tauri::command]
async fn get_permissions(svc: State<'_, Svc>) -> Res<Vec<Permission>> {
    let svc = svc.0.clone();
    tauri::async_runtime::spawn_blocking(move || svc.permissions()).await.map_err(|e| e.to_string())
}

/// Ask the OS for a permission (system prompt) and return the refreshed list.
#[cfg(desktop)]
#[tauri::command]
async fn request_permission(app: AppHandle, svc: State<'_, Svc>, id: String) -> Res<Vec<Permission>> {
    if !permissions::is_known(&id) {
        return Err(format!("unknown permission {id}"));
    }
    let svc = svc.0.clone();
    let data_dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn_blocking(move || -> Res<Vec<Permission>> {
        if id == permissions::NOTIFICATIONS {
            // The first notification is what makes macOS show its permission prompt.
            use tauri_plugin_notification::NotificationExt;
            app.notification()
                .builder()
                .title("SentFinder")
                .body("Notifications are on — you'll see agent activity here.")
                .show()
                .map_err(|e| e.to_string())?;
            let mut st = permissions::load_state(&data_dir);
            st.notifications_requested = true;
            permissions::save_state(&data_dir, &st).map_err(err)?;
        } else {
            permissions::request_system_permission(&id);
        }
        Ok(svc.permissions())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(desktop)]
#[tauri::command]
async fn open_permission_settings(id: String) -> Res<()> {
    tauri::async_runtime::spawn_blocking(move || permissions::open_settings(&id)).await.map_err(|e| e.to_string())?
}

#[cfg(desktop)]
#[tauri::command]
fn get_autostart(app: AppHandle) -> Res<bool> {
    use tauri_plugin_autostart::ManagerExt;
    app.autolaunch().is_enabled().map_err(|e| e.to_string())
}

#[cfg(desktop)]
#[tauri::command]
fn set_autostart(app: AppHandle, enabled: bool) -> Res<bool> {
    use tauri_plugin_autostart::ManagerExt;
    let l = app.autolaunch();
    if enabled { l.enable() } else { l.disable() }.map_err(|e| e.to_string())?;
    l.is_enabled().map_err(|e| e.to_string())
}

#[cfg(mobile)]
#[tauri::command]
fn get_autostart() -> Res<bool> {
    Ok(false)
}

#[cfg(mobile)]
#[tauri::command]
fn set_autostart(_enabled: bool) -> Res<bool> {
    Err("Launch at login is only available on desktop".into())
}

/// First launch of a release build turns "launch at login" on (once; the user can turn it off).
/// Debug builds never register themselves. Returns whether autostart should be enabled now.
#[cfg(desktop)]
fn autostart_first_run(marker: &std::path::Path, debug_build: bool) -> bool {
    if debug_build || marker.exists() {
        return false;
    }
    if let Some(dir) = marker.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    std::fs::write(marker, b"1").is_ok()
}

#[cfg(desktop)]
fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

/// Menu-bar / system-tray icon: click shows the window; the menu has Show and Quit.
#[cfg(desktop)]
fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    use tauri::menu::{Menu, MenuItem};
    use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
    let show = MenuItem::with_id(app, "show", "Show SentFinder", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit SentFinder", true, None::<&str>)?;
    let clipboard = MenuItem::with_id(app, "clipboard-picker", "Send clipboard to device…", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &clipboard, &quit])?;
    let mut tray = TrayIconBuilder::with_id("main")
        .tooltip("SentFinder")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "show" => show_main(app),
            "clipboard-picker" => drop_handoff::open_picker(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                show_main(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}

/// Stop autopilots (killing running agents), then the sync nodes. Safe to call twice.
#[cfg(desktop)]
fn shutdown_services(app: &AppHandle) {
    let (Some(m), Some(s)) = (app.try_state::<App>(), app.try_state::<Svc>()) else { return };
    let (m, s) = (m.0.clone(), s.0.clone());
    tauri::async_runtime::block_on(async move {
        s.shutdown().await;
        m.shutdown().await;
    });
}

/// Is a newer SentFinder published? `null` when up to date (or on mobile).
#[tauri::command]
async fn check_update(app: AppHandle) -> Res<Option<serde_json::Value>> {
    #[cfg(desktop)]
    {
        let info = updates::check(&app).await?;
        Ok(info.map(|i| serde_json::to_value(i).unwrap_or_default()))
    }
    #[cfg(not(desktop))]
    {
        let _ = app;
        Ok(None)
    }
}

/// Download, verify and install the update, then relaunch. Progress: `sf://update-progress`.
#[tauri::command]
async fn install_update(app: AppHandle) -> Res<()> {
    #[cfg(desktop)]
    {
        let h = app.clone();
        let shutdown = async move {
            let (Some(m), Some(s)) = (h.try_state::<App>(), h.try_state::<Svc>()) else { return };
            let (m, s) = (m.0.clone(), s.0.clone());
            s.shutdown().await;
            m.shutdown().await;
        };
        updates::install(&app, shutdown).await
    }
    #[cfg(not(desktop))]
    {
        let _ = app;
        Err("Updates are installed from the iPhone app file".into())
    }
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

#[cfg(desktop)]
pub fn run() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,iroh=warn,tao=warn".into()),
        )
        .try_init();

    // Launched at login (`--background`): run everything, keep the window hidden.
    let background = std::env::args().any(|a| a == "--background");

    let mut builder = tauri::Builder::default();

    // Must be the first plugin: a second launch focuses the running app instead of starting another.
    #[cfg(desktop)]
    {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            if !args.iter().any(|a| a == "--background") {
                show_main(app);
            }
        }));
    }

    builder = builder.plugin(tauri_plugin_dialog::init()).plugin(tauri_plugin_notification::init());
    #[cfg(desktop)]
    {
        builder = builder.plugin(tauri_plugin_updater::Builder::new().build());
    }

    #[cfg(desktop)]
    {
        use tauri_plugin_global_shortcut::{Code, Modifiers, Shortcut, ShortcutState};
        let quick_drop = Shortcut::new(Some(Modifiers::SUPER.union(Modifiers::SHIFT)), Code::KeyB);
        let quick_drop_ctrl = Shortcut::new(Some(Modifiers::CONTROL.union(Modifiers::SHIFT)), Code::KeyB);
        let clipboard = drop_handoff::clipboard_shortcut();
        builder = builder
            .plugin(
                tauri_plugin_global_shortcut::Builder::new()
                    .with_handler(move |app, shortcut, event| {
                        if event.state() != ShortcutState::Pressed {
                            return;
                        }
                        if shortcut == &clipboard {
                            drop_handoff::open_picker(app);
                        } else if shortcut == &quick_drop || shortcut == &quick_drop_ctrl {
                            open_quick_drop(app);
                        }
                    })
                    .build(),
            )
            .plugin(tauri_plugin_autostart::init(
                tauri_plugin_autostart::MacosLauncher::LaunchAgent,
                Some(vec!["--background"]),
            ))
            // Closing the main window only hides it: sync nodes and autopilots keep running.
            // The Dock icon / Cmd+Tab (macOS Reopen) and the tray bring it back.
            .on_window_event(|window, event| {
                if let tauri::WindowEvent::CloseRequested { api, .. } = event
                    && window.label() == "main"
                {
                    api.prevent_close();
                    let _ = window.hide();
                }

            });
    }

    builder
        .setup(move |app| {
            let data_dir = app.path().app_data_dir()?;
            let handle = app.handle().clone();
            // Native approval notifications hook the same event stream as the UI.
            let notifier = notify::Notifier::new(handle.clone(), data_dir.clone());

            let emit: runtime::EmitFn = Arc::new(move |name, payload| {
                notifier.on_event(name, &payload);
                let _ = handle.emit(name, payload);
            });
            let manager = Manager::new(data_dir.clone(), true, emit.clone());
            let perm_dir = data_dir.clone();
            let svc = Services::new(
                manager.clone(),
                data_dir.clone(),
                emit,
                services::quick_path_env(),
                Arc::new(move || {
                    let mut p = permissions::system_permissions();
                    p.push(permissions::notifications_permission(permissions::load_state(&perm_dir).notifications_requested));
                    p
                }),
            );
            app.manage(App(manager.clone()));
            app.manage(Svc(svc.clone()));

            #[cfg(desktop)]
            {
                if let Err(e) = build_tray(app.handle()) {
                    tracing::warn!("tray icon unavailable: {e}");
                }
                if autostart_first_run(&data_dir.join("autostart-initialized"), cfg!(debug_assertions)) {
                    use tauri_plugin_autostart::ManagerExt;
                    if let Err(e) = app.autolaunch().enable() {
                        tracing::warn!("could not enable launch at login: {e}");
                    }
                }
                if background && let Some(w) = app.get_webview_window("main") {
                    let _ = w.hide();
                }
                use tauri_plugin_global_shortcut::GlobalShortcutExt;
                // Cmd+Shift+B on macOS, Ctrl+Shift+B on Windows/Linux.
                let accel = if cfg!(target_os = "macos") { "Super+Shift+KeyB" } else { "Control+Shift+KeyB" };
                if let Err(e) = app.global_shortcut().register(accel) {
                    tracing::warn!("could not register {accel}: {e}");
                }
                if let Err(e) = app.global_shortcut().register(drop_handoff::clipboard_shortcut()) {
                    tracing::warn!("could not register clipboard shortcut: {e}");
                }
                drop_handoff::spawn_receiver(app.handle().clone(), manager.clone());
            }
            #[cfg(not(desktop))]
            let _ = background;

            // Bring everything up even if the window stays hidden: nodes, autopilots, activity feed.
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                manager.spawn_activity_poller();
                stats::spawn_uptime_sampler(manager.clone());
                svc.resolve_login_path().await;
                manager.start_all().await;
                for s in manager.list().await {
                    allow_assets(&handle, &manager, &s.id).await;
                }
                svc.run_startup().await;
            });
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
            get_voice_settings,
            set_voice_key,
            speak_finder_reply,
            voice_summary::get_voice_summary_settings,
            voice_summary::set_voice_summary_settings,
            voice_summary::poll_voice_summary,
            templates::list_templates,
            templates::inspect_template,
            templates::export_template,
            templates::save_workspace_template,
            templates::apply_template,
            templates::apply_workspace_device_template,
            orchestration::plan_create,
            orchestration::plan_save,
            orchestration::plan_validate,
            orchestration::plan_get,
            orchestration::plan_list,
            orchestration::plan_hash,
            orchestration::plan_request_approval,
            orchestration::plan_approve,
            orchestration::plan_start,
            recipes::recipe_list,
            recipes::recipe_preview,
            recipes::recipe_request_approval,
            recipes::recipe_activate,
            deliveries::delivery_list,
            deliveries::delivery_inbox,
            deliveries::delivery_approve,
            deliveries::delivery_request_changes,
            recap::recap_preview,
            recap::recap_export,
            recap::recap_share,
            gates::gate_list,
            gates::gate_get,
            gates::gate_decide,
            gates::pairing_phone_info,
            gates::pairing_trust_owner,
            gates::gate_apply_decision,
            gates::away_status,
            gates::away_set,
            pairing::pairing_preview,
            pairing::pairing_confirm_phone,
            pairing::pairing_replace_phone,
            pairing::discover_agent_clis,
            task_runs::task_prepare_worktree,
            task_runs::task_run_gates,
            task_runs::task_run_preview,
            task_runs::task_record_review,
            task_runs::task_merge,
            task_runs::task_run_get,
            checkpoints::checkpoint_list,
            checkpoints::checkpoint_get,
            checkpoints::checkpoint_reconcile,
            lil_finder_summarize,
            lil_finder_chat,
            lil_finder_dispatch,
            mark_caught_up,
            join_qr_svg,
            read_clipboard,
            quick_drop_send,
            hide_quick_drop,
            drop_handoff::plan_drop,
            drop_handoff::send_files,
            drop_handoff::send_clipboard,
            drop_handoff::get_drop_settings,
            drop_handoff::set_drop_settings,
            list_live_screens,
            start_live_share,
            stop_live_share,
            list_activity,
            sync_status,
            detect_agent_clis,
            list_autopilots,
            set_autopilot,
            set_autopilot_options,
            control_agent,
            engine::steer_agent,
            engine::handoff_task,
            engine::get_handoff,
            engine::set_handoff,
            list_trusted,
            set_trusted,
            list_runs,
            local_device_id,
            remove_autopilot,
            restart_app,
            check_update,
            install_update,
            take_over,
            startup_status,
            run_startup,
            get_permissions,
            request_permission,
            open_permission_settings,
            notify::get_notify_settings,
            notify::set_notify_settings,
            replay::get_run_log,
            replay::run_markdown,
            replay::save_run_markdown,
            replay::share_run,
            replay::read_shared_run,
            schedules::list_schedules,
            schedules::save_schedule,
            schedules::approve_schedule,
            schedules::delete_schedule,
            schedules::run_schedule_now,
            schedules::next_runs,
            get_autostart,
            set_autostart,
            stats::get_stats,
            stats::get_prices,
            stats::set_prices,
            stats::get_budgets,
            stats::set_budgets
        ])
        .build(tauri::generate_context!())
        .expect("error while building SentFinder")
        .run(|app, event| match event {
            // Dock click / Cmd+Tab with the window hidden.
            #[cfg(target_os = "macos")]
            tauri::RunEvent::Reopen { .. } => show_main(app),
            tauri::RunEvent::ExitRequested { .. } | tauri::RunEvent::Exit => shutdown_services(app),
            _ => {}
        });
}

#[cfg(all(test, desktop))]
mod tests {
    use super::*;

    #[test]
    fn autostart_defaults_on_only_once_and_never_in_debug_builds() {
        let d = tempfile::tempdir().unwrap();
        let marker = d.path().join("data").join("autostart-initialized");
        assert!(!autostart_first_run(&marker, true), "debug builds don't register");
        assert!(!marker.exists());
        assert!(autostart_first_run(&marker, false), "first release run enables it");
        assert!(marker.exists());
        assert!(!autostart_first_run(&marker, false), "later runs respect the user's choice");
    }
}
