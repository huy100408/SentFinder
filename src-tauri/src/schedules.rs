//! Desktop IPC for recurring messages and tasks. Only desktop operator commands can approve.

use crate::{App, Res, Svc, err};
use sentfinder_core::schedule::{self, CronPreview, LocalZone, Schedule, ScheduleView};
use sentfinder_core::{Store, now_ms};
use tauri::{AppHandle, Emitter, State};

async fn in_workspace<T: Send + 'static>(
    app: &App,
    workspace_id: &str,
    f: impl FnOnce(&Store, &str) -> anyhow::Result<T> + Send + 'static,
) -> Res<T> {
    let store = app.0.store_of(workspace_id).await.map_err(err)?;
    tokio::task::spawn_blocking(move || {
        let here = sentfinder_cli::device_id(store.root())?;
        f(&store, &here)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(err)
}

#[tauri::command]
pub async fn list_schedules(
    st: State<'_, App>,
    svc: State<'_, Svc>,
    workspace_id: String,
) -> Res<Vec<ScheduleView>> {
    let agents = svc.0.schedule_agents(&workspace_id);
    in_workspace(&st, &workspace_id, move |store, here| {
        schedule::schedule_views(store, here, &agents, now_ms(), &LocalZone)
    })
    .await
}

#[tauri::command]
pub async fn save_schedule(
    st: State<'_, App>,
    svc: State<'_, Svc>,
    workspace_id: String,
    schedule: Schedule,
) -> Res<Schedule> {
    let agents = svc.0.schedule_agents(&workspace_id);
    in_workspace(&st, &workspace_id, move |store, here| {
        let author = format!("user@{}", sentfinder_cli::device_name());
        schedule::save_draft(store, schedule, &author, now_ms(), here, &agents)
    })
    .await
}

#[tauri::command]
pub async fn approve_schedule(
    st: State<'_, App>,
    svc: State<'_, Svc>,
    workspace_id: String,
    schedule: Schedule,
) -> Res<Schedule> {
    let agents = svc.0.schedule_agents(&workspace_id);
    in_workspace(&st, &workspace_id, move |store, here| {
        schedule::approve_schedule(store, &schedule, here, &agents, now_ms())
    })
    .await
}

#[tauri::command]
pub async fn delete_schedule(
    st: State<'_, App>,
    workspace_id: String,
    schedule_id: String,
) -> Res<()> {
    in_workspace(&st, &workspace_id, move |store, here| {
        if !schedule::remove_schedule(store, &schedule_id, here)? {
            anyhow::bail!("schedule no longer exists");
        }
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn run_schedule_now(
    app: AppHandle,
    st: State<'_, App>,
    workspace_id: String,
    schedule_id: String,
) -> Res<Vec<String>> {
    let (ids, events) = in_workspace(&st, &workspace_id, move |store, here| {
        let ids = schedule::run_now(store, here, &schedule_id, now_ms())?;
        // Manual runs should be visible even if the desktop isn't the process running sync.
        // A failed feed refresh must not invite retrying a run that was already posted.
        let events = store
            .read_feed(None, None)
            .unwrap_or_default()
            .into_iter()
            .filter(|event| ids.contains(&event.id))
            .collect::<Vec<_>>();
        Ok((ids, events))
    })
    .await?;
    for event in events {
        let _ = app.emit(
            "sf://feed",
            serde_json::json!({ "workspace_id": workspace_id, "event": event }),
        );
    }
    Ok(ids)
}

#[tauri::command]
pub async fn next_runs(cron: String, count: usize) -> Res<CronPreview> {
    if cron.len() > 256 {
        return Err("cron expression is too long".into());
    }
    tokio::task::spawn_blocking(move || schedule::preview(&cron, count, now_ms(), &LocalZone))
        .await
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::Manager;
    use sentfinder_cli::scheduler::Scheduler;
    use sentfinder_core::{ConnectionMode, Device, FeedKind, Platform};
    use std::{sync::Arc, time::Duration};

    #[tokio::test]
    async fn schedules_app_runner_delivers_and_releases_its_lock() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("workspace");
        let here = sentfinder_cli::device_id(&root).unwrap();
        let store = Store::init(
            &root,
            "Schedule test",
            Device {
                id: here.clone(),
                name: "Test local".into(),
                platform: Platform::Windows,
                connection: ConnectionMode::Local,
                ping_ms: None,
                last_seen_timestamp: 0,
                is_host: true,
            },
        )
        .unwrap();
        let old = now_ms() - 120_000;
        let draft = schedule::save_draft(
            &store,
            Schedule {
                name: "App check".into(),
                cron: "* * * * *".into(),
                to: vec!["bot".into()],
                text: "Read the status".into(),
                ..Schedule::default()
            },
            "user",
            old,
            &here,
            &[],
        )
        .unwrap();
        schedule::approve_schedule(&store, &draft, &here, &[], old).unwrap();

        let manager = Manager::new(temp.path().join("app-data"), false, Arc::new(|_, _| {}));
        let workspace = manager.create(root.to_str().unwrap(), None).await.unwrap();
        manager.open(&workspace.id).await.unwrap();
        let messages = tokio::time::timeout(Duration::from_secs(4), async {
            loop {
                let (messages, _) = store.inbox("bot").unwrap();
                if !messages.is_empty() {
                    break messages;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("app runner never emitted the due slot");
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].kind, FeedKind::Message);
        assert_eq!(
            messages[0].text,
            "⏰ Scheduled (App check): Read the status"
        );

        let mut contender = Scheduler::new(&root).unwrap();
        assert!(
            contender.tick(now_ms()).unwrap().is_none(),
            "app holds the shared runner lock"
        );
        manager.shutdown().await;
        tokio::time::timeout(Duration::from_secs(4), async {
            while contender.tick(now_ms()).unwrap().is_none() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("shutdown did not release the runner lock");
    }
}
