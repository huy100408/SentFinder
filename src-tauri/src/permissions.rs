//! OS permissions SentFinder needs (macOS): Screen Recording (live share), Accessibility and
//! Notifications. On other platforms everything is reported as granted and not required.
//!
//! The macOS FFI lives in [`mac`] (CoreGraphics / ApplicationServices / CoreFoundation, linked as
//! frameworks) and compiles only on macOS. Everything else here is platform independent and tested.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Permission {
    /// "screen_recording" | "accessibility" | "notifications"
    pub id: String,
    pub label: String,
    pub granted: bool,
    pub required: bool,
    pub why: String,
    /// Granted in System Settings after SentFinder started; the running process only sees it after
    /// a restart (macOS caches Screen Recording per process).
    #[serde(default)]
    pub needs_restart: bool,
}

pub const SCREEN_RECORDING: &str = "screen_recording";
pub const ACCESSIBILITY: &str = "accessibility";
pub const NOTIFICATIONS: &str = "notifications";

pub fn is_known(id: &str) -> bool {
    matches!(id, SCREEN_RECORDING | ACCESSIBILITY | NOTIFICATIONS)
}

/// The System Settings deep link for a permission (macOS).
pub fn settings_url(id: &str) -> Option<&'static str> {
    match id {
        SCREEN_RECORDING => Some("x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture"),
        ACCESSIBILITY => Some("x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"),
        NOTIFICATIONS => Some("x-apple.systempreferences:com.apple.Notifications-Settings.extension"),
        _ => None,
    }
}

fn describe(id: &str, granted: bool, required: bool) -> Permission {
    let (label, why) = match id {
        SCREEN_RECORDING => ("Screen Recording", "Lets SentFinder share this Mac's screen live with your other devices and agents."),
        ACCESSIBILITY => ("Accessibility", "Lets agents you authorize see and control apps on this Mac."),
        _ => ("Notifications", "Tells you when an agent is woken up, needs an approval, or finishes work."),
    };
    Permission { id: id.into(), label: label.into(), granted, required, why: why.into(), needs_restart: false }
}

/// Command-line flag that turns the app binary into a one-shot permission probe.
pub const PROBE_ARG: &str = "--sf-permission-probe";

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Probe {
    pub screen_recording: bool,
    pub accessibility: bool,
}

/// Entry point for the probe child: prints a fresh answer and returns `true` (the caller exits).
/// A new process reads the current TCC database, so it sees grants made after the app started.
pub fn run_probe_if_requested() -> bool {
    if !std::env::args().skip(1).any(|a| a == PROBE_ARG) {
        return false;
    }
    #[cfg(target_os = "macos")]
    let probe = Probe { screen_recording: mac::screen_recording_granted(), accessibility: mac::accessibility_granted() };
    #[cfg(not(target_os = "macos"))]
    let probe = Probe { screen_recording: true, accessibility: true };
    println!("{}", serde_json::to_string(&probe).unwrap_or_default());
    true
}

/// Parse the probe child's stdout (first JSON line wins).
pub fn parse_probe(stdout: &str) -> Option<Probe> {
    stdout.lines().find_map(|l| serde_json::from_str(l.trim()).ok())
}

/// Run the app binary as a probe with a timeout. `None` if it can't be run or answer in time.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn fresh_probe() -> Option<Probe> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};
    let exe = std::env::current_exe().ok()?;
    let mut child = Command::new(exe).arg(PROBE_ARG).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if start.elapsed() < Duration::from_secs(4) => std::thread::sleep(Duration::from_millis(25)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let mut out = String::new();
    child.stdout.take()?.read_to_string(&mut out).ok()?;
    parse_probe(&out)
}

/// Combine the in-process answer with a fresh probe: a grant only the probe sees means the
/// permission is on but this process needs a restart to use it (Screen Recording). Accessibility
/// takes effect live, so a probe-only grant there needs no restart.
pub fn apply_probe(perms: &mut [Permission], probe: Option<Probe>) {
    let Some(probe) = probe else { return };
    for p in perms.iter_mut().filter(|p| !p.granted) {
        let fresh = match p.id.as_str() {
            SCREEN_RECORDING => probe.screen_recording,
            ACCESSIBILITY => probe.accessibility,
            _ => false,
        };
        if fresh {
            p.granted = true;
            p.needs_restart = p.id == SCREEN_RECORDING;
        }
    }
}

