//! Proof-of-work recap: a self-contained HTML/SVG visual built only from accepted delivery
//! metadata. Nothing leaves the machine except by an explicit save (user-chosen path) or a
//! separate, acknowledged share. Redaction/scanning is best effort, not a secret-proof guarantee.
//!
//! Always excluded: code/diffs, prompts, test output, absolute paths, hostnames, device and
//! workspace identifiers. Opt-in toggles add agent names, summary text, commit, test command,
//! diff stat line.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use anyhow::{bail, Result};
use sentfinder_core::activity::clean_text;
use sentfinder_core::orchestration::RecapV1;
use sentfinder_core::{now_ms, sha256_hex, FeedEvent, FeedKind, Store};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tauri::{AppHandle, Emitter, State};

use crate::deliveries::{build_card, valid_delivery_id, DeliveryCard};
use crate::{err, App, Res};

const MAX_DELIVERIES: usize = 12;
const MAX_HTML: usize = 256 * 1024;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RecapOptions {
    pub include_agent_names: bool,
    pub include_summary: bool,
    pub include_commit: bool,
    pub include_test_command: bool,
    pub include_diff_stat: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecapView {
    pub preview_id: String,
    pub sha256: String,
    pub html: String,
    pub recap: RecapV1,
    pub warnings: Vec<String>,
}

struct Frozen {
    html: String,
    title: String,
    count: usize,
}
type FrozenMap = Mutex<HashMap<(String, String), Frozen>>;
fn frozen() -> &'static FrozenMap {
    static F: OnceLock<FrozenMap> = OnceLock::new();
    F.get_or_init(|| Mutex::new(HashMap::new()))
}

fn esc(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '&' => "&amp;".to_string(),
            '<' => "&lt;".into(),
            '>' => "&gt;".into(),
            '"' => "&quot;".into(),
            '\'' => "&#39;".into(),
            c => c.to_string(),
        })
        .collect()
}

fn handle(s: &str) -> String {
    let h: String = s.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '@')).take(40).collect();
    if h.is_empty() { "agent".into() } else { h }
}

fn trunc(s: &str, n: usize) -> String {
    sentfinder_core::activity::truncate_chars(s, n)
}

fn row(i: usize, c: &DeliveryCard, o: &RecapOptions, aliases: &mut Vec<String>) -> String {
    let d = &c.delivery;
    let mut names: Vec<String> = vec![handle(&d.test.actor_agent), handle(&d.review.actor_agent)];
    names.sort();
    names.dedup();
    for n in &names {
        if !aliases.contains(n) {
            aliases.push(n.clone());
        }
    }
    let agents_line = if o.include_agent_names { names.join(", ") } else {
        names.iter().map(|n| format!("Agent {}", aliases.iter().position(|a| a == n).unwrap() + 1)).collect::<Vec<_>>().join(", ")
    };
    let request = if o.include_summary { trunc(&clean_text(&d.summary, 90, false), 44) } else { format!("Request {}", i + 1) };
    let mut checks = vec![format!("Tests {}", if c.test.status == "passed" { "passed" } else { "NOT verified" }), format!("Review {}", if c.review.verdict == "approved" { "approved" } else { "NOT verified" })];
    if o.include_test_command {
        if let Some(cmd) = &c.test.command {
            checks.push(trunc(cmd, 36));
        }
    }
    let mut result = vec!["Accepted".to_string()];
    if o.include_commit {
        if let Some(cm) = &c.commit {
            result.push(format!("commit {}", &cm[..7.min(cm.len())]));
        }
    }
    if o.include_diff_stat {
        if let Some(line) = c.diff_stat.as_deref().and_then(|s| s.lines().last()) {
            result.push(trunc(line.trim(), 36));
        }
    }
    let boxes = [
        ("Request", vec![request]),
        (&*format!("{} agents collaborated", names.len()), vec![trunc(&agents_line, 38)]),
        ("Checks", checks),
        ("Result", result),
    ];
    let y = 20 + i * 150;
    let mut s = String::new();
    for (k, (head, lines)) in boxes.iter().enumerate() {
        let x = 10 + k * 235;
        s += &format!("<rect x=\"{x}\" y=\"{y}\" width=\"205\" height=\"120\" rx=\"10\" fill=\"#1b2433\" stroke=\"#4b6a9b\"/>");
        s += &format!("<text x=\"{}\" y=\"{}\" class=\"h\">{}</text>", x + 12, y + 26, esc(head));
        for (j, l) in lines.iter().take(4).enumerate() {
            s += &format!("<text x=\"{}\" y=\"{}\" class=\"t\">{}</text>", x + 12, y + 52 + j * 18, esc(l));
        }
        if k < 3 {
            s += &format!("<path d=\"M{} {} L{} {}\" stroke=\"#8fb1e6\" stroke-width=\"2\" marker-end=\"url(#a)\"/>", x + 205, y + 60, x + 235, y + 60);
        }
    }
    s
}

