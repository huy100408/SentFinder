use anyhow::Result;
use iroh::test_utils::run_relay_server;
use sentfinder_core::{
    ActionKind, ApprovalInput, ApprovalStatus, ConnectionMode, Device, GatedAction, HandoffInput,
    Pipeline, PipelineStep, Platform, Store,
};
use iroh::RelayMap;
use sentfinder_net::{Node, NodeEvent, NodeOptions, RelayChoice};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tempfile::tempdir;

fn tiny_png() -> Vec<u8> {
    // 1x1 opaque red PNG (stored/deflate uncompressed block)
    let mut raw = Vec::new();
    raw.extend_from_slice(&[0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
    fn chunk(tag: &[u8; 4], data: &[u8], out: &mut Vec<u8>) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(tag);
        out.extend_from_slice(data);
        let mut crc = crc32(tag);
        crc = crc32_update(crc, data);
        out.extend_from_slice(&crc.to_be_bytes());
    }
    chunk(b"IHDR", &[0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0, 0, 0], &mut raw);
    // filter 0 + RGB
    let scan = [0u8, 255, 0, 0];
    let mut zlib = Vec::new();
    zlib.push(0x78);
    zlib.push(0x01);
    zlib.push(0x01); // stored, last
    zlib.extend_from_slice(&(scan.len() as u16).to_le_bytes());
    zlib.extend_from_slice(&(!scan.len() as u16).to_le_bytes());
    zlib.extend_from_slice(&scan);
    let adler = adler32(&scan);
    zlib.extend_from_slice(&adler.to_be_bytes());
    chunk(b"IDAT", &zlib, &mut raw);
    chunk(b"IEND", &[], &mut raw);
    raw
}

fn crc32(data: &[u8]) -> u32 {
    crc32_update(0xffffffff, data) ^ 0xffffffff
}
fn crc32_update(mut crc: u32, data: &[u8]) -> u32 {
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xedb88320
            } else {
                crc >> 1
            };
        }
    }
    crc
}
fn adler32(data: &[u8]) -> u32 {
    let mut a = 1u32;
    let mut b = 0u32;
    for &x in data {
        a = (a + x as u32) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}

fn sha_hex(b: &[u8]) -> String {
    hex::encode(Sha256::digest(b))
}

async fn wait_until<F, Fut>(timeout: Duration, mut f: F) -> Result<()>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    let start = Instant::now();
    loop {
        if f().await {
            return Ok(());
        }
        if start.elapsed() > timeout {
            anyhow::bail!("timeout");
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn opts(name: &str, platform: Platform, relay: RelayMap) -> NodeOptions {
    NodeOptions {
        device_name: name.into(),
        platform,
        relay: RelayChoice::TestRelay(relay),
        enable_mdns: false,
    }
}

async fn verify_device_handoffs(host: &Node, source: &Arc<Store>, client: &Node, receiver: &Store) -> Result<()> {
    use sentfinder_core::drop::{read_manifest, DropSettings};
    use sentfinder_net::handoff::{deliver_files, receive_clipboard, send_clipboard, send_files_on_route, Clipboard};

    let sender = host.endpoint_id();
    let target = client.endpoint_id();
    source.ensure_agent("receiver", None, Some(target.clone()))?;
    receiver.ensure_agent("receiver", None, Some(target.clone()))?;
    let incoming = DropSettings { accept_files: true, accept_clipboard: true, accept_from: Some(vec![sender.clone()]), ..Default::default() };
    let file = source.root().join("multichunk.bin");
    let data = vec![0xC3; 17 * 1024 * 1024];
    std::fs::write(&file, &data)?;
    let (notice, drop) = send_files_on_route(source.clone(), Some(host.clone()), "receiver".into(),
        vec![file.to_string_lossy().into_owned()], true, |_| {}).await?;
    assert_eq!(notice.kind, sentfinder_core::FeedKind::System);
    assert_eq!(drop.to_device, target);
    let attachment = format!("attachments/{}", drop.files[0].attachment);
    host.push_paths(vec![format!("drops/{}.json", drop.id), attachment.clone()]).await?;
    wait_until(Duration::from_secs(30), || async {
        read_manifest(receiver, &drop.id).is_some()
            && receiver.sync_file_path(&attachment, false).is_ok_and(|path| path.is_file())
    }).await?;
    let now = sentfinder_core::now_ms();
    assert!(deliver_files(receiver, &DropSettings::default(), now)?.is_empty());
    assert_eq!(deliver_files(receiver, &incoming, now)?.len(), 1);
    assert_eq!(std::fs::read(receiver.root().join("inbox/receiver/multichunk.bin"))?, data);
    assert!(deliver_files(receiver, &incoming, now)?.is_empty());

    let text = "SentFinder clipboard handoff fixture";
    send_clipboard(source, &target, Clipboard::Text(text.into()), now)?;
    let rel = source.manifest()?.into_iter().find(|entry| entry.rel_path.starts_with(&format!("clipboard/{target}/")))
        .ok_or_else(|| anyhow::anyhow!("missing clipboard envelope"))?.rel_path;
    let envelope = source.read_rel(&rel)?;
    assert!(!String::from_utf8_lossy(&envelope).contains(text));
    host.push_paths(vec![rel.clone()]).await?;
    wait_until(Duration::from_secs(15), || async { receiver.read_rel(&rel).is_ok() }).await?;
    assert_eq!(receiver.read_rel(&rel)?, envelope);
    assert!(receive_clipboard(receiver, &DropSettings::default(), now)?.is_none());
    assert_eq!(receive_clipboard(receiver, &incoming, now)?, Some((sender, Clipboard::Text(text.into()))));
    receiver.write_rel(&rel, &envelope)?; // an older peer can still send the same envelope
    assert!(receive_clipboard(receiver, &incoming, now)?.is_none());
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cross_network_png_approval_pipeline_digest() -> Result<()> {
    let (map, relay_url, _server) = run_relay_server().await?;

    let host_dir = tempdir()?;
    let client_dir = tempdir()?;
    let host_store = Arc::new(Store::init(
        host_dir.path(),
        "lab",
        Device {
            id: "host-placeholder".into(),
            name: "host".into(),
            platform: Platform::Windows,
            connection: ConnectionMode::Local,
            ping_ms: Some(0),
            last_seen_timestamp: 0,
            is_host: true,
        },
    )?);
    // seed a 3-step pipeline
    let pipe = Pipeline {
        id: "p-lab".into(),
        name: "lab".into(),
        steps: vec![
            PipelineStep {
                agent: "alpha".into(),
                device_hint: None,
                prompt: "step one".into(),
                attach_previous: true,
            },
            PipelineStep {
                agent: "beta".into(),
                device_hint: None,
                prompt: "step two".into(),
                attach_previous: true,
            },
            PipelineStep {
                agent: "gamma".into(),
                device_hint: None,
                prompt: "step three".into(),
                attach_previous: true,
            },
        ],
    };
    host_store.save_pipelines(&[pipe])?;

    let host = Node::host(host_store.clone(), opts("host", Platform::Windows, map.clone())).await?;
    let mut ticket = host.ticket().await?;
    // Simulate separate networks: the client knows nothing but the host's EndpointId and the
    // relay URL, exactly what an `sf1:` code carries when no LAN address is reachable.
    ticket.direct_addrs.clear();
    assert_eq!(ticket.relay_url.as_deref(), Some(relay_url.to_string().as_str()));
    let ticket = sentfinder_core::JoinTicket::decode(&ticket.encode_legacy()?)?;

    let (client, client_store) =
        Node::join(&ticket, client_dir.path(), opts("client", Platform::Macos, map.clone())).await?;
    // The client adopted the host's workspace identity, not a fresh one.
    assert_eq!(client_store.workspace()?.id, host_store.workspace()?.id);
    host_store.save_pipelines(&[Pipeline {
        id: "p-lab".into(),
        name: "lab".into(),
        steps: vec![
            PipelineStep {
                agent: "alpha".into(),
                device_hint: None,
                prompt: "step one".into(),
                attach_previous: true,
            },
            PipelineStep {
                agent: "beta".into(),
                device_hint: None,
                prompt: "step two".into(),
                attach_previous: true,
            },
            PipelineStep {
                agent: "gamma".into(),
                device_hint: None,
                prompt: "step three".into(),
                attach_previous: true,
            },
        ],
    }])?;
    host.push_paths(vec!["pipelines.json".into()]).await?;

    // PNG from host
    let png = tiny_png();
    let want_sha = sha_hex(&png);
    let att_id = host_store.save_attachment_bytes(&png, "png")?;
    host_store.post_message(
        "user@host",
        &host.endpoint_id(),
        "screenshot",
        vec![att_id.clone()],
        Platform::Windows,
    )?;
    host.push_paths(vec![
        format!("attachments/{att_id}"),
        "feed.jsonl".into(),
    ])
    .await?;

    wait_until(Duration::from_secs(30), || {
        let cs = client_store.clone();
        let id = att_id.clone();
        async move { cs.read_rel(&format!("attachments/{id}")).is_ok() }
    })
    .await?;
    let got = client_store.read_rel(&format!("attachments/{att_id}"))?;
    assert_eq!(sha_hex(&got), want_sha);

    let mut host_rx = host.subscribe();
    let action = GatedAction {
        kind: ActionKind::ShellCommand,
        command: Some("echo hi".into()),
        paths: vec![],
        description: "echo".into(),
    };
    let req = client_store.request_approval(ApprovalInput {
        requested_by: "hermes".into(),
        requester_device_id: client.endpoint_id(),
        target_agent: "host-agent".into(),
        target_device_id: Some(host.endpoint_id()),
        action,
        task_id: None,
    })?;
    client
        .push_paths(vec![
            format!("approvals/{}.json", req.id),
            "feed.jsonl".into(),
        ])
        .await?;

    let seen = wait_until(Duration::from_secs(30), || {
        let hs = host_store.clone();
        let id = req.id.clone();
        async move { hs.read_rel(&format!("approvals/{id}.json")).is_ok() }
    });
    seen.await?;
    // The host (the receiving machine) must be notified via a NodeEvent.
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut got_event = false;
    while Instant::now() < deadline {
        if let Ok(Ok(NodeEvent::ApprovalRequested(a))) =
            tokio::time::timeout(Duration::from_millis(200), host_rx.recv()).await
        {
            if a.id == req.id {
                got_event = true;
                break;
            }
        }
    }
    assert!(got_event, "host did not raise ApprovalRequested");
    assert_eq!(host_store.get_approval(&req.id)?.status, ApprovalStatus::Pending);
    host_store.decide_approval(&req.id, true, "user@host")?;
    host.push_paths(vec![format!("approvals/{}.json", req.id)])
        .await?;
    wait_until(Duration::from_secs(30), || {
        let cs = client_store.clone();
        let id = req.id.clone();
        async move {
            cs.read_rel(&format!("approvals/{id}.json"))
                .ok()
                .and_then(|b| serde_json::from_slice::<sentfinder_core::ApprovalRequest>(&b).ok())
                .map(|a| a.status == ApprovalStatus::Approved)
                .unwrap_or(false)
        }
    })
    .await?;

    let run = host_store.trigger_pipeline("p-lab", "kickoff", "user")?;
    host.push_paths(vec![
        format!("pipeline_runs/{}.json", run.id),
        "feed.jsonl".into(),
        format!("tasks/{}.json", run.step_tasks[0]),
    ])
    .await?;

    wait_until(Duration::from_secs(30), || {
        let cs = client_store.clone();
        let id = run.id.clone();
        async move { cs.read_rel(&format!("pipeline_runs/{id}.json")).is_ok() }
    })
    .await?;

    for step in 0..3 {
        let run_path = format!("pipeline_runs/{}.json", run.id);
        // The handoff report and the updated run are separate sync files. The report
        // may arrive first, so wait for the host to see the new task ID before using it.
        wait_until(Duration::from_secs(30), || async {
            host_store.read_rel(&run_path).ok()
                .and_then(|bytes| serde_json::from_slice::<sentfinder_core::PipelineRun>(&bytes).ok())
                .is_some_and(|r| r.step_tasks.len() > step)
        }).await?;
        let run_now: sentfinder_core::PipelineRun =
            serde_json::from_slice(&host_store.read_rel(&run_path)?)?;
        let task_id = run_now.step_tasks[step].clone();
        let (st, nd): (Arc<Store>, Node) = if step % 2 == 0 {
            (host_store.clone(), host.clone())
        } else {
            (client_store.clone(), client.clone())
        };
        wait_until(Duration::from_secs(30), || {
            let s = st.clone();
            let tid = task_id.clone();
            async move { s.read_rel(&format!("tasks/{tid}.json")).is_ok() }
        })
        .await?;
        st.complete_task_with_handoff(
            &task_id,
            HandoffInput {
                summary: format!("done step {step}"),
                files_changed: vec![],
                attachments: vec![],
                next_action: "continue".into(),
            },
            if step % 2 == 0 { "alpha" } else { "beta" },
            &nd.endpoint_id(),
        )?;
        let mut paths = vec![
            format!("reports/handoff-{task_id}.md"),
            format!("tasks/{task_id}.json"),
            format!("pipeline_runs/{}.json", run.id),
            "feed.jsonl".into(),
        ];
        if let Ok(run_after) = st.read_rel(&format!("pipeline_runs/{}.json", run.id)) {
            if let Ok(r) = serde_json::from_slice::<sentfinder_core::PipelineRun>(&run_after) {
                if let Some(next) = r.step_tasks.get(step + 1) {
                    paths.push(format!("tasks/{next}.json"));
                }
            }
        }
        nd.push_paths(paths).await?;
        wait_until(Duration::from_secs(30), || {
            let hs = host_store.clone();
            let cs = client_store.clone();
            let tid = task_id.clone();
            async move {
                hs.read_rel(&format!("reports/handoff-{tid}.md")).is_ok()
                    && cs.read_rel(&format!("reports/handoff-{tid}.md")).is_ok()
            }
        })
        .await?;
    }

    // step 2/3 descriptions contain previous handoff
    let tasks: Vec<String> = {
        let run_now: sentfinder_core::PipelineRun =
            serde_json::from_slice(&host_store.read_rel(&format!("pipeline_runs/{}.json", run.id))?)?;
        run_now.step_tasks
    };
    for i in 1..3 {
        let prev = &tasks[i - 1];
        let t: sentfinder_core::Task =
            serde_json::from_slice(&host_store.read_rel(&format!("tasks/{}.json", tasks[i]))?)?;
        assert!(
            t.description.contains(&format!("handoff-{prev}.md")),
            "step {} missing previous handoff path: {}",
            i + 1,
            t.description
        );
    }

    // Feed events stream independently of files: wait until the client's feed has converged.
    wait_until(Duration::from_secs(30), || {
        let cs = client_store.clone();
        async move {
            cs.read_feed(None, None)
                .map(|f| {
                    f.iter()
                        .filter(|e| e.kind == sentfinder_core::FeedKind::TaskCompleted)
                        .count()
                        == 3
                        && f.iter().any(|e| e.kind == sentfinder_core::FeedKind::PipelineCompleted)
                })
                .unwrap_or(false)
        }
    })
    .await?;

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_millis() as i64;
    let digest = client_store.get_lil_finder_digest(&client.endpoint_id(), now)?;
    assert_eq!(digest.completed.len(), 3);
    assert!(
        digest
            .new_attachments
            .iter()
            .any(|a| a.id == att_id || a.id.contains(&att_id)),
        "digest missing png"
    );
    assert!(digest.pending_approvals.is_empty());

    verify_device_handoffs(&host, &host_store, &client, &client_store).await?;
    client.shutdown().await;
    host.shutdown().await;
    Ok(())
}
