use anyhow::{Context, Result, bail};
use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};
use sentfinder_core::JoinTicket;
use std::collections::HashMap;
use std::time::Duration;

pub const SERVICE_TYPE: &str = "_sentfinder._udp.local.";

/// DNS TXT strings are limited to 255 bytes each (key + '=' + value), and a join ticket is
/// usually 600–900 bytes, so the ticket is split across `t0`, `t1`, … with the count in `tn`.
const CHUNK: usize = 200;

pub fn txt_from_code_ticket(code: &str, ticket: &str) -> HashMap<String, String> {
    let mut m = HashMap::new();
    m.insert("code".into(), code.to_string());
    // Tickets are ASCII (`sf1:` + base32), so byte chunks are valid UTF-8.
    let chunks: Vec<&str> = ticket
        .as_bytes()
        .chunks(CHUNK)
        .map(|c| std::str::from_utf8(c).unwrap_or_default())
        .collect();
    m.insert("tn".into(), chunks.len().to_string());
    for (i, c) in chunks.iter().enumerate() {
        m.insert(format!("t{i}"), (*c).to_string());
    }
    m
}

pub fn parse_txt(props: &HashMap<String, String>) -> Option<(String, String)> {
    let code = props.get("code")?.clone();
    let n: usize = props.get("tn")?.parse().ok()?;
    let mut ticket = String::new();
    for i in 0..n {
        ticket.push_str(props.get(&format!("t{i}"))?);
    }
    (!ticket.is_empty()).then_some((code, ticket))
}

pub fn start_advertiser(code: &str, ticket: &str) -> Result<ServiceDaemon> {
    let mdns = ServiceDaemon::new().context("mdns daemon")?;
    let instance = format!("sf-{}", code.replace('-', "").to_lowercase());
    // The service only carries the ticket (iroh dials the addresses inside it), so the A/AAAA
    // records are filled in automatically from this machine's interfaces.
    let info = ServiceInfo::new(
        SERVICE_TYPE,
        &instance,
        &format!("{instance}.local."),
        "",
        7331,
        txt_from_code_ticket(code, ticket),
    )?
    .enable_addr_auto();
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

    #[test]
    fn long_ticket_is_chunked_under_txt_limit() {
        let ticket = format!("sf1:{}", "a".repeat(850));
        let m = txt_from_code_ticket("SF-4540", &ticket);
        for (k, v) in &m {
            assert!(k.len() + 1 + v.len() <= 255, "{k} too long");
        }
        assert_eq!(parse_txt(&m).unwrap().1, ticket);
        let mut missing = m.clone();
        missing.remove("t2");
        assert!(parse_txt(&missing).is_none());
    }

    #[test]
    fn advertiser_accepts_real_sized_ticket() {
        let ticket = format!("sf1:{}", "b".repeat(900));
        let d = start_advertiser("SF-9999", &ticket).expect("register");
        let _ = d.shutdown();
    }
}
