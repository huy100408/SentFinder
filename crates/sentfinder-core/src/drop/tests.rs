use super::*;

#[test]
fn automatic_receiving_is_off_by_default() {
    let settings: DropSettings = serde_json::from_str("{}").unwrap();
    assert!(!settings.accept_clipboard);
    assert!(!DropSettings::default().accept_clipboard);
    assert!(!settings.accept_files);
}

#[test]
fn windows_special_names_cannot_be_used_as_sync_paths() {
    for rel in ["LOCAL/device.key", "local./device.key", "attachments/x:stream", "attachments/NUL.txt", "./workspace.json"] {
        assert!(!crate::util::is_synced_path(rel), "{rel}");
    }
}
use crate::activity::AgentActivity;
use crate::model::{ConnectionMode, Device, Platform};
use tempfile::tempdir;

fn dev(id: &str, name: &str) -> Device {
    Device {
        id: id.into(),
        name: name.into(),
        platform: Platform::Unknown,
        connection: ConnectionMode::Local,
        ping_ms: None,
        last_seen_timestamp: 0,
        is_host: false,
    }
}

/// A workspace with devices `devA` (host) and `devB`.
fn workspace(root: &Path) -> Store {
    let s = Store::init(root, "drop-test", dev("devA", "Windows PC")).unwrap();
    s.upsert_device(dev("devB", "MacBook")).unwrap();
    s
}

fn run_agent_on(store: &Store, agent: &str, device: &str) {
    store
        .write_activity(&AgentActivity { agent: agent.into(), device_id: device.into(), ..Default::default() })
        .unwrap();
}

fn send_files(store: &Store, author: &str, device: &str, _name: &str, agent: &str, paths: &[String], progress: &mut dyn FnMut(DropProgress)) -> Result<(FeedEvent, DropManifest)> {
    super::send_files(store, author, device, agent, paths, true, |bytes| Ok(crate::sha256_hex(bytes).repeat(2)), progress)
}
fn deliver_pending(store: &Store, device: &str, s: &DropSettings, now: i64) -> Result<Vec<Delivery>> {
    super::deliver_pending(store, device, s, now, |_device, bytes, sig| sig == crate::sha256_hex(bytes).repeat(2))
}
fn receiving() -> DropSettings {
    DropSettings { accept_files: true, accept_from: Some(vec!["devA".into()]), ..Default::default() }
}

fn no_progress() -> impl FnMut(DropProgress) {
    |_| {}
}

#[test]
fn crc32_matches_the_standard_check_value() {
    assert_eq!(crc32_update(0, b"123456789"), 0xCBF4_3926);
    let mid = crc32_update(0, b"1234");
    assert_eq!(crc32_update(mid, b"56789"), 0xCBF4_3926);
}

#[test]
fn file_names_are_made_safe() {
    assert_eq!(sanitize_file_name("../../etc/passwd"), "passwd");
    assert_eq!(sanitize_file_name("C:\\Users\\me\\report.pdf"), "report.pdf");
    assert_eq!(sanitize_file_name("a<b>c:d|e?.txt"), "a_b_c_d_e_.txt");
    assert_eq!(sanitize_file_name("CON.txt"), "_CON.txt");
    assert_eq!(sanitize_file_name("com1"), "_com1");
    assert_eq!(sanitize_file_name("COM0.txt"), "_COM0.txt");
    assert_eq!(sanitize_file_name("  .. "), "file");
    assert_eq!(sanitize_file_name(""), "file");
    assert_eq!(sanitize_file_name("naïve ✓.txt"), "naïve ✓.txt");
    assert_eq!(sanitize_file_name("trailing. "), "trailing");
    let long = format!("{}.tar.gz", "é".repeat(200));
    let s = sanitize_file_name(&long);
    assert!(s.len() <= 120 && s.ends_with(".gz"), "{s}");
    assert_eq!(agent_dir_name("@Hermes"), "hermes");
    assert_eq!(agent_dir_name("../x"), "___x");
    assert_eq!(agent_dir_name(""), "agent");
}

