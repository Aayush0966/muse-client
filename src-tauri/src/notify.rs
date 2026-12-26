// Desktop notifications. On Linux they carry buttons: clicking one opens the
// app on the right tab, and an approval can be answered in place. An approval
// listens for its buttons for as long as Muse waits, also after the popup has
// moved to the notification centre, and goes away once it is answered.
use serde_json::json;
use tauri::{AppHandle, Emitter, Manager};

/// Where something reaches the user. One place at a time, never two.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    App,
    Pill,
    Desktop,
}

/// Asked in the pill, answered in the pill. Otherwise the app if it is being
/// used, then the pill, then the app if it can at least be seen. A desktop
/// notification is for when nothing of Muse is on screen.
pub(crate) fn place(in_front: bool, pill: bool, asked_in_pill: bool, on_screen: impl FnOnce() -> bool) -> Place {
    match (pill, in_front) {
        (true, _) if asked_in_pill => Place::Pill,
        (_, true) => Place::App,
        (true, false) => Place::Pill,
        (false, false) if on_screen() => Place::App,
        _ => Place::Desktop,
    }
}

/// The app's window is the one being used.
pub(crate) fn in_front(app: &AppHandle) -> bool {
    app.get_window("main").and_then(|w| w.is_focused().ok()).unwrap_or(false)
}

/// The app's window can be seen, used or not. Only Hyprland says so for a
/// window that is not in front; elsewhere that counts as not seen.
fn on_screen(app: &AppHandle) -> bool {
    if in_front(app) {
        return true;
    }
    #[cfg(target_os = "linux")]
    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some() {
        let read = |what: &str| {
            let out = std::process::Command::new("hyprctl").args([what, "-j"]).output().ok()?;
            serde_json::from_slice::<serde_json::Value>(&out.stdout).ok()
        };
        if let (Some(windows), Some(monitors)) = (read("clients"), read("monitors")) {
            return seen_on_hyprland(&windows, &monitors, std::process::id());
        }
    }
    false
}

/// The main window is on a workspace some monitor shows, and no other window
/// fills that workspace.
#[cfg(target_os = "linux")]
fn seen_on_hyprland(windows: &serde_json::Value, monitors: &serde_json::Value, pid: u32) -> bool {
    let windows = windows.as_array().map(Vec::as_slice).unwrap_or_default();
    let monitors = monitors.as_array().map(Vec::as_slice).unwrap_or_default();
    // The title starts with a dot while something waits (tray.rs).
    let main = |w: &serde_json::Value| w["initialTitle"].as_str().is_some_and(|t| t.trim_start_matches("• ") == "Muse");
    let Some(ours) = windows.iter().find(|w| w["pid"] == pid && main(w) && w["hidden"] != true) else {
        return false;
    };
    let on = &ours["workspace"]["id"];
    let shown = monitors.iter().any(|m| m["activeWorkspace"]["id"] == *on || m["specialWorkspace"]["id"] == *on);
    let fills = |w: &serde_json::Value| w["fullscreen"].as_i64().unwrap_or(0) > 0 || w["fullscreen"] == true;
    let covered = !fills(ours) && windows.iter().any(|w| w["workspace"]["id"] == *on && fills(w));
    shown && !covered
}

/// How long the popup stays: a word in passing, and a question.
#[cfg(target_os = "linux")]
const GLANCE: std::time::Duration = std::time::Duration::from_secs(5);
#[cfg(target_os = "linux")]
const QUESTION: std::time::Duration = std::time::Duration::from_secs(30);

