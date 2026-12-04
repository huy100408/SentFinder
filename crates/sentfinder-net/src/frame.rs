use anyhow::{Context, Result, bail};
use base64::Engine;
use serde::{Deserialize, Serialize};
use sentfinder_core::{Device, FeedEvent, ManifestEntry, WorkspaceFile};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub const MAX_CHUNK_RAW: usize = 64 * 1024;
pub const MAX_FRAME: usize = 256 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum Frame {
    Hello {
        workspace_id: String,
        device: Device,
        nonce: String,
    },
    Challenge {
        nonce: String,
    },
    Auth {
        hmac: String,
    },
    Welcome {
        workspace: WorkspaceFile,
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

pub fn chunk_frames(rel_path: &str, data: &[u8]) -> Vec<Frame> {
    let mut frames = Vec::new();
    let mut offset = 0u64;
    for piece in data.chunks(MAX_CHUNK_RAW) {
        frames.push(Frame::Chunk {
            rel_path: rel_path.to_string(),
            offset,
            data_b64: base64::engine::general_purpose::STANDARD.encode(piece),
        });
        offset += piece.len() as u64;
    }
    frames.push(Frame::ChunkEnd {
        rel_path: rel_path.to_string(),
        sha256: sha256_hex(data),
    });
    frames
}

pub fn sha256_hex(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

pub fn decode_b64(s: &str) -> Result<Vec<u8>> {
    Ok(base64::engine::general_purpose::STANDARD.decode(s)?)
}

#[derive(Default)]
pub struct IncomingFile {
    pub rel_path: String,
    pub buf: Vec<u8>,
}

impl IncomingFile {
    pub fn apply_chunk(&mut self, rel_path: &str, offset: u64, data: &[u8]) -> Result<()> {
        if self.rel_path.is_empty() {
            self.rel_path = rel_path.to_string();
        } else if self.rel_path != rel_path {
            bail!("chunk path mismatch");
        }
        let start = offset as usize;
        let end = start + data.len();
        if self.buf.len() < end {
            self.buf.resize(end, 0);
        }
        self.buf[start..end].copy_from_slice(data);
        Ok(())
    }

    pub fn finish(self, expected_sha: &str) -> Result<(String, Vec<u8>)> {
        let got = sha256_hex(&self.buf);
        if got != expected_sha {
            bail!("chunk sha mismatch: expected {expected_sha} got {got}");
        }
        Ok((self.rel_path, self.buf))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_hello_and_chunk() {
        let f = Frame::Ping { ts: 42 };
        let enc = encode_frame(&f).unwrap();
        assert_eq!(&enc[..4], &(serde_json::to_vec(&f).unwrap().len() as u32).to_be_bytes());
        let decoded = decode_payload(&enc[4..]).unwrap();
        assert_eq!(decoded, f);
    }

    #[test]
    fn chunk_sha_mismatch_rejected() {
        let mut inc = IncomingFile::default();
        inc.apply_chunk("a.txt", 0, b"hello").unwrap();
        let err = inc.finish("deadbeef").unwrap_err();
        assert!(err.to_string().contains("sha mismatch"));
    }

    #[test]
    fn chunk_frames_cover_bytes() {
        let data = vec![7u8; MAX_CHUNK_RAW + 10];
        let frames = chunk_frames("x.bin", &data);
        assert!(matches!(frames.last(), Some(Frame::ChunkEnd { .. })));
        assert_eq!(frames.len(), 3);
    }
}
