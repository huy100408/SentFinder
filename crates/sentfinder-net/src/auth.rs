use anyhow::{Result, bail};
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

type HmacSha256 = Hmac<Sha256>;

/// HMAC-SHA256(token, host_nonce ‖ client_endpoint_id) as lowercase hex.
pub fn compute_auth_hmac(token: &str, host_nonce: &str, client_endpoint_id: &str) -> Result<String> {
    let mut mac = HmacSha256::new_from_slice(token.as_bytes())
        .map_err(|e| anyhow::anyhow!("hmac key: {e}"))?;
    mac.update(host_nonce.as_bytes());
    mac.update(client_endpoint_id.as_bytes());
    Ok(hex::encode(mac.finalize().into_bytes()))
}

pub fn verify_auth_hmac(
    token: &str,
    host_nonce: &str,
    client_endpoint_id: &str,
    provided: &str,
) -> Result<()> {
    let expected = compute_auth_hmac(token, host_nonce, client_endpoint_id)?;
    if expected.as_bytes().len() != provided.as_bytes().len() {
        bail!("denied: hmac length");
    }
    let mut diff = 0u8;
    for (a, b) in expected.as_bytes().iter().zip(provided.as_bytes()) {
        diff |= a ^ b;
    }
    if diff != 0 {
        bail!("denied: bad hmac");
    }
    Ok(())
}

pub fn random_nonce() -> String {
    hex::encode(rand::random::<[u8; 16]>())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmac_wrong_token_denied() {
        let good = compute_auth_hmac("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "nn", "ep").unwrap();
        let err = verify_auth_hmac("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", "nn", "ep", &good).unwrap_err();
        assert!(err.to_string().contains("denied"));
        verify_auth_hmac("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "nn", "ep", &good).unwrap();
    }
}
