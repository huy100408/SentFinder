use sentfinder_core::orchestration::*;

fn plan() -> PlanV1 {
    PlanV1 {
        version: 1,
        id: "plan_123e4567-e89b-42d3-a456-426614174000".into(),
        workspace_id: "workspace".into(),
        goal: "goal".into(),
        revision: 1,
        created_ms: 1,
        tasks: vec![PlanTask {
            id: "task_123e4567-e89b-42d3-a456-426614174001".into(),
            title: "title".into(),
            objective: "objective".into(),
            assigned_agent: "author".into(),
            assigned_device_id: "device-a".into(),
            depends_on: vec![],
            test_commands: vec!["test".into()],
            reviewer_agent: "reviewer".into(),
            reviewer_device_id: "device-b".into(),
        }],
        budget: BudgetLimit {
            max_tokens: Some(100),
            max_usd: None,
        },
        state: PlanState::Draft,
    }
}

#[test]
fn invalid_dag_and_duplicate_ids_rejected() {
    let mut p = plan();
    assert!(validate_plan(&p).is_ok());
    p.tasks.push(p.tasks[0].clone());
    assert!(validate_plan(&p).is_err());
    p.tasks.pop();
    let id = p.tasks[0].id.clone();
    p.tasks[0].depends_on.push(id);
    assert!(validate_plan(&p).is_err());
}

#[test]
fn self_review_rejected() {
    let mut p = plan();
    p.tasks[0].reviewer_agent = p.tasks[0].assigned_agent.clone();
    p.tasks[0].reviewer_device_id = p.tasks[0].assigned_device_id.clone();
    assert!(validate_plan(&p).is_err());
}

#[test]
fn plan_revision_changes_approval_hash() {
    let mut p = plan();
    let original = plan_approval_hash(&p).unwrap();
    p.state = PlanState::Running;
    assert_eq!(original, plan_approval_hash(&p).unwrap());
    p.revision += 1;
    assert_ne!(original, plan_approval_hash(&p).unwrap());
}

#[test]
fn unknown_schema_denied() {
    let mut p = plan();
    p.version = 2;
    assert!(validate_plan(&p).is_err());
    let mut v = serde_json::to_value(plan()).unwrap();
    v["unexpected"] = true.into();
    assert!(serde_json::from_value::<PlanV1>(v).is_err());
}

#[test]
fn malicious_path_rejected() {
    let mut p = plan();
    p.id = "../../escape".into();
    assert!(validate_plan(&p).is_err());
}

#[test]
fn old_workspace_untouched() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join(".sentfinder")).unwrap();
    let legacy = root.path().join(".sentfinder/workspace.json");
    std::fs::write(&legacy, br#"{"id":"workspace","legacy":true}"#).unwrap();
    let store = OrchestrationStore::open(root.path(), "workspace").unwrap();
    assert!(store.read_plan(&plan().id).is_err());
    assert_eq!(
        std::fs::read(&legacy).unwrap(),
        br#"{"id":"workspace","legacy":true}"#
    );
    assert_eq!(
        std::fs::read_dir(root.path().join(".sentfinder"))
            .unwrap()
            .count(),
        1
    );
}

#[test]
fn local_store_lock_roundtrip_and_bounded_reads() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join(".sentfinder")).unwrap();
    std::fs::write(
        root.path().join(".sentfinder/workspace.json"),
        br#"{"id":"workspace"}"#,
    )
    .unwrap();
    let store = OrchestrationStore::open(root.path(), "workspace").unwrap();
    let guard = store.lock_local().unwrap();
    assert!(store.lock_local().is_err());
    let state =
        serde_json::json!({"version":1,"workspace_id":"workspace","owner_device_id":"device-a"});
    assert!(
        guard
            .write(LocalRecord::State, &serde_json::json!({"version":1}))
            .is_err()
    );
    assert!(
        guard
            .write(
                LocalRecord::PhoneTrust,
                &serde_json::json!({"version":1,"workspace_id":"workspace"})
            )
            .is_err()
    );
    guard.write(LocalRecord::State, &state).unwrap();
    assert_eq!(
        guard.read::<serde_json::Value>(LocalRecord::State).unwrap(),
        state
    );
    assert!(
        guard
            .write(LocalRecord::State, &serde_json::json!({"version":2}))
            .is_err()
    );
    drop(guard);
    let guard = store.lock_local().unwrap();
    let path = root
        .path()
        .join(".sentfinder/local/orchestration/v1/state.json");
    std::fs::write(path, vec![b'x'; 65537]).unwrap();
    assert!(guard.read::<serde_json::Value>(LocalRecord::State).is_err());
}