/// Pure renderer: no I/O, deterministic for equal inputs (no timestamps).
pub fn render_html(cards: &[DeliveryCard], o: &RecapOptions) -> String {
    let mut aliases = Vec::new();
    let rows: String = cards.iter().enumerate().map(|(i, c)| row(i, c, o, &mut aliases)).collect();
    let h = 20 + cards.len() * 150;
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'\"><title>Proof of work</title><style>body{{margin:0;background:#0e1420;color:#e6edf7;font-family:system-ui,sans-serif}}main{{max-width:980px;margin:24px auto;padding:0 16px}}.h{{font:600 14px system-ui,sans-serif;fill:#e6edf7}}.t{{font:12px system-ui,sans-serif;fill:#b8c6dd}}small{{color:#8a99b3}}</style></head><body><main><h1>Proof of work</h1><p>{} finished and accepted deliveries: request &rarr; agents collaborated &rarr; checks &rarr; result.</p><svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 950 {h}\" width=\"100%\" role=\"img\" aria-label=\"Proof of work recap\"><defs><marker id=\"a\" markerWidth=\"8\" markerHeight=\"8\" refX=\"6\" refY=\"3\" orient=\"auto\"><path d=\"M0 0 L6 3 L0 6 z\" fill=\"#8fb1e6\"/></marker></defs>{rows}</svg><small>Generated by SentFinder from local delivery metadata. Names, paths, code, prompts and logs are omitted unless explicitly included. Redaction is best effort.</small></main></body></html>",
        cards.len()
    )
}

const SECRET_PREFIXES: &[&str] = &["sk-", "ghp_", "gho_", "ghu_", "ghs_", "github_pat_", "xoxb-", "xoxp-", "xoxa-", "AKIA", "AIza", "eyJ"];
const MARKERS: &[&str] = &["SF-SECRET-SENTINEL", "-----BEGIN", "auth_token", "authtoken", "workspace.json", "password=", "secret=", "api_key", "bearer "];

/// Refuse output that appears to contain secrets, absolute paths, or known device/host names.
pub fn scan_output(html: &str, forbidden_literals: &[String]) -> Result<()> {
    if html.len() > MAX_HTML {
        bail!("recap is too large");
    }
    let lower = html.to_ascii_lowercase();
    for m in MARKERS {
        if lower.contains(&m.to_ascii_lowercase()) {
            bail!("Recap refused: output contains something that looks like a secret or credential file. Remove optional details and retry.");
        }
    }
    let b = html.as_bytes();
    for p in SECRET_PREFIXES {
        for (pos, _) in html.match_indices(p) {
            let boundary = pos == 0 || !b[pos - 1].is_ascii_alphanumeric();
            let tail = html[pos + p.len()..].bytes().take_while(|c| c.is_ascii_alphanumeric() || *c == b'_' || *c == b'-').count();
            if boundary && tail >= 8 {
                bail!("Recap refused: output contains a token-like string. Remove optional details and retry.");
            }
        }
    }
    for (i, w) in b.windows(3).enumerate() {
        let boundary = i == 0 || !b[i - 1].is_ascii_alphanumeric();
        if boundary && w[0].is_ascii_alphabetic() && w[1] == b':' && (w[2] == b'\\' || w[2] == b'/') {
            bail!("Recap refused: output contains an absolute path.");
        }
    }
    for p in ["/users/", "/home/", "/etc/", "/var/", "/tmp/", "/private/", "\\\\"] {
        if lower.contains(p) {
            bail!("Recap refused: output contains an absolute path.");
        }
    }
    for lit in forbidden_literals {
        if lit.chars().count() >= 3 && lower.contains(&lit.to_ascii_lowercase()) {
            bail!("Recap refused: output contains a device name, device ID or hostname.");
        }
    }
    Ok(())
}

