//! `sentfinder control | trust | activity` against a real workspace folder.

use std::process::Command;

const BIN: &str = env!("CARGO_BIN_EXE_sentfinder");

fn sf(args: &[&str]) -> String {
    let out = Command::new(BIN).args(args).output().expect("run sentfinder");
    assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn cli_steering_and_handoff_emit_signed_payloads() {
    use sentfinder_cli::control::{ControlAction, ControlRequest, signing_bytes};
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_str().unwrap();
    sf(&["init", dir, "--name", "Engine control fixture"]);
    sf(&["control", dir, "steer", "bot", "--text", "Use the blue fixture"]);
    sf(&["control", dir, "handoff", "bot", "--to", "helper", "--reason", "run stalled"]);
    let dir = tmp.path().join(".sentfinder/control/bot");
    let requests: Vec<ControlRequest> = std::fs::read_dir(dir).unwrap().map(|e| {
        serde_json::from_slice(&std::fs::read(e.unwrap().path()).unwrap()).unwrap()
    }).collect();
    assert_eq!(requests.len(), 2);
    let steer = requests.iter().find(|r| r.action == ControlAction::Steer).unwrap();
    let handoff = requests.iter().find(|r| r.action == ControlAction::Handoff).unwrap();
    assert_eq!(steer.text, "Use the blue fixture");
    assert_eq!(handoff.to, "helper");
    for req in &requests {
        assert!(sentfinder_net::verify_device_sig(&req.from_device, &signing_bytes(req), &req.sig));
    }
}

#[test]
fn control_trust_and_activity_commands() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_str().unwrap();
    sf(&["init", dir, "--name", "Ctl"]);

    let out = sf(&["control", dir, "pause", "bot", "--reason", "stuck", "--as", "hermes"]);
    assert!(out.starts_with("sent c-"), "{out}");
    let files: Vec<_> = std::fs::read_dir(tmp.path().join(".sentfinder/control/bot")).unwrap().flatten().collect();
    assert_eq!(files.len(), 1);
    let req: serde_json::Value = serde_json::from_slice(&std::fs::read(files[0].path()).unwrap()).unwrap();
    assert_eq!((req["action"].as_str(), req["from_agent"].as_str(), req["target"].as_str()), (Some("pause"), Some("hermes"), Some("bot")));
    assert_eq!(req["sig"].as_str().unwrap().len(), 128);
    let feed = sf(&["feed", dir]);
    assert!(feed.contains("@hermes asked @bot to pause: stuck"), "{feed}");
    sf(&["control", dir, "stop-run", "bot"]);
    sf(&["control", dir, "resume", "bot"]);

    assert!(sf(&["trust", dir, "list"]).contains("No trusted controllers"));
    sf(&["trust", dir, "add", "hermes", "dev-abc"]);
    assert!(sf(&["trust", dir, "list"]).contains("@hermes"));
    sf(&["trust", dir, "remove", "hermes", "dev-abc"]);
    assert!(sf(&["trust", dir, "list"]).contains("No trusted controllers"));

    assert!(sf(&["activity", dir]).contains("No activity"));
    let j: serde_json::Value = serde_json::from_str(&sf(&["activity", dir, "--json"])).unwrap();
    assert_eq!(j["agents"], serde_json::json!([]));
}