#[test]
fn plan_storage_validates_scope_ids_and_size() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join(".sentfinder")).unwrap();
    std::fs::write(
        root.path().join(".sentfinder/workspace.json"),
        br#"{"id":"workspace"}"#,
    )
    .unwrap();
    assert!(OrchestrationStore::open(root.path(), "wrong").is_err());
    let store = OrchestrationStore::open(root.path(), "workspace").unwrap();
    store.write_plan(&plan()).unwrap();
    assert_eq!(store.read_plan(&plan().id).unwrap().id, plan().id);
    assert!(store.read_plan("../../escape").is_err());
    assert!(
        store
            .lock_local()
            .unwrap()
            .write(
                LocalRecord::Checkpoint("../evil"),
                &serde_json::json!({"version":1})
            )
            .is_err()
    );
    let file = root
        .path()
        .join(format!(".sentfinder/plans/v1/{}.json", plan().id));
    std::fs::write(file, vec![b'x'; 65537]).unwrap();
    assert!(store.read_plan(&plan().id).is_err());
}

#[test]
fn symlinked_storage_is_rejected() {
    let root = tempfile::tempdir().unwrap();
    let target = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join(".sentfinder")).unwrap();
    std::fs::write(
        root.path().join(".sentfinder/workspace.json"),
        br#"{"id":"workspace"}"#,
    )
    .unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(target.path(), root.path().join(".sentfinder/plans")).unwrap();
    #[cfg(windows)]
    {
        // Junctions do not require Windows developer-mode symlink privileges.
        let status = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(root.path().join(".sentfinder").join("plans"))
            .arg(target.path())
            .status()
            .unwrap();
        assert!(status.success());
    }
    let store = OrchestrationStore::open(root.path(), "workspace").unwrap();
    assert!(store.write_plan(&plan()).is_err());
    assert_eq!(std::fs::read_dir(target.path()).unwrap().count(), 0);
}

#[test]
fn manifest_hash_binds_full_evidence_and_request() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join(".sentfinder")).unwrap();
    std::fs::write(
        root.path().join(".sentfinder/workspace.json"),
        br#"{"id":"workspace"}"#,
    )
    .unwrap();
    let store = OrchestrationStore::open(root.path(), "workspace").unwrap();
    let evidence = EvidenceRef {
        id: "x".into(),
        media_type: "text/plain".into(),
        sha256: "a".repeat(64),
        size: 1,
        label: "label".into(),
    };
    let hash = evidence_manifest_hash(&[evidence.clone()]).unwrap();
    let mut edited = evidence.clone();
    edited.label = "changed".into();
    assert_ne!(hash, evidence_manifest_hash(&[edited]).unwrap());
    let request = GateRequest {
        version: 1,
        id: "gate_123e4567-e89b-42d3-a456-426614174002".into(),
        workspace_id: "workspace".into(),
        owner_device_id: "owner".into(),
        phone_device_id: "phone".into(),
        task_id: None,
        purpose: GatePurpose::Plan,
        action_sha256: "a".repeat(64),
        evidence: vec![evidence],
        evidence_sha256: "b".repeat(64),
        created_ms: 1,
        expires_ms: 2,
        nonce: "nonce".into(),
    };
    assert!(store.write_request(&request).is_err());
}

#[test]
fn explicit_provisioning_refuses_remnants_and_partial_state() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join(".sentfinder")).unwrap();
    std::fs::write(
        root.path().join(".sentfinder/workspace.json"),
        br#"{"id":"workspace"}"#,
    )
    .unwrap();
    let store = OrchestrationStore::open(root.path(), "workspace").unwrap();
    let guard = store.lock_local().unwrap();
    guard.provision_new_authority("owner").unwrap();
    assert!(guard.provision_new_authority("owner").is_err());
    std::fs::remove_file(
        root.path()
            .join(".sentfinder/local/orchestration/v1/consumed.json"),
    )
    .unwrap();
    assert!(guard.provision_new_authority("owner").is_err());
    assert!(
        guard
            .was_consumed(
                "owner",
                "gate_123e4567-e89b-42d3-a456-426614174002",
                "nonce"
            )
            .is_err()
    );
    let second = tempfile::tempdir().unwrap();
    std::fs::create_dir(second.path().join(".sentfinder")).unwrap();
    std::fs::write(
        second.path().join(".sentfinder/workspace.json"),
        br#"{"id":"workspace"}"#,
    )
    .unwrap();
    let other = OrchestrationStore::open(second.path(), "workspace").unwrap();
    let lock = other.lock_local().unwrap();
    lock.write(
        LocalRecord::PhoneTrust,
        &serde_json::json!({"version":1,"workspace_id":"workspace","owner_device_id":"owner"}),
    )
    .unwrap();
    assert!(lock.provision_new_authority("owner").is_err());
}

