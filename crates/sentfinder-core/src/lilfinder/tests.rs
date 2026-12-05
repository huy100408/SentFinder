use super::*;
use crate::{Device, FeedKind};

fn fixture() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::init(
        dir.path(),
        "Test Crew",
        Device {
            id: "desk".into(),
            name: "Desk".into(),
            platform: Platform::Windows,
            connection: ConnectionMode::Local,
            ping_ms: Some(0),
            last_seen_timestamp: 1,
            is_host: true,
        },
    )
    .unwrap();
    store
        .ensure_agent("hermes", None, Some("desk".into()))
        .unwrap();
    store
        .upsert_device(Device {
            id: "mac".into(),
            name: "Mac".into(),
            platform: Platform::Macos,
            connection: ConnectionMode::Offline,
            ping_ms: None,
            last_seen_timestamp: 1,
            is_host: false,
        })
        .unwrap();
    store
        .ensure_agent("mac-agent", None, Some("mac".into()))
        .unwrap();
    (dir, store)
}

fn assignment(agent: &str, device: &str, title: &str) -> Assignment {
    Assignment {
        agent: agent.into(),
        device: device.into(),
        title: title.into(),
        details: "Check it".into(),
    }
}

#[test]
fn extracts_valid_assignments_even_with_bad_siblings_and_fences() {
    let (_dir, store) = fixture();
    let ws = store.workspace().unwrap();
    let response = parse_chat_reply(
        &ws,
        "Here is the plan.\n```json\nnot valid!\n```\n```JSON\n{\"assignments\":[{\"agent\":\"@HERMES\",\"device\":\"desk\",\"title\":\"Review\",\"details\":\"Check it\"},{\"agent\":\"ghost\",\"device\":\"Desk\",\"title\":\"No\",\"details\":\"No\"},{\"agent\":5}]}\n```\nEnd.",
    );
    assert_eq!(response.text, "Here is the plan.\nEnd.");
    assert_eq!(
        response.assignments,
        vec![assignment("hermes", "Desk", "Review")]
    );
    assert_eq!(
        parse_chat_reply(&ws, "Hello\n```json\n{\"assignments\":[").text,
        "Hello"
    );
    let example = "Example:\n```json\n{\"example\":true}\n```";
    assert_eq!(parse_chat_reply(&ws, example).text, example);
}

#[test]
fn prompt_lists_workspace_context_but_not_join_credentials() {
    let (_dir, store) = fixture();
    for i in 0..41 {
        store
            .post_message(
                "hermes",
                "desk",
                &format!("event [{i}]"),
                vec![],
                Platform::Windows,
            )
            .unwrap();
    }
    let tasks = dispatch(
        &store,
        "desk",
        "user@Desk",
        Platform::Windows,
        vec![assignment("hermes", "Desk", "Review")],
    )
    .unwrap();
    let ws = store.workspace().unwrap();
    let mut mac = ws.devices.iter().find(|d| d.id == "mac").unwrap().clone();
    mac.ping_ms = Some(12);
    mac.connection = ConnectionMode::DirectLan;
    let prompt = build_chat_prompt(
        &ws,
        "desk",
        &[mac],
        &tasks,
        &store.read_feed(None, None).unwrap(),
    );
    for text in [
        "Test Crew",
        "Windows",
        "Macos",
        "online",
        "12 ms",
        "@hermes",
        "@mac-agent",
        "Idle",
        "Review",
        "event [40]",
        "```json",
    ] {
        assert!(prompt.contains(text), "missing {text}");
    }
    assert!(!prompt.contains("event [0]"));
    assert!(!prompt.contains(&ws.auth_token));
    assert!(!prompt.contains(&ws.lan_code));
}

#[test]
fn dispatch_writes_tasks_and_only_mentions_selected_agents() {
    let (_dir, store) = fixture();
    assert!(
        dispatch(
            &store,
            "desk",
            "user@Desk",
            Platform::Windows,
            vec![
                assignment("hermes", "Desk", "Valid"),
                assignment("ghost", "Desk", "Invalid")
            ]
        )
        .is_err()
    );
    assert!(store.list_tasks().unwrap().is_empty());
    assert!(
        dispatch(
            &store,
            "desk",
            "user@Desk",
            Platform::Windows,
            vec![assignment("hermes", "Mac", "Wrong device")]
        )
        .is_err()
    );
    assert!(store.list_tasks().unwrap().is_empty());
    store
        .ensure_agent("all", None, Some("desk".into()))
        .unwrap();
    assert!(
        dispatch(
            &store,
            "desk",
            "user@Desk",
            Platform::Windows,
            vec![assignment("all", "Desk", "Reserved broadcast handle")]
        )
        .is_err()
    );
    assert!(store.list_tasks().unwrap().is_empty());
    let tasks = dispatch(
        &store,
        "desk",
        "user@Desk",
        Platform::Windows,
        vec![assignment("hermes", "Desk", "Review @all")],
    )
    .unwrap();
    assert_eq!(store.get_task(&tasks[0].id).unwrap(), tasks[0]);
    let feed = store.read_feed(None, None).unwrap();
    let messages: Vec<_> = feed
        .iter()
        .filter(|ev| ev.kind == FeedKind::Message)
        .collect();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].to_agents, ["hermes"]);
    assert_eq!(messages[0].author, "user@Desk");
    assert_eq!(messages[0].device_id, "desk");
}

#[test]
fn fallback_obeys_seen_cursor_and_keeps_current_tasks() {
    let (_dir, store) = fixture();
    store
        .post_message("hermes", "desk", "old note", vec![], Platform::Windows)
        .unwrap();
    let old_ts = store.read_feed(None, None).unwrap()[0].ts;
    store.mark_seen("desk", old_ts).unwrap();
    dispatch(
        &store,
        "desk",
        "user@Desk",
        Platform::Windows,
        vec![assignment("hermes", "desk", "Review")],
    )
    .unwrap();
    let mut event = store.read_feed(None, None).unwrap()[0].clone();
    event.id.push_str("-new");
    event.ts = old_ts + 1;
    event.text = "new note".into();
    store.append_event(event).unwrap();
    let reply = summarize(&store, "desk", old_ts + 2, None).unwrap();
    assert!(!reply.used_llm);
    assert!(reply.text.contains("new note"));
    assert!(reply.text.contains("Review"));
    assert!(!reply.text.contains("old note"));
    let bad_provider = LlmConfig {
        fallback_model: None,
        base_url: "invalid URL".into(),
        model: "example-model".into(),
        api_key: "fixture-key".into(),
    };
    let failed_llm = summarize(&store, "desk", old_ts + 2, Some(&bad_provider)).unwrap();
    assert!(!failed_llm.used_llm);
    assert_eq!(failed_llm.text, reply.text);
    assert_eq!(
        store.workspace().unwrap().devices[0].last_seen_timestamp,
        old_ts
    );
}
