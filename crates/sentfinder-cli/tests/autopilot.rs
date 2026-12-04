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
    let replies: Vec<&str> = feed.lines().filter(|l| l.contains("] bot: ")).collect();
    assert_eq!(replies.len(), 1, "feed:\n{feed}");
    assert!(replies[0].contains("You are @bot"), "{}", replies[0]);
    // The full (multi-line) prompt the agent received quotes the inbox message.
    let raw = std::fs::read_to_string(tmp.path().join(".sentfinder").join("feed.jsonl")).unwrap();
    let bot_texts: Vec<String> = raw
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|v| v["author"] == "bot")
        .map(|v| v["text"].as_str().unwrap_or_default().to_string())
        .collect();
    assert_eq!(bot_texts.len(), 1);
    assert!(bot_texts[0].contains("@bot can you review the build?") && !bot_texts[0].contains("unrelated"));

    // Already handled: a second pass must not wake the agent again (and the bot's own
    // message, which mentions @bot inside the quoted prompt, must not wake it either).
    run();
    let feed2 = sf(&["feed", dir, "--limit", "50"]);
    assert_eq!(feed2.lines().filter(|l| l.contains("] bot: ")).count(), 1, "feed:\n{feed2}");

    // A new message wakes it again.
    sf(&["send", dir, "--as", "user", "@bot thanks, one more thing"]);
    run();
    let feed3 = sf(&["feed", dir, "--limit", "50"]);
    assert_eq!(feed3.lines().filter(|l| l.contains("] bot: ")).count(), 2, "feed:\n{feed3}");
}
