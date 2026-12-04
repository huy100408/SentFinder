use anyhow::{anyhow, bail, Context, Result};
use data_encoding::{BASE32_NOPAD, BASE64URL_NOPAD};
use rand::Rng;
use sha2::{Digest, Sha256};

use crate::model::JoinTicket;

const LEGACY_PREFIX: &str = "sf1:";
const SHORT_PREFIX: &str = "sf2-";
const SHORT_VERSION: u8 = 2;
const ENDPOINT_END: usize = 1 + 32;
const TOKEN_END: usize = ENDPOINT_END + 10;
const SHORT_BYTES: usize = TOKEN_END + 2;
const SHORT_CHARS: usize = SHORT_BYTES * 4 / 3;

impl JoinTicket {
    /// Encode a 64-character universal code: `sf2-` followed by unpadded base64url
    /// with `.` replacing `-` (so dashes can be ignored when pasted).
    /// The payload is version (1 byte), endpoint ID (32 bytes), invitation key
    /// (10 bytes), and the first two SHA-256 bytes of the preceding 43 bytes.
    /// The body is case-sensitive: base32/base58 with this payload exceeds 64 characters.
    pub fn encode(&self) -> Result<String> {
        let mut payload = [0; SHORT_BYTES];
        payload[0] = SHORT_VERSION;
        hex::decode_to_slice(&self.endpoint_id, &mut payload[1..ENDPOINT_END])
            .context("invalid ticket endpoint id")?;
        let token = match self.v {
            1 => Self::short_auth_token(&self.token),
            SHORT_VERSION => self.token.clone(),
            v => bail!("unsupported ticket version {v}"),
        };
        hex::decode_to_slice(token, &mut payload[ENDPOINT_END..TOKEN_END])
            .context("invalid short ticket token")?;
        let digest = Sha256::digest(&payload[..TOKEN_END]);
        payload[TOKEN_END..].copy_from_slice(&digest[..2]);
        Ok(format!(
            "{SHORT_PREFIX}{}",
            BASE64URL_NOPAD.encode(&payload).replace('-', ".")
        ))
    }

    /// Preserve address hints and the legacy handshake for LAN and old hosts.
    pub fn encode_legacy(&self) -> Result<String> {
        if self.v != 1 {
            bail!("only version 1 tickets can be encoded as sf1:");
        }
        let json = serde_json::to_vec(self)?;
        let b32 = BASE32_NOPAD.encode(&json).to_ascii_lowercase();
        Ok(format!("{LEGACY_PREFIX}{b32}"))
    }

    /// Derive the 80-bit invitation key from a legacy workspace token, in lowercase hex.
    pub fn short_auth_token(workspace_token: &str) -> String {
        let mut hasher = Sha256::new();
        hasher.update(b"sentfinder/sf2/auth\0");
        hasher.update(workspace_token.as_bytes());
        hex::encode(&hasher.finalize()[..TOKEN_END - ENDPOINT_END])
    }

    /// Recognize a universal-code prefix without trying to decode its payload.
    pub fn is_universal_code(s: &str) -> bool {
        let prefix = s.trim_start().get(..4);
        prefix.is_some_and(|p| {
            p.eq_ignore_ascii_case(SHORT_PREFIX) || p.eq_ignore_ascii_case(LEGACY_PREFIX)
        })
    }

    pub fn decode(s: &str) -> Result<Self> {
        let s = s.trim();
        match s.get(..4) {
            Some(p) if p.eq_ignore_ascii_case(SHORT_PREFIX) => Self::decode_short(&s[4..]),
            Some(p) if p.eq_ignore_ascii_case(LEGACY_PREFIX) => Self::decode_legacy(&s[4..]),
            _ => bail!("ticket must start with sf2- or sf1:"),
        }
    }

