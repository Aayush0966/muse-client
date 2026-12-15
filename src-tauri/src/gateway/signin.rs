// Signing in to muse.ai in a window of its own. The window uses the account's
// private profile, has no access to the app, and closes once the login works.
use std::time::Duration;

use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};
use url::Url;

use super::{login, service};
use crate::debug;

pub fn label(id: &str) -> String {
    format!("signin-{id}")
}

/// Close one account's sign-in window, or all of them.
pub fn close(app: &AppHandle, id: Option<&str>) {
    let only = id.map(label);
    for (name, window) in app.webview_windows() {
        if only.as_ref().map_or(name.starts_with("signin-"), |o| *o == name) {
            debug::event("signin", &format!("closing window {name}"));
            if let Err(e) = window.close() {
                debug::error(&format!("signin close {name}: {e}"));
            }
        }
    }
}

/// Open the window, signed out of muse.ai so the user picks who to be, and
/// watch for the login. Never call it from the main thread.
pub async fn open(app: &AppHandle, id: &str) -> Result<(), String> {
    let label = label(id);
    if let Some(window) = app.get_webview_window(&label) {
        debug::account_event(app, id, "signin", "window already open, focusing");
        return window.set_focus().map_err(|e| {
            debug::error(&format!("signin focus existing: {e}"));
            e.to_string()
        });
    }
    debug::account_event(app, id, "signin", "opening window");
    let muse: Url = crate::MUSE_URL.parse().map_err(|e: url::ParseError| e.to_string())?;
    let blank: Url = "about:blank".parse().map_err(|e: url::ParseError| e.to_string())?;
    let mut builder = WebviewWindowBuilder::new(app, &label, WebviewUrl::External(blank))
        .title(format!("Sign in to Muse: {}", crate::account_label(app, id)))
        .inner_size(560.0, 780.0)
        .visible(true)
        .focused(true)
        // A white backing store: if the web process is slow to paint, the
        // window reads as loading, not as a dead black rectangle.
        .background_color(tauri::window::Color(255, 255, 255, 255))
        .on_navigation({
            let (app, id) = (app.clone(), id.to_string());
            move |url| {
                // Host/path only: OAuth codes live in the query string.
                debug::account_event(&app, &id, "signin-nav", &debug::safe_url(url));
                true
            }
        })
        .on_page_load({
            let (app, id) = (app.clone(), id.to_string());
            move |_wv, payload| {
                debug::account_event(
                    &app,
                    &id,
                    "signin-load",
                    &format!("{:?} {}", payload.event(), debug::safe_url(payload.url())),
                );
            }
        })
        .data_directory(crate::profile_dir(app, id)?);
    // Transient for the main window, so tiling compositors (niri,
    // Hyprland) stack and focus it as the main window's dialog instead of
    // an unrelated top-level that can open unfocused.
    if let Some(main) = app.get_webview_window("main") {
        builder = builder.parent(&main).map_err(|e| e.to_string())?;
    }
    let window = builder.build().map_err(|e| {
        debug::error(&format!("signin window build: {e}"));
        e.to_string()
    })?;
    debug::account_event(app, id, "signin", "window built");
    {
        let (app, id) = (app.clone(), id.to_string());
        window.on_window_event(move |event| match event {
            tauri::WindowEvent::Focused(focused) => {
                debug::account_event(&app, &id, "signin", &format!("focused={focused}"));
            }
            tauri::WindowEvent::CloseRequested { .. } => {
                debug::account_event(&app, &id, "signin", "close requested");
            }
            tauri::WindowEvent::Destroyed => {
                debug::account_event(&app, &id, "signin", "destroyed");
            }
            _ => {}
        });
    }
    // A sign-in form needs no GPU compositing. Software rendering sidesteps
    // the WebKitGTK accelerated-compositing failures that leave this
    // window black and input-dead on some Wayland/driver combinations,
    // the same reason the chat webview disables it.
    #[cfg(target_os = "linux")]
    let _ = window.with_webview(|platform| {
        use gtk::prelude::WidgetExt;
        use webkit2gtk::{SettingsExt, WebViewExt};
        let view = platform.inner();
        if let Some(settings) = WebViewExt::settings(&view) {
            settings.set_hardware_acceleration_policy(webkit2gtk::HardwareAccelerationPolicy::Never);
        }
        view.grab_focus();
    });
    let stale = window.cookies_for_url(muse.clone()).unwrap_or_default();
    debug::account_event(app, id, "signin", &format!("clearing {} stale cookie(s)", stale.len()));
    for cookie in stale {
        let _ = window.delete_cookie(cookie);
    }
    window.navigate(muse.clone()).map_err(|e| {
        debug::error(&format!("signin navigate: {e}"));
        e.to_string()
    })?;
    debug::account_event(app, id, "signin", &format!("navigating to {}", debug::safe_url(&muse)));
    if let Err(e) = window.show() {
        debug::error(&format!("signin show: {e}"));
    }
    if let Err(e) = window.set_focus() {
        debug::error(&format!("signin focus: {e}"));
    }

    let (app, id) = (app.clone(), id.to_string());
    tauri::async_runtime::spawn(async move {
        let mut tried = String::new();
        loop {
            tokio::time::sleep(Duration::from_millis(1500)).await;
            let Some(window) = app.get_webview_window(&label) else {
                debug::account_event(&app, &id, "signin", "watcher stopped: window gone");
                return;
            };
            let cookies = window.cookies_for_url(muse.clone()).unwrap_or_default();
            let pairs = cookies
                .iter()
                .map(|c| (c.domain().unwrap_or("muse.ai"), c.name(), c.value()));
            let Some(jar) = login::from_webview(pairs) else { continue };
            // Only try a login once; the page may still be finishing it.
            let header = login::header(&jar);
            if header == tried {
                continue;
            }
            tried = header;
            match service::adopt(&app, &id, jar, "app", "Signed in here").await {
                Ok(()) => {
                    debug::account_event(&app, &id, "signin", "login adopted, closing window");
                    let _ = window.close();
                    return;
                }
                Err(error) => {
                    debug::error(&format!("signin adopt failed: {error}"));
                    // The window is in front of the app: say it there.
                    let _ = window.set_title(&error);
                    service::sign_in_failed(&app, &id, &error);
                }
            }
        }
    });
    Ok(())
}
