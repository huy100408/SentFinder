use super::*;

#[test]
fn config_precedence_and_key_only_defaults() {
    let file = PartialConfig {
        base_url: Some("https://file.example/v1".into()),
        model: Some("file-model".into()),
        api_key: Some("file-test-key".into()),
        fallback_model: None,
    };
    let (config, settings) = resolve(
        PartialConfig {
            model: Some("env-model".into()),
            ..Default::default()
        },
        file.clone(),
    );
    let config = config.unwrap();
    assert_eq!(config.base_url, "https://file.example/v1");
    assert_eq!(config.model, "env-model");
    assert!(config.api_key == "file-test-key");
    assert_eq!(settings.source, SettingsSource::Env);
    assert_eq!(
        resolve(PartialConfig::default(), file).1.source,
        SettingsSource::File
    );
    let (config, settings) = resolve(
        PartialConfig {
            api_key: Some("env-test-key".into()),
            ..Default::default()
        },
        PartialConfig::default(),
    );
    let config = config.unwrap();
    assert_eq!(config.base_url, "https://tokenharbor.ai/v1");
    assert_eq!(config.model, "deepseek-v4.1-flash:free");
    assert!(settings.has_key);
    assert_eq!(
        serde_json::to_value(settings)
            .unwrap()
            .as_object()
            .unwrap()
            .len(),
        5
    );
    let (config, settings) = resolve(PartialConfig::default(), PartialConfig::default());
    assert!(config.is_none());
    assert_eq!(settings.source, SettingsSource::None);
}

#[test]
fn strips_multiple_and_unclosed_thinking_blocks() {
    assert_eq!(
        strip_think("<THINK>private</THINK> Hello<think>x\ny</think> there <think>unfinished"),
        "Hello there"
    );
    assert_eq!(strip_think("plain response"), "plain response");
}

#[test]
fn saves_locally_and_keeps_key_without_copying_env_credentials() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("SentFinder/llm.json");
    let env = PartialConfig {
        api_key: Some("env-test-key".into()),
        ..Default::default()
    };
    let saved = save_settings_at(
        &path,
        env.clone(),
        "http://localhost:8080/v1",
        "model-a",
        None,
        None,
    )
    .unwrap();
    assert_eq!(saved.source, SettingsSource::Env);
    assert!(read_config(&path).api_key.is_none());
    save_settings_at(
        &path,
        env,
        DEFAULT_BASE_URL,
        "model-b",
        Some("file-test-key".into()),
        Some("backup".into()),
    )
    .unwrap();
    let saved = save_settings_at(
        &path,
        PartialConfig::default(),
        DEFAULT_BASE_URL,
        "model-c",
        None,
        None,
    )
    .unwrap();
    assert_eq!(saved.source, SettingsSource::File);
    assert_eq!(saved.model, "model-c");
    assert!(read_config(&path).api_key.as_deref() == Some("file-test-key"));
}
