use crate::{App, Res, err};
use sentfinder_core::{
    FeedEvent,
    drop::{self, DropPlan, DropSettings},
};
use sentfinder_net::handoff;
use tauri::{AppHandle, Emitter, State};

#[tauri::command]
pub async fn plan_drop(paths: Vec<String>) -> Res<DropPlan> {
    tokio::task::spawn_blocking(move || drop::plan_paths(&paths))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn send_files(
    app: AppHandle,
    state: State<'_, App>,
    workspace_id: String,
    agent: String,
    paths: Vec<String>,
    confirmed: Option<bool>,
    request_id: Option<String>,
) -> Res<FeedEvent> {
    if request_id.as_ref().is_some_and(|id| id.len() > 64) {
        return Err("File drop request ID is too long.".into());
    }
    let (store, node) = state.0.drop_route(&workspace_id).await.map_err(err)?;
    let (event, _) = handoff::send_files_on_route(store, node, agent, paths, confirmed.unwrap_or(false), {
        let (app, id) = (app.clone(), workspace_id.clone());
        let mut last = None;
        move |p| {
            let now = std::time::Instant::now();
            if p.done == p.total || last.is_none_or(|t| now.duration_since(t) >= std::time::Duration::from_millis(100)) {
                last = Some(now);
                let _ = app.emit("sf://drop-progress", serde_json::json!({"workspace_id": id, "request_id": request_id, "progress": p}));
            }
        }
    }).await.map_err(err)?;
    let _ = app.emit(
        "sf://feed",
        serde_json::json!({"workspace_id": workspace_id, "event": event}),
    );
    Ok(event)
}

#[tauri::command]
pub async fn get_drop_settings(state: State<'_, App>, workspace_id: String) -> Res<DropSettings> {
    let store = state.0.store_of(&workspace_id).await.map_err(err)?;
    Ok(drop::load_settings(&store))
}

#[tauri::command]
pub async fn set_drop_settings(
    state: State<'_, App>,
    workspace_id: String,
    settings: DropSettings,
) -> Res<DropSettings> {
    let store = state.0.store_of(&workspace_id).await.map_err(err)?;
    save_verified_settings(&store, &settings).map_err(err)
}

fn save_verified_settings(
    store: &sentfinder_core::Store,
    settings: &DropSettings,
) -> anyhow::Result<DropSettings> {
    settings.validate()?;
    let ids = settings.accept_from.as_deref().unwrap_or_default();
    if (settings.accept_files || settings.accept_clipboard) && ids.is_empty() {
        anyhow::bail!("Add a verified device key before enabling automatic receiving.");
    }
    if !ids.is_empty() {
        let own = sentfinder_net::local_device_id(store.root())?;
        let mut unique = std::collections::HashSet::new();
        if !ids
            .iter()
            .all(|id| handoff::valid_device_id(id) && id != &own && unique.insert(id))
        {
            anyhow::bail!(
                "Enter distinct, independently verified device keys other than this device’s key."
            );
        }
    }
    drop::save_settings(store, settings)
}

#[cfg(desktop)]
fn validate_destination(store: &sentfinder_core::Store, to: &str) -> anyhow::Result<()> {
    if !handoff::valid_device_id(to)
        || !drop::load_settings(store).trusts(to)
        || !store.workspace()?.devices.iter().any(|d| d.id == to)
        || sentfinder_net::local_device_id(store.root())? == to
    {
        anyhow::bail!(
            "Choose another registered device whose full key you independently verified."
        );
    }
    Ok(())
}

#[tauri::command]
pub async fn send_clipboard(
    state: State<'_, App>,
    workspace_id: String,
    to_device: String,
) -> Res<()> {
    #[cfg(desktop)]
    {
        let store = state.0.store_of(&workspace_id).await.map_err(err)?;
        tokio::task::spawn_blocking(move || {
            validate_destination(&store, &to_device)?;
            let clipboard = desktop::read()?;
            handoff::send_clipboard(&store, &to_device, clipboard, sentfinder_core::now_ms())
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(err)
    }
    #[cfg(not(desktop))]
    {
        let _ = (state, workspace_id, to_device);
        Err("Clipboard handoff is available on desktop.".into())
    }
}

#[cfg(desktop)]
pub fn open_picker(app: &AppHandle) {
    crate::show_main(app);
    let _ = app.emit_to("main", "sf://clipboard-picker", ());
}

#[cfg(desktop)]
pub fn clipboard_shortcut() -> tauri_plugin_global_shortcut::Shortcut {
    use tauri_plugin_global_shortcut::{Code, Modifiers, Shortcut};
    let key = if cfg!(target_os = "macos") {
        Modifiers::SUPER
    } else {
        Modifiers::CONTROL
    };
    Shortcut::new(Some(key | Modifiers::SHIFT), Code::KeyV)
}

#[cfg(desktop)]
pub fn spawn_receiver(app: AppHandle, manager: std::sync::Arc<crate::runtime::Manager>) {
    spawn_clipboard_receiver(app.clone(), manager.clone());
    tauri::async_runtime::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(2));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tick.tick().await;
            for item in manager.list().await {
                let Ok(store) = manager.store_of(&item.id).await else {
                    continue;
                };
                let app = app.clone();
                if let Ok(Err(error)) =
                    tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
                        let s = drop::load_settings(&store);
                        if s.accept_files
                            && s.accept_from.as_ref().is_some_and(|ids| !ids.is_empty())
                            && !handoff::deliver_files(&store, &s, sentfinder_core::now_ms())?
                                .is_empty()
                        {
                            let _ = app
                                .emit("sf://state", serde_json::json!({"workspace_id": item.id}));
                        }
                        Ok(())
                    })
                    .await
                {
                    tracing::warn!("file inbox delivery failed: {error:#}");
                }
            }
        }
    });
}

