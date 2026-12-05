//! Shows the real approval toast (same code path as the app: `notify::approval_spec` +
//! `notify::win::show`) and prints what the activation callback receives.
//!
//! ```text
//! cargo run -p sentfinder-app --example approval_toast
//! SF_TOAST_APPID=Microsoft.Windows.PowerShell cargo run -p sentfinder-app --example approval_toast   # diagnostics only
//! SF_TOAST_BUTTONS=0 ...                                                                      # "Approve from notifications" off
//! ```
//! It waits up to `SF_TOAST_WAIT` seconds (default 90) for a click, then prints `RESULT ...` and exits
//! with status 0 when the toast was activated and 2 when it timed out.

#[cfg(windows)]
fn main() {
    use sentfinder_app_lib::notify::{approval_spec, win, Action};
    use sentfinder_core::ApprovalRequest;
    use std::sync::mpsc;
    use std::time::Duration;

    let approval: ApprovalRequest = serde_json::from_value(serde_json::json!({
        "id": "approval-demo-1", "requested_by": "sentfinder-demo", "requester_device_id": "dev", "target_agent": "sentfinder-demo",
        "target_device_id": null,
        "action": { "kind": "shell_command", "command": null, "paths": [], "description": "SentFinder test notification — no command will run" },
        "task_id": null, "status": "pending", "created_at": 0, "expires_at": 9_999_999_999_999i64, "decided_at": null, "decided_by": null
    }))
    .expect("demo approval");
    let buttons = std::env::var("SF_TOAST_BUTTONS").map(|v| v != "0").unwrap_or(true);
    let spec = approval_spec("workspace-demo", &approval, buttons);
    let app_id = std::env::var("SF_TOAST_APPID").unwrap_or_else(|_| sentfinder_app_lib::notify::APP_ID.to_owned());
    let (tx, rx) = mpsc::channel::<Option<String>>();
    win::show(&app_id, &spec, move |arg| {
        let _ = tx.send(arg);
    })
    .expect("toast shown");
    println!("SHOWN app_id={app_id} title={:?} buttons={:?}", spec.title, spec.buttons.iter().map(|b| b.0.clone()).collect::<Vec<_>>());
    let wait = std::env::var("SF_TOAST_WAIT").ok().and_then(|s| s.parse().ok()).unwrap_or(90);
    match rx.recv_timeout(Duration::from_secs(wait)) {
        Ok(arg) => {
            let action = arg.as_deref().and_then(Action::decode);
            println!("RESULT activated arg={arg:?} action={action:?}");
        }
        Err(_) => {
            println!("RESULT timed out after {wait}s without a click");
            std::process::exit(2);
        }
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("This example shows the Windows toast; macOS/Linux use the notification plugin.");
}