#[test]
fn size_policy_warns_above_500mb_and_refuses_above_4gb() {
    let item = |size| PlanItem { path: "x".into(), name: "x".into(), is_dir: false, size, files: 1, error: None };
    let ok = build_plan(vec![item(10 * 1024 * 1024)]);
    assert!(ok.warn.is_none() && ok.refuse.is_none());
    let at_limit = build_plan(vec![item(WARN_BYTES)]);
    assert!(at_limit.warn.is_none(), "exactly 500 MB is still fine");
    let big = build_plan(vec![item(WARN_BYTES + 1)]);
    assert!(big.warn.as_deref().unwrap().contains("500 MB") && big.refuse.is_none());
    let max = build_plan(vec![item(MAX_BYTES)]);
    assert!(max.refuse.is_none() && max.warn.is_some());
    let too_big = build_plan(vec![item(MAX_BYTES + 1)]);
    assert!(too_big.refuse.as_deref().unwrap().contains("4 GB"));
    assert!(too_big.warn.is_none());
    // The limit is on the whole drop, not per file.
    let many = build_plan(vec![item(3 * 1024 * 1024 * 1024), item(2 * 1024 * 1024 * 1024)]);
    assert!(many.refuse.is_some());
    assert!(build_plan(vec![]).refuse.is_some());
    let bad = build_plan(vec![PlanItem { error: Some("cannot read".into()), ..item(0) }]);
    assert!(bad.refuse.as_deref().unwrap().contains("cannot read"));
}

#[test]
fn plan_reads_real_files_and_folders() {
    let d = tempdir().unwrap();
    fs::write(d.path().join("a.bin"), vec![1u8; 1500]).unwrap();
    fs::create_dir_all(d.path().join("dir/sub")).unwrap();
    fs::write(d.path().join("dir/x.txt"), b"xx").unwrap();
    fs::write(d.path().join("dir/sub/y.txt"), b"yyy").unwrap();
    let plan = plan_paths(&[
        d.path().join("a.bin").display().to_string(),
        d.path().join("dir").display().to_string(),
    ]);
    assert!(plan.refuse.is_none(), "{plan:?}");
    assert_eq!(plan.total_bytes, 1505);
    assert_eq!(plan.items[0].size, 1500);
    assert!(plan.items[1].is_dir && plan.items[1].files == 2 && plan.items[1].size == 5);
    let missing = plan_paths(&[d.path().join("nope").display().to_string()]);
    assert!(missing.refuse.is_some());
    let empty_dir = d.path().join("empty");
    fs::create_dir_all(&empty_dir).unwrap();
    assert!(plan_paths(&[empty_dir.display().to_string()]).refuse.is_some());
}

#[test]
fn import_file_streams_hashes_and_dedupes() {
    let d = tempdir().unwrap();
    let store = workspace(&d.path().join("ws"));
    // Larger than one copy buffer so the streaming loop runs several times.
    let data: Vec<u8> = (0..(COPY_BUF * 2 + 123)).map(|i| (i % 251) as u8).collect();
    let src = d.path().join("My Report (final).pdf");
    fs::write(&src, &data).unwrap();
    let mut steps = Vec::new();
    let f = import_file(&store, &src, &mut |p| steps.push(p)).unwrap();
    assert_eq!(f.name, "My Report (final).pdf");
    assert_eq!(f.size, data.len() as u64);
    assert_eq!(f.sha256, crate::sha256_hex(&data));
    assert_eq!(f.attachment, format!("{}.pdf", &f.sha256[..16]));
    assert_eq!(fs::read(store.attachment_path(&f.attachment).unwrap()).unwrap(), data);
    assert!(steps.len() >= 3 && steps.last().unwrap().done == data.len() as u64);
    assert!(steps.iter().all(|p| p.phase == "preparing"));
    // Same bytes again: same attachment, no temp files left behind.
    let again = import_file(&store, &src, &mut no_progress()).unwrap();
    assert_eq!(again.attachment, f.attachment);
    let leftovers: Vec<_> = fs::read_dir(store.sf_dir().join("attachments"))
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
        .collect();
    assert!(leftovers.is_empty());
    // Odd extensions are kept lowercase, unusual ones become .bin.
    let weird = d.path().join("blob.WeIrD-EXT-TOO-LONG");
    fs::write(&weird, b"z").unwrap();
    assert!(import_file(&store, &weird, &mut no_progress()).unwrap().attachment.ends_with(".bin"));
    let upper = d.path().join("PHOTO.JPG");
    fs::write(&upper, b"jpgish").unwrap();
    assert!(import_file(&store, &upper, &mut no_progress()).unwrap().attachment.ends_with(".jpg"));
}