#[cfg(desktop)]
fn spawn_clipboard_receiver(app: AppHandle, manager: std::sync::Arc<crate::runtime::Manager>) {
    // File copies must not delay delivery of the two-minute clipboard envelope.
    tauri::async_runtime::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(2));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut last_purge = None;
        loop {
            tick.tick().await;
            let now = std::time::Instant::now();
            let purge = last_purge
                .is_none_or(|p| now.duration_since(p) >= std::time::Duration::from_secs(60));
            if purge {
                last_purge = Some(now);
            }
            for item in manager.list().await {
                let Ok(store) = manager.store_of(&item.id).await else {
                    continue;
                };
                let app = app.clone();
                let result = tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
                    if purge { handoff::purge_clipboard(&store, std::time::SystemTime::now()); }
                    let s = drop::load_settings(&store);
                    let Some((from, value)) = handoff::receive_clipboard(&store, &s, sentfinder_core::now_ms())? else { return Ok(()) };
                    let current = drop::load_settings(&store);
                    if !current.accept_clipboard || !current.trusts(&from) { return Ok(()) }
                    desktop::write(value)?;
                    let name = drop::device_name(&store, &from).map(|s| drop::sanitize_file_name(&s)).unwrap_or_else(|| "a verified device".into());
                    let _ = app.emit("sf://clipboard-received", serde_json::json!({"workspace_id": item.id, "from_device": from, "name": name}));
                    use tauri_plugin_notification::NotificationExt;
                    let _ = app.notification().builder().title("SentFinder clipboard")
                        .body(format!("Clipboard received from {name}")).show();
                    Ok(())
                }).await;
                if !matches!(result, Ok(Ok(()))) {
                    // Do not log clipboard contents, decoder details, or OS clipboard errors.
                    tracing::warn!("could not apply a clipboard handoff");
                }
            }
        }
    });
}

#[cfg(desktop)]
mod desktop {
    use anyhow::{Result, anyhow, bail};
    use sentfinder_core::drop::CLIPBOARD_MAX_BYTES;
    use sentfinder_net::handoff::Clipboard;
    use std::{
        borrow::Cow,
        sync::{Mutex, OnceLock},
    };

    const MAX_PIXELS: usize = 8 * 1024 * 1024;
    const MAX_DIMENSION: usize = 8192;

    fn pixels(w: usize, h: usize) -> Result<usize> {
        match w.checked_mul(h) {
            Some(n) if w <= MAX_DIMENSION && h <= MAX_DIMENSION && n > 0 && n <= MAX_PIXELS => {
                Ok(n)
            }
            _ => bail!("clipboard image exceeds the 8-megapixel / 8192px dimension limit"),
        }
    }

    pub fn read() -> Result<Clipboard> {
        let mut os =
            arboard::Clipboard::new().map_err(|_| anyhow!("System clipboard unavailable."))?;
        if let Ok(img) = os.get_image() {
            let n = pixels(img.width, img.height)?;
            if img.bytes.len() != n * 4 {
                bail!("invalid clipboard image");
            }
            let mut bytes = Vec::new();
            let mut encoder = png::Encoder::new(&mut bytes, img.width as u32, img.height as u32);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header()?;
            writer.write_image_data(&img.bytes)?;
            writer.finish()?;
            return Ok(Clipboard::Png(bytes));
        }
        Ok(Clipboard::Text(os.get_text().map_err(|_| {
            anyhow!("copy some text or an image first")
        })?))
    }

