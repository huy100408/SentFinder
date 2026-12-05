//! Approval notifications with one-click Approve / Deny.
//!
//! * **Windows** — a real WinRT toast (`tauri-winrt-notification`) with **Approve** and **Deny** buttons.
//!   The activation callback runs in-process and calls the same [`Manager::decide_approval`] the
//!   in-app buttons use. Clicking the toast body opens the approval dialog. The toast uses the
//!   AppUserModelID the NSIS installer registers (`dev.sentfinder.app`).
//! * **macOS** — an actual body click opens the approval dialog in bundled builds. True action
//!   buttons would need a signed app and `UNNotificationCategory`.
//! * **Linux and unsupported delivery paths** — informational notices. Ordinary focus changes
//!   never stand in for clicks.
//!
//! The setting "Approve from notifications" (default on) turns the Windows buttons off; the
//! notification is then informational and clicking it only opens the dialog.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sentfinder_core::activity::clean_text;
use sentfinder_core::{ApprovalRequest, ApprovalStatus};
use tauri::{AppHandle, Emitter, Manager as _};

use crate::runtime::Manager;

/// The id the NSIS installer registers; also `identifier` in `tauri.conf.json`.
pub const APP_ID: &str = "dev.sentfinder.app";
/// Event the webview listens to: `{ workspace_id, approval_id }`.
pub const OPEN_EVENT: &str = "sf://open-approval";
const SETTINGS_FILE: &str = "notify-settings.json";


// ───────────────────────────── settings ─────────────────────────────

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NotifySettings {
    /// Show Approve / Deny buttons on approval notifications (Windows).
    #[serde(default = "yes")]
    pub approve_from_notifications: bool,
}

impl Default for NotifySettings {
    fn default() -> Self {
        NotifySettings { approve_from_notifications: true }
    }
}

pub fn load_settings(data_dir: &Path) -> NotifySettings {
    match std::fs::read(data_dir.join(SETTINGS_FILE)) {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or(NotifySettings { approve_from_notifications: false }),
        Err(e) => NotifySettings { approve_from_notifications: e.kind() == std::io::ErrorKind::NotFound },
    }
}

pub fn save_settings(data_dir: &Path, s: &NotifySettings) -> anyhow::Result<()> {
    sentfinder_core::atomic_write(&data_dir.join(SETTINGS_FILE), &serde_json::to_vec_pretty(s)?)
}

/// What the settings UI needs: the toggle plus whether this build shows notifications natively
/// (desktop) or leaves them to the webview (iOS).
#[derive(Debug, Clone, Serialize)]
pub struct NotifySettingsView {
    pub approve_from_notifications: bool,
    pub native: bool,
    /// True when the notification itself can carry Approve / Deny buttons.
    pub buttons: bool,
    pub platform: &'static str,
}

fn view(s: &NotifySettings) -> NotifySettingsView {
    NotifySettingsView {
        approve_from_notifications: s.approve_from_notifications,
        native: cfg!(desktop),
        buttons: cfg!(windows),
        platform: if cfg!(windows) {
            "windows"
        } else if cfg!(target_os = "macos") {
            "macos"
        } else if cfg!(target_os = "ios") {
            "ios"
        } else {
            "linux"
        },
    }
}

#[tauri::command]
pub fn get_notify_settings(app: AppHandle) -> Result<NotifySettingsView, String> {
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    Ok(view(&load_settings(&dir)))
}

#[tauri::command]
pub fn set_notify_settings(app: AppHandle, approve_from_notifications: bool) -> Result<NotifySettingsView, String> {
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let s = NotifySettings { approve_from_notifications };
    save_settings(&dir, &s).map_err(|e| format!("{e:#}"))?;
    Ok(view(&s))
}

// ───────────────────────────── actions ─────────────────────────────

/// What a notification click asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Approve { workspace_id: String, approval_id: String },
    Deny { workspace_id: String, approval_id: String },
    Open { workspace_id: String, approval_id: String },
}

const ARG_PREFIX: &str = "sf-approval";

fn esc(s: &str) -> String {
    s.replace('%', "%25").replace('|', "%7C")
}