// --- a tiny independent zip reader (central directory) to validate what we write ---------------

fn u16le(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}
fn u32le(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

/// `(name, data)` for every entry; verifies crc, sizes and local header agreement.
fn read_zip(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
    let eocd = bytes.len() - 22;
    assert_eq!(u32le(bytes, eocd), 0x0605_4b50, "EOCD signature");
    let count = u16le(bytes, eocd + 10) as usize;
    let cd_size = u32le(bytes, eocd + 12) as usize;
    let cd_off = u32le(bytes, eocd + 16) as usize;
    assert_eq!(cd_off + cd_size, eocd, "central directory ends at EOCD");
    let mut out = Vec::new();
    let mut p = cd_off;
    for _ in 0..count {
        assert_eq!(u32le(bytes, p), 0x0201_4b50);
        let method = u16le(bytes, p + 10);
        let crc = u32le(bytes, p + 16);
        let csize = u32le(bytes, p + 20) as usize;
        let usize_ = u32le(bytes, p + 24) as usize;
        let nlen = u16le(bytes, p + 28) as usize;
        let off = u32le(bytes, p + 42) as usize;
        let name = String::from_utf8(bytes[p + 46..p + 46 + nlen].to_vec()).unwrap();
        assert_eq!(method, 0);
        assert_eq!(csize, usize_);
        // local header
        assert_eq!(u32le(bytes, off), 0x0403_4b50);
        assert_eq!(u32le(bytes, off + 14), crc);
        assert_eq!(u32le(bytes, off + 18) as usize, csize);
        let lname = u16le(bytes, off + 26) as usize;
        let lextra = u16le(bytes, off + 28) as usize;
        assert_eq!(&bytes[off + 30..off + 30 + lname], name.as_bytes());
        let data = bytes[off + 30 + lname + lextra..off + 30 + lname + lextra + csize].to_vec();
        assert_eq!(crc32_update(0, &data), crc, "crc of {name}");
        out.push((name, data));
        p += 46 + nlen;
    }
    out
}

#[test]
fn folder_becomes_a_valid_zip() {
    let d = tempdir().unwrap();
    let store = workspace(&d.path().join("ws"));
    let dir = d.path().join("project");
    fs::create_dir_all(dir.join("src/deep")).unwrap();
    fs::create_dir_all(dir.join("empty")).unwrap();
    fs::write(dir.join("README.md"), b"# hi").unwrap();
    fs::write(dir.join("src/main.rs"), b"fn main() {}").unwrap();
    let big: Vec<u8> = (0..COPY_BUF + 77).map(|i| (i * 7 % 256) as u8).collect();
    fs::write(dir.join("src/deep/big.bin"), &big).unwrap();
    fs::write(dir.join("ünï.txt"), "unicode").unwrap();
    fs::write(dir.join("zero.txt"), b"").unwrap();
    let f = import_folder(&store, &dir, &mut no_progress()).unwrap();
    assert!(f.zipped && f.name == "project.zip" && f.attachment.ends_with(".zip"));
    let bytes = fs::read(store.attachment_path(&f.attachment).unwrap()).unwrap();
    assert_eq!(bytes.len() as u64, f.size);
    assert_eq!(crate::sha256_hex(&bytes), f.sha256);
    let entries = read_zip(&bytes);
    let get = |n: &str| entries.iter().find(|(name, _)| name == n).unwrap_or_else(|| panic!("{n} missing in {:?}", entries.iter().map(|e| &e.0).collect::<Vec<_>>())).1.clone();
    assert_eq!(get("project/README.md"), b"# hi");
    assert_eq!(get("project/src/main.rs"), b"fn main() {}");
    assert_eq!(get("project/src/deep/big.bin"), big);
    assert_eq!(get("project/ünï.txt"), b"unicode");
    assert_eq!(get("project/zero.txt"), b"");
    assert!(entries.iter().any(|(n, d)| n == "project/empty/" && d.is_empty()));
    assert!(entries.iter().any(|(n, _)| n == "project/"));
    assert!(entries.iter().all(|(n, _)| !n.contains("..") && !n.starts_with('/')));
    // Deterministic content hash id → importing again reuses it.
    assert_eq!(import_folder(&store, &dir, &mut no_progress()).unwrap().size, f.size);
}

#[cfg(unix)]
#[test]
fn symlinks_are_not_followed_into_the_zip() {
    let d = tempdir().unwrap();
    let store = workspace(&d.path().join("ws"));
    let dir = d.path().join("p");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("a.txt"), b"a").unwrap();
    std::os::unix::fs::symlink("/etc/passwd", dir.join("link")).unwrap();
    let f = import_folder(&store, &dir, &mut no_progress()).unwrap();
    let entries = read_zip(&fs::read(store.attachment_path(&f.attachment).unwrap()).unwrap());
    assert!(entries.iter().all(|(n, _)| !n.ends_with("link")));
}

