//! Template imports install configuration, never device authority or executable template input.
use crate::{App, Res, Svc, err};
use sentfinder_core::{activity::clean_text, template::{self as core, ExportInput, ItemStatus, LocalAgentInfo, TemplateReport, WorkspaceTemplate}};
use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

#[derive(Serialize)]
pub(crate) struct TemplateChoice {
    name: String,
    description: String,
    counts: String,
    json: String,
}

fn choice(t: &WorkspaceTemplate) -> Res<TemplateChoice> {
    Ok(TemplateChoice {
        name: clean_text(&t.name, 80, false),
        description: clean_text(&t.description, 500, true),
        counts: t.counts(),
        json: core::template_to_json(t).map_err(err)?,
    })
}

#[tauri::command]
pub(crate) fn list_templates() -> Res<Vec<TemplateChoice>> {
    core::builtin_templates().iter().map(choice).collect()
}

#[tauri::command]
pub(crate) fn inspect_template(json: String) -> Res<TemplateChoice> {
    choice(&core::parse_template(&json).map_err(err)?)
}

async fn export(st: &App, svc: &Svc, workspace_id: &str) -> Res<String> {
    let store = st.0.store_of(workspace_id).await.map_err(err)?;
    let local: Vec<_> = svc.0.list_autopilots(workspace_id).await.map_err(err)?.into_iter()
        .map(|s| LocalAgentInfo {
            handle: s.agent, command: s.command, model: s.model,
            timeout_secs: Some(s.timeout_secs), enabled: s.enabled || s.external_pid.is_some(),
        }).collect();
    let trusted_any = !svc.0.list_trusted(workspace_id).await.map_err(err)?.is_empty();
    tokio::task::spawn_blocking(move || {
        let t = core::export_workspace(&store, &ExportInput { local: &local, trusted_any })?;
        core::template_to_json(&t)
    }).await.map_err(|e| e.to_string())?.map_err(err)
}

#[tauri::command]
pub(crate) async fn export_template(st: State<'_, App>, svc: State<'_, Svc>, workspace_id: String) -> Res<String> {
    export(&st, &svc, &workspace_id).await
}

#[tauri::command]
pub(crate) async fn save_workspace_template(app: AppHandle, st: State<'_, App>, svc: State<'_, Svc>, workspace_id: String) -> Res<bool> {
    #[cfg(desktop)]
    {
        use tauri_plugin_dialog::DialogExt as _;
        let json = export(&st, &svc, &workspace_id).await?;
        tokio::task::spawn_blocking(move || -> Res<bool> {
            let Some(file) = app.dialog().file().set_file_name("workspace.sftemplate.json")
                .add_filter("SentFinder workspace template", &["json"]).blocking_save_file() else { return Ok(false); };
            let path = file.into_path().map_err(|e| e.to_string())?;
            if !path.file_name().and_then(|s| s.to_str()).is_some_and(|name| name.ends_with(core::EXTENSION)) {
                return Err("Use a filename ending in .sftemplate.json".into());
            }
            std::fs::write(path, json).map_err(|e| format!("Could not save the template: {e}"))?;
            Ok(true)
        }).await.map_err(|e| e.to_string())?
    }
    #[cfg(not(desktop))]
    {
        let _ = (app, st, svc, workspace_id);
        Err("Template file export is available on desktop.".into())
    }
}

#[tauri::command]
pub(crate) async fn apply_template(app: AppHandle, st: State<'_, App>, svc: State<'_, Svc>, workspace_id: String, json: String, scope: String) -> Res<TemplateReport> {
    let t = core::parse_template(&json).map_err(err)?;
    match scope.as_str() {
        "workspace" => {
            let store = st.0.store_of(&workspace_id).await.map_err(err)?;
            let report = tokio::task::spawn_blocking(move || core::apply_workspace(&store, &t))
                .await.map_err(|e| e.to_string())?.map_err(err)?;
            let _ = app.emit("sf://state", serde_json::json!({ "workspace_id": workspace_id }));
            Ok(report)
        }
        "device" => apply_device(&st, &svc, &workspace_id, t).await,
        _ => Err("Template scope must be 'workspace' or 'device'.".into()),
    }
}

