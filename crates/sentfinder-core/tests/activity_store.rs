use sentfinder_core::activity::{ActivityState, AgentActivity, TAIL_MAX_LINES};
use sentfinder_core::{ConnectionMode, Device, Platform, Store};
use std::fs;
use tempfile::tempdir;

fn host() -> Device {
    Device {
        id: "host-ep".into(),
        name: "WinBox".into(),
        platform: Platform::Windows,
        connection: ConnectionMode::Local,
        ping_ms: None,
        last_seen_timestamp: 0,
        is_host: true,
    }
}

fn act(agent: &str, state: ActivityState) -> AgentActivity {
    AgentActivity {
        agent: agent.into(),
        device_id: "host-ep".into(),
        device_name: "WinBox".into(),
        platform: "windows".into(),
        state,
        summary: format!("{agent} working"),
        started_ms: 10,
        updated_ms: 20,
        command: "hermes".into(),
        ..Default::default()
    }
}

#[test]
fn activity_roundtrip_list_and_scrub() {
    let dir = tempdir().unwrap();
    let store = Store::init(dir.path(), "Crew", host()).unwrap();
    assert!(store.list_activity().unwrap().is_empty());
    assert!(store.read_activity("hermes").unwrap().is_none());

    let mut a = act("hermes", ActivityState::Running);
    a.tail = (0..90).map(|i| format!("\u{1b}[32mline {i}\u{1b}[0m token=abc{i}")).collect();
    a.command = "C:\\bin\\hermes.exe".into();
    store.write_activity(&a).unwrap();
    store.write_activity(&act("claude", ActivityState::Idle)).unwrap();

    let list = store.list_activity().unwrap();
    assert_eq!(list.iter().map(|x| x.agent.as_str()).collect::<Vec<_>>(), ["claude", "hermes"]);
    let h = store.read_activity("@Hermes").unwrap().unwrap();
    assert_eq!(h.state, ActivityState::Running);
    assert_eq!(h.command, "hermes");
    assert_eq!(h.tail.len(), TAIL_MAX_LINES);
    assert_eq!(h.tail.last().unwrap(), "line 89 token=[redacted]");

    // Stored where the file sync carries it, as the contract's JSON field names.
    let raw: serde_json::Value = serde_json::from_slice(&fs::read(dir.path().join(".sentfinder/activity/hermes.json")).unwrap()).unwrap();
    for k in [
        "agent", "device_id", "device_name", "platform", "state", "summary", "from", "task_ids", "event_ids", "started_ms",
        "updated_ms", "finished_ms", "exit_code", "runs_today", "tail", "command",
    ] {
        assert!(raw.get(k).is_some(), "missing {k}");
    }
    assert_eq!(raw["state"], "running");
    assert!(store.is_synced_path("activity/hermes.json"));
    assert!(store.manifest().unwrap().iter().any(|m| m.rel_path == "activity/hermes.json"));

    // A synced copy from a peer arrives via write_rel and shows up in the list.
    let peer = serde_json::to_vec(&act("hermes-mac", ActivityState::Done)).unwrap();
    store.write_rel("activity/hermes-mac.json", &peer).unwrap();
    assert_eq!(store.list_activity().unwrap().len(), 3);

    // Garbage files are ignored.
    fs::write(dir.path().join(".sentfinder/activity/broken.json"), b"{nope").unwrap();
    assert_eq!(store.list_activity().unwrap().len(), 3);
}

#[test]
fn identical_activity_is_not_rewritten() {
    let dir = tempdir().unwrap();
    let store = Store::init(dir.path(), "Crew", host()).unwrap();
    let a = act("hermes", ActivityState::Idle);
    store.write_activity(&a).unwrap();
    let p = dir.path().join(".sentfinder/activity/hermes.json");
    let m1 = fs::metadata(&p).unwrap().modified().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(30));
    store.write_activity(&a).unwrap();
    assert_eq!(fs::metadata(&p).unwrap().modified().unwrap(), m1);
}
