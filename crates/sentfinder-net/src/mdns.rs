use anyhow::{Context, Result, bail};
use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};
use sentfinder_core::JoinTicket;
use std::collections::HashMap;
use std::time::Duration;

pub const SERVICE_TYPE: &str = "_sentfinder._udp.local.";

pub fn txt_from_code_ticket(code: &str, ticket: &str) -> HashMap<String, String> {
    let mut m = HashMap::new();
    m.insert("code".into(), code.to_string());
    m.insert("ticket".into(), ticket.to_string());
    m
}

pub fn parse_txt(props: &HashMap<String, String>) -> Option<(String, String)> {
    let code = props.get("code")?.clone();
    let ticket = props.get("ticket")?.clone();
    Some((code, ticket))
}

pub fn start_advertiser(code: &str, ticket: &str) -> Result<ServiceDaemon> {
    let mdns = ServiceDaemon::new().context("mdns daemon")?;
    let info = ServiceInfo::new(
        SERVICE_TYPE,
        &format!("sf-{}", code.replace('-', "")),
        "local.",
        "127.0.0.1",
        7331,
        txt_from_code_ticket(code, ticket),
    )?;
    mdns.register(info).context("mdns register")?;
    Ok(mdns)
}

pub async fn resolve_lan_code(code: &str, timeout: Duration) -> Result<JoinTicket> {
    let want = code.trim().to_uppercase();
    let mdns = ServiceDaemon::new().context("mdns daemon")?;
    let receiver = mdns.browse(SERVICE_TYPE).context("mdns browse")?;
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            bail!("lan code {want} not found");
        }
        match tokio::time::timeout(remaining, async {
            loop {
                match receiver.recv_async().await {
                    Ok(ServiceEvent::ServiceResolved(info)) => {
                        let props: HashMap<String, String> = info
                            .get_properties()
                            .iter()
                            .map(|p| (p.key().to_string(), p.val_str().to_string()))
                            .collect();
                        if let Some((c, t)) = parse_txt(&props)
                            && c.eq_ignore_ascii_case(&want)
                        {
                            return JoinTicket::decode(&t);
                        }
                    }
                    Ok(_) => {}
                    Err(e) => return Err(anyhow::anyhow!(e)),
                }
            }
        })
        .await
        {
            Ok(Ok(ticket)) => return Ok(ticket),
            Ok(Err(e)) => return Err(e),
            Err(_) => bail!("lan code {want} not found"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn txt_roundtrip() {
        let m = txt_from_code_ticket("SF-1234", "sf1:abc");
        let (c, t) = parse_txt(&m).unwrap();
        assert_eq!(c, "SF-1234");
        assert_eq!(t, "sf1:abc");
    }
}