#[tauri::command]
pub(crate) async fn apply_workspace_device_template(st: State<'_, App>, svc: State<'_, Svc>, workspace_id: String) -> Res<TemplateReport> {
    let json = export(&st, &svc, &workspace_id).await?;
    apply_device(&st, &svc, &workspace_id, core::parse_template(&json).map_err(err)?).await
}

async fn apply_device(st: &App, svc: &Svc, workspace_id: &str, t: WorkspaceTemplate) -> Res<TemplateReport> {
    let mut report = TemplateReport::new(&clean_text(&t.name, 80, false), "device");
    #[cfg(not(desktop))]
    {
        let _ = (st, svc, workspace_id);
        report.warnings.push("Autopilots and trusted-controller setup are desktop features.".into());
    }
    #[cfg(desktop)]
    {
        use crate::services::{AutopilotConfig, mcp_configured};
        use core::{DeviceAction, DeviceContext, ExistingAutopilot};
        let mut t = t;
        let store = st.0.store_of(workspace_id).await.map_err(err)?;
        let device = st.0.device_id_of(workspace_id).await.map_err(err)?;
        let statuses = svc.0.list_autopilots(workspace_id).await.map_err(err)?;
        let trusted = svc.0.list_trusted(workspace_id).await.map_err(err)?;
        let clis = svc.0.detect_agent_clis();
        let (plan, missing) = tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
            let ws = store.workspace()?;
            let mut missing = vec![];
            t.agents.retain(|a| {
                let present = ws.agents.iter().any(|x| x.handle.eq_ignore_ascii_case(&a.handle));
                if !present { missing.push(format!("@{}", a.handle)); }
                present
            });
            let bound = ws.agents.iter().filter_map(|a| {
                let id = a.device_id.as_ref()?;
                let name = ws.devices.iter().find(|d| &d.id == id).map(|d| clean_text(&d.name, 80, false)).unwrap_or_else(|| "another device".into());
                Some((a.handle.to_ascii_lowercase(), (id.clone(), name)))
            }).collect();
            let ctx = DeviceContext {
                platform: std::env::consts::OS.into(), this_device_id: device,
                clis: clis.iter().map(|c| (c.id.clone(), c.found)).collect(),
                presets: clis.into_iter().map(|c| (c.id, c.preset)).collect(),
                bound, autopilots: statuses.into_iter().map(|s| ExistingAutopilot {
                    agent: s.agent, command: s.command, enabled: s.enabled, model: s.model,
                    timeout_secs: Some(s.timeout_secs), external: s.external_pid.is_some(),
                }).collect(),
                devices: ws.devices.into_iter().map(|d| (d.id, d.name)).collect(),
                trusted: trusted.into_iter().map(|t| (t.agent, t.device_id)).collect(),
            };
            Ok((core::plan_device(&t, &ctx, &|cli, _| (!mcp_configured(cli)).then(||
                "Use the MCP setup instructions in Autopilot settings. No CLI configuration was changed.".into())), missing))
        }).await.map_err(|e| e.to_string())?.map_err(err)?;
        report.items.extend(plan.report);
        for name in missing { report.push("autopilot", &name, ItemStatus::Skipped, "agent is not in this workspace yet"); }
        for DeviceAction::StageAutopilot { agent, cli, command, model, timeout_secs } in plan.actions {
            let service = svc.0.clone();
            let name = format!("@{agent}");
            let config = AutopilotConfig { workspace_id: workspace_id.into(), agent, command, enabled: false, model, timeout_secs };
            match tokio::task::spawn_blocking(move || service.insert_disabled_preset(config)).await {
                Ok(Ok(true)) => report.push("autopilot", &name, ItemStatus::Applied, &format!("{cli} preset staged disabled — enable it yourself in Autopilot settings")),
                Ok(Ok(false)) => report.push("autopilot", &name, ItemStatus::Skipped, "local autopilot settings already exist — kept yours"),
                Ok(Err(e)) => report.push("autopilot", &name, ItemStatus::Skipped, &format!("Could not save the preset: {e}")),
                Err(_) => report.push("autopilot", &name, ItemStatus::Skipped, "Could not save the preset"),
            }
        }
        if report.items.is_empty() {
            report.warnings.push("No setup to apply yet. If you just joined, wait for workspace sync and try again from Settings → Templates.".into());
        }
    }
    Ok(report)
}