    fn decode_short(body: &str) -> Result<Self> {
        let mut cleaned = [0; SHORT_CHARS];
        let mut len = 0;
        for c in body.chars().filter(|c| *c != '-' && !c.is_whitespace()) {
            if len == SHORT_CHARS {
                bail!("invalid short join code length (expected {SHORT_CHARS} symbols)");
            }
            cleaned[len] = match c {
                '.' => b'-',
                c if c.is_ascii() => c as u8,
                _ => bail!("invalid character in short join code"),
            };
            len += 1;
        }
        if len != SHORT_CHARS {
            bail!("invalid short join code length (expected {SHORT_CHARS} symbols)");
        }
        let mut payload = [0; SHORT_BYTES];
        BASE64URL_NOPAD
            .decode_mut(&cleaned, &mut payload)
            .map_err(|_| anyhow!("invalid character in short join code"))?;
        let digest = Sha256::digest(&payload[..TOKEN_END]);
        if payload[TOKEN_END..] != digest[..2] {
            bail!("short join code checksum mismatch; check spelling and capital letters");
        }
        if payload[0] != SHORT_VERSION {
            bail!("unsupported short ticket version {}", payload[0]);
        }
        Ok(Self {
            v: SHORT_VERSION,
            endpoint_id: hex::encode(&payload[1..ENDPOINT_END]),
            token: hex::encode(&payload[ENDPOINT_END..TOKEN_END]),
            workspace_id: String::new(),
            workspace_name: String::new(),
            relay_url: None,
            direct_addrs: Vec::new(),
        })
    }

    fn decode_legacy(body: &str) -> Result<Self> {
        let cleaned: String = body
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect::<String>()
            .to_ascii_uppercase();
        let bytes = BASE32_NOPAD
            .decode(cleaned.as_bytes())
            .map_err(|e| anyhow!("invalid base32: {e}"))?;
        let t: JoinTicket = serde_json::from_slice(&bytes)?;
        if t.v != 1 {
            bail!("unsupported ticket version {}", t.v);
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
            endpoint_id: "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f".into(),
            relay_url: Some("https://relay.example".into()),
            direct_addrs: vec!["127.0.0.1:1234".into()],
            token: "deadbeef".into(),
        }
    }

    #[test]
    fn short_code_roundtrip() {
        let t = sample();
        let enc = t.encode().unwrap();
        assert_eq!(
            enc,
            "sf2-AgABAgMEBQYHCAkKCwwNDg8QERITFBUWFxgZGhscHR4fZ7lGRroeA9fT1Wrz"
        );
        assert_eq!(enc.len(), 64);
        let decoded = JoinTicket::decode(&enc).unwrap();
        assert_eq!(decoded.v, 2);
        assert_eq!(decoded.endpoint_id, t.endpoint_id);
        assert_eq!(decoded.token.len(), 20);
        assert!(decoded.workspace_id.is_empty());
        assert!(decoded.workspace_name.is_empty());
        assert!(decoded.direct_addrs.is_empty());
        assert!(decoded.relay_url.is_none());
        assert_eq!(decoded.encode().unwrap(), enc);
    }

    #[test]
    fn short_code_tolerates_prefix_case_and_separators() {
        let enc = sample().encode().unwrap();
        let (left, right) = enc[4..].split_at(17);
        assert_eq!(
            JoinTicket::decode(&format!(" \nSf2-{left}- \t{right}\n")).unwrap(),
            JoinTicket::decode(&enc).unwrap(),
        );
    }

    #[test]
    fn short_code_detects_typo() {
        let mut enc = sample().encode().unwrap();
        let replacement = if &enc[20..21] == "A" { "B" } else { "A" };
        enc.replace_range(20..21, replacement);
        assert!(JoinTicket::decode(&enc)
            .unwrap_err()
            .to_string()
            .contains("checksum"));
    }

    #[test]
    fn still_parses_legacy_ticket() {
        let t = sample();
        let body = BASE32_NOPAD.encode(&serde_json::to_vec(&t).unwrap());
        let (left, right) = body.split_at(17);
        assert_eq!(
            JoinTicket::decode(&format!("Sf1:{left}\n{right}")).unwrap(),
            t
        );
        assert!(JoinTicket::decode("🍎🍎").is_err());
    }

    #[test]
    fn lan_code_format() {
        let c = generate_lan_code();
        assert!(c.starts_with("SF-"));
        assert_eq!(c.len(), 7);
        assert!(c[3..].chars().all(|ch| ch.is_ascii_digit()));
    }
}
