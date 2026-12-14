// Desktop notifications. On Linux they carry buttons: clicking one opens the
// app on the right tab, and an approval can be answered in place.
use serde_json::json;
use tauri::{AppHandle, Emitter, Manager};

#[cfg(target_os = "linux")]
const DISPLAY_TIME: std::time::Duration = std::time::Duration::from_secs(3);

/// What clicking a notification does.
#[derive(Clone)]
enum Target {
    /// Show the app on this tab.
    Tab(String),
    /// A pending approval and the actions it offers.
    Approval { id: u64, account: Option<String>, allow: bool, deny: bool },
}

/// Ask the interface to put `tab` on screen, leaving any screen it had open.
pub(crate) fn select(app: &AppHandle, tab: &str) {
    let account = super::pages::account_of(app, tab);
    let _ = app.emit("app://reveal", json!({"tab_id": tab, "account_id": account}));
}

/// Bring the window forward and show `tab`.
fn reveal(app: &AppHandle, tab: Option<&str>) {
    if let Some(window) = app.get_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
    #[cfg(target_os = "linux")]
    focus_on_hyprland();
    if let Some(tab) = tab {
        select(app, tab);
    }
}

/// Wayland compositors may ignore a focus request; Hyprland has its own,
/// spelled differently under its Lua and classic configs.
#[cfg(target_os = "linux")]
fn focus_on_hyprland() {
    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_none() {
        return;
    }
    let window = format!("pid:{}", std::process::id());
    let dispatch = |args: &[&str]| {
        std::process::Command::new("hyprctl")
            .arg("dispatch")
            .args(args)
            .output()
            .is_ok_and(|o| !String::from_utf8_lossy(&o.stdout).starts_with("error"))
    };
    if !dispatch(&[&format!("hl.dsp.focus({{ window = \"{window}\" }})")]) {
        dispatch(&["focuswindow", &window]);
    }
}

/// Muse is waiting in `tab`.
pub(crate) fn tab(app: &AppHandle, title: &str, body: &str, tab: &str) {
    show(app, title, body, Target::Tab(tab.to_string()));
}

pub(crate) fn approval(app: &AppHandle, request: &super::approvals::Request, allow: bool, deny: bool) {
    if !super::agents::settings(app).notify_approvals {
        return;
    }
    let who = request
        .account
        .as_deref()
        .map(|a| super::account_label(app, a))
        .unwrap_or_else(|| "Muse".into());
    show(
        app,
        &format!("{who} asks: {}", request.title),
        &request.detail,
        Target::Approval { id: request.id, account: request.account.clone(), allow, deny },
    );
}

#[cfg(target_os = "linux")]
fn desktop_note(title: &str, body: &str, target: &Target) -> notify_rust::Notification {
    use notify_rust::{Hint, Timeout};

    // Many notification servers read the body as markup.
    let mut preview: String = body.chars().take(300).collect();
    if body.chars().nth(300).is_some() {
        preview.push('…');
    }
    let preview = preview
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let mut note = notify_rust::Notification::new();
    note.appname("Muse").summary(title).body(&preview).icon("muse-client")
        .timeout(Timeout::Milliseconds(DISPLAY_TIME.as_millis() as u32))
        .hint(Hint::Transient(true))
        .action("default", "Open");
    if let Target::Approval { allow, deny, .. } = target {
        if *allow {
            note.action("allow", "Allow once");
        } else {
            note.action("review", "Review in Muse");
        }
        if *deny {
            note.action("deny", "Deny");
        }
    }
    note
}

#[cfg(target_os = "linux")]
fn show(app: &AppHandle, title: &str, body: &str, target: Target) {
    use notify_rust::NotificationResponse;

    let note = desktop_note(title, body, &target);
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let handle = match note.show_async().await {
            Ok(handle) => handle,
            Err(e) => return crate::debug::error(&format!("Muse notification: {e}")),
        };
        let mut response = None;
        let action = handle.wait_for_action_async(|action| response = Some(action.clone()));
        let _ = tokio::time::timeout(DISPLAY_TIME, action).await;
        // Some notification servers ignore the requested timeout.
        if !matches!(response, Some(NotificationResponse::Closed(_))) {
            handle.close_async().await;
        }
        match (target, response) {
            (Target::Tab(tab), Some(NotificationResponse::Default)) => reveal(&app, Some(&tab)),
            (Target::Approval { account, .. }, Some(NotificationResponse::Default)) => reveal(&app, account.as_deref()),
            (Target::Approval { id, account, allow, deny }, Some(NotificationResponse::Action(action))) => {
                match action.as_str() {
                    "allow" if allow => super::approvals::answer(&app, id, true, false),
                    "deny" if deny => super::approvals::answer(&app, id, false, false),
                    "review" => reveal(&app, account.as_deref()),
                    _ => {}
                }
            }
            _ => {}
        }
    });
}

#[cfg(not(target_os = "linux"))]
fn show(app: &AppHandle, title: &str, body: &str, _target: Target) {
    let _ = super::notify_user(app, title, body);
}

#[tauri::command]
pub(crate) fn test_notification(app: AppHandle) {
    let active = app
        .state::<super::AppState>()
        .active_id
        .lock()
        .ok()
        .and_then(|a| a.clone())
        .unwrap_or_default();
    tab(
        &app,
        "Muse notifications work",
        "This is how Muse will reach you when it needs a yes or no.",
        &active,
    );
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn long_approval_notifications_keep_both_actions_and_expire() {
    let target = Target::Approval { id: 1, account: None, allow: true, deny: true };
    let note = desktop_note("Muse asks", &"<command> ".repeat(60), &target);
    assert_eq!(note.actions, ["default", "Open", "allow", "Allow once", "deny", "Deny"]);
    assert!(note.body.starts_with("&lt;command&gt;"));
    assert!(note.body.ends_with('…'));
    assert!(matches!(note.timeout, notify_rust::Timeout::Milliseconds(3_000)));
}
