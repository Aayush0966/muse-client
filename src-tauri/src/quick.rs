// Quick ask: Ctrl+Shift+Space (Cmd+Shift+Space on macOS) opens a small
// window over whatever you are doing. Pick a Muse, type, Enter: the question
// goes to that Muse's open chat (same instructions and approvals as typing it
// there) and the answer shows in the window. Escape or clicking away hides it;
// a question still waiting keeps waiting, and the answer is there when the
// window comes back.
use tauri::{AppHandle, Emitter, EventTarget, Manager, WebviewUrl, WebviewWindowBuilder};

pub(crate) const LABEL: &str = "quick";

/// Show the window, or hide it when it is already in front.
pub(crate) fn toggle(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(LABEL) {
        let shown = window.is_visible().unwrap_or(false) && window.is_focused().unwrap_or(false);
        if shown {
            let _ = window.hide();
        } else {
            let _ = window.center();
            let _ = window.show();
            let _ = window.set_focus();
            let _ = app.emit_to(EventTarget::webview(LABEL), "quick://shown", ());
        }
        return;
    }
    let built = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("quick.html".into()))
        .title("Ask Muse")
        .inner_size(660.0, 440.0)
        .min_inner_size(480.0, 200.0)
        .decorations(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(true)
        .center()
        .focused(true)
        .build();
    match built {
        Ok(window) => {
            let handle = window.clone();
            window.on_window_event(move |event| {
                // Clicking away puts it away, like a launcher.
                if let tauri::WindowEvent::Focused(false) = event {
                    let _ = handle.hide();
                }
            });
        }
        Err(e) => crate::debug::error(&format!("quick ask window: {e}")),
    }
}

/// The main window is gone: a hidden quick window must not keep the app alive.
pub(crate) fn close(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = window.destroy();
    }
}

/// Only the quick window may use these commands.
fn mine(webview: &tauri::Webview) -> Result<(), String> {
    let local = webview.url().is_ok_and(|u| u.path() == "/quick.html" && u.scheme() != "https");
    if webview.label() == LABEL && local { Ok(()) } else { Err("only the quick ask window may do this".into()) }
}

#[tauri::command]
pub(crate) fn quick_accounts(app: AppHandle, webview: tauri::Webview) -> Result<Vec<serde_json::Value>, String> {
    mine(&webview)?;
    Ok(crate::gateway::service::quick_accounts(&app))
}

#[tauri::command]
pub(crate) async fn quick_ask(app: AppHandle, webview: tauri::Webview, account: String, text: String) -> Result<serde_json::Value, String> {
    mine(&webview)?;
    let text = text.trim();
    if text.is_empty() {
        return Err("type a question first".into());
    }
    crate::gateway::service::quick_ask(&app, &account, text).await
}

#[tauri::command]
pub(crate) fn quick_status(app: AppHandle, webview: tauri::Webview, account: String) -> Result<serde_json::Value, String> {
    mine(&webview)?;
    Ok(crate::gateway::service::quick_status(&app, &account))
}

/// Open the main window on this Muse's chat.
#[tauri::command]
pub(crate) fn quick_open(app: AppHandle, webview: tauri::Webview, account: String) -> Result<(), String> {
    mine(&webview)?;
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = window.hide();
    }
    if let Some(window) = app.get_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
    app.emit_to(EventTarget::webview("main"), "quick://open", account).map_err(|e| e.to_string())
}

#[tauri::command]
pub(crate) fn quick_hide(app: AppHandle, webview: tauri::Webview) -> Result<(), String> {
    mine(&webview)?;
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = window.hide();
    }
    Ok(())
}
