//! Library half of the `sentfinder` CLI: the MCP server and shared helpers, so the Tauri app
//! and integration tests can reuse them.

pub mod away_hook;
#[cfg(not(any(target_os = "ios", target_os = "android")))]
pub mod autopilot;
#[cfg(not(any(target_os = "ios", target_os = "android")))]
pub mod checkpoint;
pub mod control;
#[cfg(not(any(target_os = "ios", target_os = "android")))]
pub mod mcp;
#[cfg(not(any(target_os = "ios", target_os = "android")))]
pub mod scheduler;
#[cfg(not(any(target_os = "ios", target_os = "android")))]
pub mod sse;
#[cfg(not(any(target_os = "ios", target_os = "android")))]
pub mod stats;
#[cfg(not(any(target_os = "ios", target_os = "android")))]
pub mod stream;

use anyhow::Result;
use sentfinder_core::Platform;
use std::path::Path;

/// Platform of the machine this binary runs on.
pub fn this_platform() -> Platform {
    if cfg!(target_os = "macos") {
        Platform::Macos
    } else if cfg!(target_os = "windows") {
        Platform::Windows
    } else if cfg!(target_os = "ios") {
        Platform::Ios
    } else if cfg!(target_os = "linux") {
        Platform::Linux
    } else {
        Platform::Unknown
    }
}

/// Human-friendly device name (hostname).
#[cfg(not(any(target_os = "ios", target_os = "android")))]
pub fn device_name() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            // macOS: the friendly name ("Brian's MacBook Air"); HOSTNAME isn't exported there.
            let try_cmd = |prog: &str, args: &[&str]| {
                std::process::Command::new(prog)
                    .args(args)
                    .output()
                    .ok()
                    .filter(|o| o.status.success())
                    .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                    .filter(|s| !s.is_empty())
            };
            if cfg!(target_os = "macos") {
                try_cmd("scutil", &["--get", "ComputerName"])
            } else {
                None
            }
            .or_else(|| try_cmd("hostname", &[]))
        })
        .or_else(|| {
            std::fs::read_to_string("/etc/hostname")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_else(|| format!("{:?} device", this_platform()))
}

/// The stable device id for a workspace folder (iroh EndpointId derived from the local key).
pub fn device_id(root: &Path) -> Result<String> {
    sentfinder_net::local_device_id(root)
}
