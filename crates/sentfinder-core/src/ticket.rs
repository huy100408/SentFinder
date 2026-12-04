use anyhow::{anyhow, Result};
use data_encoding::BASE32_NOPAD;
use rand::Rng;

use crate::model::JoinTicket;

const PREFIX: &str = "sf1:";

impl JoinTicket {
    pub fn encode(&self) -> Result<String> {
        let json = serde_json::to_vec(self)?;
        let b32 = BASE32_NOPAD.encode(&json).to_ascii_lowercase();
        Ok(format!("{PREFIX}{b32}"))
    }

    pub fn decode(s: &str) -> Result<Self> {
        let rest = s
            .strip_prefix(PREFIX)
            .or_else(|| s.strip_prefix("SF1:"))
            .or_else(|| {
                if s.len() >= 4 && s[..4].eq_ignore_ascii_case(PREFIX) {
                    Some(&s[4..])
                } else {
                    None
                }
            })
            .ok_or_else(|| anyhow!("ticket must start with sf1:"))?;
        let cleaned: String = rest
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect::<String>()
            .to_ascii_uppercase();
        let bytes = BASE32_NOPAD
            .decode(cleaned.as_bytes())
            .map_err(|e| anyhow!("invalid base32: {e}"))?;
        let t: JoinTicket = serde_json::from_slice(&bytes)?;
        if t.v != 1 {
            return Err(anyhow!("unsupported ticket version {}", t.v));
        }
        Ok(t)
    }
}

pub fn generate_lan_code() -> String {
    let n: u16 = rand::rng().random_range(0..10000);
    format!("SF-{n:04}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> JoinTicket {
        JoinTicket {
            v: 1,
            workspace_id: "abc".into(),
            workspace_name: "Demo".into(),
            endpoint_id: "ep".into(),
            relay_url: Some("https://relay.example".into()),
            direct_addrs: vec!["127.0.0.1:1234".into()],
            token: "deadbeef".into(),
        }
    }

    #[test]
    fn roundtrip_case_insensitive() {
        let t = sample();
        let enc = t.encode().unwrap();
        assert!(enc.starts_with("sf1:"));
        assert!(!enc.contains('='));
        assert_eq!(enc, enc.to_ascii_lowercase());
        let dec = JoinTicket::decode(&enc).unwrap();
        assert_eq!(dec, t);
        let upper = enc.to_ascii_uppercase();
        assert_eq!(JoinTicket::decode(&upper).unwrap(), t);
    }

    #[test]
    fn lan_code_format() {
        let c = generate_lan_code();
        assert!(c.starts_with("SF-"));
        assert_eq!(c.len(), 7);
        assert!(c[3..].chars().all(|ch| ch.is_ascii_digit()));
    }
}
