//! Machine-local settings and a blocking OpenAI-compatible client.

use anyhow::{Context, Result, ensure};
use reqwest::{Url, blocking::Client, redirect::Policy};
use serde::{Deserialize, Serialize};
use std::{
    env, fs,
    io::Write,
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};

const DEFAULT_BASE_URL: &str = "https://tokenharbor.ai/v1";
const DEFAULT_MODEL: &str = "deepseek-v4.1-flash:free";
static SAVE_LOCK: Mutex<()> = Mutex::new(());

// Deliberately not Debug/Serialize: IPC exposes LlmSettings instead.
pub struct LlmConfig {
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub fallback_model: Option<String>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingsSource {
    Env,
    File,
    None,
}

#[derive(Debug, Serialize)]
pub struct LlmSettings {
    pub base_url: String,
    pub model: String,
    pub fallback_model: Option<String>,
    pub has_key: bool,
    pub source: SettingsSource,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    System,
    User,
    Assistant,
}

#[derive(Serialize)]
pub struct Message {
    role: Role,
    content: String,
}

impl Message {
    pub fn new(role: Role, content: impl Into<String>) -> Self {
        Self {
            role,
            content: content.into(),
        }
    }
}

#[derive(Clone, Default, Deserialize, Serialize)]
struct PartialConfig {
    base_url: Option<String>,
    api_key: Option<String>,
    model: Option<String>,
    fallback_model: Option<String>,
}

impl PartialConfig {
    fn from_env() -> Self {
        Self {
            base_url: env::var("SENTFINDER_LLM_BASE_URL").ok(),
            api_key: env::var("SENTFINDER_LLM_API_KEY").ok(),
            model: env::var("SENTFINDER_LLM_MODEL").ok(),
            fallback_model: env::var("SENTFINDER_LLM_FALLBACK_MODEL").ok(),
        }
    }

    fn trimmed(self) -> Self {
        fn nonempty(s: Option<String>) -> Option<String> {
            s.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())
        }
        Self {
            base_url: nonempty(self.base_url),
            api_key: nonempty(self.api_key),
            model: nonempty(self.model),
            fallback_model: nonempty(self.fallback_model),
        }
    }
}

fn config_path() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("SentFinder").join("llm.json"))
}