#[test]
fn empty_folder_and_missing_paths_are_refused_without_side_effects() {
    let d = tempdir().unwrap();
    let store = workspace(&d.path().join("ws"));
    run_agent_on(&store, "hermes", "devB");
    let empty = d.path().join("e");
    fs::create_dir_all(&empty).unwrap();
    let err = send_files(&store, "me", "devA", "Windows PC", "hermes", &[empty.display().to_string()], &mut no_progress()).unwrap_err();
    assert!(err.to_string().contains("no files"), "{err}");
    assert!(send_files(&store, "me", "devA", "PC", "hermes", &["/definitely/not/here".into()], &mut no_progress()).is_err());
    assert!(send_files(&store, "me", "devA", "PC", "  ", &[], &mut no_progress()).is_err());
    assert!(list_manifests(&store).is_empty());
    assert!(store.read_feed(None, None).unwrap().is_empty());
}

#[test]
fn send_files_posts_a_message_to_the_agent_and_writes_a_manifest() {
    let d = tempdir().unwrap();
    let store = workspace(&d.path().join("ws"));
    run_agent_on(&store, "hermes", "devB");
    let a = d.path().join("notes.txt");
    let b = d.path().join("shot.png");
    fs::write(&a, b"some notes").unwrap();
    fs::write(&b, b"\x89PNG....").unwrap();
    let (ev, m) = send_files(
        &store,
        "me@pc",
        "devA",
        "Windows PC",
        "@hermes",
        &[a.display().to_string(), b.display().to_string()],
        &mut no_progress(),
    )
    .unwrap();
    assert_eq!(ev.to_agents, vec!["hermes".to_string()]);
    assert_eq!(ev.attachments.len(), 2);
    assert!(ev.text.contains("notes.txt") && ev.text.contains("shot.png"));
    assert_eq!(ev.kind, FeedKind::System);
    assert!(ev.text.contains("MacBook"), "names the agent's device: {}", ev.text);
    assert_eq!(m.agent, "hermes");
    assert_eq!(read_manifest(&store, &m.id).unwrap(), m);
    assert_eq!(list_manifests(&store).len(), 1);
    assert_eq!(store.read_feed(None, None).unwrap().len(), 1);
    let info = file_info(&store, &ev.attachments);
    assert_eq!(info.len(), 2);
    assert_eq!(info[&m.files[0].attachment].name, "notes.txt");
    assert!(read_manifest(&store, "../evil").is_none());
}

#[test]
fn delivery_device_prefers_activity_then_registered_agent() {
    let d = tempdir().unwrap();
    let store = workspace(&d.path().join("ws"));
    assert_eq!(delivery_device(&store, "codex").unwrap(), None);
    store.update_workspace(|w| w.agents.push(crate::model::Agent {
        handle: "codex".into(),
        display_name: "Codex".into(),
        device_id: Some("devA".into()),
        status: crate::model::AgentStatus::Idle,
        last_active: 0,
    })).unwrap();
    assert_eq!(delivery_device(&store, "@Codex").unwrap().as_deref(), Some("devA"));
    run_agent_on(&store, "codex", "devB");
    assert_eq!(delivery_device(&store, "codex").unwrap().as_deref(), Some("devB"));
}

