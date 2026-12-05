use super::*;
use crate::{ConnectionMode, Device};

fn workspace() -> (tempfile::TempDir, Store) {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::init(tmp.path(), "Template fixture", Device {
        id: "local-device".into(), name: "Fixture".into(), platform: Platform::Linux,
        connection: ConnectionMode::Local, ping_ms: None, last_seen_timestamp: 0, is_host: true,
    }).unwrap();
    (tmp, store)
}

#[test]
fn import_is_inert_preserves_existing_settings_and_skips_on_reapply() {
    let (_tmp, store) = workspace();
    let mut tpl = builtin_templates().remove(0);
    tpl.agents[0].command = Some("unknown-fixture-command --password plain-fixture-value".into());
    tpl.schedules[0].enabled = true;
    let initial = apply_workspace(&store, &tpl).unwrap();
    assert_eq!(initial.count(ItemStatus::Applied), 7);
    assert!(!store.load_rules().unwrap()[0].enabled);
    let schedules: serde_json::Value = serde_json::from_slice(&std::fs::read(store.sf_dir().join("schedules.json")).unwrap()).unwrap();
    assert_eq!(schedules[0]["enabled"], false);
    let record = std::fs::read_to_string(record_path(&store)).unwrap();
    assert!(!record.contains("plain-fixture-value"));
    assert!(!store.sf_dir().join("local/trust.json").exists());
    let repeat = apply_workspace(&store, &tpl).unwrap();
    assert_eq!(repeat.count(ItemStatus::Applied), 0);
    assert_eq!(repeat.count(ItemStatus::Skipped), 7);
    assert!(repeat.items.iter().all(|item| !item.detail.is_empty()));
    assert_eq!(std::fs::read_to_string(record_path(&store)).unwrap(), record);
}

#[test]
fn exports_never_copy_local_commands_or_known_credentials_in_shared_text() {
    let (_tmp, store) = workspace();
    let mut tpl = builtin_templates().remove(0);
    tpl.pipelines[0].steps[0].prompt = "Go. API_KEY=plain-fixture-value".into();
    apply_workspace(&store, &tpl).unwrap();
    let local = [LocalAgentInfo { handle: "claude".into(), command: vec!["unknown-program".into(), "plain-fixture-value".into()], enabled: true, ..Default::default() }];
    let exported = export_workspace(&store, &ExportInput { local: &local, trusted_any: true }).unwrap();
    let json = template_to_json(&exported).unwrap();
    assert!(!json.contains("plain-fixture-value"));
    assert!(!json.contains("unknown-program"));
    assert_eq!(parse_template(&json).unwrap(), exported);
}

#[test]
fn planner_only_offers_local_presets_and_makes_trust_manual() {
    let mut tpl = builtin_templates().remove(0);
    tpl.agents[1].cli = "custom".into();
    tpl.agents[1].command = Some("run-me-on-import".into());
    let ctx = DeviceContext {
        platform: "windows".into(), this_device_id: "local-device".into(),
        clis: BTreeMap::from([("claude".into(), true)]),
        presets: BTreeMap::from([("claude".into(), vec!["claude".into(), "-p".into()])]),
        devices: vec![("local-device".into(), "Here".into()), ("other-device".into(), "There".into())],
        ..Default::default()
    };
    let plan = plan_device(&tpl, &ctx, &|_, _| Some("fixture MCP snippet".into()));
    assert_eq!(plan.actions.len(), 1);
    assert!(plan.report.iter().any(|r| r.kind == "trust" && r.status == ItemStatus::Hint));
    assert!(plan.report.iter().any(|r| r.name == "@hermes" && r.status == ItemStatus::Skipped && !r.detail.contains("run-me-on-import")));
    assert!(plan.report.iter().any(|r| r.kind == "mcp" && r.status == ItemStatus::Hint));
}

#[test]
fn validates_real_cron_and_rejects_argument_shaped_models() {
    let mut t = builtin_templates().remove(0);
    t.schedules[0].cron = "77 0 * * *".into();
    assert!(t.validate().is_err());
    t.schedules[0].cron = "0 9 * * MON-FRI".into();
    t.agents[0].model = Some("--dangerous".into());
    assert!(t.validate().is_err());
}

#[test]
fn every_builtin_exports_and_reapplies_without_duplicates() {
    let presets = builtin_templates();
    assert_eq!(presets.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), [
        "Solo dev (Claude + Hermes)", "Mac + PC crew", "Review pipeline",
    ]);
    for preset in presets {
        let (_tmp, store) = workspace();
        let parsed = parse_template(&template_to_json(&preset).unwrap()).unwrap();
        let first = apply_workspace(&store, &parsed).unwrap();
        let second = apply_workspace(&store, &parsed).unwrap();
        assert!(first.count(ItemStatus::Applied) > 0);
        assert_eq!(second.count(ItemStatus::Applied), 0);
        assert_eq!(second.count(ItemStatus::Skipped), first.count(ItemStatus::Applied));
    }
}
