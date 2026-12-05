use sentfinder_core::orchestration::{GatePurpose, GateRequest};
use sentfinder_net::gate_decision::{PhoneTrust, sign_decision, verify_decision};

#[test]
fn signed_decision_matches_owner_local_request() {
    let phone = tempfile::tempdir().unwrap();
    let id = sentfinder_net::local_device_id(phone.path()).unwrap();
    let req = GateRequest {
        version: 1,
        id: "gate_123e4567-e89b-42d3-a456-426614174000".into(),
        workspace_id: "ws".into(),
        owner_device_id: "owner".into(),
        phone_device_id: id.clone(),
        task_id: None,
        purpose: GatePurpose::ToolAction,
        action_sha256: "a".repeat(64),
        evidence: vec![],
        evidence_sha256: sentfinder_core::orchestration::evidence_manifest_hash(&[]).unwrap(),
        created_ms: 1000,
        expires_ms: 60000,
        nonce: "nonce".into(),
    };
    let trust = PhoneTrust {
        workspace_id: "ws".into(),
        owner_device_id: "owner".into(),
        phone_device_id: id,
    };
    let decision = sign_decision(phone.path(), &req, true, 2000, 60000).unwrap();
    assert!(verify_decision(&decision, &req, &trust, 3000).is_ok());
    let mut projection = serde_json::to_value(&decision).unwrap();
    projection.as_object_mut().unwrap().remove("sig");
    let canonical = serde_json::to_vec(&projection).unwrap();
    let mut bytes = b"sentfinder-gate-decision-v1\n".to_vec();
    bytes.extend(&canonical);
    assert!(sentfinder_net::verify_device_sig(
        &trust.phone_device_id,
        &bytes,
        &decision.sig
    ));
    assert!(!sentfinder_net::verify_device_sig(
        &trust.phone_device_id,
        &canonical,
        &decision.sig
    ));
    let other = tempfile::tempdir().unwrap();
    assert!(sign_decision(other.path(), &req, true, 2000, 60000).is_err());
    let mut swapped = PhoneTrust {
        workspace_id: "ws".into(),
        owner_device_id: "other".into(),
        phone_device_id: trust.phone_device_id.clone(),
    };
    assert!(verify_decision(&decision, &req, &swapped, 3000).is_err());
    swapped.owner_device_id = "owner".into();
    swapped.workspace_id = "other".into();
    assert!(verify_decision(&decision, &req, &swapped, 3000).is_err());
    swapped.workspace_id = "ws".into();
    swapped.phone_device_id = sentfinder_net::local_device_id(other.path()).unwrap();
    assert!(verify_decision(&decision, &req, &swapped, 3000).is_err());
    for field in 0..5 {
        let mut altered = req.clone();
        match field {
            0 => altered.action_sha256 = "c".repeat(64),
            1 => altered.evidence_sha256 = "c".repeat(64),
            2 => altered.nonce = "different".into(),
            3 => altered.id = "different".into(),
            _ => altered.expires_ms = 50000,
        }
        assert!(verify_decision(&decision, &altered, &trust, 3000).is_err());
    }
    assert!(verify_decision(&decision, &req, &trust, 60000).is_err());
    assert!(verify_decision(&decision, &req, &trust, -118001).is_err());
    let mut tampered = decision.clone();
    tampered.approved = false;
    assert!(verify_decision(&tampered, &req, &trust, 3000).is_err());
    let mut json = serde_json::to_value(&decision).unwrap();
    json["unexpected"] = true.into();
    assert!(serde_json::from_value::<sentfinder_core::orchestration::GateDecision>(json).is_err());

    #[derive(Default)]
    struct Store(std::collections::HashSet<String>);
    impl sentfinder_net::gate_decision::DecisionConsumer for Store {
        fn consume_once(
            &mut self,
            workspace: &str,
            owner: &str,
            nonce: &str,
        ) -> anyhow::Result<()> {
            anyhow::ensure!(
                self.0.insert(format!("{workspace}/{owner}/{nonce}")),
                "replay"
            );
            Ok(())
        }
    }
    let mut store = Store::default();
    assert!(
        verify_decision(&decision, &req, &trust, 3000)
            .unwrap()
            .consume(&mut store)
            .unwrap()
            .approved
    );
    assert!(
        verify_decision(&decision, &req, &trust, 3000)
            .unwrap()
            .consume(&mut store)
            .is_err()
    );
    let denied = sign_decision(phone.path(), &req, false, 2000, 60000).unwrap();
    assert!(
        verify_decision(&denied, &req, &trust, 3000)
            .unwrap()
            .consume(&mut store)
            .is_err()
    );
}