fn forbidden(store: &Store, workspace_id: &str) -> Vec<String> {
    let mut v = vec![workspace_id.to_string(), crate::runtime::device_name()];
    if let Ok(ws) = store.workspace() {
        for d in ws.devices {
            v.push(d.id);
            v.push(d.name);
        }
    }
    v.retain(|s| !s.trim().is_empty());
    v
}

/// Build and freeze a preview. Only locally accepted deliveries with passing evidence qualify.
pub fn preview(store: &Store, workspace_id: &str, ids: &[String], o: &RecapOptions) -> Result<RecapView> {
    if ids.is_empty() || ids.len() > MAX_DELIVERIES {
        bail!("choose between 1 and {MAX_DELIVERIES} deliveries");
    }
    let mut cards = Vec::new();
    for id in ids {
        if !valid_delivery_id(id) || ids.iter().filter(|x| *x == id).count() > 1 {
            bail!("invalid or duplicate delivery id");
        }
        let c = build_card(store, workspace_id, id)?;
        if c.local_status != "accepted" || !c.blockers.is_empty() {
            bail!("only accepted deliveries with complete, passing evidence can be recapped");
        }
        cards.push(c);
    }
    let html = render_html(&cards, o);
    scan_output(&html, &forbidden(store, workspace_id))?;
    let sha = sha256_hex(html.as_bytes());
    let title = format!("Proof of work · {} deliveries", cards.len());
    frozen_put(workspace_id, &sha, Frozen { html: html.clone(), title: title.clone(), count: cards.len() });
    let mut warnings = vec!["Preview is exactly what will be saved or shared. Redaction is best effort and not a guarantee.".to_string()];
    if o.include_agent_names || o.include_summary || o.include_commit || o.include_test_command || o.include_diff_stat {
        warnings.push("Optional details are included; review them before saving or sharing.".into());
    }
    Ok(RecapView {
        preview_id: sha.clone(),
        sha256: sha,
        html,
        recap: RecapV1 { version: 1, title: title.clone(), summary: format!("{} accepted deliveries", cards.len()), delivery_ids: ids.to_vec(), evidence: vec![], generated_ms: now_ms() },
        warnings,
    })
}

fn frozen_put(ws: &str, id: &str, f: Frozen) {
    let mut m = frozen().lock().unwrap_or_else(|e| e.into_inner());
    if m.len() >= 8 {
        m.clear();
    }
    m.insert((ws.into(), id.into()), f);
}

fn frozen_get(store: &Store, ws: &str, id: &str) -> Result<Frozen> {
    let m = frozen().lock().unwrap_or_else(|e| e.into_inner());
    let Some(f) = m.get(&(ws.to_string(), id.to_string())) else { bail!("Preview expired. Generate the preview again.") };
    if sha256_hex(f.html.as_bytes()) != id {
        bail!("Preview changed. Generate the preview again.");
    }
    scan_output(&f.html, &forbidden(store, ws))?;
    Ok(Frozen { html: f.html.clone(), title: f.title.clone(), count: f.count })
}

/// Write the frozen preview to a path the user chose.
pub fn export_to(store: &Store, ws: &str, preview_id: &str, path: &Path) -> Result<()> {
    let f = frozen_get(store, ws, preview_id)?;
    std::fs::write(path, f.html)?;
    Ok(())
}

/// Share the frozen preview to the workspace feed; requires explicit acknowledgement.
/// Attached as `.txt` (the attachment allow-list of every peer) and carries no mentions.
pub fn share_frozen(store: &Store, ws: &str, preview_id: &str, acknowledged: bool, author: &str, device_id: &str) -> Result<FeedEvent> {
    if !acknowledged {
        bail!("Confirm that every workspace peer will be able to read this recap.");
    }
    let f = frozen_get(store, ws, preview_id)?;
    let attachment = store.save_attachment_bytes(f.html.as_bytes(), "txt")?;
    let ev = FeedEvent {
        id: uuid_like(),
        ts: now_ms(),
        kind: FeedKind::Message,
        author: author.into(),
        device_id: device_id.into(),
        text: format!("🧾 Proof-of-work recap — {} deliveries", f.count),
        mentions: vec![],
        to_agents: vec![],
        attachments: vec![attachment],
        task_id: None,
        approval_id: None,
        pipeline_run_id: None,
        report_path: None,
    };
    store.append_event(ev.clone())?;
    let _ = &f.title;
    Ok(ev)
}