/// Screen Recording + Accessibility (the two the OS reports directly). Notifications are added
/// by the caller because that needs the Tauri notification plugin.
pub fn system_permissions() -> Vec<Permission> {
    #[cfg(target_os = "macos")]
    {
        let mut perms = vec![
            describe(SCREEN_RECORDING, mac::screen_recording_granted(), true),
            describe(ACCESSIBILITY, mac::accessibility_granted(), true),
        ];
        if perms.iter().any(|p| !p.granted) {
            apply_probe(&mut perms, fresh_probe());
        }
        perms
    }
    #[cfg(not(target_os = "macos"))]
    {
        vec![describe(SCREEN_RECORDING, true, false), describe(ACCESSIBILITY, true, false)]
    }
}

/// Notifications row. macOS has no cheap authorization query for the notification plugin's
/// backend, so "granted" there means "we already asked once" (the first notification triggers the
/// system prompt); the user can always revisit it in System Settings.
pub fn notifications_permission(requested_before: bool) -> Permission {
    if cfg!(target_os = "macos") {
        describe(NOTIFICATIONS, requested_before, true)
    } else {
        describe(NOTIFICATIONS, true, false)
    }
}

/// Ask the OS for a permission. Screen Recording / Accessibility show the system prompt (first
/// time only; afterwards the user must use System Settings). Returns whether it is granted now.
/// Notifications are handled by the caller. Non-macOS: always granted.
pub fn request_system_permission(id: &str) -> bool {
    #[cfg(target_os = "macos")]
    {
        match id {
            SCREEN_RECORDING => mac::request_screen_recording(),
            ACCESSIBILITY => mac::request_accessibility(),
            _ => false,
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = id;
        true
    }
}

/// Open the System Settings pane for a permission. Only meaningful on macOS.
pub fn open_settings(id: &str) -> Result<(), String> {
    let url = settings_url(id).ok_or_else(|| format!("unknown permission {id}"))?;
    if !cfg!(target_os = "macos") {
        return Err("System permissions are only managed on macOS".into());
    }
    std::process::Command::new("open").arg(url).status().map_err(|e| e.to_string()).and_then(|s| {
        if s.success() { Ok(()) } else { Err(format!("`open` exited with {s}")) }
    })
}

/// Persisted bits (`permissions.json` in the app data dir).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct PermState {
    #[serde(default)]
    pub notifications_requested: bool,
}

pub fn state_path(data_dir: &Path) -> PathBuf {
    data_dir.join("permissions.json")
}

