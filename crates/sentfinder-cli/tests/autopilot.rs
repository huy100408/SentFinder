//! End-to-end: a real `sentfinder autopilot --once` run wakes a real command (the `sentfinder`
//! binary itself, posting the prompt as the agent's reply) for a new inbox message.

use std::process::Command;

const BIN: &str = env!("CARGO_BIN_EXE_sentfinder");

fn sf(args: &[&str]) -> String {
    let out = Command::new(BIN).args(args).output().expect("run sentfinder");
    assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn autopilot_wakes_agent_once_per_message() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_str().unwrap();
    sf(&["init", dir, "--name", "Auto"]);
    sf(&["send", dir, "--as", "alice", "@bot can you review the build?"]);
    sf(&["send", dir, "--as", "alice", "@carol unrelated"]);

    let run = || {
        sf(&["autopilot", dir, "--agent", "bot", "--once", "--catch-up", "--no-notify", "--", BIN, "send", dir, "--as", "bot"]);
    };
    run();
    let feed = sf(&["feed", dir, "--limit", "50"]);
    let replies: Vec<&str> = feed.lines().filter(|l| l.contains("[Message] bot: ")).collect();
    assert_eq!(replies.len(), 1, "feed:\n{feed}");
    assert!(replies[0].contains("You are @bot"), "{}", replies[0]);
    // The full (multi-line) prompt the agent received quotes the inbox message.
    let raw = std::fs::read_to_string(tmp.path().join(".sentfinder").join("feed.jsonl")).unwrap();
    let bot_texts: Vec<String> = raw
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|v| v["author"] == "bot" && v["kind"] == "message")
        .map(|v| v["text"].as_str().unwrap_or_default().to_string())
        .collect();
    assert_eq!(bot_texts.len(), 1);
    assert!(bot_texts[0].contains("@bot can you review the build?") && !bot_texts[0].contains("unrelated"));

    // Already handled: a second pass must not wake the agent again (and the bot's own
    // message, which mentions @bot inside the quoted prompt, must not wake it either).
    run();
    let feed2 = sf(&["feed", dir, "--limit", "50"]);
    assert_eq!(feed2.lines().filter(|l| l.contains("[Message] bot: ")).count(), 1, "feed:\n{feed2}");

    // A new message wakes it again.
    sf(&["send", dir, "--as", "user", "@bot thanks, one more thing"]);
    run();
    let feed3 = sf(&["feed", dir, "--limit", "50"]);
    assert_eq!(feed3.lines().filter(|l| l.contains("[Message] bot: ")).count(), 2, "feed:\n{feed3}");
}

fn plant_lock(dir: &std::path::Path, file: &str) {
    // Held by this (live) test process, "owned" by the app.
    let lock = serde_json::json!({ "pid": std::process::id(), "owner": "app", "started_ms": 1 });
    let p = dir.join(".sentfinder").join("local").join(file);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, lock.to_string()).unwrap();
}

#[test]
fn serve_and_autopilot_refuse_to_double_run_when_the_app_holds_the_lock() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_str().unwrap();
    sf(&["init", dir, "--name", "Locked"]);

    plant_lock(tmp.path(), "serve.lock");
    let out = Command::new(BIN).args(["serve", dir]).output().unwrap();
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("already running in the SentFinder app"), "{err}");
    assert!(err.contains(&format!("pid {}", std::process::id())), "{err}");
    // The foreign lock was not stolen or deleted.
    assert!(tmp.path().join(".sentfinder/local/serve.lock").exists());

    plant_lock(tmp.path(), "autopilot-bot.lock");
    let out = Command::new(BIN)
        .args(["autopilot", dir, "--agent", "bot", "--once", "--catch-up", "--no-notify", "--", BIN, "--version"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("autopilot for @bot is already running in the SentFinder app"), "{err}");
}

#[test]
fn cli_autopilot_publishes_synced_activity_and_releases_its_lock() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_str().unwrap();
    sf(&["init", dir, "--name", "Act"]);
    sf(&["send", dir, "--as", "alice", "@bot ping"]);
    sf(&["autopilot", dir, "--agent", "bot", "--once", "--catch-up", "--no-notify", "--", BIN, "send", dir, "--as", "bot"]);
    let raw = std::fs::read(tmp.path().join(".sentfinder/activity/bot.json")).expect("activity file");
    let a: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    assert_eq!(a["state"], "done");
    assert_eq!(a["exit_code"], 0);
    assert_eq!(a["command"], "sentfinder");
    assert_eq!(a["summary"], "@bot ping from @alice");
    assert_eq!(a["runs_today"], 1);
    assert!(!tmp.path().join(".sentfinder/local/autopilot-bot.lock").exists());
}
