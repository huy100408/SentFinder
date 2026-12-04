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
    Permission { id: id.into(), label: label.into(), granted, required, why: why.into() }
}

/// Screen Recording + Accessibility (the two the OS reports directly). Notifications are added
/// by the caller because that needs the Tauri notification plugin.
pub fn system_permissions() -> Vec<Permission> {
    #[cfg(target_os = "macos")]
    {
        vec![
            describe(SCREEN_RECORDING, mac::screen_recording_granted(), true),
            describe(ACCESSIBILITY, mac::accessibility_granted(), true),
        ]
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
        for k in ["id", "label", "granted", "required", "why"] {
            assert!(v.get(k).is_some(), "{k}");
        }
        assert_eq!(v["id"], "screen_recording");
        assert_eq!(v["granted"], false);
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
