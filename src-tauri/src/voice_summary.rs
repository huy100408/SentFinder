//! Blocking Fish and LLM calls run off the async runtime. Only finished text and audio cross IPC.
use crate::{App, Res, err};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use sentfinder_core::{llm::LlmConfig, voice, voice_summary::{self as core, Clock, Env, Note, NoteKind, Outcome, VoiceSummarySettings}};
use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

#[derive(Serialize)]
pub(crate) struct Playback {
    kind: NoteKind,
    text: String,
    audio: Option<String>,
    audio_error: Option<String>,
}

#[tauri::command]
pub(crate) async fn get_voice_summary_settings(st: State<'_, App>, workspace_id: String) -> Res<VoiceSummarySettings> {
    let store = st.0.store_of(&workspace_id).await.map_err(err)?;
    tokio::task::spawn_blocking(move || core::get_settings(&store)).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub(crate) async fn set_voice_summary_settings(st: State<'_, App>, workspace_id: String, settings: VoiceSummarySettings) -> Res<VoiceSummarySettings> {
    let store = st.0.store_of(&workspace_id).await.map_err(err)?;
    tokio::task::spawn_blocking(move || core::set_settings(&store, settings)).await.map_err(|e| e.to_string())?.map_err(err)
}

#[tauri::command]
pub(crate) async fn poll_voice_summary(app: AppHandle, st: State<'_, App>, workspace_id: String, preview: bool) -> Res<Option<Playback>> {
    let store = st.0.store_of(&workspace_id).await.map_err(err)?;
    let device = st.0.device_id_of(&workspace_id).await.map_err(err)?;
    let note = tokio::task::spawn_blocking(move || -> anyhow::Result<Option<Note>> {
        let settings = core::get_settings(&store);
        if !preview && !settings.daily_enabled && (!settings.run_enabled || settings.run_agents.is_empty()) {
            return Ok(None);
        }
        let key = voice::current_key()?;
        let llm = LlmConfig::load();
        let env = Env { fish_key: key.as_deref(), fish_endpoint: voice::fish_endpoint(), llm: llm.as_ref() };
        if preview || settings.daily_enabled {
            if let Outcome::Ready(note) = core::daily_summary(&store, &device, &Clock::local()?, preview, &env)? {
                return Ok(Some(note));
            }
        }
        if !preview && settings.run_enabled {
            for agent in settings.run_agents {
                if let Outcome::Ready(note) = core::run_summary(&store, &device, &agent, &env)? {
                    return Ok(Some(note));
                }
            }
        }
        Ok(None)
    }).await.map_err(|e| e.to_string())?.map_err(err)?;
    let Some(note) = note else { return Ok(None); };
    if let Some(event) = note.event {
        let _ = app.emit("sf://feed", serde_json::json!({ "workspace_id": workspace_id, "event": event }));
    }
    Ok(Some(Playback {
        kind: note.kind, text: note.text, audio: note.audio.map(|bytes| STANDARD.encode(bytes)), audio_error: note.audio_error,
    }))
}
