use sentfinder_core::orchestration::{GatePurpose, GateRequest, OrchestrationStore};
use sentfinder_net::{
    gate_decision::sign_decision,
    gate_store::{provision, register_request, replace_phone, verify_and_consume},
};

#[test]
fn local_authority_consumes_once_and_rejects_changed_data() {
    let root = tempfile::tempdir().unwrap();
    let phone = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join(".sentfinder")).unwrap();
    std::fs::write(
        root.path().join(".sentfinder/workspace.json"),
        br#"{"id":"ws"}"#,
    )
    .unwrap();
    let store = OrchestrationStore::open(root.path(), "ws").unwrap();
    let phone_id = sentfinder_net::local_device_id(phone.path()).unwrap();
    let request = GateRequest {
        version: 1,
        id: format!("gate_{}", uuid::Uuid::new_v4()),
        workspace_id: "ws".into(),
        owner_device_id: "owner".into(),
        phone_device_id: phone_id.clone(),
        task_id: None,
        purpose: GatePurpose::ToolAction,
        action_sha256: "a".repeat(64),
        evidence: vec![],
        evidence_sha256: sentfinder_core::orchestration::evidence_manifest_hash(&[]).unwrap(),
        created_ms: 1000,
        expires_ms: 60000,
        nonce: "nonce".into(),
    };
    let guard = store.lock_local().unwrap();
    provision(&guard, "ws", "owner", &phone_id).unwrap();
    let mut corrupt = request.clone();
    corrupt
        .evidence
        .push(sentfinder_core::orchestration::EvidenceRef {
            id: "e".into(),
            media_type: "text/plain".into(),
            sha256: "c".repeat(64),
            size: 2,
            label: "unavailable".into(),
        });
    assert!(register_request(&guard, &store, corrupt).is_err());
    assert!(provision(&guard, "ws", "owner", &phone_id).is_err());
    let request = register_request(&guard, &store, request).unwrap();
    let decision = sign_decision(phone.path(), &request, true, 2000, 60000).unwrap();
    let mut changed = request.clone();
    changed.action_sha256 = "c".repeat(64);
    assert!(verify_and_consume(&guard, &store, &decision, &changed, 3000).is_err());
    changed = request.clone();
    changed.action_sha256 = "d".repeat(64);
    assert!(verify_and_consume(&guard, &store, &decision, &changed, 3000).is_err());
    store.write_request(&changed).unwrap();
    let forged_synced = sign_decision(phone.path(), &changed, true, 2000, 60000).unwrap();
    assert!(verify_and_consume(&guard, &store, &forged_synced, &changed, 3000).is_err());
    assert!(verify_and_consume(&guard, &store, &decision, &changed, 3000).is_err());
    assert!(
        verify_and_consume(&guard, &store, &decision, &request, 3000)
            .unwrap()
            .approved()
    );
    drop(guard);
    drop(store);
    let store = OrchestrationStore::open(root.path(), "ws").unwrap();
    let guard = store.lock_local().unwrap();
    assert!(verify_and_consume(&guard, &store, &decision, &request, 3000).is_err());
    let mut denied_request = request.clone();
    denied_request.id = format!("gate_{}", uuid::Uuid::new_v4());
    denied_request.nonce = "nonce2".into();
    let denied_request = register_request(&guard, &store, denied_request).unwrap();
    let denied = sign_decision(phone.path(), &denied_request, false, 2000, 60000).unwrap();
    assert!(
        !verify_and_consume(&guard, &store, &denied, &denied_request, 3000)
            .unwrap()
            .approved()
    );
    drop(guard);
    drop(store);
    let store = OrchestrationStore::open(root.path(), "ws").unwrap();
    let guard = store.lock_local().unwrap();
    assert!(verify_and_consume(&guard, &store, &denied, &denied_request, 3000).is_err());
    let mut third = request.clone();
    third.id = format!("gate_{}", uuid::Uuid::new_v4());
    third.nonce = "nonce3".into();
    let third = register_request(&guard, &store, third).unwrap();
    let signed = sign_decision(phone.path(), &third, true, 2000, 60000).unwrap();
    std::fs::remove_file(
        root.path()
            .join(".sentfinder/local/orchestration/v1/consumed.json"),
    )
    .unwrap();
    assert!(verify_and_consume(&guard, &store, &signed, &third, 3000).is_err());
    assert!(provision(&guard, "ws", "owner", &phone_id).is_err());
}