    fn decode(bytes: &[u8]) -> Result<arboard::ImageData<'static>> {
        if bytes.len() > CLIPBOARD_MAX_BYTES {
            bail!("clipboard PNG exceeds its size limit");
        }
        let mut decoder = png::Decoder::new_with_limits(
            std::io::Cursor::new(bytes),
            png::Limits {
                bytes: CLIPBOARD_MAX_BYTES * 4,
            },
        );
        decoder.set_ignore_text_chunk(true);
        decoder.set_ignore_iccp_chunk(true);
        decoder.set_transformations(png::Transformations::normalize_to_color8());
        let header = decoder.read_header_info()?;
        let size = pixels(header.width as usize, header.height as usize)?;
        let mut reader = decoder.read_info()?;
        let mut decoded = vec![
            0;
            reader
                .output_buffer_size()
                .filter(|&n| n <= size * 4)
                .ok_or_else(|| anyhow!("invalid PNG buffer size"))?
        ];
        let output = reader.next_frame(&mut decoded)?;
        let (width, height) = (output.width as usize, output.height as usize);
        let n = pixels(width, height)?;
        let mut rgba = Vec::with_capacity(n * 4);
        let data = &decoded[..output.buffer_size()];
        match output.color_type {
            png::ColorType::Rgba => rgba.extend_from_slice(data),
            png::ColorType::Rgb => {
                for p in data.chunks_exact(3) {
                    rgba.extend_from_slice(&[p[0], p[1], p[2], 255]);
                }
            }
            png::ColorType::Grayscale => {
                for &v in data {
                    rgba.extend_from_slice(&[v, v, v, 255]);
                }
            }
            png::ColorType::GrayscaleAlpha => {
                for p in data.chunks_exact(2) {
                    rgba.extend_from_slice(&[p[0], p[0], p[0], p[1]]);
                }
            }
            png::ColorType::Indexed => bail!("unsupported clipboard PNG"),
        }
        if rgba.len() != n * 4 {
            bail!("invalid clipboard PNG");
        }
        Ok(arboard::ImageData {
            width,
            height,
            bytes: Cow::Owned(rgba),
        })
    }

    pub fn write(value: Clipboard) -> Result<()> {
        // X11 uses clipboard ownership; retain the handle while the app is alive.
        static OS: OnceLock<Mutex<Option<arboard::Clipboard>>> = OnceLock::new();
        let mut state = OS
            .get_or_init(|| Mutex::new(None))
            .lock()
            .map_err(|_| anyhow!("clipboard lock unavailable"))?;
        if state.is_none() {
            *state = Some(arboard::Clipboard::new()?);
        }
        let os = state.as_mut().expect("initialized");
        match value {
            Clipboard::Text(text) => os.set_text(text)?,
            Clipboard::Png(bytes) => os.set_image(decode(&bytes)?)?,
        }
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn png_decode_checks_dimensions_before_allocating() {
            assert!(pixels(8192, 8192).is_err());
            assert!(pixels(usize::MAX, 2).is_err());
            let mut oversized_header = Vec::new();
            let _ = png::Encoder::new(&mut oversized_header, 8192, 8192)
                .write_header()
                .unwrap();
            assert!(
                decode(&oversized_header)
                    .unwrap_err()
                    .to_string()
                    .contains("8-megapixel")
            );
            let mut png = Vec::new();
            let mut enc = png::Encoder::new(&mut png, 1, 1);
            enc.set_color(png::ColorType::Rgb);
            enc.write_header()
                .unwrap()
                .write_image_data(&[7, 8, 9])
                .unwrap();
            assert_eq!(&*decode(&png).unwrap().bytes, &[7, 8, 9, 255]);
        }
    }
}

#[cfg(all(test, desktop))]
mod tests {
    use super::*;
    use sentfinder_core::{ConnectionMode, Device, Platform, Store};

    fn device(id: String) -> Device {
        Device {
            id,
            name: "Scratch device".into(),
            connection: ConnectionMode::Local,
            platform: Platform::Windows,
            ping_ms: None,
            last_seen_timestamp: 0,
            is_host: false,
        }
    }

    #[test]
    fn desktop_trust_requires_verified_distinct_keys_and_is_device_local() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let remote = tempfile::tempdir()?;
        let store = Store::init(dir.path(), "handoff-test", device("placeholder".into()))?;
        let local = sentfinder_net::local_device_id(store.root())?;
        let peer = sentfinder_net::local_device_id(remote.path())?;
        let mut s = DropSettings {
            accept_clipboard: true,
            ..Default::default()
        };
        assert!(save_verified_settings(&store, &s).is_err());
        for ids in [
            vec!["peer".into()],
            vec![local],
            vec![peer.clone(), peer.clone()],
        ] {
            s.accept_from = Some(ids);
            assert!(save_verified_settings(&store, &s).is_err());
        }
        store.upsert_device(device(peer.clone()))?;
        assert!(
            validate_destination(&store, &peer).is_err(),
            "membership is not verification"
        );
        s.accept_from = Some(vec![peer.clone()]);
        s.inbox_dir = "../outside".into();
        assert!(save_verified_settings(&store, &s).is_err());
        s.inbox_dir = "incoming".into();
        s.accept_clipboard = false;
        save_verified_settings(&store, &s)?;
        validate_destination(&store, &peer)?;
        assert!(!drop::load_settings(&store).accept_clipboard);
        assert!(store.sf_dir().join("local/drop.json").is_file());
        assert!(
            !store
                .manifest()?
                .iter()
                .any(|entry| entry.rel_path.ends_with("drop.json"))
        );
        Ok(())
    }
}
