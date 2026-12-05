use super::*;
use crate::activity::{ActivityStep, StepKind};
use crate::{ConnectionMode, Device, Platform, is_synced_path};
use std::{io::{BufRead, BufReader, Read, Write}, net::TcpListener, thread, time::Duration};

fn workspace() -> (tempfile::TempDir, Store) {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::init(tmp.path(), "Voice", Device {
        id: "local-device".into(), name: "Fixture".into(), platform: Platform::Linux,
        connection: ConnectionMode::Local, ping_ms: None, last_seen_timestamp: 0, is_host: true,
    }).unwrap();
    (tmp, store)
}

fn fish(status: &str) -> (String, thread::JoinHandle<serde_json::Value>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/v1/tts", listener.local_addr().unwrap());
    let status = status.to_owned();
    let server = thread::spawn(move || {
        listener.set_nonblocking(true).unwrap();
        let start = std::time::Instant::now();
        let stream = loop {
            match listener.accept() {
                Ok((stream, _)) => break stream,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && start.elapsed() < Duration::from_secs(5) => thread::sleep(Duration::from_millis(10)),
                Err(e) => panic!("no Fish request: {e}"),
            }
        };
        stream.set_nonblocking(false).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut rd = BufReader::new(stream);
        let mut line = String::new();
        rd.read_line(&mut line).unwrap();
        assert!(line.starts_with("POST /v1/tts "));
        let mut headers = std::collections::HashMap::new();
        loop {
            line.clear();
            assert_ne!(rd.read_line(&mut line).unwrap(), 0);
            if line == "\r\n" { break; }
            let (name, value) = line.trim_end().split_once(':').unwrap();
            headers.insert(name.to_ascii_lowercase(), value.trim().to_owned());
        }
        assert_eq!(headers["authorization"], format!("Bearer {}", "voice-test-only"));
        assert_eq!(headers["model"], "s3-pro");
        let mut body = vec![0; headers["content-length"].parse().unwrap()];
        rd.read_exact(&mut body).unwrap();
        write!(rd.get_mut(), "HTTP/1.1 {status}\r\nContent-Type: audio/mpeg\r\nContent-Length: 3\r\nConnection: close\r\n\r\nID3").unwrap();
        serde_json::from_slice(&body).unwrap()
    });
    (endpoint, server)
}

fn ready(o: Outcome) -> Note {
    match o { Outcome::Ready(note) => note, Outcome::Skipped(why) => panic!("unexpected skip: {why}") }
}

#[test]
fn run_sends_only_a_safe_note_to_fish_and_never_routes_the_feed_event() {
    let (_tmp, store) = workspace();
    set_settings(&store, VoiceSummarySettings { run_enabled: true, run_agents: vec!["@BUILDER".into()], ..Default::default() }).unwrap();
    let a = AgentActivity {
        agent: "builder".into(), device_id: "local-device".into(), state: ActivityState::Failed,
        started_ms: now_ms(), finished_ms: Some(now_ms()), end_reason: Some(EndReason::Failed),
        summary: "Do not transmit this task prompt".into(), end_detail: "Failed @other token=only-fixture-value".into(),
        steps: vec![
            ActivityStep::new(1, StepKind::Output, "RAW_PRIVATE_OUTPUT", "more raw text"),
            ActivityStep::new(2, StepKind::Control, "Steered", "PRIVATE_STEERING_PROMPT"),
            ActivityStep::new(3, StepKind::Tool, "Tool fixture", "PRIVATE_TOOL_ARGUMENT"),
        ],
        ..Default::default()
    };
    let context = run_context(&a);
    assert!(!context.contains("task prompt"));
    assert!(!context.contains("RAW_PRIVATE_OUTPUT"));
    assert!(!context.contains("PRIVATE_STEERING_PROMPT"));
    assert!(!context.contains("PRIVATE_TOOL_ARGUMENT"));
    assert!(!context.contains("Failed @other"));
    assert!(context.contains("Tool"));
    assert!(!context.contains("only-fixture-value"));
    store.write_activity(&a).unwrap();
    let (endpoint, server) = fish("200 OK");
    let env = Env { fish_key: Some("voice-test-only"), fish_endpoint: &endpoint, llm: None };
    let note = ready(run_summary(&store, "local-device", "builder", &env).unwrap());
    assert_eq!(note.audio.as_deref(), Some(&b"ID3"[..]));
    let payload = server.join().unwrap();
    assert_eq!(payload["reference_id"], voice::VOICE_ID);
    assert_eq!(payload["format"], "mp3");
    assert_eq!(payload["text"], note.text);
    assert!(!note.text.contains("only-fixture-value"));
    assert!(!note.text.contains("Failed @other"));
    let feed = store.read_feed(None, None).unwrap();
    assert_eq!(feed.len(), 1);
    let event = &feed[0];
    assert_eq!(event.kind, FeedKind::System);
    assert_eq!(event.text, format!("{NOTE_PREFIX}{}", note.text));
    assert!(event.mentions.is_empty() && event.to_agents.is_empty() && event.attachments.is_empty());
    assert!(matches!(run_summary(&store, "local-device", "builder", &env).unwrap(), Outcome::Skipped(_)));
    let settings_path = stored_path(&store);
    assert!(settings_path.is_file());
    let rel = settings_path.strip_prefix(store.sf_dir()).unwrap();
    assert!(!is_synced_path(rel.to_str().unwrap()));
    assert!(store.manifest().unwrap().iter().all(|entry| !entry.rel_path.ends_with("voice-summary.json")));
}

