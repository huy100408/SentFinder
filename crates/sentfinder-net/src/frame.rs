use anyhow::{Context, Result, bail};
use base64::Engine;
use serde::{Deserialize, Serialize};
use sentfinder_core::{Device, FeedEvent, ManifestEntry, WorkspaceFile};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub const MAX_CHUNK_RAW: usize = 64 * 1024;
pub const MAX_FRAME: usize = 256 * 1024;
pub const CAP_STREAMING_FILES: u64 = 1 << 0;
pub const CAP_ATTACHMENT_ROUTE: u64 = 1 << 1;
pub const LOCAL_CAPABILITIES: u64 = CAP_STREAMING_FILES | CAP_ATTACHMENT_ROUTE;

fn no_capabilities(bits: &u64) -> bool {
    *bits == 0
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum Frame {
    Hello {
        workspace_id: String,
        device: Device,
        nonce: String,
        #[serde(default, skip_serializing_if = "no_capabilities")]
        capabilities: u64,
    },
    Challenge {
        nonce: String,
    },
    Auth {
        hmac: String,
    },
    Welcome {
        workspace: WorkspaceFile,
        #[serde(default, skip_serializing_if = "no_capabilities")]
        capabilities: u64,
    },
    Denied {
        reason: String,
    },
    Manifest {
        entries: Vec<ManifestEntry>,
        #[serde(default)]
        feed_ids: Vec<String>,
    },
    Want {
        rel_paths: Vec<String>,
    },
    Chunk {
        rel_path: String,
        offset: u64,
        data_b64: String,
    },
    ChunkEnd {
        rel_path: String,
        sha256: String,
    },
    FeedAppend {
        event: FeedEvent,
    },
    WorkspaceUpdate {
        workspace: WorkspaceFile,
    },
    Ping {
        ts: i64,
    },
    Pong {
        ts: i64,
    },
    // These two variants require CAP_ATTACHMENT_ROUTE on the authenticated link.
    AttachmentRoute {
        request: uuid::Uuid,
        target: String,
    },
    AttachmentRouteResult {
        request: uuid::Uuid,
        streaming: Option<bool>,
    },
    Bye,
    Error {
        message: String,
    },
}

pub fn encode_frame(frame: &Frame) -> Result<Vec<u8>> {
    let json = serde_json::to_vec(frame)?;
    if json.len() > MAX_FRAME {
        bail!("frame too large: {}", json.len());
    }
    let mut out = Vec::with_capacity(4 + json.len());
    out.extend_from_slice(&(json.len() as u32).to_be_bytes());
    out.extend_from_slice(&json);
    Ok(out)
}

pub fn decode_payload(json: &[u8]) -> Result<Frame> {
    serde_json::from_slice(json).context("decode frame json")
}

pub async fn write_frame<W: AsyncWrite + Unpin>(w: &mut W, frame: &Frame) -> Result<()> {
    let buf = encode_frame(frame)?;
    w.write_all(&buf).await?;
    w.flush().await?;
    Ok(())
}

pub async fn read_frame<R: AsyncRead + Unpin>(r: &mut R) -> Result<Frame> {
    let mut len_buf = [0u8; 4];
    r.read_exact(&mut len_buf).await?;
    let len = u32::from_be_bytes(len_buf) as usize;
    if len == 0 || len > MAX_FRAME {
        bail!("invalid frame length {len}");
    }
    let mut json = vec![0u8; len];
    r.read_exact(&mut json).await?;
    decode_payload(&json)
}

pub fn sha256_hex(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

pub fn decode_b64(s: &str) -> Result<Vec<u8>> {
    Ok(base64::engine::general_purpose::STANDARD.decode(s)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_handshake_round_trips_and_preserves_offered_capabilities() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let device = Device {
            id: "dev".into(), name: "dev".into(), platform: sentfinder_core::Platform::Unknown,
            connection: sentfinder_core::ConnectionMode::Local, ping_ms: None,
            last_seen_timestamp: 0, is_host: true,
        };
        let workspace = sentfinder_core::Store::init(dir.path(), "fixture", device.clone())?.workspace()?;
        for old in [
            serde_json::json!({"t": "hello", "workspace_id": workspace.id, "device": device, "nonce": "fixture"}),
            serde_json::json!({"t": "welcome", "workspace": workspace}),
        ] {
            assert!(serde_json::to_value(decode_payload(&serde_json::to_vec(&old)?)?)?.get("capabilities").is_none());
            let mut offered = old;
            offered["capabilities"] = 1.into();
            assert_eq!(serde_json::to_value(decode_payload(&serde_json::to_vec(&offered)?)?)?["capabilities"], 1);
        }
        Ok(())
    }

    #[test]
    fn length_prefixed_frame_roundtrip() {
        let f = Frame::Ping { ts: 42 };
        let enc = encode_frame(&f).unwrap();
        assert_eq!(&enc[..4], &(serde_json::to_vec(&f).unwrap().len() as u32).to_be_bytes());
        let decoded = decode_payload(&enc[4..]).unwrap();
        assert_eq!(decoded, f);
    }
}