fn uuid_like() -> String {
    // Store::new_event_id is private; derive a unique, time-ordered-enough id from time + counter.
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let h = sha256_hex(format!("recap{}{n}{}", now_ms(), std::process::id()).as_bytes());
    format!("{}-{}-4{}-a{}-{}", &h[0..8], &h[8..12], &h[12..15], &h[15..18], &h[18..30])
}

#[tauri::command]
pub async fn recap_preview(st: State<'_, App>, workspace_id: String, delivery_ids: Vec<String>, options: RecapOptions) -> Res<RecapView> {
    let store = st.0.store_of(&workspace_id).await.map_err(err)?;
    tokio::task::spawn_blocking(move || preview(&store, &workspace_id, &delivery_ids, &options)).await.map_err(|e| e.to_string())?.map_err(err)
}

/// Asks where to save; returns the chosen path or `null` when cancelled.
#[tauri::command]
pub async fn recap_export(app: AppHandle, st: State<'_, App>, workspace_id: String, preview_id: String) -> Res<Option<String>> {
    let store = st.0.store_of(&workspace_id).await.map_err(err)?;
    // Validate before showing any dialog.
    let (s2, w2, p2) = (store.clone(), workspace_id.clone(), preview_id.clone());
    tokio::task::spawn_blocking(move || frozen_get(&s2, &w2, &p2).map(|_| ())).await.map_err(|e| e.to_string())?.map_err(err)?;
    #[cfg(desktop)]
    {
        use tauri_plugin_dialog::DialogExt;
        let picked = tauri::async_runtime::spawn_blocking(move || app.dialog().file().set_file_name("proof-of-work-recap.html").add_filter("HTML", &["html"]).blocking_save_file())
            .await
            .map_err(|e| e.to_string())?;
        let Some(path) = picked else { return Ok(None) };
        let path = path.into_path().map_err(|e| e.to_string())?;
        let p = path.clone();
        tokio::task::spawn_blocking(move || export_to(&store, &workspace_id, &preview_id, &p)).await.map_err(|e| e.to_string())?.map_err(err)?;
        Ok(Some(path.display().to_string()))
    }
    #[cfg(not(desktop))]
    {
        let _ = (app, store);
        Err("Saving files is only available on desktop".into())
    }
}

