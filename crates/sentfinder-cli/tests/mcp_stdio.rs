//! End-to-end: drive the real `sentfinder` binary — `init`, then the MCP server over stdio
//! exactly as Hermes / Codex / Claude Code would.

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_sentfinder")
}

#[test]
fn init_then_mcp_stdio_session() {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().join("MyApp");
    let out = Command::new(bin()).args(["init"]).arg(&ws).args(["--name", "MyApp"]).output().unwrap();
    assert!(out.status.success(), "init failed: {}", String::from_utf8_lossy(&out.stderr));
    assert!(String::from_utf8_lossy(&out.stdout).contains("LAN code: SF-"));

    let mut child = Command::new(bin())
        .arg("mcp")
        .arg(&ws)
        .args(["--agent", "codex"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let mut rpc = |msg: Value| -> Option<Value> {
        writeln!(stdin, "{msg}").unwrap();
        stdin.flush().unwrap();
        msg.get("id")?;
        let mut line = String::new();
        stdout.read_line(&mut line).unwrap();
        Some(serde_json::from_str(&line).unwrap())
    };

    let init = rpc(json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
        "protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"0"}}})).unwrap();
    assert_eq!(init["result"]["serverInfo"]["name"], "sentfinder");
    assert!(rpc(json!({"jsonrpc":"2.0","method":"notifications/initialized"})).is_none());

    let tools = rpc(json!({"jsonrpc":"2.0","id":2,"method":"tools/list"})).unwrap();
    let names: Vec<_> = tools["result"]["tools"].as_array().unwrap().iter()
        .map(|tool| tool["name"].as_str().unwrap()).collect();
    for name in ["start_live_screen", "stop_live_screen", "get_live_screen"] {
        assert!(names.contains(&name), "missing MCP tool {name}");
    }

    let screen = rpc(json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{
        "name":"get_live_screen","arguments":{}}})).unwrap();
    assert_eq!(screen["result"]["isError"], false);
    assert!(screen["result"]["content"][0]["text"].as_str().unwrap().contains("No active live screen"));

    let task = rpc(json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{
        "name":"assign_task","arguments":{"title":"Build login page","assigned_to":"codex"}}})).unwrap();
    let task_id = task["result"]["structuredContent"]["task_id"].as_str().unwrap().to_string();

    let done = rpc(json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{
        "name":"complete_task_with_handoff","arguments":{
            "task_id": task_id, "summary":"Login page built; tests pass.",
            "files_changed":["src/Login.tsx"], "next_action":"@hermes verify on macOS"}}})).unwrap();
    assert_eq!(done["result"]["isError"], false, "{done}");

    let handoff = std::fs::read_to_string(ws.join(format!(".sentfinder/reports/handoff-{task_id}.md"))).unwrap();
    for section in ["## Summary", "## Files Changed", "## Attachments", "## Next Action"] {
        assert!(handoff.contains(section), "missing {section}");
    }

    let feed = rpc(json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{
        "name":"read_workspace_feed","arguments":{"limit":50}}})).unwrap();
    let events = feed["result"]["structuredContent"]["events"].as_array().unwrap();
    assert!(events.iter().any(|e| e["kind"] == "task_completed"));

    drop(stdin);
    let status = child.wait().unwrap();
    assert!(status.success());

    // The CLI sees the same state.
    let tasks = Command::new(bin()).arg("tasks").arg(&ws).output().unwrap();
    assert!(String::from_utf8_lossy(&tasks.stdout).contains("Build login page"));
    let digest = Command::new(bin()).arg("digest").arg(&ws).output().unwrap();
    assert!(String::from_utf8_lossy(&digest.stdout).contains("MyApp"));
}
