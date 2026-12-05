//! Statistics tab backend: `get_stats`, `get_prices`/`set_prices`, `get_budgets`/`set_budgets`
//! and the once-a-minute uptime sampler. The aggregation itself lives in
//! `sentfinder_core::stats`; the price and budget files are owned by `sentfinder_core::usage`.

use crate::runtime::Manager;
use crate::{err, App, Res};
use sentfinder_core::stats::{self, StatsOptions, StatsReport};
use sentfinder_core::usage::{self, Budget, Price};
use sentfinder_core::{now_ms, ConnectionMode};
use std::sync::Arc;
use std::time::Duration;
use tauri::State;

const RANGES: [u32; 4] = [1, 7, 30, 90];

/// Everything the Statistics tab shows for the last `days` (1 | 7 | 30 | 90) days.
#[tauri::command]
pub async fn get_stats(st: State<'_, App>, workspace_id: String, days: u32) -> Res<StatsReport> {
    if !RANGES.contains(&days) {
        return Err(format!("days must be one of {RANGES:?}"));
    }
    let m = st.0.clone();
    let store = m.store_of(&workspace_id).await.map_err(err)?;
    let local = m.device_id_of(&workspace_id).await.map_err(err)?;
    let online: Vec<String> = m
        .state(&workspace_id)
        .await
        .map(|s| s.peers.into_iter().filter(|d| d.connection != ConnectionMode::Offline).map(|d| d.id).collect())
        .unwrap_or_default();
    tokio::task::spawn_blocking(move || {
        let opts = StatsOptions { days, now_ms: now_ms(), local_device_id: Some(local), online_device_ids: online };
        stats::compute_stats(&store, &opts)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(err)
}

/// The workspace's price list (the built-in defaults until someone edits it).
#[tauri::command]
pub async fn get_prices(st: State<'_, App>, workspace_id: String) -> Res<Vec<Price>> {
    let root = st.0.workspace_root(&workspace_id).await.map_err(err)?;
    tokio::task::spawn_blocking(move || usage::load_prices(&root)).await.map_err(|e| e.to_string())
}

/// Save an edited price list (synced to every device). An empty list restores the defaults.
#[tauri::command]
pub async fn set_prices(st: State<'_, App>, workspace_id: String, prices: Vec<Price>) -> Res<Vec<Price>> {
    let root = st.0.workspace_root(&workspace_id).await.map_err(err)?;
    let clean = stats::validate_prices(&prices).map_err(err)?;
    tokio::task::spawn_blocking(move || -> anyhow::Result<Vec<Price>> {
        // An empty table is the shared reset marker. Sync copies file writes, so deleting
        // prices.json would not reliably reset peers that already have an override.
        usage::save_prices(&root, &clean)?;
        Ok(usage::load_prices(&root))
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(err)
}

#[tauri::command]
pub async fn get_budgets(st: State<'_, App>, workspace_id: String) -> Res<Vec<Budget>> {
    let root = st.0.workspace_root(&workspace_id).await.map_err(err)?;
    tokio::task::spawn_blocking(move || usage::load_budgets(&root)).await.map_err(|e| e.to_string())
}

/// Save daily budgets (`"*"` = every agent without its own). Autopilots enforce them.
#[tauri::command]
pub async fn set_budgets(st: State<'_, App>, workspace_id: String, budgets: Vec<Budget>) -> Res<Vec<Budget>> {
    let root = st.0.workspace_root(&workspace_id).await.map_err(err)?;
    let clean = stats::validate_budgets(&budgets).map_err(err)?;
    tokio::task::spawn_blocking(move || -> anyhow::Result<Vec<Budget>> {
        usage::save_budgets(&root, &clean)?;
        Ok(usage::load_budgets(&root))
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(err)
}

/// Sample every open workspace's autopilot liveness once a minute so the health table can show
/// uptime. Runs until the app exits.
pub fn spawn_uptime_sampler(manager: Arc<Manager>) {
    tauri::async_runtime::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(60));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tick.tick().await;
            for ws in manager.list().await {
                let (Ok(store), Ok(local)) = (manager.store_of(&ws.id).await, manager.device_id_of(&ws.id).await) else { continue };
                let online: Vec<String> = manager
                    .state(&ws.id)
                    .await
                    .map(|s| s.peers.into_iter().filter(|d| d.connection != ConnectionMode::Offline).map(|d| d.id).collect())
                    .unwrap_or_default();
                let _ = tokio::task::spawn_blocking(move || {
                    let opts = StatsOptions { days: 1, now_ms: now_ms(), local_device_id: Some(local), online_device_ids: online };
                    if let Err(e) = stats::record_uptime(&store, &opts) {
                        tracing::debug!("uptime sample failed: {e:#}");
                    }
                })
                .await;
            }
        }
    });
}
