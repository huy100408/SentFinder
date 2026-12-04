use serde::{Deserialize, Serialize};

use crate::model::{ApprovalRequest, ApprovalStatus, FeedEvent, FeedKind, WorkspaceFile};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DigestHandoff {
    pub task_id: String,
    pub title: String,
    pub agent: String,
    pub device_name: String,
    pub highlights: Vec<String>,
    pub report_path: String,
    pub event_id: Option<String>,
    pub completed_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DigestAttachment {
    pub id: String,
    pub author: String,
    pub event_id: String,
    pub ts: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DigestReport {
    pub path: String,
    pub title: String,
    pub author: String,
    pub event_id: Option<String>,
    pub ts: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentActivity {
    pub agent: String,
    pub device_name: String,
    pub messages: usize,
    pub tasks_completed: usize,
    pub images: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LilFinderDigest {
    pub workspace_id: String,
    pub workspace_name: String,
    pub since: i64,
    pub now: i64,
    pub first_join: bool,
    pub greeting: String,
    pub completed: Vec<DigestHandoff>,
    pub new_attachments: Vec<DigestAttachment>,
    pub new_reports: Vec<DigestReport>,
    pub pending_approvals: Vec<ApprovalRequest>,
    pub by_agent: Vec<AgentActivity>,
    pub total_events: usize,
    pub headline: String,
}

const DAY_MS: i64 = 24 * 60 * 60 * 1000;

pub fn digest_since(ws: &WorkspaceFile, device_id: &str, now: i64) -> (i64, bool) {
    let device = ws.devices.iter().find(|d| d.id == device_id);
    match device {
        None => (now.saturating_sub(DAY_MS), true),
        Some(d) if d.last_seen_timestamp == 0 => (now.saturating_sub(DAY_MS), true),
        Some(d) => (d.last_seen_timestamp, false),
    }
}

pub fn greeting(workspace_name: &str, first_join: bool) -> String {
    if first_join {
        format!(
            "Hey! Welcome to {workspace_name}! Here's what the crew got done in the last 24 hours:"
        )
    } else {
        format!(
            "Hey! Welcome back to {workspace_name}! Here's what the crew got done while you were away:"
        )
    }
}

pub fn highlights_from_handoff_md(md: &str) -> Vec<String> {
    let mut in_summary = false;
    let mut bullets: Vec<String> = Vec::new();
    for line in md.lines() {
        let t = line.trim();
        if t.starts_with("## ") {
            in_summary = t.eq_ignore_ascii_case("## Summary");
            continue;
        }
        if !in_summary {
            continue;
        }
        if t.starts_with('#') {
            break;
        }
        if t.is_empty() {
            continue;
        }
        let item = t.trim_start_matches(['-', '*', '•']).trim();
        if !item.is_empty() {
            bullets.push(item.to_string());
        }
        if bullets.len() >= 3 {
            break;
        }
    }
    if bullets.is_empty() {
        if let Some(sec) = md.split("## Summary").nth(1) {
            let rest = sec.split("## ").next().unwrap_or(sec);
            let words: Vec<&str> = rest.split_whitespace().collect();
            if !words.is_empty() {
                let take = words.len().min(24);
                bullets.push(words[..take].join(" "));
            }
        }
    }
    bullets.into_iter().take(3).collect()
}

pub fn device_name_of(ws: &WorkspaceFile, device_id: &str) -> String {
    ws.devices
        .iter()
        .find(|d| d.id == device_id)
        .map(|d| d.name.clone())
        .unwrap_or_else(|| device_id.to_string())
}

pub fn build_digest(
    ws: &WorkspaceFile,
    device_id: &str,
    now: i64,
    events: &[FeedEvent],
    pending_approvals: Vec<ApprovalRequest>,
    handoff_loader: impl Fn(&str) -> Option<String>,
) -> LilFinderDigest {
    let (since, first_join) = digest_since(ws, device_id, now);
    let greeting = greeting(&ws.name, first_join);
    let relevant: Vec<&FeedEvent> = events
        .iter()
        .filter(|e| e.ts > since && e.ts <= now)
        .collect();
    let total_events = relevant.len();

    let mut completed = Vec::new();
    let mut new_attachments = Vec::new();
    let mut new_reports = Vec::new();

    for e in &relevant {
        if e.kind == FeedKind::TaskCompleted {
            let report_path = e.report_path.clone().unwrap_or_else(|| {
                format!(
                    "reports/handoff-{}.md",
                    e.task_id.as_deref().unwrap_or("unknown")
                )
            });
            let md = handoff_loader(&report_path).unwrap_or_default();
            let highlights = highlights_from_handoff_md(&md);
            completed.push(DigestHandoff {
                task_id: e.task_id.clone().unwrap_or_default(),
                title: e.text.clone(),
                agent: e.author.clone(),
                device_name: device_name_of(ws, &e.device_id),
                highlights,
                report_path,
                event_id: Some(e.id.clone()),
                completed_at: e.ts,
            });
        }
        for att in &e.attachments {
            new_attachments.push(DigestAttachment {
                id: att.clone(),
                author: e.author.clone(),
                event_id: e.id.clone(),
                ts: e.ts,
            });
        }
        if e.kind == FeedKind::Report {
            if let Some(p) = &e.report_path {
                new_reports.push(DigestReport {
                    path: p.clone(),
                    title: e.text.clone(),
                    author: e.author.clone(),
                    event_id: Some(e.id.clone()),
                    ts: e.ts,
                });
            }
        }
        if e.kind == FeedKind::TaskCompleted {
            if let Some(p) = &e.report_path {
                if !new_reports.iter().any(|r| r.path == *p) {
                    new_reports.push(DigestReport {
                        path: p.clone(),
                        title: format!("Handoff {}", e.task_id.as_deref().unwrap_or("")),
                        author: e.author.clone(),
                        event_id: Some(e.id.clone()),
                        ts: e.ts,
                    });
                }
            }
        }
    }

    let pending_approvals: Vec<ApprovalRequest> = pending_approvals
        .into_iter()
        .filter(|a| a.status == ApprovalStatus::Pending)
        .collect();

    let mut by_agent: Vec<AgentActivity> = Vec::new();
    for e in &relevant {
        let handle = e.author.trim_start_matches('@').to_string();
        if handle.starts_with("user@") {
            continue;
        }
        let slot = if let Some(i) = by_agent.iter().position(|a| a.agent == handle) {
            i
        } else {
            by_agent.push(AgentActivity {
                agent: handle.clone(),
                device_name: device_name_of(ws, &e.device_id),
                messages: 0,
                tasks_completed: 0,
                images: 0,
            });
            by_agent.len() - 1
        };
        match e.kind {
            FeedKind::Message => by_agent[slot].messages += 1,
            FeedKind::TaskCompleted => by_agent[slot].tasks_completed += 1,
            FeedKind::Image => by_agent[slot].images += 1,
            _ => {}
        }
    }

    let quiet = completed.is_empty()
        && new_attachments.is_empty()
        && new_reports.is_empty()
        && pending_approvals.is_empty();
    let headline = if quiet {
        "All quiet — nothing new since you last checked.".to_string()
    } else {
        format!(
            "{} completed, {} attachments, {} reports, {} pending approvals.",
            completed.len(),
            new_attachments.len(),
            new_reports.len(),
            pending_approvals.len()
        )
    };

    LilFinderDigest {
        workspace_id: ws.id.clone(),
        workspace_name: ws.name.clone(),
        since,
        now,
        first_join,
        greeting,
        completed,
        new_attachments,
        new_reports,
        pending_approvals,
        by_agent,
        total_events,
        headline,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Agent, ConnectionMode, Device, Platform, Security};

    fn ws() -> WorkspaceFile {
        WorkspaceFile {
            version: 1,
            id: "w".into(),
            name: "Demo".into(),
            created_at: 0,
            host_device_id: "h".into(),
            auth_token: "aa".into(),
            lan_code: "SF-0001".into(),
            devices: vec![Device {
                id: "d1".into(),
                name: "laptop".into(),
                platform: Platform::Windows,
                connection: ConnectionMode::Local,
                ping_ms: None,
                last_seen_timestamp: 1000,
                is_host: true,
            }],
            agents: vec![Agent {
                handle: "hermes".into(),
                display_name: "Hermes".into(),
                device_id: Some("d1".into()),
                status: crate::model::AgentStatus::Idle,
                last_active: 0,
            }],
            security: Security::default(),
        }
    }

    #[test]
    fn first_join_when_absent() {
        let w = ws();
        let (since, first) = digest_since(&w, "missing", 10_000 + DAY_MS);
        assert!(first);
        assert_eq!(since, 10_000);
        let g = greeting("Demo", true);
        assert!(g.contains("Welcome to Demo"));
        let g2 = greeting("Demo", false);
        assert!(g2.contains("Welcome back"));
    }

    #[test]
    fn highlights_from_summary() {
        let md = "# Handoff\n\n## Summary\n- one\n- two\n- three\n- four\n\n## Files Changed\n";
        let h = highlights_from_handoff_md(md);
        assert_eq!(h, vec!["one", "two", "three"]);
    }
}
