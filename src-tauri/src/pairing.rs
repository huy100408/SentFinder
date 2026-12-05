//! Desktop guided pairing and agent CLI discovery.
use super::gates::{fingerprint, normalize_fingerprint};
use super::services::AgentCli;
use super::{err, App, Res, Svc};
use sentfinder_core::orchestration::OrchestrationStore;
use serde::Serialize;
use std::time::{Duration, Instant};
use tauri::State;

#[derive(Debug, Clone, Serialize)]
pub struct PairingPreview {
    pub ticket: String,
    pub owner_device_id: String,
    pub fingerprint: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct CliCapability {
    pub id: String,
    pub found: bool,
    pub version: Option<String>,
    pub away_supported: bool,
    pub reason: String,
}

/// Away needs a *proven* native pre-tool hook adapter (see `gates::AWAY_PROVEN_RUNNERS`).
pub fn capabilities(clis: Vec<AgentCli>, proven: &[&str], version_of: impl Fn(&str) -> Option<String>) -> Vec<CliCapability> {
    clis.into_iter()
        .map(|c| {
            let version = c.path.as_deref().filter(|_| c.found).and_then(&version_of);
            let away_supported = c.found && proven.contains(&c.id.as_str());
            let reason = if !c.found {
                "Not found on PATH.".to_string()
            } else if away_supported {
                "Verified native pre-tool permission hook.".to_string()
            } else {
                "Installed. No verified native pre-tool permission hook adapter, so phone gating (Away) is unavailable; runs are unprotected.".to_string()
            };
            CliCapability { id: c.id, found: c.found, version, away_supported, reason }
        })
        .collect()
}

/// Run `<exe> --version` with a hard 3 s cap; first line only, bounded length.
fn probe_version(exe: &str) -> Option<String> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    let mut cmd = Command::new(exe);
    cmd.arg("--version").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = cmd.spawn().ok()?;
    let start = Instant::now();
    loop {
        match child.try_wait().ok()? {
            Some(status) if status.success() => break,
            Some(_) => return None,
            None if start.elapsed() > Duration::from_secs(3) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            None => std::thread::sleep(Duration::from_millis(25)),
        }
    }
    let mut out = String::new();
    child.stdout.take()?.take(512).read_to_string(&mut out).ok()?;
    let line = out.lines().next()?.trim();
    (!line.is_empty()).then(|| line.chars().take(80).collect())
}

#[tauri::command]
pub async fn discover_agent_clis(svc: State<'_, Svc>, workspace_id: String) -> Res<Vec<CliCapability>> {
    let _ = workspace_id;
    let clis = svc.0.detect_agent_clis();
    tauri::async_runtime::spawn_blocking(move || capabilities(clis, super::gates::AWAY_PROVEN_RUNNERS, probe_version))
        .await
        .map_err(|e| e.to_string())
}

/// Shown only on this desktop: the join ticket (render a QR with `join_qr_svg`) and this owner's key
/// fingerprint, to be compared with what the phone displays.
#[tauri::command]
pub async fn pairing_preview(st: State<'_, App>, workspace_id: String) -> Res<PairingPreview> {
    let ticket = st.0.join_code(&workspace_id).await.map_err(err)?;
    let owner_device_id = st.0.device_id_of(&workspace_id).await.map_err(err)?;
    Ok(PairingPreview { fingerprint: fingerprint(&owner_device_id), owner_device_id, ticket })
}

/// Explicit trust grant. `fingerprint` must be what the user read off the phone; it is compared with
/// the fingerprint recomputed from `phone_device_id`, and the phone must already be a workspace device.
pub fn confirm_phone(
    root: &std::path::Path,
    workspace_id: &str,
    owner_device_id: &str,
    known_devices: &[String],
    phone_device_id: &str,
    typed_fingerprint: &str,
) -> anyhow::Result<()> {
    anyhow::ensure!(phone_device_id != owner_device_id, "the owner cannot be its own phone");
    anyhow::ensure!(known_devices.iter().any(|d| d == phone_device_id), "phone is not a device of this workspace");
    anyhow::ensure!(
        normalize_fingerprint(typed_fingerprint) == normalize_fingerprint(&fingerprint(phone_device_id)),
        "fingerprint does not match"
    );
    let store = OrchestrationStore::open(root, workspace_id)?;
    let guard = store.lock_local()?;
    sentfinder_net::gate_store::provision(&guard, workspace_id, owner_device_id, phone_device_id)
}

/// Replace the paired phone. Same checks as [`confirm_phone`]; replay state is kept and pending
/// requests for the old phone are invalidated (see `gate_store::replace_phone`).
pub fn replace_phone(
    root: &std::path::Path,
    workspace_id: &str,
    owner_device_id: &str,
    known_devices: &[String],
    new_phone_id: &str,
    typed_fingerprint: &str,
) -> anyhow::Result<()> {
    anyhow::ensure!(new_phone_id != owner_device_id, "the owner cannot be its own phone");
    anyhow::ensure!(known_devices.iter().any(|d| d == new_phone_id), "phone is not a device of this workspace");
    anyhow::ensure!(
        normalize_fingerprint(typed_fingerprint) == normalize_fingerprint(&fingerprint(new_phone_id)),
        "fingerprint does not match"
    );
    let store = OrchestrationStore::open(root, workspace_id)?;
    let guard = store.lock_local()?;
    sentfinder_net::gate_store::replace_phone(&guard, workspace_id, owner_device_id, new_phone_id)
}

