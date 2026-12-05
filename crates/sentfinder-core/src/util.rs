use anyhow::{anyhow, Result};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    hex::encode(h.finalize())
}

pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = {
        let mut t = path.as_os_str().to_os_string();
        t.push(".tmp");
        PathBuf::from(t)
    };
    {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    if path.exists() {
        let _ = fs::remove_file(path);
    }
    fs::rename(&tmp, path)?;
    Ok(())
}

/// Validate a relative path (using `/`) against `.sentfinder/`.
/// Rejects `..`, absolute paths, empty, and `local/` (and anything under it).
pub fn validate_rel_path(rel: &str) -> Result<String> {
    if rel.is_empty() {
        return Err(anyhow!("empty path"));
    }
    if rel.contains('\\') {
        return Err(anyhow!("path must use / separators"));
    }
    if rel.split('/').any(|part| !portable_component(part)) {
        return Err(anyhow!("invalid synced path component"));
    }
    let p = Path::new(rel);
    if p.is_absolute() {
        return Err(anyhow!("absolute paths are not allowed"));
    }
    if rel.starts_with('/') {
        return Err(anyhow!("absolute paths are not allowed"));
    }
    let mut parts: Vec<&str> = Vec::new();
    for c in p.components() {
        match c {
            Component::Normal(s) => {
                let s = s.to_str().ok_or_else(|| anyhow!("non-utf8 path"))?;
                parts.push(s);
            }
            Component::CurDir => {}
            Component::ParentDir => return Err(anyhow!("path traversal is not allowed")),
            Component::Prefix(_) | Component::RootDir => {
                return Err(anyhow!("absolute paths are not allowed"));
            }
        }
    }
    if parts.is_empty() {
        return Err(anyhow!("empty path"));
    }
    if parts[0].eq_ignore_ascii_case("local") {
        return Err(anyhow!("local/ is not a synced path"));
    }
    Ok(parts.join("/"))
}

pub fn is_synced_path(rel: &str) -> bool {
    match validate_rel_path(rel) {
        Ok(p) => !p.eq_ignore_ascii_case("feed.jsonl") && !p.to_ascii_lowercase().ends_with(".tmp"),
        Err(_) => false,
    }
}

/// Reject Windows aliases, alternate data streams and device names on every OS.
pub(crate) fn portable_component(part: &str) -> bool {
    if part.is_empty() || part.ends_with(['.', ' ']) || part.chars().any(|c| {
        c.is_control() || matches!(c, '/' | '\\' | ':' | '<' | '>' | '"' | '|' | '?' | '*')
    }) {
        return false;
    }
    let stem = part.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    !matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        && !["COM", "LPT"].iter().any(|p| stem.strip_prefix(p).is_some_and(|n| {
            matches!(n, "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³")
        }))
}

pub(crate) fn is_link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 { return true; } // includes junctions
    }
    meta.file_type().is_symlink()
}

/// Traverse descendants of a locally controlled directory without following links or junctions.
pub(crate) fn checked_parent(root: &Path, rel: &str, create: bool) -> Result<PathBuf> {
    let meta = fs::symlink_metadata(root)?;
    if !meta.is_dir() || is_link(&meta) { return Err(anyhow!("unsafe root directory")); }
    let mut path = root.to_path_buf();
    let mut parts = rel.split('/').peekable();
    while let Some(part) = parts.next() {
        if !portable_component(part) { return Err(anyhow!("invalid path component")); }
        path.push(part);
        let leaf = parts.peek().is_none();
        match fs::symlink_metadata(&path) {
            Ok(m) if !is_link(&m) && if leaf { m.is_file() } else { m.is_dir() } => {}
            Ok(_) => return Err(anyhow!("unsafe file or directory: {}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && leaf => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && create => {
                match fs::create_dir(&path) {
                    Ok(()) => {},
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {},
                    Err(e) => return Err(e.into()),
                }
                let m = fs::symlink_metadata(&path)?;
                if !m.is_dir() || is_link(&m) { return Err(anyhow!("unsafe directory")); }
            }
            Err(e) => return Err(e.into()),
        }
    }
    Ok(path)
}

pub fn normalize_joined(root: &Path, p: &str) -> PathBuf {
    let path = Path::new(p);
    let joined = if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    };
    let mut out = PathBuf::new();
    for c in joined.components() {
        match c {
            Component::Prefix(_) | Component::RootDir => out.push(c.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                let _ = out.pop();
            }
            Component::Normal(s) => out.push(s),
        }
    }
    out
}

pub fn is_image_ext(ext: &str) -> bool {
    matches!(
        ext.trim_start_matches('.').to_ascii_lowercase().as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "gif"
    )
}

pub fn attachment_ext_ok(ext: &str) -> bool {
    is_image_ext(ext) || ext.trim_start_matches('.').eq_ignore_ascii_case("txt")
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn sha256_known() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn atomic_write_roundtrip() {
        let d = tempdir().unwrap();
        let p = d.path().join("a.json");
        atomic_write(&p, b"{\"ok\":true}").unwrap();
        assert_eq!(fs::read(&p).unwrap(), b"{\"ok\":true}");
        atomic_write(&p, b"two").unwrap();
        assert_eq!(fs::read(&p).unwrap(), b"two");
    }

    #[test]
    fn rel_path_rejects_traversal() {
        assert!(validate_rel_path("../etc/passwd").is_err());
        assert!(validate_rel_path("tasks/../../x").is_err());
        assert!(validate_rel_path("local/device.key").is_err());
        assert!(validate_rel_path("/abs").is_err());
        assert!(validate_rel_path("tasks/t-1.json").is_ok());
        assert!(!is_synced_path("feed.jsonl"));
        assert!(is_synced_path("workspace.json"));
        assert!(!is_synced_path("local/x"));
    }

    #[test]
    fn now_ms_positive() {
        assert!(now_ms() > 1_700_000_000_000);
    }
}
