use sentfinder_core::{
    merge_workspace, now_ms, parse_mentions, render_handoff, word_count, ActionKind, ApprovalInput,
    ApprovalStatus, ConnectionMode, Device, FeedKind, GatedAction, HandoffInput, JoinTicket,
    NewTask, Pipeline, PipelineStep, Platform, Rule, RuleAction, RuleActionKind, RuleTrigger,
    RunStatus, Store, TaskStatus, TriggerKind,
};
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

fn handoff_task() -> NewTask {
    NewTask {
        title: "Review handoff @hermes".into(),
        description: "Review the changes".into(),
        assigned_to: "@Hermes".into(),
        created_by: "user@WinBox".into(),
        attachments: vec![],
        action: None,
        requester_device_id: "host-ep".into(),
    }
}

#[test]
fn handle_only_inbox_does_not_claim_a_synced_device_task() {
    let dir = tempdir().unwrap();
    let store = Store::init(dir.path(), "Crew", host()).unwrap();
    let (task, _) = store.create_task(handoff_task()).unwrap();
    let mut wire = serde_json::to_value(&task).unwrap();
    wire["assigned_device_id"] = serde_json::json!("target-device");
    store
        .write_rel(
            &format!("tasks/{}.json", task.id),
            &serde_json::to_vec(&wire).unwrap(),
        )
        .unwrap();
    assert_eq!(store.list_tasks().unwrap().len(), 1);
    assert_eq!(store.inbox("hermes").unwrap(), (vec![], vec![]));
}

#[test]
fn device_task_wakes_only_the_bound_agent_and_device() {
    let dir = tempdir().unwrap();
    let store = Store::init(dir.path(), "Crew", host()).unwrap();
    let (task, approval) = store
        .create_device_task(handoff_task(), "target-device")
        .unwrap();
    assert!(approval.is_none());
    assert_eq!(task.assigned_device_id.as_deref(), Some("target-device"));
    assert_eq!(store.get_task(&task.id).unwrap(), task);
    let events = store.read_feed(None, None).unwrap();
    assert_eq!(events.len(), 1);
    let event = &events[0];
    assert_eq!(event.kind, FeedKind::TaskCreated);
    assert!(
        event.mentions.is_empty() && event.to_agents.is_empty(),
        "v0.3 routes solely from these fields"
    );
    assert!(event.targets_device_task("@hermes", "target-device"));
    assert!(!event.targets_device_task("hermes", "Target-device"));
    assert!(!event.targets_device_task("other", "target-device"));
    assert_eq!(store.inbox("hermes").unwrap(), (vec![], vec![]));
    assert_eq!(
        store.inbox_for_device("hermes", "host-ep").unwrap(),
        (vec![], vec![])
    );
    assert_eq!(
        store.inbox_for_device("other", "target-device").unwrap(),
        (vec![], vec![])
    );
    assert_eq!(
        store.inbox_for_device("@hermes", "target-device").unwrap(),
        (events.clone(), vec![task.clone()])
    );
    assert_eq!(
        store
            .device_task_for_event(event, "hermes", "target-device")
            .unwrap(),
        Some(task.clone())
    );
    assert_eq!(
        store
            .device_task_for_event(event, "hermes", "host-ep")
            .unwrap(),
        None
    );

    let done = store
        .update_task_status(&task.id, TaskStatus::Done)
        .unwrap();
    assert_eq!(done.assigned_device_id, task.assigned_device_id);
    assert!(store
        .device_task_for_event(event, "hermes", "target-device")
        .unwrap()
        .is_none());
    assert_eq!(
        store.inbox_for_device("hermes", "target-device").unwrap(),
        (vec![], vec![])
    );
}