fn read_config(path: &Path) -> PartialConfig {
    fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn resolve(env: PartialConfig, file: PartialConfig) -> (Option<LlmConfig>, LlmSettings) {
    let env = env.trimmed();
    let file = file.trimmed();
    let env_override = env.api_key.is_some() || env.base_url.is_some() || env.model.is_some();
    let api_key = env.api_key.or(file.api_key);
    let source = match (api_key.is_some(), env_override) {
        (false, _) => SettingsSource::None,
        (true, true) => SettingsSource::Env,
        (true, false) => SettingsSource::File,
    };
    let base_url = env
        .base_url
        .or(file.base_url)
        .unwrap_or_else(|| DEFAULT_BASE_URL.into());
    let model = env
        .model
        .or(file.model)
        .unwrap_or_else(|| DEFAULT_MODEL.into());
    let fallback_model = env
        .fallback_model
        .or(file.fallback_model)
        .filter(|backup| backup != &model);
    let settings = LlmSettings {
        fallback_model: fallback_model.clone(),
        base_url: base_url.clone(),
        model: model.clone(),
        has_key: api_key.is_some(),
        source,
    };
    (
        api_key.map(|api_key| LlmConfig {
            base_url,
            api_key,
            model,
            fallback_model,
        }),
        settings,
    )
}

fn load_settings() -> (Option<LlmConfig>, LlmSettings) {
    let file = config_path()
        .as_deref()
        .map(read_config)
        .unwrap_or_default();
    resolve(PartialConfig::from_env(), file)
}

pub fn get_settings() -> LlmSettings {
    load_settings().1
}

pub fn save_settings(
    base_url: &str,
    model: &str,
    api_key: Option<String>,
    fallback_model: Option<String>,
) -> Result<LlmSettings> {
    let _guard = SAVE_LOCK
        .lock()
        .map_err(|_| anyhow::anyhow!("LLM settings lock unavailable"))?;
    let path = config_path().context("Could not find the user configuration directory")?;
    save_settings_at(
        &path,
        PartialConfig::from_env(),
        base_url,
        model,
        api_key,
        fallback_model,
    )
}

fn save_settings_at(
    path: &Path,
    env: PartialConfig,
    base_url: &str,
    model: &str,
    api_key: Option<String>,
    fallback_model: Option<String>,
) -> Result<LlmSettings> {
    let base_url = base_url.trim();
    endpoint(base_url)?;
    let model = model.trim();
    ensure!(!model.is_empty(), "The LLM model cannot be empty");
    // Keep the persisted key when omitted; an env key remains active without copying it to disk.
    let api_key = api_key.or_else(|| read_config(path).api_key);
    let file = PartialConfig {
        base_url: Some(base_url.into()),
        model: Some(model.into()),
        api_key,
        fallback_model,
    }
    .trimmed();
    persist(path, &file)?;
    let loaded = read_config(path);
    ensure!(
        loaded.base_url == file.base_url
            && loaded.model == file.model
            && loaded.api_key == file.api_key
            && loaded.fallback_model == file.fallback_model,
        "Could not verify saved LLM settings"
    );
    Ok(resolve(env, loaded).1)
}

fn persist(path: &Path, file: &PartialConfig) -> Result<()> {
    let dir = path.parent().context("Missing LLM settings directory")?;
    fs::create_dir_all(dir).context("Could not create LLM settings directory")?;
    let mut temp = tempfile::NamedTempFile::new_in(dir)
        .context("Could not create temporary LLM settings file")?;
    let mut bytes = serde_json::to_vec_pretty(file)?;
    bytes.push(b'\n');
    temp.write_all(&bytes)
        .context("Could not write LLM settings")?;
    temp.as_file()
        .sync_all()
        .context("Could not sync LLM settings")?;
    temp.persist(path)
        .map_err(|e| e.error)
        .context("Could not replace LLM settings")?;
    Ok(())
}

fn endpoint(base_url: &str) -> Result<Url> {
    let mut url = Url::parse(base_url).map_err(|_| anyhow::anyhow!("Invalid LLM base URL"))?;
    ensure!(
        matches!(url.scheme(), "http" | "https")
            && url.host().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none(),
        "Use an HTTP(S) LLM base URL without credentials, a query, or a fragment"
    );
    url.path_segments_mut()
        .map_err(|_| anyhow::anyhow!("Invalid LLM base URL path"))?
        .pop_if_empty()
        .extend(["chat", "completions"]);
    Ok(url)
}

impl LlmConfig {
    pub fn load() -> Option<Self> {
        load_settings().0
    }

    pub fn save(&self) -> Result<()> {
        save_settings(
            &self.base_url,
            &self.model,
            Some(self.api_key.clone()),
            self.fallback_model.clone(),
        )?;
        Ok(())
    }

    pub fn complete(&self, messages: &[Message]) -> Result<String> {
        match self.complete_with(&self.model, messages) {
            Err(error) if error.is::<RateLimited>() => {
                let backup = self
                    .fallback_model
                    .as_deref()
                    .filter(|name| *name != self.model);
                match backup {
                    Some(model) => self
                        .complete_with(model, messages)
                        .context("Primary model was rate-limited and the backup model failed"),
                    None => Err(error),
                }
            }
            result => result,
        }
    }

    fn complete_with(&self, model: &str, messages: &[Message]) -> Result<String> {
        #[derive(Serialize)]
        struct Request<'a> {
            model: &'a str,
            messages: &'a [Message],
            stream: bool,
        }
        #[derive(Deserialize)]
        struct Response {
            choices: Vec<Choice>,
        }
        #[derive(Deserialize)]
        struct Choice {
            message: Reply,
        }
        #[derive(Deserialize)]
        struct Reply {
            content: Option<String>,
        }

        let url = endpoint(&self.base_url)?;
        let client = Client::builder()
            .user_agent("SentFinder/0.2")
            .timeout(Duration::from_secs(60))
            .redirect(Policy::none())
            .build()
            .map_err(|_| anyhow::anyhow!("Could not initialize the LLM HTTP client"))?;
        let response = client
            .post(url)
            .bearer_auth(&self.api_key)
            .json(&Request {
                model,
                messages,
                stream: false,
            })
            .send()
            .map_err(|e| {
                if e.is_timeout() {
                    anyhow::anyhow!("LLM request timed out")
                } else {
                    anyhow::anyhow!("Could not reach the LLM provider")
                }
            })?;
        let status = response.status();
        if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            return Err(RateLimited.into());
        }
        ensure!(
            status.is_success(),
            "LLM provider returned HTTP {}",
            status.as_u16()
        );
        // Do not expose provider error bodies, URLs, or request metadata to IPC.
        let payload: Response = response
            .json()
            .map_err(|_| anyhow::anyhow!("Invalid LLM response"))?;
        let text = payload
            .choices
            .into_iter()
            .next()
            .and_then(|c| c.message.content)
            .map(|s| strip_think(&s))
            .unwrap_or_default();
        ensure!(!text.is_empty(), "LLM provider returned no reply");
        Ok(text)
    }
}

#[derive(Debug)]
struct RateLimited;
impl std::fmt::Display for RateLimited {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("LLM provider rate limit or quota reached (HTTP 429)")
    }
}
impl std::error::Error for RateLimited {}

fn strip_think(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    let mut out = String::new();
    let mut cursor = 0;
    let mut depth = 0_usize;
    for (index, _) in lower.match_indices('<') {
        let suffix = &lower[index..];
        if suffix.starts_with("<think>") {
            if depth == 0 {
                out.push_str(&text[cursor..index]);
            }
            depth += 1;
        } else if depth > 0 && suffix.starts_with("</think>") {
            depth -= 1;
            cursor = index + "</think>".len();
        }
    }
    if depth == 0 {
        out.push_str(&text[cursor..]);
    }
    out.trim().to_owned()
}

#[cfg(test)]
mod tests;