/// Explicit re-pair: the UI must have obtained user confirmation before calling this.
#[tauri::command]
pub async fn pairing_replace_phone(st: State<'_, App>, workspace_id: String, new_phone_id: String, fingerprint: String) -> Res<bool> {
    let root = st.0.workspace_root(&workspace_id).await.map_err(err)?;
    let owner = st.0.device_id_of(&workspace_id).await.map_err(err)?;
    let devices: Vec<String> = st.0.store_of(&workspace_id).await.map_err(err)?.workspace().map_err(err)?.devices.into_iter().map(|d| d.id).collect();
    tauri::async_runtime::spawn_blocking(move || replace_phone(&root, &workspace_id, &owner, &devices, &new_phone_id, &fingerprint))
        .await
        .map_err(|e| e.to_string())?
        .map_err(err)?;
    Ok(true)
}

#[tauri::command]
pub async fn pairing_confirm_phone(st: State<'_, App>, workspace_id: String, phone_device_id: String, fingerprint: String) -> Res<bool> {
    let root = st.0.workspace_root(&workspace_id).await.map_err(err)?;
    let owner = st.0.device_id_of(&workspace_id).await.map_err(err)?;
    let devices: Vec<String> = st.0.store_of(&workspace_id).await.map_err(err)?.workspace().map_err(err)?.devices.into_iter().map(|d| d.id).collect();
    tauri::async_runtime::spawn_blocking(move || confirm_phone(&root, &workspace_id, &owner, &devices, &phone_device_id, &fingerprint))
        .await
        .map_err(|e| e.to_string())?
        .map_err(err)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cli(id: &str, found: bool) -> AgentCli {
        AgentCli { id: id.into(), found, path: found.then(|| format!("/bin/{id}")), preset: vec![] }
    }

    #[test]
    fn capabilities_never_claim_away_without_proof() {
        let caps = capabilities(vec![cli("hermes", true), cli("claude", false)], &[], |p| Some(format!("v of {p}")));
        assert_eq!(caps[0].version.as_deref(), Some("v of /bin/hermes"));
        assert!(!caps[0].away_supported && caps[0].reason.contains("unavailable"));
        assert!(caps[1].version.is_none() && !caps[1].found && !caps[1].away_supported);
        let proven = capabilities(vec![cli("hermes", true)], &["hermes"], |_| None);
        assert!(proven[0].away_supported);
    }

    #[test]
    fn confirm_requires_matching_fingerprint_and_known_device() {
        let mk = || {
            let d = tempfile::tempdir().unwrap();
            std::fs::create_dir_all(d.path().join(".sentfinder")).unwrap();
            std::fs::write(d.path().join(".sentfinder/workspace.json"), r#"{"id":"ws"}"#).unwrap();
            d
        };
        let (owner_dir, phone_dir) = (mk(), mk());
        let owner = sentfinder_net::local_device_id(owner_dir.path()).unwrap();
        let phone = sentfinder_net::local_device_id(phone_dir.path()).unwrap();
        let other = sentfinder_net::local_device_id(mk().path()).unwrap();
        let devices = vec![owner.clone(), phone.clone()];
        let root = owner_dir.path();
        assert!(confirm_phone(root, "ws", &owner, &devices, &phone, &fingerprint(&other)).is_err());
        assert!(confirm_phone(root, "ws", &owner, &devices, &other, &fingerprint(&other)).is_err(), "unknown device");
        assert!(confirm_phone(root, "ws", &owner, &devices, &owner, &fingerprint(&owner)).is_err());
        confirm_phone(root, "ws", &owner, &devices, &phone, &fingerprint(&phone).to_uppercase().replace('-', " ")).unwrap();
        assert!(confirm_phone(root, "ws", &owner, &devices, &phone, &fingerprint(&phone)).is_err(), "already provisioned");
    }

    #[test]
    fn replace_phone_needs_fingerprint_and_prior_pairing_and_keeps_authority() {
        let mk = || {
            let d = tempfile::tempdir().unwrap();
            std::fs::create_dir_all(d.path().join(".sentfinder")).unwrap();
            std::fs::write(d.path().join(".sentfinder/workspace.json"), r#"{"id":"ws"}"#).unwrap();
            d
        };
        let (owner_dir, p1_dir, p2_dir) = (mk(), mk(), mk());
        let owner = sentfinder_net::local_device_id(owner_dir.path()).unwrap();
        let p1 = sentfinder_net::local_device_id(p1_dir.path()).unwrap();
        let p2 = sentfinder_net::local_device_id(p2_dir.path()).unwrap();
        let devices = vec![owner.clone(), p1.clone(), p2.clone()];
        let root = owner_dir.path();
        assert!(replace_phone(root, "ws", &owner, &devices, &p2, &fingerprint(&p2)).is_err(), "never paired");
        confirm_phone(root, "ws", &owner, &devices, &p1, &fingerprint(&p1)).unwrap();
        assert!(replace_phone(root, "ws", &owner, &devices, &p2, &fingerprint(&p1)).is_err(), "wrong fingerprint");
        assert!(replace_phone(root, "ws", &owner, &["x".into()], &p2, &fingerprint(&p2)).is_err(), "unknown device");
        let marker = root.join(".sentfinder/local/orchestration/v1/authority.json");
        let ledger = root.join(".sentfinder/local/orchestration/v1/consumed.json");
        let (m, l) = (std::fs::read(&marker).unwrap(), std::fs::read(&ledger).unwrap());
        replace_phone(root, "ws", &owner, &devices, &p2, &fingerprint(&p2)).unwrap();
        assert_eq!((m, l), (std::fs::read(&marker).unwrap(), std::fs::read(&ledger).unwrap()));
        let store = OrchestrationStore::open(root, "ws").unwrap();
        let trust: serde_json::Value = store.lock_local().unwrap().read(sentfinder_core::orchestration::LocalRecord::PhoneTrust).unwrap();
        assert_eq!(trust["phone_device_id"], p2.as_str());
    }
}
