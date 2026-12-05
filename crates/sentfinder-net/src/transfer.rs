//! Stream the existing sentfinder/1 Chunk/ChunkEnd protocol without building a file-sized frame queue.
use crate::frame::{CAP_STREAMING_FILES, Frame, MAX_CHUNK_RAW, decode_b64};
use anyhow::{Result, bail};
use base64::{Engine, engine::general_purpose::STANDARD};
use sentfinder_core::{Store, drop};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, time::{Duration, Instant}};
use tempfile::TempPath;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const MAX_OTHER_BYTES: u64 = 16 * 1024 * 1024;
// v0.3.x assembles a whole file in RAM, and the workspace host may also enqueue
// a second base64 copy for its other peers. Do not send large attachments to it.
pub const LEGACY_FILE_MAX_BYTES: u64 = 16 * 1024 * 1024;
const MAX_IN_FLIGHT: usize = 8;
const IDLE: Duration = Duration::from_secs(90);

pub fn limit(rel: &str) -> u64 {
    match rel.split('/').next().unwrap_or_default().to_ascii_lowercase().as_str() {
        "attachments" => drop::MAX_BYTES,
        "clipboard" => drop::CLIPBOARD_MAX_BYTES as u64,
        "drops" => drop::MAX_MANIFEST_BYTES as u64,
        _ => MAX_OTHER_BYTES,
    }
}

pub fn priority_file(rel: &str) -> bool {
    rel.split_once('/').is_some_and(|(dir, _)| {
        dir.eq_ignore_ascii_case("control") || dir.eq_ignore_ascii_case("clipboard")
    })
}

pub fn send_limit(rel: &str, capabilities: u64) -> u64 {
    let max = limit(rel);
    if capabilities & CAP_STREAMING_FILES == 0 { max.min(LEGACY_FILE_MAX_BYTES) } else { max }
}

pub struct OutgoingFile {
    rel: String,
    file: tokio::fs::File,
    buf: Vec<u8>,
    sha: Sha256,
    offset: u64,
    size: u64,
}

impl OutgoingFile {
    pub async fn open(store: &Store, rel: String, capabilities: u64) -> Result<Self> {
        let path = store.sync_file_path(&rel, false)?;
        let file = tokio::fs::File::open(path).await?;
        let size = file.metadata().await?.len();
        let max = send_limit(&rel, capabilities);
        if size > max { bail!("{rel}: file exceeds peer transfer limit of {max} bytes"); }
        Ok(Self { rel, file, buf: vec![0; MAX_CHUNK_RAW], sha: Sha256::new(), offset: 0, size })
    }

    pub fn started(&self) -> bool { self.offset != 0 }

    /// Produce one frame, allowing the peer writer to run other lanes between chunks.
    /// Do not publish a final hash for an incomplete or over-limit file.
    pub async fn next_frame(&mut self) -> Result<Frame> {
        let n = self.file.read(&mut self.buf).await?;
        let offset = self.offset;
        if n == 0 {
            if offset != self.size { bail!("{}: file shrank during transfer", self.rel); }
            return Ok(Frame::ChunkEnd {
                rel_path: self.rel.clone(), sha256: hex::encode(std::mem::take(&mut self.sha).finalize()),
            });
        }
        if offset + n as u64 > self.size { bail!("{}: file grew during transfer", self.rel); }
        self.sha.update(&self.buf[..n]);
        self.offset += n as u64;
        Ok(Frame::Chunk { rel_path: self.rel.clone(), offset, data_b64: STANDARD.encode(&self.buf[..n]) })
    }
}

struct Partial {
    file: tokio::fs::File,
    temp: TempPath,
    sha: Sha256,
    bytes: u64,
    touched: Instant,
}

#[derive(Default)]
pub struct Incoming(HashMap<String, Partial>);