/// Simulates the agent's device: a second store sharing the same attachments/manifests.
#[test]
fn only_the_agents_device_copies_files_into_its_inbox() {
    let d = tempdir().unwrap();
    let store = workspace(&d.path().join("ws"));
    run_agent_on(&store, "hermes", "devB");
    let src = d.path().join("data.csv");
    fs::write(&src, b"a,b\n1,2\n").unwrap();
    let t0 = now_ms();
    // The receiving device looks once before anything is dropped (becomes its first_seen).
    let s = receiving();
    assert!(deliver_pending(&store, "devB", &s, t0 - 1000).unwrap().is_empty());
    let (_, m) = send_files(&store, "me", "devA", "PC", "hermes", &[src.display().to_string()], &mut no_progress()).unwrap();

    // devA (the sender, not the agent's device) never copies anything.
    assert!(deliver_pending(&store, "devA", &s, t0).unwrap().is_empty());
    assert!(!store.root().join("inbox").exists());

    let got = deliver_pending(&store, "devB", &s, t0 + 1).unwrap();
    assert_eq!(got.len(), 1);
    let dest = store.root().join("inbox").join("hermes").join("data.csv");
    assert_eq!(fs::read(&dest).unwrap(), b"a,b\n1,2\n");
    assert_eq!(Path::new(&got[0].path), dest);
    assert_eq!(got[0].drop_id, m.id);
    // A System line tells the feed (and agent) where it is.
    let feed = store.read_feed(None, None).unwrap();
    let note = feed.iter().find(|e| e.text.starts_with("📥")).expect("delivered note");
    assert!(note.text.contains("📥") && note.text.contains("data.csv") && note.text.contains("@hermes"), "{}", note.text);
    assert!(note.kind == FeedKind::System && note.mentions.is_empty());
    // Idempotent.
    assert!(deliver_pending(&store, "devB", &s, t0 + 2).unwrap().is_empty());
    assert_eq!(store.read_feed(None, None).unwrap().iter().filter(|e| e.text.starts_with("📥")).count(), 1);
}

#[test]
fn delivery_waits_for_the_file_and_never_overwrites() {
    let d = tempdir().unwrap();
    let store = workspace(&d.path().join("ws"));
    run_agent_on(&store, "hermes", "devB");
    let s = receiving();
    let t0 = now_ms();
    assert!(deliver_pending(&store, "devB", &s, t0).unwrap().is_empty());
    let src = d.path().join("same.txt");
    fs::write(&src, b"first").unwrap();
    let (_, m1) = send_files(&store, "me", "devA", "PC", "hermes", &[src.display().to_string()], &mut no_progress()).unwrap();
    // Attachment not synced yet: simulate by truncating it.
    let att = store.attachment_path(&m1.files[0].attachment).unwrap();
    let saved = fs::read(&att).unwrap();
    fs::write(&att, &saved[..2]).unwrap();
    assert!(deliver_pending(&store, "devB", &s, t0).unwrap().is_empty(), "partial file is not delivered");
    assert!(!store.root().join("inbox/hermes/same.txt").exists());
    fs::write(&att, &saved).unwrap();
    assert_eq!(deliver_pending(&store, "devB", &s, t0).unwrap().len(), 1);
    // Different content, same name → numbered copy; the first file is untouched.
    fs::write(&src, b"second").unwrap();
    send_files(&store, "me", "devA", "PC", "hermes", &[src.display().to_string()], &mut no_progress()).unwrap();
    let got = deliver_pending(&store, "devB", &s, t0).unwrap();
    assert_eq!(got.len(), 1);
    assert!(got[0].path.ends_with("same (1).txt"), "{}", got[0].path);
    assert_eq!(fs::read(store.root().join("inbox/hermes/same.txt")).unwrap(), b"first");
    assert_eq!(fs::read(store.root().join("inbox/hermes/same (1).txt")).unwrap(), b"second");
}

