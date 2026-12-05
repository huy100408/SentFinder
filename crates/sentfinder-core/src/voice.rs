//! Device-local Fish Audio configuration and bounded speech generation.
use anyhow::{Context, Result, anyhow, bail, ensure};
use reqwest::{blocking::Client, redirect::Policy};
use serde::Serialize;
use std::{
    env, fs,
    io::{Read, Write},
    path::PathBuf,
    time::Duration,
};

pub const VOICE_ID: &str = "4ceb198ff09045aebe1bfdd54ec83fb6";
const ENDPOINT: &str = "https://api.fish.audio/v1/tts";
const MAX_TEXT: usize = 3_000;
const MAX_AUDIO: u64 = 5 * 1024 * 1024;

#[derive(Serialize)]
pub struct VoiceSettings {
    has_key: bool,
    from_environment: bool,
    voice_id: &'static str,
}

pub struct FishVoice(String);

fn key_path() -> Result<PathBuf> {
    Ok(dirs::config_dir()
        .context("Could not find the user configuration directory")?
        .join("SentFinder")
        .join("fish-audio.key"))
}

fn env_key() -> Option<String> {
    env::var("FISH_API_KEY")
        .ok()
        .map(|key| key.trim().to_owned())
        .filter(|key| !key.is_empty())
}

fn file_key() -> Result<Option<String>> {
    match fs::read_to_string(key_path()?) {
        Ok(value) => Ok(Some(value.trim().to_owned()).filter(|key| !key.is_empty())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => bail!("Could not read the saved Fish Audio key."),
    }
}

pub fn get_settings() -> Result<VoiceSettings> {
    let from_environment = env_key().is_some();
    Ok(VoiceSettings {
        has_key: from_environment || file_key()?.is_some(),
        from_environment,
        voice_id: VOICE_ID,
    })
}

pub fn set_key(key: Option<String>) -> Result<VoiceSettings> {
    let path = key_path()?;
    if let Some(key) = key {
        let key = key.trim();
        ensure!(
            !key.is_empty() && key.len() <= 512 && key.bytes().all(|c| c.is_ascii_graphic()),
            "Enter a valid Fish Audio API key."
        );
        let dir = path
            .parent()
            .context("Could not find the voice settings directory")?;
        fs::create_dir_all(dir).context("Could not create the voice settings directory")?;
        let mut temp =
            tempfile::NamedTempFile::new_in(dir).context("Could not prepare the key file")?;
        temp.write_all(key.as_bytes())
            .context("Could not write the key file")?;
        temp.as_file()
            .sync_all()
            .context("Could not save the key file")?;
        temp.persist(&path)
            .map_err(|e| e.error)
            .context("Could not replace the key file")?;
    } else if let Err(error) = fs::remove_file(path) {
        if error.kind() != std::io::ErrorKind::NotFound {
            bail!("Could not remove the saved Fish Audio key.");
        }
    }
    get_settings()
}

/// Shown when speech is requested but no Fish Audio key is configured.
pub const NO_KEY_MESSAGE: &str = "Add a Fish Audio key in Settings";

/// The configured Fish Audio key (environment first, then the saved key file), if any.
pub fn current_key() -> Result<Option<String>> {
    match env_key() {
        Some(key) => Ok(Some(key)),
        None => file_key(),
    }
}

/// Production Fish Audio endpoint.
pub fn fish_endpoint() -> &'static str {
    ENDPOINT
}

/// Speak `text` with an explicit key and endpoint (the key may be absent: that is a clear error).
/// Used by voice summaries so the HTTP boundary can be pointed at a local fixture in tests.
pub fn speak_with(key: Option<&str>, endpoint: &str, text: &str) -> Result<Vec<u8>> {
    let key = key.context(NO_KEY_MESSAGE)?;
    FishVoice::new(key).speak_at(endpoint, text)
}

pub fn speak(text: &str) -> Result<Vec<u8>> {
    let key = match env_key() {
        Some(key) => Some(key),
        None => file_key()?,
    }
    .context("Configure a Fish Audio key in Voice settings.")?;
    FishVoice::new(&key).speak_at(ENDPOINT, text)
}

impl FishVoice {
    fn new(key: &str) -> Self {
        Self(key.to_owned())
    }

    fn speak_at(&self, endpoint: &str, text: &str) -> Result<Vec<u8>> {
        let text = text.trim();
        ensure!(!text.is_empty(), "There is no text to speak.");
        ensure!(
            text.chars().take(MAX_TEXT + 1).count() <= MAX_TEXT,
            "This reply is too long for speech (maximum 3,000 characters)."
        );
        let response = Client::builder()
            .redirect(Policy::none())
            .connect_timeout(Duration::from_secs(8))
            .timeout(Duration::from_secs(40))
            .build()
            .map_err(|_| anyhow!("Could not initialize Fish Audio."))?
            .post(endpoint)
            .bearer_auth(&self.0)
            .header("model", "s3-pro")
            .json(&serde_json::json!({"text":text,"reference_id":VOICE_ID,"format":"mp3"}))
            .send()
            .map_err(|_| {
                anyhow!("Could not reach Fish Audio. Check your internet connection and try again.")
            })?;
        match response.status().as_u16() {
            200 => {}
            401 | 403 => bail!(
                "Fish Audio rejected the key or voice. Check your Voice settings and model access."
            ),
            429 => bail!("Fish Audio is rate-limiting this request. Try again later."),
            status => bail!("Fish Audio could not generate speech (HTTP {status})."),
        }
        let mime = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        ensure!(
            matches!(
                mime.split(';').next().unwrap_or("").trim(),
                "audio/mpeg" | "audio/mp3" | "application/octet-stream"
            ),
            "Fish Audio returned an unexpected audio format."
        );
        let mut bytes = Vec::new();
        response
            .take(MAX_AUDIO + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| anyhow!("Could not finish downloading speech."))?;
        ensure!(
            !bytes.is_empty() && bytes.len() as u64 <= MAX_AUDIO,
            "Fish Audio returned an invalid audio size."
        );
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests;
