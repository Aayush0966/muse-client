// Signing in to muse.ai inside an embedded browser tab of the main app window.
// The tab shares the account's private profile, stays inside the app, and
// closes automatically once the login is adopted.
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use serde_json::json;
use tauri::{AppHandle, Emitter, EventTarget, Manager, WebviewUrl};
use url::Url;

use super::{login, service};
use crate::{debug, pages};

/// Active embedded sign-in tab ID per sanitized account ID.
static SIGNIN_TABS: LazyLock<Mutex<HashMap<String, String>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(crate) fn is_signin_tab(tab_id: &str) -> bool {
    SIGNIN_TABS
        .lock()
        .map(|map| map.values().any(|id| id == tab_id))
        .unwrap_or(false)
}

pub(crate) fn forget_tab(tab_id: &str) {
    if let Ok(mut map) = SIGNIN_TABS.lock() {
        map.retain(|_, id| id != tab_id);
    }
}

/// Close one account's embedded sign-in tab, or all of them.
/// Safe to call from any thread (including the GTK main thread on window destroy).
pub fn close(app: &AppHandle, id: Option<&str>) {
    let to_close: Vec<(String, String)> = match SIGNIN_TABS.lock() {
        Ok(mut map) => match id {
            Some(account) => {
                let account = crate::sanitize_id(account);
                map.remove(&account)
                    .map(|tab| vec![(account, tab)])
                    .unwrap_or_default()
            }
            None => map.drain().collect(),
        },
        Err(_) => Vec::new(),
    };
    for (account, tab_id) in to_close {
        debug::account_event(app, &account, "signin", &format!("closing embedded tab {tab_id}"));
        let app = app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            if let Err(e) = pages::close(&app, &tab_id) {
                debug::account_event(&app, &account, "signin", &format!("close tab {tab_id}: {e}"));
            }
        });
    }
}

fn reveal_tab(app: &AppHandle, account: &str, tab_id: &str) {
    let _ = app.emit_to(
        EventTarget::webview("main"),
        "app://reveal",
        json!({ "tab_id": tab_id, "account_id": account }),
    );
}

/// Open an embedded browser tab inside the main window, signed out of muse.ai
/// so the user picks who to be, and watch for the login. Never call it from the
/// main thread.
pub async fn open(app: &AppHandle, id: &str) -> Result<(), String> {
    let id = crate::sanitize_id(id);
    let existing = SIGNIN_TABS
        .lock()
        .ok()
        .and_then(|map| map.get(&id).cloned());
    if let Some(tab_id) = existing {
        if app.get_webview(&crate::webview_label(&tab_id)).is_some()
            && pages::all(app).iter().any(|p| p.id == tab_id)
        {
            debug::account_event(app, &id, "signin", &format!("tab {tab_id} already open, revealing"));
            let app_clone = app.clone();
            let tab_clone = tab_id.clone();
            let _ = tauri::async_runtime::spawn_blocking(move || {
                let _ = pages::show(&app_clone, &tab_clone);
                if let Some(wv) = app_clone.get_webview(&crate::webview_label(&tab_clone)) {
                    let _ = wv.set_focus();
                }
            })
            .await;
            reveal_tab(app, &id, &tab_id);
            return Ok(());
        }
        forget_tab(&tab_id);
    }

    debug::account_event(app, &id, "signin", "opening embedded browser tab");
    let muse: Url = crate::MUSE_URL.parse().map_err(|e: url::ParseError| e.to_string())?;
    let blank: Url = "about:blank".parse().map_err(|e: url::ParseError| e.to_string())?;

    let app_for_open = app.clone();
    let id_for_open = id.clone();
    let muse_for_open = muse.clone();
    let tab_id = tauri::async_runtime::spawn_blocking(move || -> Result<String, String> {
        let below = pages::shown_tab(&app_for_open, &id_for_open);
        let session = service::current_session(&app_for_open, &id_for_open);
        let tab_id = pages::open_url(
            &app_for_open,
            &id_for_open,
            session.as_deref(),
            WebviewUrl::External(blank),
            None,
            true,
            Some(&below),
            true,
        )?;
        if let Ok(mut map) = SIGNIN_TABS.lock() {
            map.insert(id_for_open.clone(), tab_id.clone());
        }
        if let Some(wv) = app_for_open.get_webview(&crate::webview_label(&tab_id)) {
            let stale = wv.cookies_for_url(muse_for_open.clone()).unwrap_or_default();
            debug::account_event(
                &app_for_open,
                &id_for_open,
                "signin",
                &format!("clearing {} stale cookie(s) in {tab_id}", stale.len()),
            );
            for cookie in stale {
                let _ = wv.delete_cookie(cookie);
            }
            if let Err(e) = wv.navigate(muse_for_open.clone()) {
                debug::error(&format!("signin navigate {tab_id}: {e}"));
                forget_tab(&tab_id);
                let _ = pages::close(&app_for_open, &tab_id);
                return Err(e.to_string());
            }
            let _ = wv.set_focus();
        }
        debug::account_event(
            &app_for_open,
            &id_for_open,
            "signin",
            &format!("opened embedded tab {tab_id} at {}", debug::safe_url(&muse_for_open)),
        );
        Ok(tab_id)
    })
    .await
    .map_err(|e| e.to_string())??;

    reveal_tab(app, &id, &tab_id);

    let (app, id) = (app.clone(), id);
    tauri::async_runtime::spawn(async move {
        let mut tried = String::new();
        loop {
            tokio::time::sleep(Duration::from_millis(1500)).await;
            let active = SIGNIN_TABS
                .lock()
                .ok()
                .and_then(|map| map.get(&id).cloned());
            if active.as_deref() != Some(tab_id.as_str()) {
                debug::account_event(&app, &id, "signin", "watcher stopped: tab replaced or closed");
                return;
            }
            let Some(wv) = app.get_webview(&crate::webview_label(&tab_id)) else {
                debug::account_event(&app, &id, "signin", "watcher stopped: embedded tab gone");
                forget_tab(&tab_id);
                return;
            };
            let cookies = wv.cookies_for_url(muse.clone()).unwrap_or_default();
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
                    debug::account_event(&app, &id, "signin", "login adopted, closing embedded tab");
                    close(&app, Some(&id));
                    return;
                }
                Err(error) => {
                    debug::error(&format!("signin adopt failed: {error}"));
                    service::sign_in_failed(&app, &id, &error);
                }
            }
        }
    });
    Ok(())
}