pub fn load_state(data_dir: &Path) -> PermState {
    std::fs::read(state_path(data_dir)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn save_state(data_dir: &Path, s: &PermState) -> anyhow::Result<()> {
    sentfinder_core::atomic_write(&state_path(data_dir), &serde_json::to_vec_pretty(s)?)
}

#[cfg(target_os = "macos")]
mod mac {
    //! Minimal FFI. Signatures (from the SDK headers):
    //! `bool CGPreflightScreenCaptureAccess(void)`, `bool CGRequestScreenCaptureAccess(void)`,
    //! `Boolean AXIsProcessTrusted(void)`, `Boolean AXIsProcessTrustedWithOptions(CFDictionaryRef)`.
    use std::ffi::c_void;

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGPreflightScreenCaptureAccess() -> bool;
        fn CGRequestScreenCaptureAccess() -> bool;
    }

    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        fn AXIsProcessTrusted() -> u8;
        fn AXIsProcessTrustedWithOptions(options: *const c_void) -> u8;
        static kAXTrustedCheckOptionPrompt: *const c_void;
    }

    #[repr(C)]
    struct CallBacks {
        _opaque: [u8; 0],
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFBooleanTrue: *const c_void;
        static kCFTypeDictionaryKeyCallBacks: CallBacks;
        static kCFTypeDictionaryValueCallBacks: CallBacks;
        fn CFDictionaryCreate(
            allocator: *const c_void,
            keys: *const *const c_void,
            values: *const *const c_void,
            num_values: isize,
            key_callbacks: *const CallBacks,
            value_callbacks: *const CallBacks,
        ) -> *const c_void;
        fn CFRelease(cf: *const c_void);
    }

    pub fn screen_recording_granted() -> bool {
        // SAFETY: no arguments, no side effects.
        unsafe { CGPreflightScreenCaptureAccess() }
    }

    /// Shows the system prompt the first time; returns the current state.
    pub fn request_screen_recording() -> bool {
        // SAFETY: no arguments.
        unsafe { CGRequestScreenCaptureAccess() }
    }

    pub fn accessibility_granted() -> bool {
        // SAFETY: no arguments, no side effects.
        unsafe { AXIsProcessTrusted() != 0 }
    }

    /// Shows the "grant access" prompt (which can open System Settings); returns the current state.
    pub fn request_accessibility() -> bool {
        // SAFETY: builds {kAXTrustedCheckOptionPrompt: kCFBooleanTrue} with the standard CFType
        // callbacks, passes it to the AX call, then releases it. All pointers are valid
        // framework-owned constants or the dictionary we own.
        unsafe {
            let keys = [kAXTrustedCheckOptionPrompt];
            let values = [kCFBooleanTrue];
            let dict = CFDictionaryCreate(
                std::ptr::null(),
                keys.as_ptr(),
                values.as_ptr(),
                1,
                &kCFTypeDictionaryKeyCallBacks,
                &kCFTypeDictionaryValueCallBacks,
            );
            if dict.is_null() {
                return AXIsProcessTrusted() != 0;
            }
            let trusted = AXIsProcessTrustedWithOptions(dict) != 0;
            CFRelease(dict);
            trusted
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deep_links_match_the_contract() {
        assert_eq!(
            settings_url("screen_recording"),
            Some("x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture")
        );
        assert_eq!(
            settings_url("accessibility"),
            Some("x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility")
        );
        assert_eq!(
            settings_url("notifications"),
            Some("x-apple.systempreferences:com.apple.Notifications-Settings.extension")
        );
        assert_eq!(settings_url("camera"), None);
        assert!(is_known("accessibility") && !is_known("camera"));
        assert!(open_settings("camera").is_err());
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn other_platforms_report_everything_granted_and_not_required() {
        let mut all = system_permissions();
        all.push(notifications_permission(false));
        assert_eq!(all.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["screen_recording", "accessibility", "notifications"]);
        assert!(all.iter().all(|p| p.granted && !p.required));
        assert!(request_system_permission("screen_recording"));
        assert!(open_settings("screen_recording").is_err());
    }

    #[test]
    fn permission_json_shape() {
        let p = describe(SCREEN_RECORDING, false, true);
        let v = serde_json::to_value(&p).unwrap();
        for k in ["id", "label", "granted", "required", "why", "needs_restart"] {
            assert!(v.get(k).is_some(), "{k}");
        }
        assert_eq!(v["id"], "screen_recording");
        assert_eq!(v["granted"], false);
    }

    #[test]
    fn probe_grant_marks_screen_recording_for_restart() {
        let mut perms = vec![describe(SCREEN_RECORDING, false, true), describe(ACCESSIBILITY, false, true), describe(NOTIFICATIONS, false, true)];
        apply_probe(&mut perms, parse_probe("noise\n{\"screen_recording\":true,\"accessibility\":true}\n"));
        assert!(perms[0].granted && perms[0].needs_restart);
        assert!(perms[1].granted && !perms[1].needs_restart);
        assert!(!perms[2].granted, "notifications are not probed");
        let mut untouched = vec![describe(SCREEN_RECORDING, false, true)];
        apply_probe(&mut untouched, None);
        assert!(!untouched[0].granted && !untouched[0].needs_restart);
        let mut denied = vec![describe(SCREEN_RECORDING, false, true)];
        apply_probe(&mut denied, parse_probe(r#"{"screen_recording":false,"accessibility":false}"#));
        assert!(!denied[0].granted);
    }

    #[test]
    fn notification_request_is_remembered() {
        let d = tempfile::tempdir().unwrap();
        assert!(!load_state(d.path()).notifications_requested);
        save_state(d.path(), &PermState { notifications_requested: true }).unwrap();
        assert!(load_state(d.path()).notifications_requested);
        if cfg!(target_os = "macos") {
            assert!(!notifications_permission(false).granted && notifications_permission(true).granted);
        }
    }
}
