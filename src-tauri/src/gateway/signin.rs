// Signing in to muse.ai in a window of its own. The window uses the account's
// private profile, has no access to the app, and closes once the login works.
use std::time::Duration;

use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};
use url::Url;

use super::{login, service};

pub fn label(id: &str) -> String {
    format!("signin-{id}")
}

/// Close one account's sign-in window, or all of them.
pub fn close(app: &AppHandle, id: Option<&str>) {
    let only = id.map(label);
    for (name, window) in app.webview_windows() {
        if only.as_ref().map_or(name.starts_with("signin-"), |o| *o == name) {
            let _ = window.close();
        }
    }
}

/// Open the window, signed out of muse.ai so the user picks who to be, and
/// watch for the login. Never call it from the main thread.
pub async fn open(app: &AppHandle, id: &str) -> Result<(), String> {
    let label = label(id);
    if let Some(window) = app.get_webview_window(&label) {
        return window.set_focus().map_err(|e| e.to_string());
    }
    let muse: Url = crate::MUSE_URL.parse().map_err(|e: url::ParseError| e.to_string())?;
    let blank: Url = "about:blank".parse().map_err(|e: url::ParseError| e.to_string())?;
    let window = WebviewWindowBuilder::new(app, &label, WebviewUrl::External(blank))
        .title(format!("Sign in to Muse: {}", crate::account_label(app, id)))
        .inner_size(560.0, 780.0)
        .data_directory(crate::profile_dir(app, id)?)
        .build()
        .map_err(|e| e.to_string())?;
    for cookie in window.cookies_for_url(muse.clone()).unwrap_or_default() {
        let _ = window.delete_cookie(cookie);
    }
    window.navigate(muse.clone()).map_err(|e| e.to_string())?;

    let (app, id) = (app.clone(), id.to_string());
    tauri::async_runtime::spawn(async move {
        let mut tried = String::new();
        loop {
            tokio::time::sleep(Duration::from_millis(1500)).await;
            let Some(window) = app.get_webview_window(&label) else { return };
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
                    let _ = window.close();
                    return;
                }
                Err(error) => {
                    // The window is in front of the app: say it there.
                    let _ = window.set_title(&error);
                    service::sign_in_failed(&app, &id, &error);
                }
            }
        }
    });
    Ok(())
}
