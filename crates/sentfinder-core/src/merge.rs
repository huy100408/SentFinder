use crate::model::{Agent, Device, WorkspaceFile};

/// Merge two workspace files. `remote_is_host` means take id/name/token/lan_code/security
/// from `remote`; otherwise from `local`. Devices union by id (max last_seen; connection/ping
/// from the newer). Agents union by handle (newer last_active wins).
pub fn merge_workspace(
    local: WorkspaceFile,
    remote: WorkspaceFile,
    remote_is_host: bool,
) -> WorkspaceFile {
    let (id, name, created_at, host_device_id, auth_token, lan_code, version, security) =
        if remote_is_host {
            (
                remote.id.clone(),
                remote.name.clone(),
                remote.created_at,
                remote.host_device_id.clone(),
                remote.auth_token.clone(),
                remote.lan_code.clone(),
                remote.version,
                remote.security.clone(),
            )
        } else {
            (
                local.id.clone(),
                local.name.clone(),
                local.created_at,
                local.host_device_id.clone(),
                local.auth_token.clone(),
                local.lan_code.clone(),
                local.version,
                local.security.clone(),
            )
        };
    let mut devices: Vec<Device> = local.devices;
    for r in remote.devices {
        if let Some(l) = devices.iter_mut().find(|d| d.id == r.id) {
            if r.last_seen_timestamp >= l.last_seen_timestamp {
                l.connection = r.connection;
                l.ping_ms = r.ping_ms;
                l.last_seen_timestamp = r.last_seen_timestamp;
                l.name = r.name;
                l.platform = r.platform;
                l.is_host = r.is_host;
            }
        } else {
            devices.push(r);
        }
    }
    let mut agents: Vec<Agent> = local.agents;
    for r in remote.agents {
        if let Some(l) = agents
            .iter_mut()
            .find(|a| a.handle.eq_ignore_ascii_case(&r.handle))
        {
            if r.last_active >= l.last_active {
                *l = r;
            }
        } else {
            agents.push(r);
        }
    }
    WorkspaceFile {
        version: version.max(1),
        id,
        name,
        created_at,
        host_device_id,
        auth_token,
        lan_code,
        devices,
        agents,
        security,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AgentStatus, ConnectionMode, Platform, Security};

    fn base() -> WorkspaceFile {
        WorkspaceFile {
            version: 1,
            id: "id-local".into(),
            name: "Local".into(),
            created_at: 1,
            host_device_id: "host".into(),
            auth_token: "tok-l".into(),
            lan_code: "SF-1111".into(),
            devices: vec![Device {
                id: "a".into(),
                name: "A".into(),
                platform: Platform::Macos,
                connection: ConnectionMode::Offline,
                ping_ms: Some(9),
                last_seen_timestamp: 10,
                is_host: true,
            }],
            agents: vec![Agent {
                handle: "hermes".into(),
                display_name: "H".into(),
                device_id: Some("a".into()),
                status: AgentStatus::Idle,
                last_active: 5,
            }],
            security: Security::default(),
        }
    }

    #[test]
    fn union_and_host_fields() {
        let local = base();
        let mut remote = base();
        remote.id = "id-remote".into();
        remote.name = "Remote".into();
        remote.auth_token = "tok-r".into();
        remote.lan_code = "SF-2222".into();
        remote.devices[0].last_seen_timestamp = 99;
        remote.devices[0].connection = ConnectionMode::DirectLan;
        remote.devices[0].ping_ms = Some(3);
        remote.devices.push(Device {
            id: "b".into(),
            name: "B".into(),
            platform: Platform::Windows,
            connection: ConnectionMode::EncryptedRelay,
            ping_ms: None,
            last_seen_timestamp: 1,
            is_host: false,
        });
        remote.agents[0].last_active = 50;
        remote.agents[0].status = AgentStatus::Working;

        let m = merge_workspace(local.clone(), remote.clone(), true);
        assert_eq!(m.id, "id-remote");
        assert_eq!(m.name, "Remote");
        assert_eq!(m.auth_token, "tok-r");
        assert_eq!(m.lan_code, "SF-2222");
        assert_eq!(m.devices.len(), 2);
        let a = m.devices.iter().find(|d| d.id == "a").unwrap();
        assert_eq!(a.last_seen_timestamp, 99);
        assert_eq!(a.connection, ConnectionMode::DirectLan);
        assert_eq!(a.ping_ms, Some(3));
        assert_eq!(m.agents[0].status, AgentStatus::Working);

        let m2 = merge_workspace(local, remote, false);
        assert_eq!(m2.id, "id-local");
        assert_eq!(m2.name, "Local");
    }
}