fn unesc(s: &str) -> String {
    s.replace("%7C", "|").replace("%25", "%")
}

impl Action {
    /// The string a toast button carries; `decode` is its inverse.
    pub fn encode(&self) -> String {
        let (verb, w, a) = match self {
            Action::Approve { workspace_id, approval_id } => ("approve", workspace_id, approval_id),
            Action::Deny { workspace_id, approval_id } => ("deny", workspace_id, approval_id),
            Action::Open { workspace_id, approval_id } => ("open", workspace_id, approval_id),
        };
        format!("{ARG_PREFIX}|{verb}|{}|{}", esc(w), esc(a))
    }

    pub fn decode(arg: &str) -> Option<Action> {
        let mut p = arg.split('|');
        if p.next()? != ARG_PREFIX {
            return None;
        }
        let verb = p.next()?;
        let (workspace_id, approval_id) = (unesc(p.next()?), unesc(p.next()?));
        if p.next().is_some() || workspace_id.is_empty() || approval_id.is_empty() {
            return None;
        }
        match verb {
            "approve" => Some(Action::Approve { workspace_id, approval_id }),
            "deny" => Some(Action::Deny { workspace_id, approval_id }),
            "open" => Some(Action::Open { workspace_id, approval_id }),
            _ => None,
        }
    }

    pub fn ids(&self) -> (&str, &str) {
        match self {
            Action::Approve { workspace_id, approval_id }
            | Action::Deny { workspace_id, approval_id }
            | Action::Open { workspace_id, approval_id } => (workspace_id, approval_id),
        }
    }
}