#[tauri::command]
pub async fn recap_share(app: AppHandle, st: State<'_, App>, workspace_id: String, preview_id: String, acknowledged: bool) -> Res<FeedEvent> {
    let store = st.0.store_of(&workspace_id).await.map_err(err)?;
    let device_id = st.0.device_id_of(&workspace_id).await.map_err(err)?;
    let author = format!("user@{}", crate::runtime::device_name());
    let ws = workspace_id.clone();
    let ev = tokio::task::spawn_blocking(move || share_frozen(&store, &ws, &preview_id, acknowledged, &author, &device_id))
        .await
        .map_err(|e| e.to_string())?
        .map_err(err)?;
    let _ = app.emit("sf://feed", json!({ "workspace_id": workspace_id, "event": ev }));
    let _ = app.emit("sf://state", json!({ "workspace_id": workspace_id }));
    Ok(ev)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deliveries::{approve, tests as dt};

    fn accepted() -> (tempfile::TempDir, Store, String, String) {
        let (d, store, ws) = dt::workspace();
        let id = dt::make(&store, &ws, true, 0, true);
        approve(&store, &ws, &id).unwrap();
        (d, store, ws, id)
    }

    #[test]
    fn default_recap_excludes_everything_private_and_is_frozen_by_hash() {
        let (_d, store, ws, id) = accepted();
        let v = preview(&store, &ws, &[id.clone()], &RecapOptions::default()).unwrap();
        assert_eq!(v.sha256, sha256_hex(v.html.as_bytes()));
        for private in ["tester", "reviewer", "Add widget", "abcdef1", "cargo test", "src/a.rs", "ok 12 tests", "dev-host", &ws, &id, crate::deliveries::tests::TASK, crate::deliveries::tests::PLAN] {
            assert!(!v.html.contains(private), "leaked {private}");
        }
        assert!(v.html.contains("Agent 1") && v.html.contains("Tests passed") && v.html.contains("<svg"));
        assert!(!v.html.contains("<script") && v.html.matches("http://").count() == 1, "only the SVG namespace may be a URL");
        // same inputs -> same hash
        assert_eq!(preview(&store, &ws, &[id.clone()], &RecapOptions::default()).unwrap().sha256, v.sha256);

        let out = _d.path().join("recap.html");
        export_to(&store, &ws, &v.preview_id, &out).unwrap();
        assert_eq!(std::fs::read_to_string(&out).unwrap(), v.html);
        assert!(export_to(&store, &ws, &"0".repeat(64), &out).is_err());
    }

    #[test]
    fn opt_in_adds_only_selected_details() {
        let (_d, store, ws, id) = accepted();
        let o = RecapOptions { include_summary: true, include_commit: true, include_agent_names: true, ..Default::default() };
        let v = preview(&store, &ws, &[id], &o).unwrap();
        assert!(v.html.contains("Add widget") && v.html.contains("abcdef1") && v.html.contains("tester"));
        assert!(!v.html.contains("cargo test") && !v.html.contains("src/a.rs"));
    }

    #[test]
    fn unaccepted_or_unknown_deliveries_are_refused() {
        let (_d, store, ws) = dt::workspace();
        let id = dt::make(&store, &ws, true, 0, true);
        assert!(preview(&store, &ws, &[id], &RecapOptions::default()).is_err());
        assert!(preview(&store, &ws, &[], &RecapOptions::default()).is_err());
        assert!(preview(&store, &ws, &["../x".into()], &RecapOptions::default()).is_err());
    }

    #[test]
    fn private_sentinel_in_summary_is_refused_when_opted_in_and_absent_otherwise() {
        let (_d, store, ws, id) = accepted();
        // Rewrite the delivery summary with a secret sentinel and re-accept.
        let path = store.sf_dir().join("deliveries").join("v1").join(format!("{id}.json"));
        let mut d: sentfinder_core::orchestration::DeliveryV1 = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        d.summary = "fix SF-SECRET-SENTINEL-12345 in C:\\Users\\me\\proj".into();
        std::fs::write(&path, serde_json::to_vec(&d).unwrap()).unwrap();
        approve(&store, &ws, &id).unwrap();
        let v = preview(&store, &ws, &[id.clone()], &RecapOptions::default()).unwrap();
        assert!(!v.html.contains("SENTINEL") && !v.html.contains("Users"));
        let o = RecapOptions { include_summary: true, ..Default::default() };
        let e = preview(&store, &ws, &[id], &o).unwrap_err().to_string();
        assert!(e.contains("refused"), "{e}");
    }

    #[test]
    fn scanner_catches_tokens_paths_and_device_names() {
        assert!(scan_output("<p>ok</p>", &[]).is_ok());
        assert!(scan_output("x ghp_abcdefghij12", &[]).is_err());
        assert!(scan_output("see D:/work", &[]).is_err());
        assert!(scan_output("at /home/me", &[]).is_err());
        assert!(scan_output("on MyLaptop", &["mylaptop".into()]).is_err());
        assert!(scan_output("-----BEGIN KEY", &[]).is_err());
        assert!(scan_output("task-ghp_x is fine", &[]).is_ok());
    }

    #[test]
    fn share_requires_acknowledgement_and_posts_inert_attachment() {
        let (_d, store, ws, id) = accepted();
        let v = preview(&store, &ws, &[id], &RecapOptions::default()).unwrap();
        assert!(share_frozen(&store, &ws, &v.preview_id, false, "user@x", "dev-host").is_err());
        assert!(store.read_feed(None, None).unwrap().is_empty());
        let ev = share_frozen(&store, &ws, &v.preview_id, true, "user@x", "dev-host").unwrap();
        assert!(ev.mentions.is_empty() && ev.attachments[0].ends_with(".txt"));
        let bytes = std::fs::read(store.attachment_path(&ev.attachments[0]).unwrap()).unwrap();
        assert_eq!(bytes, v.html.as_bytes());
        assert_eq!(store.read_feed(None, None).unwrap().len(), 1);
    }
}