#[test]
fn device_task_waits_for_both_synced_records() {
    let sender_dir = tempdir().unwrap();
    let sender = Store::init(sender_dir.path(), "Crew", host()).unwrap();
    let (task, _) = sender
        .create_device_task(handoff_task(), "target-device")
        .unwrap();
    let event = sender.read_feed(None, None).unwrap().pop().unwrap();
    let path = format!("tasks/{}.json", task.id);
    let bytes = sender.read_rel(&path).unwrap();
    for event_first in [true, false] {
        let dir = tempdir().unwrap();
        let receiver = Store::init(dir.path(), "Crew", host()).unwrap();
        if event_first {
            receiver.append_event(event.clone()).unwrap();
        } else {
            receiver.write_rel(&path, &bytes).unwrap();
        }
        assert!(receiver
            .inbox_for_device("hermes", "target-device")
            .unwrap()
            .0
            .is_empty());
        if event_first {
            receiver.write_rel(&path, &bytes).unwrap();
        } else {
            receiver.append_event(event.clone()).unwrap();
        }
        assert_eq!(
            receiver
                .inbox_for_device("hermes", "target-device")
                .unwrap()
                .0,
            vec![event.clone()]
        );

        // A v0.3 task writer can drop the optional field. Do not fall back to handle routing.
        let mut legacy: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        legacy.as_object_mut().unwrap().remove("assigned_device_id");
        receiver
            .write_rel(&path, &serde_json::to_vec(&legacy).unwrap())
            .unwrap();
        assert!(receiver
            .get_task(&task.id)
            .unwrap()
            .assigned_device_id
            .is_none());
        assert!(receiver
            .inbox_for_device("hermes", "target-device")
            .unwrap()
            .0
            .is_empty());
    }
}

#[test]
fn device_task_rejects_blank_targets_and_approval_actions() {
    let dir = tempdir().unwrap();
    let store = Store::init(dir.path(), "Crew", host()).unwrap();
    assert!(store.create_device_task(handoff_task(), " ").is_err());
    let mut new = handoff_task();
    new.assigned_to = "@".into();
    assert!(store.create_device_task(new, "target-device").is_err());
    let mut new = handoff_task();
    new.action = Some(GatedAction {
        kind: ActionKind::FileDelete,
        command: None,
        paths: vec!["fixture.txt".into()],
        description: "Delete fixture".into(),
    });
    assert!(store.create_device_task(new, "target-device").is_err());
    assert!(store.list_tasks().unwrap().is_empty());
    assert!(store.list_approvals().unwrap().is_empty());
    assert!(store.read_feed(None, None).unwrap().is_empty());
}

#[test]
fn device_task_does_not_gain_a_handle_only_approval_route() {
    let dir = tempdir().unwrap();
    let store = Store::init(dir.path(), "Crew", host()).unwrap();
    let (task, _) = store
        .create_device_task(handoff_task(), "target-device")
        .unwrap();
    assert!(store
        .request_approval(ApprovalInput {
            requested_by: "hermes".into(),
            requester_device_id: "target-device".into(),
            target_agent: "hermes".into(),
            target_device_id: Some("target-device".into()),
            action: GatedAction {
                kind: ActionKind::FileDelete,
                command: None,
                paths: vec!["fixture.txt".into()],
                description: "Delete fixture".into(),
            },
            task_id: Some(task.id.clone()),
        })
        .is_err());
    assert_eq!(store.get_task(&task.id).unwrap(), task);
    assert!(store.list_approvals().unwrap().is_empty());
    assert_eq!(store.read_feed(None, None).unwrap().len(), 1);
}