/// What happened after an action ran.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Approved or denied through `decide_approval`; carries the final status word.
    Decided(&'static str),
    /// The caller should bring the app forward and open the approval dialog.
    OpenDialog,
    /// A stale or duplicate activation must not write another decision.
    Unchanged,
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

async fn current_request(m: &Manager, workspace: &str, id: &str) -> Result<ApprovalRequest, String> {
    if !valid_id(workspace) || !valid_id(id) { return Err("Invalid workspace or approval ID.".into()); }
    let store = m.store_of(workspace).await.map_err(crate::err)?;
    if store.workspace().map_err(crate::err)?.id != workspace { return Err("Workspace identity changed.".into()); }
    let approval = store.get_approval(id).map_err(crate::err)?;
    if approval.id != id { return Err("Approval identity changed.".into()); }
    Ok(approval)
}

fn is_pending(a: &ApprovalRequest) -> bool {
    a.status == ApprovalStatus::Pending && a.expires_at > sentfinder_core::now_ms()
}

/// Run an action against the same `decide_approval` the in-app buttons use.
async fn apply_action(m: &Manager, data_dir: &Path, action: &Action, shown: &ApprovalRequest) -> Result<Outcome, String> {
    let (workspace, id) = action.ids();
    let current = current_request(m, workspace, id).await?;
    if !is_pending(&current) { return Ok(Outcome::Unchanged); }
    if &current != shown { return Err("Approval changed since the notification was shown.".into()); }
    if matches!(action, Action::Open { .. }) || !load_settings(data_dir).approve_from_notifications {
        return Ok(Outcome::OpenDialog);
    }
    let approve = matches!(action, Action::Approve { .. });
    match m.decide_approval(workspace, id, approve).await {
        Ok(_) => Ok(Outcome::Decided(if approve { "approved" } else { "denied" })),
        Err(e) if e.to_string().contains("is not pending") => Ok(Outcome::Unchanged),
        Err(e) => Err(crate::err(e)),
    }
}

// ───────────────────────────── toast content ─────────────────────────────

/// Everything needed to show a notification, independent of the platform.
#[derive(Debug, Clone, PartialEq)]
pub struct ToastSpec {
    pub title: String,
    pub body: String,
    /// `(label, argument)` — empty when the buttons are off.
    pub buttons: Vec<(String, String)>,
}

/// Redacted, short text: notifications show on lock screens.
pub fn approval_spec(workspace_id: &str, a: &ApprovalRequest, buttons: bool) -> ToastSpec {
    let who = a.requested_by.trim_start_matches('@');
    let title = if who.is_empty() { "Approval needed".to_string() } else { format!("Approval needed — @{}", clean_text(who, 40, false)) };
    let mut body = clean_text(&a.action.description, 140, false);
    if body.is_empty() {
        body = "An agent is waiting for your decision.".into();
    }
    body.push_str("\nReview full details in SentFinder.");
    let mk = |label: &str, make: fn(String, String) -> Action| {
        (label.to_string(), make(workspace_id.to_string(), a.id.clone()).encode())
    };
    let buttons = if buttons {
        vec![
            mk("Approve", |workspace_id, approval_id| Action::Approve { workspace_id, approval_id }),
            mk("Deny", |workspace_id, approval_id| Action::Deny { workspace_id, approval_id }),
        ]
    } else {
        vec![]
    };
    ToastSpec { title, body, buttons }
}


// ───────────────────────────── Windows toast ─────────────────────────────

#[cfg(windows)]
pub mod win {
    use super::ToastSpec;
    use tauri_winrt_notification::{Scenario, Toast};

    /// Registers `app_id` (HKCU, no admin) so toasts from an app that was not installed through the
    /// installer still show with the right name. Idempotent; failures are only logged.
    pub fn ensure_registered(app_id: &str, display_name: &str) {
        use std::os::windows::process::CommandExt;
        let key = format!("HKCU\\Software\\Classes\\AppUserModelId\\{app_id}");
        let out = std::process::Command::new("reg")
            .args(["add", &key, "/v", "DisplayName", "/d", display_name, "/f"])
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .output();
        match out {
            Ok(o) if o.status.success() => {}
            Ok(o) => tracing::warn!("could not register toast id {app_id}: {}", String::from_utf8_lossy(&o.stderr).trim()),
            Err(e) => tracing::warn!("could not register toast id {app_id}: {e}"),
        }
    }


    /// Show `spec`; `on_activated` gets the pressed button's argument, or `None` for a click on the body.
    pub fn show<F>(app_id: &str, spec: &ToastSpec, on_activated: F) -> Result<(), String>
    where
        F: Fn(Option<String>) + Send + 'static,
    {
        let mut toast = Toast::new(app_id).title(&spec.title).text1(&spec.body);
        for (label, arg) in &spec.buttons {
            toast = toast.add_button(label, arg);
        }
        if !spec.buttons.is_empty() {
            // Stays on screen until answered instead of vanishing after a few seconds.
            toast = toast.scenario(Scenario::Reminder);
        }
        toast.on_activated(move |arg| {
            on_activated(arg);
            Ok(())
        })
        .show()
        .map_err(|e| e.to_string())
    }
}

// ───────────────────────────── notifier ─────────────────────────────

/// Shows approval notifications and routes their clicks. Created once in `setup`.
pub struct Notifier {
    app: AppHandle,
    data_dir: PathBuf,
    shown: Mutex<std::collections::HashMap<(String, String), i64>>,
    #[cfg(target_os = "macos")]
    click_slots: Arc<tokio::sync::Semaphore>,
}

impl Notifier {
    pub fn new(app: AppHandle, data_dir: PathBuf) -> Arc<Notifier> {
        Arc::new(Notifier {
            app, data_dir, shown: Mutex::default(),
            #[cfg(target_os = "macos")]
            click_slots: Arc::new(tokio::sync::Semaphore::new(4)),
        })
    }

    /// Hook for every `Manager` event; only `sf://approval` does anything.
    pub fn on_event(self: &Arc<Self>, name: &str, payload: &Value) {
        if !cfg!(desktop) || name != "sf://approval" {
            return;
        }
        let Some(workspace_id) = payload.get("workspace_id").and_then(Value::as_str).map(str::to_owned) else { return };
        let Some(approval) = payload.get("approval").and_then(|a| serde_json::from_value::<ApprovalRequest>(a.clone()).ok()) else { return };
        if !is_pending(&approval) { return; }
        let this = self.clone();
        tauri::async_runtime::spawn(async move {
            let Some(app) = this.app.try_state::<crate::App>() else { return };
            if !matches!(current_request(&app.0, &workspace_id, &approval.id).await, Ok(a) if a == approval && is_pending(&a)) { return; }
            {
                let mut shown = this.shown.lock().unwrap_or_else(|e| e.into_inner());
                let now = sentfinder_core::now_ms();
                shown.retain(|_, expiry| *expiry > now);
                let key = (workspace_id.clone(), approval.id.clone());
                if shown.len() >= 512 || shown.contains_key(&key) { return; }
                shown.insert(key, approval.expires_at);
            }
            this.show_approval(&workspace_id, &approval);
        });
    }

    #[cfg(windows)]
    fn show_approval(self: &Arc<Self>, workspace_id: &str, approval: &ApprovalRequest) {
        use std::sync::atomic::{AtomicBool, Ordering};
        let buttons = load_settings(&self.data_dir).approve_from_notifications;
        let spec = approval_spec(workspace_id, approval, buttons);
        let (this, ws, shown_request) = (self.clone(), workspace_id.to_string(), approval.clone());
        let consumed = AtomicBool::new(false);
        let shown = win::show(APP_ID, &spec, move |arg| {
            let action = match arg.as_deref() {
                None => Action::Open { workspace_id: ws.clone(), approval_id: shown_request.id.clone() },
                Some(arg) if buttons => match Action::decode(arg) {
                    Some(action) if action.ids() == (ws.as_str(), shown_request.id.as_str()) && !matches!(action, Action::Open { .. }) => action,
                    _ => return,
                },
                _ => return,
            };
            if !consumed.swap(true, Ordering::AcqRel) { this.dispatch(action, shown_request.clone()); }
        });
        if let Err(e) = shown {
            tracing::warn!("toast failed ({e}); falling back to a plain notification");
            self.plain(&spec);
        }
    }

    #[cfg(target_os = "macos")]
    fn show_approval(self: &Arc<Self>, workspace_id: &str, approval: &ApprovalRequest) {
        use mac_notification_sys::{Notification, NotificationResponse};
        let spec = approval_spec(workspace_id, approval, false);
        let bundled = std::env::current_exe().ok().is_some_and(|p| p.ancestors().any(|d| d.extension().is_some_and(|ext| ext == "app")));
        if bundled && let Ok(slot) = self.click_slots.clone().try_acquire_owned() {
            let (this, workspace_id, approval) = (self.clone(), workspace_id.to_owned(), approval.clone());
            tauri::async_runtime::spawn_blocking(move || {
                let _slot = slot;
                match Notification::new().title(&spec.title).message(&spec.body).wait_for_click(true).send() {
                    Ok(NotificationResponse::Click) => this.dispatch(Action::Open { workspace_id, approval_id: approval.id.clone() }, approval),
                    Ok(_) => {},
                    Err(e) => { tracing::warn!("macOS approval click unavailable: {e}"); this.plain(&spec); }
                }
            });
        } else {
            self.plain(&spec);
        }
    }

    #[cfg(all(desktop, not(any(windows, target_os = "macos"))))]
    fn show_approval(self: &Arc<Self>, workspace_id: &str, approval: &ApprovalRequest) {
        self.plain(&approval_spec(workspace_id, approval, false));
    }

    /// iOS keeps showing its notification from the webview.
    #[cfg(not(desktop))]
    fn show_approval(self: &Arc<Self>, _workspace_id: &str, _approval: &ApprovalRequest) {}

    #[cfg(desktop)]
    fn plain(&self, spec: &ToastSpec) {
        use tauri_plugin_notification::NotificationExt;
        if let Err(e) = self.app.notification().builder().title(&spec.title).body(&spec.body).show() {
            tracing::warn!("notification failed: {e}");
        }
    }

    #[cfg(any(windows, target_os = "macos"))]
    fn dispatch(self: &Arc<Self>, action: Action, shown: ApprovalRequest) {
        let this = self.clone();
        tauri::async_runtime::spawn(async move {
            let Some(app) = this.app.try_state::<crate::App>() else { return };
            match apply_action(&app.0, &this.data_dir, &action, &shown).await {
                Ok(Outcome::OpenDialog) => {
                    crate::show_main(&this.app);
                    if let Some(window) = this.app.get_webview_window("main") {
                        let (workspace_id, approval_id) = action.ids();
                        let _ = window.emit(OPEN_EVENT, serde_json::json!({ "workspace_id": workspace_id, "approval_id": approval_id }));
                    }
                }
                Ok(Outcome::Decided(word)) => tracing::info!("approval {} {word} from a notification", shown.id),
                Ok(Outcome::Unchanged) => {},
                Err(e) => {
                    tracing::warn!("notification action failed: {e}");
                    this.plain(&ToastSpec { title: "Could not open or decide approval".into(), body: "Review pending approvals in SentFinder.".into(), buttons: vec![] });
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sentfinder_core::{ActionKind, GatedAction};
    use std::sync::Arc;

    fn approval(id: &str, status: ApprovalStatus) -> ApprovalRequest {
        ApprovalRequest {
            id: id.into(),
            requested_by: "@hermes-mac".into(),
            requester_device_id: "dev".into(),
            target_agent: "hermes-mac".into(),
            target_device_id: None,
            action: GatedAction { kind: ActionKind::ShellCommand, command: Some("npm install left-pad".into()), paths: vec![], description: "Install a package".into() },
            task_id: None,
            status,
            created_at: 0,
            expires_at: i64::MAX,
            decided_at: None,
            decided_by: None,
        }
    }

    #[test]
    fn action_arguments_round_trip_even_with_separators_in_ids() {
        for a in [
            Action::Approve { workspace_id: "w-1".into(), approval_id: "a|b%c".into() },
            Action::Deny { workspace_id: "w|2".into(), approval_id: "id".into() },
            Action::Open { workspace_id: "w".into(), approval_id: "0190-aaaa".into() },
        ] {
            assert_eq!(Action::decode(&a.encode()), Some(a));
        }
    }

    #[test]
    fn foreign_or_malformed_arguments_are_rejected() {
        for bad in ["", "approve", "sf-approval|approve", "sf-approval|approve|w|", "sf-approval|nuke|w|a", "sf-approval|approve|w|a|extra", "other|approve|w|a"] {
            assert_eq!(Action::decode(bad), None, "{bad}");
        }
    }

    #[test]
    fn spec_has_approve_and_deny_buttons_that_carry_the_ids() {
        let spec = approval_spec("ws1", &approval("ap1", ApprovalStatus::Pending), true);
        assert_eq!(spec.title, "Approval needed — @hermes-mac");
        assert_eq!(spec.body, "Install a package\nReview full details in SentFinder.");
        let labels: Vec<_> = spec.buttons.iter().map(|b| b.0.as_str()).collect();
        assert_eq!(labels, ["Approve", "Deny"]);
        assert_eq!(Action::decode(&spec.buttons[0].1), Some(Action::Approve { workspace_id: "ws1".into(), approval_id: "ap1".into() }));
        assert_eq!(Action::decode(&spec.buttons[1].1), Some(Action::Deny { workspace_id: "ws1".into(), approval_id: "ap1".into() }));
        assert!(approval_spec("ws1", &approval("ap1", ApprovalStatus::Pending), false).buttons.is_empty());
    }

    #[test]
    fn spec_text_is_redacted_and_short() {
        let mut a = approval("ap1", ApprovalStatus::Pending);
        a.action.command = Some("curl -H 'Authorization: Bearer sk-abcdefghijklmnopqrstuvwxyz123456' https://x".into());
        a.action.description = "d".repeat(500);
        let spec = approval_spec("w", &a, true);
        assert!(!spec.body.contains("sk-abcdefghijklmnopqrstuvwxyz123456"), "{}", spec.body);
        assert!(spec.body.chars().count() < 300);
    }

    #[test]
    fn settings_default_on_and_persist() {
        let d = tempfile::tempdir().unwrap();
        assert!(load_settings(d.path()).approve_from_notifications);
        save_settings(d.path(), &NotifySettings { approve_from_notifications: false }).unwrap();
        assert!(!load_settings(d.path()).approve_from_notifications);
        std::fs::write(d.path().join(SETTINGS_FILE), "{}").unwrap();
        assert!(load_settings(d.path()).approve_from_notifications, "missing field defaults to on");
        std::fs::write(d.path().join(SETTINGS_FILE), "garbage").unwrap();
        assert!(!load_settings(d.path()).approve_from_notifications, "corrupt preferences fail closed");
    }

    #[tokio::test]
    async fn button_actions_call_decide_approval_and_open_just_opens() {
        let d = tempfile::tempdir().unwrap();
        let data = d.path().join("appdata");
        let m = Manager::new(data.clone(), false, Arc::new(|_, _| {}));
        let root = d.path().join("W");
        let s = m.create(root.to_str().unwrap(), None).await.unwrap();
        let store = m.store_of(&s.id).await.unwrap();
        let mk = || {
            store
                .request_approval(sentfinder_core::ApprovalInput {
                    requested_by: "hermes".into(),
                    requester_device_id: "dev".into(),
                    target_agent: "hermes".into(),
                    target_device_id: None,
                    action: GatedAction { kind: ActionKind::ShellCommand, command: Some("ls".into()), paths: vec![], description: "list".into() },
                    task_id: None,
                })
                .unwrap()
        };
        let (a1, a2) = (mk(), mk());
        let act = |a: &ApprovalRequest, approve| {
            let (workspace_id, approval_id) = (s.id.clone(), a.id.clone());
            if approve { Action::Approve { workspace_id, approval_id } } else { Action::Deny { workspace_id, approval_id } }
        };

        let open = Action::Open { workspace_id: s.id.clone(), approval_id: a1.id.clone() };
        let wrong = Action::Open { workspace_id: "wrong".into(), approval_id: a1.id.clone() };
        let foreign = m.create(d.path().join("other").to_str().unwrap(), None).await.unwrap();
        let wrong_request = Action::Open { workspace_id: foreign.id, approval_id: a1.id.clone() };
        assert!(apply_action(&m, &data, &wrong, &a1).await.is_err());
        assert!(apply_action(&m, &data, &wrong_request, &a1).await.is_err());
        let mut changed = a1.clone();
        changed.action.command = Some("different request".into());
        assert!(apply_action(&m, &data, &act(&a1, true), &changed).await.is_err());
        let mut expired = mk();
        expired.expires_at = sentfinder_core::now_ms() - 1;
        store.write_rel(&format!("approvals/{}.json", expired.id), &serde_json::to_vec(&expired).unwrap()).unwrap();
        assert_eq!(apply_action(&m, &data, &act(&expired, true), &expired).await, Ok(Outcome::Unchanged));
        save_settings(&data, &NotifySettings { approve_from_notifications: false }).unwrap();
        assert_eq!(apply_action(&m, &data, &act(&a1, true), &a1).await, Ok(Outcome::OpenDialog));
        assert_eq!(store.get_approval(&a1.id).unwrap().status, ApprovalStatus::Pending);
        save_settings(&data, &NotifySettings::default()).unwrap();
        assert_eq!(apply_action(&m, &data, &open, &a1).await, Ok(Outcome::OpenDialog));
        assert_eq!(apply_action(&m, &data, &act(&a1, true), &a1).await, Ok(Outcome::Decided("approved")));
        assert_eq!(apply_action(&m, &data, &act(&a2, false), &a2).await, Ok(Outcome::Decided("denied")));
        let st = m.state(&s.id).await.unwrap();
        let status = |id: &str| st.approvals.iter().find(|a| a.id == id).unwrap().status;
        assert_eq!(status(&a1.id), ApprovalStatus::Approved);
        assert_eq!(status(&a2.id), ApprovalStatus::Rejected);

        // A second click (or one on another device) reports instead of deciding twice.
        assert_eq!(apply_action(&m, &data, &act(&a1, false), &a1).await, Ok(Outcome::Unchanged));
        assert_eq!(m.state(&s.id).await.unwrap().approvals.iter().find(|a| a.id == a1.id).unwrap().status, ApprovalStatus::Approved);
        let feed = store.read_feed(None, None).unwrap();
        assert_eq!(feed.iter().filter(|e| e.kind == sentfinder_core::FeedKind::ApprovalDecided && e.approval_id.as_deref() == Some(a1.id.as_str())).count(), 1);
    }
}
