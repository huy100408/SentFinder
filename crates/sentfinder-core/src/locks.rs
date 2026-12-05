//! Single-runner locks for `.sentfinder/local/`: `serve.lock` and `autopilot-<agent>.lock`.
//!
//! A lock is a small JSON file `{pid, owner, started_ms}` created with `create_new`, so two
//! starters can never both win. A lock whose pid is no longer alive is stale and gets taken over.
//! The guard removes the file on drop. (PID reuse after a crash can in theory keep a stale lock
//! looking alive; deleting the file or `take_over` resolves that.)

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::util::now_ms;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LockOwner {
    App,
    Cli,
}

impl LockOwner {
    pub fn label(self) -> &'static str {
        match self {
            LockOwner::App => "the SentFinder app",
            LockOwner::Cli => "the sentfinder CLI",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LockInfo {
    pub pid: u32,
    pub owner: LockOwner,
    pub started_ms: i64,
}

/// Returned (inside an `anyhow::Error`, downcast with `downcast_ref::<LockHeld>()`) when another
/// live process holds the lock.
#[derive(Debug, Clone)]
pub struct LockHeld {
    pub path: PathBuf,
    pub info: LockInfo,
}

impl std::fmt::Display for LockHeld {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let what = match self.path.file_name().and_then(|n| n.to_str()) {
            Some("serve.lock") => "sync for this workspace".to_string(),
            Some(n) if n.starts_with("autopilot-") => {
                format!("autopilot for @{}", n.trim_start_matches("autopilot-").trim_end_matches(".lock"))
            }
            _ => "this".to_string(),
        };
        write!(f, "{what} is already running in {} (pid {})", self.info.owner.label(), self.info.pid)
    }
}

impl std::error::Error for LockHeld {}

/// Holds a lock file; removes it when dropped (only if it still names this process).
#[derive(Debug)]
pub struct LockGuard {
    path: PathBuf,
    info: LockInfo,
}

impl LockGuard {
    pub fn info(&self) -> &LockInfo {
        &self.info
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for LockGuard {
    fn drop(&mut self) {
        if read_lock(&self.path).as_ref() == Some(&self.info) {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

pub fn serve_lock_path(root: &Path) -> PathBuf {
    root.join(".sentfinder").join("local").join("serve.lock")
}

pub fn autopilot_lock_path(root: &Path, agent: &str) -> PathBuf {
    let a = agent.trim().trim_start_matches('@').to_ascii_lowercase();
    root.join(".sentfinder").join("local").join(format!("autopilot-{a}.lock"))
}

/// The lock file's content, if present and valid (regardless of whether the pid is alive).
pub fn read_lock(path: &Path) -> Option<LockInfo> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// The lock holder if its process is alive.
pub fn live_holder(path: &Path) -> Option<LockInfo> {
    read_lock(path).filter(|i| pid_alive(i.pid))
}

/// Take the lock for this process. Fails with [`LockHeld`] when a live process has it.
pub fn try_acquire(path: &Path, owner: LockOwner) -> Result<LockGuard> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let info = LockInfo { pid: std::process::id(), owner, started_ms: now_ms() };
    let bytes = serde_json::to_vec(&info)?;
    for _ in 0..4 {
        match std::fs::OpenOptions::new().write(true).create_new(true).open(path) {
            Ok(mut f) => {
                f.write_all(&bytes).and_then(|_| f.sync_all()).with_context(|| format!("write {}", path.display()))?;
                return Ok(LockGuard { path: path.to_path_buf(), info });
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                match read_lock_settled(path) {
                    Some(held) if pid_alive(held.pid) => {
                        bail!(LockHeld { path: path.to_path_buf(), info: held });
                    }
                    // Stale (dead pid) or garbage: remove and retry the exclusive create.
                    _ => {
                        let _ = std::fs::remove_file(path);
                    }
                }
            }
            Err(e) => return Err(e).with_context(|| format!("create {}", path.display())),
        }
    }
    bail!("could not take {} (contended)", path.display())
}

/// Another process may have just created the file and not written it yet: give it a moment.
fn read_lock_settled(path: &Path) -> Option<LockInfo> {
    for _ in 0..10 {
        if let Some(i) = read_lock(path) {
            return Some(i);
        }
        if !path.exists() {
            return None;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    None
}

/// Is a process with this pid running?
pub fn pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    pid_alive_impl(pid)
}

#[cfg(windows)]
fn pid_alive_impl(pid: u32) -> bool {
    use std::ffi::c_void;
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const STILL_ACTIVE: u32 = 259;
    const ERROR_ACCESS_DENIED: i32 = 5;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
        fn GetExitCodeProcess(handle: *mut c_void, code: *mut u32) -> i32;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }
    // SAFETY: plain Win32 calls with a handle we opened and close; `code` is a valid out pointer.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            // Access denied means it exists but belongs to someone else.
            return std::io::Error::last_os_error().raw_os_error() == Some(ERROR_ACCESS_DENIED);
        }
        let mut code = 0u32;
        let ok = GetExitCodeProcess(h, &mut code);
        CloseHandle(h);
        ok != 0 && code == STILL_ACTIVE
    }
}

// The iOS application's workspace folders are private to its own process.
#[cfg(target_os = "ios")]
fn pid_alive_impl(pid: u32) -> bool {
    pid == std::process::id()
}

#[cfg(all(unix, not(target_os = "ios")))]
fn pid_alive_impl(pid: u32) -> bool {
    unsafe extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    const EPERM: i32 = 1;
    let Ok(pid) = i32::try_from(pid) else { return false };
    // SAFETY: signal 0 only checks that the process exists.
    let r = unsafe { kill(pid, 0) };
    (r == 0 || std::io::Error::last_os_error().raw_os_error() == Some(EPERM)) && !(cfg!(target_os = "linux") && is_zombie(pid as u32))
}

/// An exited process whose parent has not reaped it yet still answers `kill(pid, 0)`; it is gone
/// for every practical purpose. Linux: `/proc/<pid>/stat` state `Z`; elsewhere `ps -o stat=`.
#[cfg(all(unix, not(target_os = "ios")))]
fn is_zombie(pid: u32) -> bool {
    if let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        // "pid (comm) S ..." — comm may contain spaces/parens, so take the field after the last ')'.
        return stat.rsplit_once(')').and_then(|(_, rest)| rest.split_whitespace().next()) == Some("Z");
    }
    std::process::Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .ok()
        .is_some_and(|o| String::from_utf8_lossy(&o.stdout).trim_start().starts_with('Z'))
}

#[cfg(not(any(unix, windows)))]
fn pid_alive_impl(_pid: u32) -> bool {
    false
}

/// Ask a process to stop (Windows: `taskkill /T /F`, i.e. the whole tree; Unix: SIGTERM).
pub fn terminate_pid(pid: u32) -> Result<()> {
    if pid == std::process::id() {
        bail!("refusing to terminate the current process");
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let out = std::process::Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .output()
            .context("run taskkill")?;
        if !out.status.success() && pid_alive(pid) {
            bail!("taskkill failed: {}", String::from_utf8_lossy(&out.stderr).trim());
        }
        Ok(())
    }
    #[cfg(all(unix, not(target_os = "ios")))]
    {
        unsafe extern "C" {
            fn kill(pid: i32, sig: i32) -> i32;
        }
        const SIGTERM: i32 = 15;
        let p = i32::try_from(pid).context("pid out of range")?;
        // SAFETY: sending a signal to another process; no memory is touched.
        if unsafe { kill(p, SIGTERM) } != 0 && pid_alive(pid) {
            bail!("could not signal pid {pid}: {}", std::io::Error::last_os_error());
        }
        Ok(())
    }
    #[cfg(any(target_os = "ios", not(any(unix, windows))))]
    {
        bail!("terminating processes is not supported on this platform")
    }
}

/// Wait (polling) until `pid` is gone. Returns whether it is.
pub fn wait_dead(pid: u32, timeout: Duration) -> bool {
    let start = Instant::now();
    while pid_alive(pid) {
        #[cfg(all(unix, not(target_os = "ios")))]
        if is_zombie(pid) {
            return true;
        }
        if start.elapsed() >= timeout {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    true
}

/// Stop the process holding `path` (if any live one other than us) and clear the lock file.
/// Returns the terminated holder.
pub fn take_over(path: &Path, timeout: Duration) -> Result<Option<LockInfo>> {
    let Some(held) = live_holder(path) else {
        let _ = std::fs::remove_file(path);
        return Ok(None);
    };
    terminate_pid(held.pid)?;
    if !wait_dead(held.pid, timeout) {
        bail!("pid {} did not exit within {}s", held.pid, timeout.as_secs());
    }
    let _ = std::fs::remove_file(path);
    Ok(Some(held))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lock_in(d: &tempfile::TempDir) -> PathBuf {
        d.path().join("local").join("serve.lock")
    }

    #[test]
    fn acquire_release_and_exclusion() {
        let d = tempfile::tempdir().unwrap();
        let p = lock_in(&d);
        let g = try_acquire(&p, LockOwner::App).unwrap();
        assert_eq!(read_lock(&p).unwrap().pid, std::process::id());
        assert_eq!(g.info().owner, LockOwner::App);
        let err = try_acquire(&p, LockOwner::Cli).unwrap_err();
        let held = err.downcast_ref::<LockHeld>().expect("LockHeld");
        assert_eq!(held.info.owner, LockOwner::App);
        assert!(err.to_string().contains("already running in the SentFinder app"), "{err}");
        drop(g);
        assert!(!p.exists());
        drop(try_acquire(&p, LockOwner::Cli).unwrap());
    }

    #[test]
    fn stale_lock_is_taken_over() {
        let d = tempfile::tempdir().unwrap();
        let p = lock_in(&d);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        // A child that has exited gives a pid that is certainly dead.
        let mut child = std::process::Command::new(std::env::current_exe().unwrap()).arg("--list").stdout(std::process::Stdio::null()).spawn().unwrap();
        let dead = child.id();
        child.wait().unwrap();
        assert!(!pid_alive(dead));
        std::fs::write(&p, serde_json::to_vec(&LockInfo { pid: dead, owner: LockOwner::Cli, started_ms: 1 }).unwrap()).unwrap();
        assert!(live_holder(&p).is_none());
        let g = try_acquire(&p, LockOwner::App).unwrap();
        assert_eq!(g.info().owner, LockOwner::App);
        assert_eq!(read_lock(&p).unwrap().pid, std::process::id());
    }

    #[test]
    fn garbage_lock_is_replaced() {
        let d = tempfile::tempdir().unwrap();
        let p = lock_in(&d);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, b"not json").unwrap();
        drop(try_acquire(&p, LockOwner::App).unwrap());
    }

    #[test]
    fn live_foreign_pid_blocks_and_take_over_terminates_it() {
        let d = tempfile::tempdir().unwrap();
        let p = lock_in(&d);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        let mut child = long_sleeper();
        let pid = child.id();
        assert!(pid_alive(pid));
        std::fs::write(&p, serde_json::to_vec(&LockInfo { pid, owner: LockOwner::Cli, started_ms: now_ms() }).unwrap()).unwrap();
        let err = try_acquire(&p, LockOwner::App).unwrap_err();
        assert_eq!(err.downcast_ref::<LockHeld>().unwrap().info.pid, pid);
        let killed = take_over(&p, Duration::from_secs(10)).unwrap().unwrap();
        assert_eq!(killed.pid, pid);
        let _ = child.wait();
        assert!(!pid_alive(pid));
        assert!(!p.exists());
        drop(try_acquire(&p, LockOwner::App).unwrap());
    }

    #[test]
    fn refuses_to_terminate_self() {
        assert!(terminate_pid(std::process::id()).is_err());
        assert!(!pid_alive(0));
    }

    fn long_sleeper() -> std::process::Child {
        #[cfg(windows)]
        let c = std::process::Command::new("ping").args(["-n", "60", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn();
        #[cfg(not(windows))]
        let c = std::process::Command::new("sleep").arg("60").spawn();
        c.unwrap()
    }
}
