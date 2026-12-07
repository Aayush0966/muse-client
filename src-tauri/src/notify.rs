// Desktop notifications. On Linux they carry buttons: clicking one opens the
// app on the right tab, and an approval can be answered in place.
use serde_json::json;
use tauri::{AppHandle, Emitter, Manager};

/// What clicking a notification does.
#[derive(Clone)]
enum Target {
    /// Show the app on this tab.
    Tab(String),
    /// A pending approval; `bool` is whether it may be allowed from here.
    Approval(u64, Option<String>, bool),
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

pub(crate) fn approval(app: &AppHandle, request: &super::approvals::Request, can_allow: bool) {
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
        Target::Approval(request.id, request.account.clone(), can_allow),
    );
}

#[cfg(target_os = "linux")]
fn show(app: &AppHandle, title: &str, body: &str, target: Target) {
    // Many notification servers read the body as markup.
    let body: String = body
        .chars()
        .take(300)
        .collect::<String>()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let mut note = notify_rust::Notification::new();
    note.appname("Muse").summary(title).body(&body).icon("muse-client");
    note.action("default", "Open");
    if let Target::Approval(_, _, can_allow) = &target {
        // Gone once the request has counted as "no" (approvals.rs).
        note.urgency(notify_rust::Urgency::Critical)
            .timeout(notify_rust::Timeout::Milliseconds(120_000));
        if *can_allow {
            note.action("allow", "Allow once");
        }
        note.action("deny", "Deny");
    }
    let app = app.clone();
    // wait_for_action blocks until the notification is used or dismissed.
    let _ = std::thread::Builder::new().name("muse-notify".into()).spawn(move || {
        match note.show() {
            Ok(handle) => handle.wait_for_action(|action| match (&target, action) {
                (Target::Tab(tab), "default") => reveal(&app, Some(tab)),
                (Target::Approval(_, account, _), "default") => reveal(&app, account.as_deref()),
                (Target::Approval(id, _, true), "allow") => {
                    super::approvals::answer(&app, *id, true, false)
                }
                (Target::Approval(id, _, _), "deny") => super::approvals::answer(&app, *id, false, false),
                _ => {}
            }),
            Err(e) => eprintln!("Muse notification: {e}"),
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