#[test]
fn durable_consumption_rejects_replay_including_denial() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join(".sentfinder")).unwrap();
    std::fs::write(
        root.path().join(".sentfinder/workspace.json"),
        br#"{"id":"workspace"}"#,
    )
    .unwrap();
    let store = OrchestrationStore::open(root.path(), "workspace").unwrap();
    let guard = store.lock_local().unwrap();
    let request = GateRequest {
        version: 1,
        id: "gate_123e4567-e89b-42d3-a456-426614174002".into(),
        workspace_id: "workspace".into(),
        owner_device_id: "owner".into(),
        phone_device_id: "phone".into(),
        task_id: None,
        purpose: GatePurpose::Plan,
        action_sha256: "a".repeat(64),
        evidence: vec![],
        evidence_sha256: evidence_manifest_hash(&[]).unwrap(),
        created_ms: 1,
        expires_ms: 2,
        nonce: "nonce".into(),
    };
    assert!(guard.consume_request(&request, false).is_err());
    std::fs::create_dir_all(root.path().join(".sentfinder/local/orchestration/v1")).unwrap();
    std::fs::write(
        root.path()
            .join(".sentfinder/local/orchestration/v1/authority.json"),
        br#"{"version":1,"workspace_id":"workspace","owner_device_id":"owner"}"#,
    )
    .unwrap();
    std::fs::write(
        root.path()
            .join(".sentfinder/local/orchestration/v1/consumed.json"),
        br#"{"version":1,"workspace_id":"workspace","owner_device_id":"owner","entries":[]}"#,
    )
    .unwrap();
    guard.consume_request(&request, false).unwrap();
    assert!(guard.consume_request(&request, false).is_err());
    let mut other = request.clone();
    other.id = "gate_123e4567-e89b-42d3-a456-426614174003".into();
    assert!(guard.consume_request(&other, true).is_err());
    other.nonce = "different".into();
    other.owner_device_id = "other".into();
    assert!(guard.consume_request(&other, true).is_err());
    drop(guard);
    let guard = store.lock_local().unwrap();
    assert!(guard.consume_request(&request, true).is_err());
    assert!(
        guard
            .was_consumed("owner", &request.id, "different")
            .unwrap()
    );
    assert!(
        guard
            .was_consumed(
                "owner",
                "gate_123e4567-e89b-42d3-a456-426614174004",
                "nonce"
            )
            .unwrap()
    );
    std::fs::remove_file(
        root.path()
            .join(".sentfinder/local/orchestration/v1/consumed.json"),
    )
    .unwrap();
    assert!(guard.consume_request(&request, true).is_err());
}

#[test]
fn local_lock_is_exclusive_across_processes() {
    use std::process::Command;
    const CHILD: &str = "SF_ORCH_LOCK_CHILD_ROOT";
    if let Ok(root) = std::env::var(CHILD) {
        let store = OrchestrationStore::open(root, "workspace").unwrap();
        assert!(store.lock_local().is_err());
        return;
    }
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join(".sentfinder")).unwrap();
    std::fs::write(
        root.path().join(".sentfinder/workspace.json"),
        br#"{"id":"workspace"}"#,
    )
    .unwrap();
    let store = OrchestrationStore::open(root.path(), "workspace").unwrap();
    let _guard = store.lock_local().unwrap();
    let status = Command::new(std::env::current_exe().unwrap())
        .arg("--exact")
        .arg("local_lock_is_exclusive_across_processes")
        .env(CHILD, root.path())
        .status()
        .unwrap();
    assert!(status.success());
}

#[test]
fn immutable_requests_and_verified_evidence() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join(".sentfinder")).unwrap();
    std::fs::write(
        root.path().join(".sentfinder/workspace.json"),
        br#"{"id":"workspace"}"#,
    )
    .unwrap();
    let store = OrchestrationStore::open(root.path(), "workspace").unwrap();
    let request = GateRequest {
        version: 1,
        id: "gate_123e4567-e89b-42d3-a456-426614174002".into(),
        workspace_id: "workspace".into(),
        owner_device_id: "owner".into(),
        phone_device_id: "phone".into(),
        task_id: None,
        purpose: GatePurpose::Plan,
        action_sha256: "a".repeat(64),
        evidence: vec![],
        evidence_sha256: evidence_manifest_hash(&[]).unwrap(),
        created_ms: 1,
        expires_ms: 2,
        nonce: "nonce".into(),
    };
    store.write_request(&request).unwrap();
    store.write_request(&request).unwrap();
    let mut changed = request.clone();
    changed.nonce = "changed".into();
    assert!(store.write_request(&changed).is_err());
    assert_eq!(store.read_request(&request.id).unwrap().nonce, "nonce");
    let hash = store.write_evidence(b"sanitized").unwrap();
    assert_eq!(store.read_evidence(&hash).unwrap(), b"sanitized");
    std::fs::write(
        root.path().join(".sentfinder/gate-evidence/v1").join(&hash),
        b"tampered",
    )
    .unwrap();
    assert!(store.read_evidence(&hash).is_err());
    assert!(store.read_evidence("../escape").is_err());
    assert!(store.write_evidence(&vec![0; 1048577]).is_err());
}

#[test]
fn invalid_budgets_rejected() {
    let mut p = plan();
    p.budget.max_usd = Some(-1.0);
    assert!(validate_plan(&p).is_err());
    p.budget.max_usd = Some(f64::NAN);
    assert!(validate_plan(&p).is_err());
}