#[test]
fn old_drops_are_history_for_a_device_that_just_started_looking() {
    let d = tempdir().unwrap();
    let store = workspace(&d.path().join("ws"));
    run_agent_on(&store, "hermes", "devB");
    let src = d.path().join("old.txt");
    fs::write(&src, b"old").unwrap();
    let (_, _m) = send_files(&store, "me", "devA", "PC", "hermes", &[src.display().to_string()], &mut no_progress()).unwrap();
    // First time devB looks is a day later: that drop pre-dates it.
    let later = now_ms() + 24 * 3600 * 1000;
    assert!(deliver_pending(&store, "devB", &receiving(), later).unwrap().is_empty());
    assert!(!store.root().join("inbox").exists());
}

#[test]
fn inbox_folder_is_configurable_and_validated() {
    let d = tempdir().unwrap();
    let store = workspace(&d.path().join("ws"));
    assert_eq!(load_settings(&store), DropSettings::default());
    assert!(save_settings(&store, &DropSettings { inbox_dir: "../escape".into(), ..Default::default() }).is_err());
    assert!(save_settings(&store, &DropSettings { inbox_dir: "  ".into(), ..Default::default() }).is_err());
    let custom = store.root().join("elsewhere");
    assert!(save_settings(&store, &DropSettings { inbox_dir: custom.display().to_string(), ..receiving() }).is_err());
    let saved = save_settings(
        &store,
        &DropSettings { inbox_dir: "elsewhere".into(), ..receiving() },
    )
    .unwrap();
    assert_eq!(load_settings(&store), saved);
    assert_eq!(inbox_dir_for(&store, &saved, "@Hermes"), custom.join("hermes"));
    assert_eq!(inbox_dir_for(&store, &DropSettings::default(), "codex"), store.root().join("inbox").join("codex"));

    // Delivery honours it.
    run_agent_on(&store, "hermes", "devB");
    let t0 = now_ms();
    deliver_pending(&store, "devB", &saved, t0).unwrap();
    let src = d.path().join("f.txt");
    fs::write(&src, b"f").unwrap();
    send_files(&store, "me", "devA", "PC", "hermes", &[src.display().to_string()], &mut no_progress()).unwrap();
    deliver_pending(&store, "devB", &saved, t0).unwrap();
    assert_eq!(fs::read(custom.join("hermes/f.txt")).unwrap(), b"f");
    // Absolute inbox paths are not leaked into the message text.
    let text = &store.read_feed(None, None).unwrap()[0].text;
    assert!(!text.contains("elsewhere"));
}

#[test]
fn cached_hash_follows_content() {
    let d = tempdir().unwrap();
    let p = d.path().join("big.bin");
    fs::write(&p, vec![3u8; 2 * 1024 * 1024]).unwrap();
    let (a, n) = cached_sha256_file(&p).unwrap();
    assert_eq!(n, 2 * 1024 * 1024);
    assert_eq!(cached_sha256_file(&p).unwrap().0, a);
    fs::write(&p, vec![4u8; 2 * 1024 * 1024 + 1]).unwrap();
    assert_ne!(cached_sha256_file(&p).unwrap().0, a);
    assert_eq!(cached_sha256_file(&p).unwrap(), sha256_file(&p).unwrap());
}

#[test]
fn manifest_uses_streamed_hashes() {
    let d = tempdir().unwrap();
    let store = workspace(&d.path().join("ws"));
    let src = d.path().join("m.txt");
    fs::write(&src, b"manifest me").unwrap();
    let f = import_file(&store, &src, &mut no_progress()).unwrap();
    let e = store
        .manifest()
        .unwrap()
        .into_iter()
        .find(|e| e.rel_path == format!("attachments/{}", f.attachment))
        .expect("attachment listed");
    assert_eq!(e.sha256, f.sha256);
    assert_eq!(e.size, f.size);
    assert!(!store.manifest().unwrap().iter().any(|e| e.rel_path.ends_with(".tmp")));
}

#[test]
fn format_size_is_human() {
    assert_eq!(format_size(0), "0 B");
    assert_eq!(format_size(1023), "1023 B");
    assert_eq!(format_size(1536), "1.5 KB");
    assert_eq!(format_size(500 * 1024 * 1024), "500 MB");
    assert_eq!(format_size(4 * 1024 * 1024 * 1024), "4.0 GB");
}