impl Incoming {
    fn start(&mut self, store: &Store, rel: &str) -> Result<()> {
        if self.0.len() >= MAX_IN_FLIGHT { bail!("too many unfinished transfers"); }
        let path = store.sync_file_path(rel, true)?;
        let (file, temp) = tempfile::Builder::new().prefix(".sync-").suffix(".tmp")
            .tempfile_in(path.parent().expect("validated parent"))?.into_parts();
        self.0.insert(rel.to_owned(), Partial { temp, file: tokio::fs::File::from_std(file), sha: Sha256::new(), bytes: 0, touched: Instant::now() });
        Ok(())
    }

    pub fn prune(&mut self) {
        self.0.retain(|_, p| p.touched.elapsed() < IDLE);
    }

    pub async fn chunk(&mut self, store: &Store, rel: String, offset: u64, encoded: &str) -> Result<()> {
        // At most one frame worth of input is decoded, independent of the declared offset.
        let result = self.append(store, &rel, offset, encoded).await;
        if result.is_err() { self.0.remove(&rel); }
        result
    }

    async fn append(&mut self, store: &Store, rel: &str, offset: u64, encoded: &str) -> Result<()> {
        let data = decode_b64(encoded)?;
        let len = data.len() as u64;
        if len == 0 || len > MAX_CHUNK_RAW as u64 || offset.checked_add(len).is_none_or(|n| n > limit(rel)) {
            bail!("invalid chunk size or offset");
        }
        // Reserve independent bounded space for control/clipboard while a bulk
        // attachment is at the full 4 GiB limit awaiting its ChunkEnd.
        let priority = priority_file(rel);
        let buffered: u64 = self.0.iter().filter(|(path, _)| priority_file(path) == priority)
            .map(|(_, p)| p.bytes).sum();
        let budget = if priority { MAX_OTHER_BYTES } else { drop::MAX_BYTES };
        if buffered + len > budget { bail!("peer transfer storage limit exceeded"); }
        if !self.0.contains_key(rel) {
            if offset != 0 { bail!("first chunk offset must be zero"); }
            self.start(store, rel)?;
        }
        let p = self.0.get_mut(rel).expect("started");
        if offset != p.bytes { bail!("chunk offsets must be contiguous"); }
        p.file.write_all(&data).await?;
        p.sha.update(&data);
        p.bytes += len;
        p.touched = Instant::now();
        Ok(())
    }

    pub async fn finish(&mut self, store: &Store, rel: &str, expected: &str) -> Result<TempPath> {
        if !self.0.contains_key(rel) {
            // The legacy wire format represents empty files with only ChunkEnd.
            if expected != crate::frame::sha256_hex(&[]) { bail!("no matching transfer"); }
            self.start(store, rel)?;
        }
        let mut p = self.0.remove(rel).expect("started");
        if hex::encode(p.sha.finalize()) != expected { bail!("chunk sha mismatch"); }
        p.file.flush().await?;
        p.file.sync_all().await?;
        std::mem::drop(p.file);
        Ok(p.temp)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::write_frame;
    use sentfinder_core::{ConnectionMode, Device, Platform};

    async fn send(writer: &mut Vec<u8>, store: &Store, rel: String) -> Result<()> {
        let mut file = OutgoingFile::open(store, rel, 0).await?;
        loop {
            let frame = file.next_frame().await?;
            write_frame(writer, &frame).await?;
            if matches!(frame, Frame::ChunkEnd { .. }) { return Ok(()); }
        }
    }

    #[tokio::test]
    async fn legacy_oversize_is_rejected_before_writing_a_frame() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::init(dir.path(), "test", Device {
            id: "dev".into(), name: "test".into(), platform: Platform::Unknown,
            connection: ConnectionMode::Local, ping_ms: None, last_seen_timestamp: 0, is_host: true,
        })?;
        let rel = "attachments/oversize.bin";
        let attachment = std::fs::File::create(store.sync_file_path(rel, true)?)?;
        attachment.set_len(LEGACY_FILE_MAX_BYTES + 1)?;
        let mut wire = Vec::new();
        assert!(send(&mut wire, &store, rel.into()).await.is_err());
        assert!(wire.is_empty());
        assert!(OutgoingFile::open(&store, rel.into(), CAP_STREAMING_FILES).await.is_ok());
        assert_eq!(send_limit(rel, CAP_STREAMING_FILES), drop::MAX_BYTES);
        Ok(())
    }