/// What clicking a notification does.
#[derive(Clone)]
enum Target {
    /// Show the app on this tab.
    Tab(String),
    /// Show this workflow run.
    Run(String),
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

/// Something about a workflow's run, opened by its id.
pub(crate) fn run(app: &AppHandle, title: &str, body: &str, run: &str) {
    show(app, title, body, Target::Run(run.to_string()));
}

/// What the user just did did not work: said wherever they are.
pub(crate) fn problem(app: &AppHandle, title: &str, body: &str, tab: &str) {
    post(app, title, body, Target::Tab(tab.to_string()));
}

/// Muse is waiting in `tab`.
pub(crate) fn tab(app: &AppHandle, title: &str, body: &str, tab: &str) {
    show(app, title, body, Target::Tab(tab.to_string()));
}

/// A question waits for the user. The app and the pill show it by themselves
/// (`place`); this moves it along as the user comes and goes, and sends it to
/// the desktop once when neither of them can be seen.
pub(crate) fn approval(app: &AppHandle, request: &super::approvals::Request, allow: bool, deny: bool) {
    const LOOK: std::time::Duration = std::time::Duration::from_millis(500);
    /// Looks in a row before a question that had a place moves to the desktop:
    /// switching between two windows is not leaving.
    const LEFT: u32 = 3;
    let (app, request) = (app.clone(), request.clone());
    tauri::async_runtime::spawn(async move {
        let mut front = in_front(&app);
        let (mut told, mut away) = (false, LEFT);
        while super::approvals::is_waiting(&app, request.id) {
            let now = in_front(&app);
            if now != front {
                front = now;
                super::approvals::moved(&app);
            }
            if !told {
                let account = request.account.as_deref();
                let at = place(now, super::pill::shows(&app), account.is_some_and(|a| super::pill::in_turn(&app, a)), || on_screen(&app));
                away = if at == Place::Desktop { away + 1 } else { 0 };
                if away > LEFT {
                    told = true;
                    if super::agents::settings(&app).notify_approvals {
                        let who = account.map(|a| super::account_label(&app, a)).unwrap_or_else(|| "Muse".into());
                        post(
                            &app,
                            &format!("{who} asks: {}", request.title),
                            &request.detail,
                            Target::Approval { id: request.id, account: request.account.clone(), allow, deny },
                        );
                    }
                }
            }
            tokio::time::sleep(LOOK).await;
        }
    });
}

/// A notification as the desktop gets it.
#[cfg(target_os = "linux")]
struct Note {
    title: String,
    body: String,
    /// Key and label, one after the other.
    actions: Vec<&'static str>,
    shown_for: std::time::Duration,
    /// Gone with its popup, instead of kept in the notification centre.
    transient: bool,
}

#[cfg(target_os = "linux")]
fn desktop_note(title: &str, body: &str, target: &Target) -> Note {
    // Many notification servers read the body as markup.
    let mut preview: String = body.chars().take(300).collect();
    if body.chars().nth(300).is_some() {
        preview.push('…');
    }
    let body = preview
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let mut actions = vec!["default", "Open"];
    if let Target::Approval { allow, deny, .. } = target {
        actions.extend(if *allow { ["allow", "Allow once"] } else { ["review", "Review in Muse"] });
        if *deny {
            actions.extend(["deny", "Deny"]);
        }
    }
    let question = matches!(target, Target::Approval { .. });
    Note { title: title.into(), body, actions, shown_for: if question { QUESTION } else { GLANCE }, transient: !question }
}

#[cfg(target_os = "linux")]
const SERVICE: &str = "org.freedesktop.Notifications";
#[cfg(target_os = "linux")]
const PATH: &str = "/org/freedesktop/Notifications";

/// Show a note and wait for the button pressed on it, for as long as
/// `wanted` says so. None: closed, or no longer wanted.
///
/// One stream listens from before the note is shown until it ends. Servers
/// send the press right next to other signals (an activation token, the
/// close), so a listener set up again for each signal loses presses.
#[cfg(target_os = "linux")]
async fn ask_desktop(bus: &zbus::Connection, note: &Note, wanted: impl Fn() -> bool) -> zbus::Result<Option<String>> {
    use futures_util::StreamExt;
    use std::collections::HashMap;
    use std::time::Duration;
    use zbus::Variant;

    let rule = zbus::MatchRule::builder().msg_type(zbus::message::Type::Signal).interface(SERVICE).build()?;
    let mut signals = zbus::MessageStream::for_match_rule(rule, bus, None).await?;
    let hints: HashMap<&str, Variant<'_>> = HashMap::from([("transient", Variant::from(note.transient)), ("urgency", Variant::from(1u8))]);
    let id: u32 = bus
        .call_method(
            Some(SERVICE),
            PATH,
            Some(SERVICE),
            "Notify",
            &("Muse", 0u32, "muse-client", &note.title, &note.body, &note.actions, hints, note.shown_for.as_millis() as i32),
        )
        .await?
        .body()
        .deserialize()?;
    let mut closed = false;
    let pressed = loop {
        // After a close, a moment more: some servers say "closed" first.
        let step = tokio::time::timeout(Duration::from_millis(if closed { 400 } else { 700 }), signals.next()).await;
        let message = match step {
            Ok(Some(Ok(message))) => message,
            Ok(Some(Err(_))) => continue,
            Ok(None) => break None,
            Err(_) if closed || !wanted() => break None,
            Err(_) => continue,
        };
        let header = message.header();
        match header.member().map(|m| m.as_str()) {
            Some("ActionInvoked") => match message.body().deserialize::<(u32, String)>() {
                Ok((of, action)) if of == id => break Some(action),
                _ => {}
            },
            Some("NotificationClosed") => {
                if message.body().deserialize::<(u32, u32)>().is_ok_and(|(of, _)| of == id) {
                    closed = true;
                }
            }
            _ => {}
        }
    };
    if !closed {
        let _ = bus.call_method(Some(SERVICE), PATH, Some(SERVICE), "CloseNotification", &(id,)).await;
    }
    Ok(pressed)
}

/// A word in passing. The app marks the same thing on its own screen, so it is
/// said only when that cannot be seen.
fn show(app: &AppHandle, title: &str, body: &str, target: Target) {
    if !on_screen(app) {
        post(app, title, body, target);
    }
}

#[cfg(target_os = "linux")]
fn post(app: &AppHandle, title: &str, body: &str, target: Target) {
    let note = desktop_note(title, body, &target);
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let since = std::time::Instant::now();
        let wanted = || match &target {
            Target::Tab(_) | Target::Run(_) => since.elapsed() < GLANCE,
            // Until it is answered or has run out, or the user is back where
            // the same question is shown.
            Target::Approval { id, .. } => super::approvals::is_waiting(&app, *id) && !in_front(&app) && !super::pill::shows(&app),
        };
        let pressed = match zbus::Connection::session().await {
            Ok(bus) => ask_desktop(&bus, &note, wanted).await,
            Err(e) => Err(e),
        };
        let pressed = match pressed {
            Ok(Some(action)) => action,
            Ok(None) => return,
            Err(e) => return crate::debug::error(&format!("Muse notification: {e}")),
        };
        match target {
            Target::Tab(tab) => reveal(&app, Some(&tab)),
            Target::Run(run) => {
                reveal(&app, None);
                let _ = app.emit("workflow://open", run);
            }
            Target::Approval { id, account, allow, deny } => match pressed.as_str() {
                "allow" if allow => super::approvals::answer(&app, id, true, false),
                "deny" if deny => super::approvals::answer(&app, id, false, false),
                _ => reveal(&app, account.as_deref()),
            },
        }
    });
}