#[test]
fn store_flow_end_to_end() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let store = Store::init(root, "Crew", host()).unwrap();
    store
        .ensure_agent("hermes", Some("Hermes"), Some("host-ep".into()))
        .unwrap();
    store.ensure_agent("codex", Some("Codex"), None).unwrap();

    let ws = store.workspace().unwrap();
    assert_eq!(ws.version, 1);
    assert!(ws.lan_code.starts_with("SF-"));
    assert_eq!(ws.auth_token.len(), 32);
    assert!(ws.security.safety_gate);
    assert_eq!(ws.security.approval_timeout_secs, 600);

    // Legacy ticket roundtrip; this fixture uses a symbolic endpoint, not a 32-byte key.
    let t = JoinTicket {
        v: 1,
        workspace_id: ws.id.clone(),
        workspace_name: ws.name.clone(),
        endpoint_id: "host-ep".into(),
        relay_url: None,
        direct_addrs: vec![],
        token: ws.auth_token.clone(),
    };
    let enc = t.encode_legacy().unwrap();
    assert!(enc.starts_with("sf1:"));
    assert_eq!(JoinTicket::decode(&enc.to_uppercase()).unwrap(), t);

    // post with mentions + @all
    let ev = store
        .post_message(
            "user@WinBox",
            "host-ep",
            "hello @hermes and @all",
            vec![],
            Platform::Windows,
        )
        .unwrap();
    assert!(ev.mentions.contains(&"hermes".to_string()));
    assert!(ev.mentions.contains(&"codex".to_string()));

    // image + rule forward Windows -> @hermes
    store
        .save_rules(&[Rule {
            id: "r-img".into(),
            name: "win shots".into(),
            enabled: true,
            trigger: RuleTrigger {
                kind: TriggerKind::ImageDropped,
                platform: Some(Platform::Windows),
                from_agent: None,
                contains: None,
            },
            action: RuleAction {
                kind: RuleActionKind::ForwardToAgent,
                agent: Some("hermes".into()),
                prompt: Some("please review this screenshot".into()),
                pipeline_id: None,
            },
        }])
        .unwrap();
    let png = [0x89u8, b'P', b'N', b'G', 0, 1, 2, 3];
    let att = store.save_attachment_bytes(&png, "png").unwrap();
    assert!(att.ends_with(".png"));
    assert_eq!(att.len(), 16 + 4);
    let img = store
        .post_message(
            "user@WinBox",
            "host-ep",
            "",
            vec![att.clone()],
            Platform::Windows,
        )
        .unwrap();
    assert_eq!(img.kind, FeedKind::Image);
    let feed = store.read_feed(None, None).unwrap();
    let fwd = feed.iter().find(|e| {
        e.kind == FeedKind::Message
            && e.text.contains("please review")
            && e.to_agents == vec!["hermes"]
    });
    assert!(fwd.is_some(), "rule should forward image to hermes");
    // rule-generated events must not re-trigger (no extra copies)
    let fwds = feed
        .iter()
        .filter(|e| e.text.contains("please review"))
        .count();
    assert_eq!(fwds, 1);

    // gated assign_task
    let (task, appr) = store
        .create_task(NewTask {
            title: "rm secrets".into(),
            description: "delete".into(),
            assigned_to: "hermes".into(),
            created_by: "user@WinBox".into(),
            attachments: vec![],
            action: Some(GatedAction {
                kind: ActionKind::FileDelete,
                command: None,
                paths: vec!["src/main.rs".into()],
                description: "delete main".into(),
            }),
            requester_device_id: "host-ep".into(),
        })
        .unwrap();
    let appr = appr.expect("gated action should create approval");
    assert_eq!(task.status, TaskStatus::PendingApproval);
    let (_evs, inbox_tasks) = store.inbox("hermes").unwrap();
    assert!(!inbox_tasks.iter().any(|t| t.id == task.id));

    store
        .decide_approval(&appr.id, true, "user@WinBox")
        .unwrap();
    let t2 = store.get_task(&task.id).unwrap();
    assert_eq!(t2.status, TaskStatus::Todo);
    let (_evs, inbox_tasks) = store.inbox("hermes").unwrap();
    assert!(inbox_tasks.iter().any(|t| t.id == task.id));

    // reject path
    let (task_r, appr_r) = store
        .create_task(NewTask {
            title: "shell".into(),
            description: "x".into(),
            assigned_to: "hermes".into(),
            created_by: "user".into(),
            attachments: vec![],
            action: Some(GatedAction {
                kind: ActionKind::ShellCommand,
                command: Some("rm -rf /".into()),
                paths: vec![],
                description: "nope".into(),
            }),
            requester_device_id: "host-ep".into(),
        })
        .unwrap();
    let appr_r = appr_r.unwrap();
    let decided = store.decide_approval(&appr_r.id, false, "user").unwrap();
    assert_eq!(decided.status, ApprovalStatus::Rejected);
    let tr = store.get_task(&task_r.id).unwrap();
    assert_eq!(tr.status, TaskStatus::Todo);
    let feed = store.read_feed(None, None).unwrap();
    assert!(feed
        .iter()
        .any(|e| e.kind == FeedKind::ApprovalDecided && e.text == "rejected"));
    let (_evs, inbox_tasks) = store.inbox("hermes").unwrap();
    assert!(!inbox_tasks.iter().any(|t| t.id == task_r.id));

    // expire
    let (task_e, appr_e) = store
        .create_task(NewTask {
            title: "pkg".into(),
            description: "x".into(),
            assigned_to: "hermes".into(),
            created_by: "user".into(),
            attachments: vec![],
            action: Some(GatedAction {
                kind: ActionKind::PackageInstall,
                command: Some("npm i evil".into()),
                paths: vec![],
                description: "install".into(),
            }),
            requester_device_id: "host-ep".into(),
        })
        .unwrap();
    let appr_e = appr_e.unwrap();
    let expired = store.expire_approvals(appr_e.expires_at + 1).unwrap();
    assert!(expired.iter().any(|a| a.id == appr_e.id));
    assert_eq!(
        store.get_approval(&appr_e.id).unwrap().status,
        ApprovalStatus::Expired
    );
    let (_evs, inbox_tasks) = store.inbox("hermes").unwrap();
    assert!(!inbox_tasks.iter().any(|t| t.id == task_e.id));

    // 3-step pipeline with injected handoff
    store
        .save_pipelines(&[Pipeline {
            id: "p1".into(),
            name: "triple".into(),
            steps: vec![
                PipelineStep {
                    agent: "hermes".into(),
                    device_hint: None,
                    prompt: "step one".into(),
                    attach_previous: true,
                },
                PipelineStep {
                    agent: "codex".into(),
                    device_hint: None,
                    prompt: "step two".into(),
                    attach_previous: true,
                },
                PipelineStep {
                    agent: "hermes".into(),
                    device_hint: None,
                    prompt: "step three".into(),
                    attach_previous: true,
                },
            ],
        }])
        .unwrap();
    let run = store
        .trigger_pipeline("p1", "the input payload", "user@WinBox")
        .unwrap();
    assert_eq!(run.status, RunStatus::Running);
    let t0 = store.get_task(&run.step_tasks[0]).unwrap();
    assert!(t0.description.contains("Input: the input payload"));
    let huge: String = (0..400).map(|i| format!("word{i} ")).collect();
    let files: Vec<String> = (0..20).map(|i| format!("f{i}.rs")).collect();
    let (done0, path0) = store
        .complete_task_with_handoff(
            &t0.id,
            HandoffInput {
                summary: huge.clone(),
                files_changed: files.clone(),
                attachments: vec![att.clone()],
                next_action: huge.clone(),
            },
            "hermes",
            "host-ep",
        )
        .unwrap();
    assert_eq!(done0.status, TaskStatus::Done);
    let md = fs::read_to_string(&path0).unwrap();
    assert!(md.contains("## Summary"));
    assert!(md.contains("## Files Changed"));
    assert!(md.contains("## Attachments"));
    assert!(md.contains("## Next Action"));
    assert!(word_count(&md) < 250);

    let run = store
        .list_runs()
        .unwrap()
        .into_iter()
        .find(|r| r.id == run.id)
        .unwrap();
    assert_eq!(run.step_tasks.len(), 2);
    let t1 = store.get_task(&run.step_tasks[1]).unwrap();
    assert!(t1
        .description
        .contains("Previous step handoff: .sentfinder/reports/handoff-"));
    assert!(t1.description.contains(&format!("Attachment IDs: {att}")));
    assert_eq!(t1.attachments, vec![att.clone()]);

    store
        .complete_task_with_handoff(
            &t1.id,
            HandoffInput {
                summary: "mid".into(),
                files_changed: vec!["a.rs".into()],
                attachments: vec![att.clone()],
                next_action: "go".into(),
            },
            "codex",
            "host-ep",
        )
        .unwrap();
    let run = store
        .list_runs()
        .unwrap()
        .into_iter()
        .find(|r| r.id == run.id)
        .unwrap();
    let t2 = store.get_task(&run.step_tasks[2]).unwrap();
    store
        .complete_task_with_handoff(
            &t2.id,
            HandoffInput {
                summary: "final summary here".into(),
                files_changed: vec![],
                attachments: vec![],
                next_action: "ship".into(),
            },
            "hermes",
            "host-ep",
        )
        .unwrap();
    let run = store
        .list_runs()
        .unwrap()
        .into_iter()
        .find(|r| r.id == run.id)
        .unwrap();
    assert_eq!(run.status, RunStatus::Completed);
    let feed = store.read_feed(None, None).unwrap();
    assert!(feed.iter().any(|e| e.kind == FeedKind::PipelineCompleted));

    // digest: last_seen vs first join
    let now = now_ms();
    let d = store.get_lil_finder_digest("missing-device", now).unwrap();
    assert!(d.first_join);
    assert!(d.greeting.contains("Welcome to Crew"));
    assert!(d.since <= now - 24 * 60 * 60 * 1000 + 1000);

    store.mark_seen("host-ep", 50).unwrap();
    let d2 = store.get_lil_finder_digest("host-ep", now).unwrap();
    assert!(!d2.first_join);
    assert!(d2.greeting.contains("Welcome back"));
    assert_eq!(d2.since, 50);
    assert!(!d2.completed.is_empty());

    store.mark_seen("host-ep", now).unwrap();
    let d3 = store.get_lil_finder_digest("host-ep", now).unwrap();
    assert!(d3.headline.to_ascii_lowercase().contains("quiet") || d3.total_events == 0);

    // merge
    let local = store.workspace().unwrap();
    let mut remote = local.clone();
    remote.name = "Other".into();
    remote.devices.push(Device {
        id: "peer".into(),
        name: "Mac".into(),
        platform: Platform::Macos,
        connection: ConnectionMode::DirectLan,
        ping_ms: Some(12),
        last_seen_timestamp: now,
        is_host: false,
    });
    let merged = merge_workspace(local.clone(), remote, true);
    assert_eq!(merged.name, "Other");
    assert!(merged.devices.iter().any(|d| d.id == "peer"));

    // manifest excludes feed and local
    let man = store.manifest().unwrap();
    assert!(!man.iter().any(|e| e.rel_path == "feed.jsonl"));
    assert!(!man.iter().any(|e| e.rel_path.starts_with("local/")));
    assert!(man.iter().any(|e| e.rel_path == "workspace.json"));

    // write_rel path traversal
    assert!(store.write_rel("../etc/passwd", b"x").is_err());
    assert!(store.write_rel("local/device.key", b"x").is_err());
    assert!(store.read_rel("tasks/../../secret").is_err());

    // append_event dedupe
    let ev = store.read_feed(None, Some(1)).unwrap();
    let id = ev[0].id.clone();
    let clone = store
        .read_feed(None, None)
        .unwrap()
        .into_iter()
        .find(|e| e.id == id)
        .unwrap();
    assert!(!store.append_event(clone).unwrap());

    // mentions helper
    assert_eq!(
        parse_mentions("@Hermes", &["hermes".into()]),
        vec!["hermes"]
    );

    // handoff helper still has 4 sections
    let md = render_handoff(
        &done0,
        &HandoffInput {
            summary: "s".into(),
            files_changed: vec![],
            attachments: vec![],
            next_action: "n".into(),
        },
    );
    assert!(md.contains("## Next Action"));
}
