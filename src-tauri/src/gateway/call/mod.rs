// Native official Muse voice calls (Cosmos WebRTC over RFC 4571 ICE-TCP).
// One active call across the app at a time; emits `call://state` to both the
// account's chat page and the main window.
mod audio;
mod opus;
mod rtc;
pub mod thrift;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde::Serialize;
use tauri::{AppHandle, Emitter, EventTarget, Manager};
use tokio::sync::watch;

use super::service;
use rtc::CallSignal;

#[derive(Serialize, Clone, Debug, PartialEq)]
pub(crate) struct CallView {
    pub account: String,
    pub muse: String,
    /// "idle", "connecting", "active", "ending", "error"
    pub phase: &'static str,
    pub muted: bool,
    pub since_ms: Option<i64>,
    pub speaking: bool,
    pub error: Option<String>,
}

struct ActiveCall {
    view: Mutex<CallView>,
    muted: Arc<AtomicBool>,
    stop: watch::Sender<bool>,
}

#[derive(Default)]
pub(crate) struct VoiceCalls(Mutex<Option<Arc<ActiveCall>>>);

fn emit(app: &AppHandle, view: Option<&CallView>, account: &str) {
    let _ = app.emit_to(EventTarget::webview(crate::webview_label(account)), "call://state", view);
    let _ = app.emit_to(EventTarget::webview("main"), "call://state", view);
}

fn current(app: &AppHandle) -> Option<Arc<ActiveCall>> {
    app.state::<VoiceCalls>().0.lock().ok().and_then(|g| g.clone())
}

/// Called on app exit so a call never stays admitted after quitting.
pub(crate) fn shut(app: &AppHandle) {
    if let Some(active) = current(app) {
        let _ = active.stop.send(true);
    }
}

/// Stop any active call for `account` (or any account when `None`).
pub(crate) fn stop_if(app: &AppHandle, account: Option<&str>) {
    if let Some(active) = current(app) {
        let matches = account.is_none_or(|id| {
            active.view.lock().ok().is_some_and(|v| v.account == id)
        });
        if matches {
            let _ = active.stop.send(true);
        }
    }
}

#[tauri::command]
pub(crate) fn call_state(app: AppHandle, webview: tauri::Webview) -> std::result::Result<Option<CallView>, String> {
    let id = service::own(&webview)?;
    Ok(current(&app).and_then(|active| {
        let view = active.view.lock().ok()?.clone();
        (view.account == id).then_some(view)
    }))
}

#[tauri::command]
pub(crate) async fn call_start(app: AppHandle, webview: tauri::Webview) -> std::result::Result<(), String> {
    let id = service::own(&webview)?;
    if !opus::available() {
        return Err("Voice calls require libopus installed when building.".into());
    }
    if !service::signed_in(&id) {
        return Err("Sign this Muse in first.".into());
    }
    // End dictation if running so the microphone isn't held twice.
    service::stop_mic_for_call(&app);

    let muse = service::status(&app, &id)
        .3
        .unwrap_or_else(|| crate::account_label(&app, &id));
    let gateway = service::connected(&app, &id).await.map_err(|e| e.to_string())?;

    let (stop_tx, stop_rx) = watch::channel(false);
    let muted = Arc::new(AtomicBool::new(false));
    let initial = CallView {
        account: id.clone(),
        muse,
        phase: "connecting",
        muted: false,
        since_ms: None,
        speaking: false,
        error: None,
    };
    let active = Arc::new(ActiveCall {
        view: Mutex::new(initial.clone()),
        muted: muted.clone(),
        stop: stop_tx,
    });

    {
        let state = app.state::<VoiceCalls>();
        let mut slot = state.0.lock().map_err(|e| e.to_string())?;
        if let Some(existing) = slot.as_ref() {
            let busy = existing
                .view
                .lock()
                .ok()
                .is_some_and(|v| matches!(v.phase, "connecting" | "active" | "ending"));
            if busy {
                return Err("A voice call is already running. End it first.".into());
            }
        }
        *slot = Some(active.clone());
    }
    emit(&app, Some(&initial), &id);

    let app_run = app.clone();
    let id_run = id.clone();
    tauri::async_runtime::spawn(async move {
        let active_sig = active.clone();
        let app_sig = app_run.clone();
        let id_sig = id_run.clone();
        let result = rtc::run_cosmos_call(gateway, muted, stop_rx, move |sig| {
            let next = {
                let mut v = active_sig.view.lock().unwrap_or_else(|e| e.into_inner());
                match sig {
                    CallSignal::Active => {
                        v.phase = "active";
                        v.since_ms = Some(thrift::now_utc_ms());
                        v.error = None;
                    }
                    CallSignal::Speaking(s) => {
                        if v.speaking == s {
                            return;
                        }
                        v.speaking = s;
                    }
                }
                v.clone()
            };
            emit(&app_sig, Some(&next), &id_sig);
        })
        .await;

        match result {
            Ok(()) => {
                if let Ok(mut slot) = app_run.state::<VoiceCalls>().0.lock() {
                    if slot.as_ref().is_some_and(|a| Arc::ptr_eq(a, &active)) {
                        *slot = None;
                    }
                }
                emit(&app_run, None, &id_run);
            }
            Err(error) => {
                crate::debug::error(&format!("Muse voice call failed: {error}"));
                let failed_view = {
                    let mut v = active.view.lock().unwrap_or_else(|e| e.into_inner());
                    v.phase = "error";
                    v.speaking = false;
                    v.error = Some(error.to_string());
                    v.clone()
                };
                emit(&app_run, Some(&failed_view), &id_run);
            }
        }
    });

    Ok(())
}

#[tauri::command]
pub(crate) fn call_stop(app: AppHandle, webview: tauri::Webview) -> std::result::Result<(), String> {
    let id = service::own(&webview)?;
    let Some(active) = current(&app) else {
        emit(&app, None, &id);
        return Ok(());
    };
    let next = {
        let mut v = active.view.lock().unwrap_or_else(|e| e.into_inner());
        if v.account != id {
            return Ok(());
        }
        if v.phase == "error" {
            drop(v);
            if let Ok(mut slot) = app.state::<VoiceCalls>().0.lock() {
                *slot = None;
            }
            emit(&app, None, &id);
            return Ok(());
        }
        v.phase = "ending";
        v.speaking = false;
        v.clone()
    };
    emit(&app, Some(&next), &id);
    let _ = active.stop.send(true);
    Ok(())
}

#[tauri::command]
pub(crate) fn call_mute(app: AppHandle, webview: tauri::Webview, muted: bool) -> std::result::Result<bool, String> {
    let id = service::own(&webview)?;
    let active = current(&app).ok_or("no active call")?;
    let next = {
        let mut v = active.view.lock().unwrap_or_else(|e| e.into_inner());
        if v.account != id {
            return Err("no active call in this chat".into());
        }
        v.muted = muted;
        active.muted.store(muted, Ordering::Relaxed);
        v.clone()
    };
    emit(&app, Some(&next), &id);
    Ok(muted)
}