#[cfg(not(target_os = "linux"))]
fn post(app: &AppHandle, title: &str, body: &str, _target: Target) {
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
    post(
        &app,
        "Muse notifications work",
        "This is how Muse reaches you when neither the app nor the pill is on screen.",
        Target::Tab(active),
    );
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use futures_util::StreamExt;

    #[test]
    fn a_question_has_one_place() {
        let no = || false;
        // Asked in the pill, answered there, also over the app.
        assert_eq!(place(true, true, true, no), Place::Pill);
        assert_eq!(place(false, true, true, no), Place::Pill);
        // The app is in use.
        assert_eq!(place(true, true, false, no), Place::App);
        assert_eq!(place(true, false, true, no), Place::App);
        // Somewhere else: the pill if there is one, then the app if seen.
        assert_eq!(place(false, true, false, || true), Place::Pill);
        assert_eq!(place(false, false, false, || true), Place::App);
        assert_eq!(place(false, false, false, no), Place::Desktop);
    }

    #[test]
    fn hyprland_says_whether_the_window_is_seen() {
        let window = |pid: u32, title: &str, on: i64, full: i64| json!({"pid": pid, "initialTitle": title, "hidden": false, "fullscreen": full, "workspace": {"id": on}});
        let monitors = json!([{"activeWorkspace": {"id": 2}, "specialWorkspace": {"id": 0}}, {"activeWorkspace": {"id": 5}, "specialWorkspace": {"id": -98}}]);
        let seen = |windows: serde_json::Value| seen_on_hyprland(&windows, &monitors, 7);
        assert!(seen(json!([window(7, "Muse", 5, 0), window(8, "Code", 5, 0)])));
        assert!(seen(json!([window(7, "• Muse", -98, 0)])));
        assert!(seen(json!([window(7, "Muse", 2, 2)])));
        // On another workspace, under a full-screen window, or only quick ask.
        assert!(!seen(json!([window(7, "Muse", 3, 0)])));
        assert!(!seen(json!([window(7, "Muse", 2, 0), window(8, "Film", 2, 2)])));
        assert!(!seen(json!([window(7, "Ask Muse", 2, 0)])));
        assert!(!seen(json!([window(9, "Muse", 2, 0)])));
        assert!(!seen(json!(null)));
    }

    #[test]
    fn a_question_offers_both_answers_and_stays_around() {
        let target = Target::Approval { id: 1, account: None, allow: true, deny: true };
        let note = desktop_note("Muse asks", &"<command> ".repeat(60), &target);
        assert_eq!(note.actions, ["default", "Open", "allow", "Allow once", "deny", "Deny"]);
        assert!(note.body.starts_with("&lt;command&gt;"));
        assert!(note.body.ends_with('…'));
        assert!(!note.transient && note.shown_for == QUESTION);
        let note = desktop_note("Muse finished", "x", &Target::Tab("a".into()));
        assert!(note.transient && note.shown_for == GLANCE);
    }

    /// A notification server on a bus of its own. For the first note it goes
    /// through the first of `scripts`, and so on: (wait, signal) in order.
    async fn server(address: &str, scripts: Vec<Vec<(u64, &'static str)>>) -> zbus::Connection {
        let bus = zbus::connection::Builder::address(address).name(SERVICE).build().await.unwrap();
        let mut calls = zbus::MessageStream::from(&bus);
        let own = bus.clone();
        tokio::spawn(async move {
            let mut scripts = scripts.into_iter();
            while let Some(Ok(call)) = calls.next().await {
                let header = call.header();
                if header.member().map(|m| m.as_str()) != Some("Notify") {
                    if header.message_type() == zbus::message::Type::MethodCall {
                        own.reply(&header, &()).await.unwrap();
                    }
                    continue;
                }
                let client = header.sender().unwrap().to_owned();
                own.reply(&header, &7u32).await.unwrap();
                for (wait, signal) in scripts.next().unwrap_or_default() {
                    tokio::time::sleep(std::time::Duration::from_millis(wait)).await;
                    let to = Some(client.clone());
                    match signal {
                        "token" => own.emit_signal(to, PATH, SERVICE, "ActivationToken", &(7u32, "t")).await.unwrap(),
                        "other" => own.emit_signal(to, PATH, SERVICE, "ActionInvoked", &(8u32, "deny")).await.unwrap(),
                        "closed" => own.emit_signal(to, PATH, SERVICE, "NotificationClosed", &(7u32, 2u32)).await.unwrap(),
                        action => own.emit_signal(to, PATH, SERVICE, "ActionInvoked", &(7u32, action)).await.unwrap(),
                    }
                }
            }
        });
        bus
    }

    /// Stops the bus even when the test fails.
    struct Daemon(std::process::Child);

    impl Drop for Daemon {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    #[test]
    fn a_press_is_heard_late_and_between_other_signals() {
        let Ok(daemon) = std::process::Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--print-address=1"])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
        else {
            return; // No D-Bus here.
        };
        let mut daemon = Daemon(daemon);
        let mut address = String::new();
        std::io::BufRead::read_line(&mut std::io::BufReader::new(daemon.0.stdout.take().unwrap()), &mut address).unwrap();
        let address = address.trim().to_string();
        let target = Target::Approval { id: 1, account: None, allow: true, deny: true };
        let note = desktop_note("Muse asks", "x", &target);
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
        let heard = runtime.block_on(async { tokio::time::timeout(std::time::Duration::from_secs(20), async {
            let scripts = vec![
                // What Wayland servers send for one press.
                vec![(0, "token"), (0, "other"), (0, "allow"), (0, "closed")],
                // Closed first, and well after the old 3 seconds.
                vec![(3_500, "closed"), (20, "deny")],
                // Dismissed.
                vec![(0, "closed")],
            ];
            let _server = server(&address, scripts).await;
            let client = zbus::connection::Builder::address(address.as_str()).build().await.unwrap();
            let mut heard = Vec::new();
            for wanted in [true, true, true, false] {
                // The last one was answered in the app: the note goes.
                heard.push(ask_desktop(&client, &note, || wanted).await.unwrap());
            }
            heard
        }).await });
        assert_eq!(heard.expect("in time"), [Some("allow".to_string()), Some("deny".to_string()), None, None]);
    }
}