#[test]
fn replace_phone_keeps_replay_state_and_rejects_old_phone() {
    let root = tempfile::tempdir().unwrap();
    let (old_phone, new_phone) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    std::fs::create_dir_all(root.path().join(".sentfinder")).unwrap();
    std::fs::write(root.path().join(".sentfinder/workspace.json"), br#"{"id":"ws"}"#).unwrap();
    let store = OrchestrationStore::open(root.path(), "ws").unwrap();
    let old_id = sentfinder_net::local_device_id(old_phone.path()).unwrap();
    let new_id = sentfinder_net::local_device_id(new_phone.path()).unwrap();
    let mk = |phone: &str| GateRequest {
        version: 1,
        id: format!("gate_{}", uuid::Uuid::new_v4()),
        workspace_id: "ws".into(),
        owner_device_id: "owner".into(),
        phone_device_id: phone.into(),
        task_id: None,
        purpose: GatePurpose::ToolAction,
        action_sha256: "a".repeat(64),
        evidence: vec![],
        evidence_sha256: sentfinder_core::orchestration::evidence_manifest_hash(&[]).unwrap(),
        created_ms: 1000,
        expires_ms: 60000,
        nonce: "n".into(),
    };
    let guard = store.lock_local().unwrap();
    provision(&guard, "ws", "owner", &old_id).unwrap();
    let consumed = register_request(&guard, &store, mk(&old_id)).unwrap();
    let d_consumed = sign_decision(old_phone.path(), &consumed, true, 2000, 60000).unwrap();
    assert!(verify_and_consume(&guard, &store, &d_consumed, &consumed, 3000).unwrap().approved());
    let pending = register_request(&guard, &store, mk(&old_id)).unwrap();
    let d_pending = sign_decision(old_phone.path(), &pending, true, 2000, 60000).unwrap();

    assert!(replace_phone(&guard, "ws", "owner", &old_id).is_err(), "same phone");
    assert!(replace_phone(&guard, "ws", "owner", "owner").is_err(), "not a key");
    assert!(replace_phone(&guard, "ws", "other", &new_id).is_err(), "wrong owner");
    replace_phone(&guard, "ws", "owner", &new_id).unwrap();

    // Replay state survives; provisioning is still refused (marker not reset).
    assert!(guard.was_consumed("owner", &consumed.id, &consumed.nonce).unwrap());
    assert!(provision(&guard, "ws", "owner", &new_id).is_err());
    assert!(verify_and_consume(&guard, &store, &d_consumed, &consumed, 3000).is_err(), "old nonce replay");
    // Old phone's decision for the formerly pending request is dead.
    assert!(verify_and_consume(&guard, &store, &d_pending, &pending, 3000).is_err());
    // Old phone cannot sign for a new request; the new phone can.
    let fresh = register_request(&guard, &store, mk(&new_id)).unwrap();
    let by_old = sign_decision(old_phone.path(), &GateRequest { phone_device_id: old_id.clone(), ..fresh.clone() }, true, 2000, 60000).unwrap();
    assert!(verify_and_consume(&guard, &store, &by_old, &fresh, 3000).is_err());
    assert!(register_request(&guard, &store, mk(&old_id)).is_err(), "old phone no longer addressable");
    let by_new = sign_decision(new_phone.path(), &fresh, true, 2000, 60000).unwrap();
    assert!(verify_and_consume(&guard, &store, &by_new, &fresh, 3000).unwrap().approved());
    assert!(verify_and_consume(&guard, &store, &by_new, &fresh, 3000).is_err());

    // Deleting the ledger makes replacement fail closed too.
    std::fs::remove_file(root.path().join(".sentfinder/local/orchestration/v1/consumed.json")).unwrap();
    assert!(replace_phone(&guard, "ws", "owner", &old_id).is_err());
}