#[test]
fn daily_preview_does_not_consume_schedule_and_provider_errors_keep_the_note() {
    let (_tmp, store) = workspace();
    set_settings(&store, VoiceSummarySettings { daily_enabled: true, ..Default::default() }).unwrap();
    let clock = Clock { date: "2026-12-05".into(), minutes: 18 * 60 - 1, day_start_ms: now_ms() - 1000 };
    let no_key = Env { fish_key: None, fish_endpoint: "", llm: None };
    assert!(matches!(daily_summary(&store, "local-device", &clock, false, &no_key).unwrap(), Outcome::Skipped(_)));
    assert_eq!(daily_summary(&store, "local-device", &clock, true, &no_key).unwrap_err().to_string(), voice::NO_KEY_MESSAGE);
    let (endpoint, preview_server) = fish("200 OK");
    let env = Env { fish_key: Some("voice-test-only"), fish_endpoint: &endpoint, llm: None };
    let preview = ready(daily_summary(&store, "local-device", &clock, true, &env).unwrap());
    assert!(preview.event.is_none() && preview.audio.is_some());
    preview_server.join().unwrap();
    assert!(store.read_feed(None, None).unwrap().is_empty());
    let (endpoint, server) = fish("429 Too Many Requests");
    let env = Env { fish_endpoint: &endpoint, ..env };
    let clock = Clock { minutes: 18 * 60, ..clock };
    let daily = ready(daily_summary(&store, "local-device", &clock, false, &env).unwrap());
    server.join().unwrap();
    assert!(daily.audio.is_none() && daily.audio_error.unwrap().contains("rate-limiting"));
    assert_eq!(store.read_feed(None, None).unwrap().len(), 1);
    assert!(matches!(daily_summary(&store, "local-device", &clock, false, &no_key).unwrap(), Outcome::Skipped(_)));
}

#[test]
fn output_is_scrubbed_before_it_is_limited_and_counts_unspaced_sentences() {
    let text = limit_sentences("**It cost $1.50.** Next!Extra? token=fixture", 2, 320);
    assert_eq!(text, "It cost $1.50. Next!");
    let text = limit_sentences("token=arbitrary-fixture-value", 2, 10);
    assert!(!text.contains("arb"));
    assert_eq!(parse_time("18:00"), Some(1080));
    assert_eq!(parse_time("+1:00"), None);
}

#[test]
fn daily_counts_history_and_usage_without_transferring_feed_text_or_authors() {
    let (_tmp, store) = workspace();
    let date = "2026-12-05";
    let ts = now_ms();
    let feed = FeedEvent {
        id: "fixture-message".into(), ts, kind: FeedKind::Message,
        author: "PRIVATE_AUTHOR".into(), text: "PRIVATE_FEED_TEXT".into(),
        device_id: "local-device".into(), mentions: vec![], to_agents: vec![], attachments: vec![],
        task_id: None, approval_id: None, pipeline_run_id: None, report_path: None,
    };
    store.append_event(feed.clone()).unwrap();
    store.append_event(FeedEvent { id: "yesterday".into(), ts: ts - 10_000, ..feed }).unwrap();
    let usage_dir = store.sf_dir().join("usage");
    std::fs::create_dir_all(&usage_dir).unwrap();
    std::fs::write(usage_dir.join("builder.json"), serde_json::to_vec(&serde_json::json!({
        "days": [{ "date": date, "runs": 2, "failed": 1, "cost_usd": 1.5 }]
    })).unwrap()).unwrap();
    let context = daily_context(&day_facts(&store, date, ts).unwrap());
    assert!(context.contains("Messages today: 1"));
    assert!(context.contains("Agent runs: 2 (1 failed), estimated cost $1.50"));
    assert!(!context.contains("PRIVATE_"));
}