    #[tokio::test]
    async fn growing_file_does_not_emit_a_new_chunk_or_completion() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::init(dir.path(), "test", Device {
            id: "dev".into(), name: "test".into(), platform: Platform::Unknown,
            connection: ConnectionMode::Local, ping_ms: None, last_seen_timestamp: 0, is_host: true,
        })?;
        let rel = "attachments/growing.bin";
        let attachment = std::fs::File::create(store.sync_file_path(rel, true)?)?;
        attachment.set_len(MAX_CHUNK_RAW as u64)?;
        let mut file = OutgoingFile::open(&store, rel.into(), 0).await?;
        assert!(matches!(file.next_frame().await?, Frame::Chunk { offset: 0, .. }));
        attachment.set_len(LEGACY_FILE_MAX_BYTES + 1)?;
        assert!(file.next_frame().await.unwrap_err().to_string().contains("grew"));
        Ok(())
    }

    #[tokio::test]
    async fn streams_a_multi_chunk_attachment_between_stores() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let device = |id: &str| Device {
            id: id.into(), name: id.into(), platform: Platform::Unknown,
            connection: ConnectionMode::Local, ping_ms: None, last_seen_timestamp: 0, is_host: true,
        };
        let source = Store::init(&dir.path().join("source"), "send", device("source"))?;
        let receiver = Store::init(&dir.path().join("receiver"), "receive", device("receiver"))?;
        let rel = "attachments/a.bin";
        let data = vec![0xA5; MAX_CHUNK_RAW + 10];
        std::fs::write(source.sync_file_path(rel, true)?, &data)?;

        let mut wire = Vec::new();
        send(&mut wire, &source, rel.into()).await?;
        let mut wire = wire.as_slice();
        let mut incoming = Incoming::default();
        for offset in [0, MAX_CHUNK_RAW as u64] {
            let Frame::Chunk { rel_path, offset: got, data_b64 } = crate::frame::read_frame(&mut wire).await? else {
                bail!("expected a legacy-format Chunk");
            };
            assert_eq!(got, offset);
            assert_eq!(rel_path, rel);
            incoming.chunk(&receiver, rel_path, got, &data_b64).await?;
        }
        let Frame::ChunkEnd { rel_path, sha256 } = crate::frame::read_frame(&mut wire).await? else {
            bail!("expected a legacy-format ChunkEnd");
        };
        assert_eq!(rel_path, rel);
        assert_eq!(sha256, crate::frame::sha256_hex(&data));
        let received = incoming.finish(&receiver, &rel_path, &sha256).await?;
        assert_eq!(std::fs::read(&received)?, data);
        assert!(wire.is_empty());
        Ok(())
    }

    #[tokio::test]
    async fn chunks_must_be_contiguous_and_bounded_before_disk_write() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::init(dir.path(), "test", Device {
            id: "dev".into(), name: "test".into(), platform: Platform::Unknown,
            connection: ConnectionMode::Local, ping_ms: None, last_seen_timestamp: 0, is_host: true,
        })?;
        let rel = "attachments/a.bin";
        assert!(Incoming::default().chunk(&store, rel.into(), 1, "YQ==").await.is_err());
        assert!(Incoming::default().chunk(&store, rel.into(), u64::MAX, "YQ==").await.is_err());
        assert!(Incoming::default().chunk(&store, rel.into(), drop::MAX_BYTES, "YQ==").await.is_err());
        let mut rx = Incoming::default();
        rx.chunk(&store, rel.into(), 0, "YQ==").await?;
        assert!(rx.chunk(&store, rel.into(), 0, "YQ==").await.is_err());
        assert!(std::fs::read_dir(store.sf_dir().join("attachments"))?.next().is_none());
        let mut rx = Incoming::default();
        rx.chunk(&store, rel.into(), 0, "YQ==").await?;
        assert!(rx.finish(&store, rel, "bad hash").await.is_err());
        assert!(std::fs::read_dir(store.sf_dir().join("attachments"))?.next().is_none());
        Ok(())
    }
}
