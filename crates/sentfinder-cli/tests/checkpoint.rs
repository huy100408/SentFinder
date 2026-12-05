use sentfinder_cli::checkpoint;
use sentfinder_core::{NewTask, Store, TaskStatus};
use std::process::Command;

const BIN: &str = env!("CARGO_BIN_EXE_sentfinder");

#[test]
fn quota_during_action_marks_uncertain_without_raw_output() {
    let capture = checkpoint::capture_quota(true, 2);
    assert_eq!(capture.known_completed.len(), 2);
    assert_eq!(capture.uncertain_actions, vec!["An action may have been in flight; operator reconciliation required."]);
    assert!(!capture.resume_allowed());
}

#[test]
fn quota_without_observed_action_still_requires_reconciliation() {
    let capture = checkpoint::capture_quota(false, 0);
    assert!(!capture.resume_allowed());
    assert!(!capture.uncertain_actions.is_empty());
}

#[test]
fn legacy_task_ids_map_to_valid_stable_keys() {
    let a = checkpoint::checkpoint_key("t-1a2b3c4d").unwrap();
    assert_eq!(a, checkpoint::checkpoint_key("t-1a2b3c4d").unwrap());
    assert_ne!(a, checkpoint::checkpoint_key("t-1a2b3c4e").unwrap());
    sentfinder_core::orchestration::validate_id(&a, "task").unwrap();
    assert!(checkpoint::checkpoint_key("../evil").is_err());
}

/// A fake runner script: counts spawns, prints a quota marker plus a secret, exits non-zero.
#[cfg(windows)]
fn fake_runner(dir: &std::path::Path, counter: &std::path::Path, secret: &str) -> String {
    let c = counter.to_str().unwrap();
    let p = dir.join("fake-runner.cmd");
    let body = format!("@echo x>> \"{c}\"\r\n@echo Error: usage limit reached, quota exceeded token={secret}\r\n@exit /b 1\r\n");
    std::fs::write(&p, body).unwrap();
    p.to_str().unwrap().to_owned()
}

#[cfg(unix)]
fn fake_runner(dir: &std::path::Path, counter: &std::path::Path, secret: &str) -> String {
    use std::os::unix::fs::PermissionsExt;
    let c = counter.to_str().unwrap();
    let p = dir.join("fake-runner.sh");
    let body = format!("#!/bin/sh\necho x >> '{c}'\necho 'Error: usage limit reached, quota exceeded token={secret}'\nexit 1\n");
    std::fs::write(&p, body).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p.to_str().unwrap().to_owned()
}

fn run(cmd: &mut Command) -> String {
    let out = cmd.output().expect("spawn");
    assert!(out.status.success(), "{cmd:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn autopilot_quota_exit_writes_sanitized_checkpoint_blocks_task_and_never_respawns() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let d = dir.to_str().unwrap();
    run(Command::new(BIN).args(["init", d, "--name", "Quota"]));
    // The workdir is a git repo so base/head commits are recorded.
    run(Command::new("git").args(["-C", d, "init", "-q"]));
    std::fs::write(dir.join("README.md"), "x").unwrap();
    run(Command::new("git").args(["-C", d, "add", "README.md"]));
    run(Command::new("git").args(["-C", d, "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "init"]));

    let secret = "sk-ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let store = Store::open(dir).unwrap();
    let (task, _) = store
        .create_task(NewTask {
            title: "Ship the thing".into(),
            description: format!("private prompt text {secret}"),
            assigned_to: "bot".into(),
            created_by: "alice".into(),
            attachments: vec![],
            action: None,
            requester_device_id: String::new(),
        })
        .unwrap();

    let counter = dir.join("spawns.txt");
    let runner_dir = tempfile::tempdir().unwrap();
    let runner = fake_runner(runner_dir.path(), &counter, secret);
    let go = || {
        Command::new(BIN)
            .args(["autopilot", d, "--agent", "bot", "--once", "--catch-up", "--no-notify", "--", &runner])
            .output()
            .unwrap()
    };
    go();
    let spawns = || std::fs::read_to_string(&counter).map(|s| s.lines().count()).unwrap_or(0);
    assert_eq!(spawns(), 1, "exactly one spawn, no extra retry");

    let store = Store::open(dir).unwrap();
    let cp = checkpoint::get(&store, &task.id).expect("checkpoint written");
    assert_eq!(cp.task_id, task.id);
    assert_eq!(cp.version, 1);
    assert!(cp.base_commit.len() >= 7 && cp.head_commit.as_deref() == Some(cp.base_commit.as_str()));
    assert!(!cp.uncertain_actions.is_empty());
    // Raw record on disk: no secret, no prompt text, no runner output.
    let key = checkpoint::checkpoint_key(&task.id).unwrap();
    let raw = std::fs::read_to_string(dir.join(format!(".sentfinder/local/orchestration/v1/checkpoints/{key}.json"))).unwrap();
    for bad in [secret, "private prompt text", "usage limit reached", "Ship the thing"] {
        assert!(!raw.contains(bad), "leaked {bad}: {raw}");
    }
    // Reconcile required; task blocked so it cannot be reassigned/replayed.
    let entries = checkpoint::list(&store).unwrap();
    assert_eq!(entries.len(), 1);
    assert!(entries[0].blocked_on_reconcile);
    assert_eq!(store.get_task(&task.id).unwrap().status, TaskStatus::PendingApproval);

    // Another autopilot pass must not wake the agent for that task again.
    go();
    assert_eq!(spawns(), 1, "blocked task is not replayed");

    // Reconcile: a note is mandatory; without approval no new task is created.
    assert!(checkpoint::reconcile(&store, &task.id, "  ", true).is_err());
    let before = store.list_tasks().unwrap().len();
    checkpoint::reconcile(&store, &task.id, "checked repo by hand", false).unwrap();
    assert_eq!(store.list_tasks().unwrap().len(), before);
    assert!(!checkpoint::list(&store).unwrap()[0].blocked_on_reconcile);
    // Explicit approval creates exactly one new attempt carrying only the sanitized summary.
    checkpoint::reconcile(&store, &task.id, "approved retry", true).unwrap();
    checkpoint::reconcile(&store, &task.id, "approved retry again", true).unwrap();
    let tasks = store.list_tasks().unwrap();
    assert_eq!(tasks.len(), before + 1);
    let new_id = checkpoint::list(&store).unwrap()[0].reconcile.clone().unwrap().new_task_id.unwrap();
    let new = store.get_task(&new_id).unwrap();
    assert_eq!(new.assigned_to, "bot");
    assert!(new.description.contains("Do not replay uncertain actions"));
    assert!(!new.description.contains(secret));
    assert_eq!(store.get_task(&task.id).unwrap().status, TaskStatus::PendingApproval);
    assert_eq!(spawns(), 1, "reconcile never spawns a runner");
}
