// Per-tab state for the sidebar Tabs panel: when the bridge last acted on
// each account's webview ("Muse is working"), and whether the user has
// taken the tab over (the bridge then refuses to act on it; BRIDGE.md).
// In memory only; it resets when the app restarts.
//
// No polling loop: every change emits `tabs://changed`, and the sidebar
// re-reads `get_tabs_status`, scheduling one re-read for when a "working"
// state expires.
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

/// A tab shows "Muse is working" this long after the last bridge action.
const WORKING_FOR: Duration = Duration::from_secs(5);
pub(crate) const TAKEOVER_ERROR: &str = "tab is in user takeover";
const CHANGED_EVENT: &str = "tabs://changed";

#[derive(Default)]
struct Tab {
    last_action: Option<Instant>,
    takeover: bool,
    title: Option<String>,
}

#[derive(Default)]
struct Inner {
    tabs: HashMap<String, Tab>,
    /// The tab the bridge acted on most recently.
    muse_tab: Option<String>,
}

#[derive(Default)]
pub(crate) struct Tabs(Mutex<Inner>);

#[derive(Serialize)]
pub(crate) struct TabStatus {
    account_id: String,
    url: String,
    title: Option<String>,
    working: bool,
    /// Milliseconds until `working` turns false (0 when not working).
    working_ms_left: u64,
    takeover: bool,
    muse_here: bool,
}

fn changed(app: &AppHandle) {
    let _ = app.emit(CHANGED_EVENT, ());
}

fn with<T>(app: &AppHandle, f: impl FnOnce(&mut Inner) -> T) -> Option<T> {
    let state = app.state::<Tabs>();
    let mut inner = state.0.lock().ok()?;
    Some(f(&mut inner))
}

/// Called by the bridge before it acts on `id`: refuses while the user has
/// the tab, otherwise records the action. Check and record happen under
/// one lock, so a takeover cannot slip in between them.
pub(crate) fn begin_action(app: &AppHandle, id: &str) -> Result<(), &'static str> {
    let allowed = with(app, |inner| {
        let tab = inner.tabs.entry(id.to_string()).or_default();
        if tab.takeover {
            return false;
        }
        tab.last_action = Some(Instant::now());
        inner.muse_tab = Some(id.to_string());
        true
    })
    .ok_or("could not read tab state")?;
    if !allowed {
        return Err(TAKEOVER_ERROR);
    }
    changed(app);
    Ok(())
}

/// Called by the bridge after an action on `id` succeeded, so a slow
/// action keeps the tab "working" for the full window after it finishes.
pub(crate) fn finish_action(app: &AppHandle, id: &str) {
    with(app, |inner| {
        if let Some(tab) = inner.tabs.get_mut(id) {
            tab.last_action = Some(Instant::now());
        }
    });
    changed(app);
}

pub(crate) fn in_takeover(app: &AppHandle, id: &str) -> bool {
    with(app, |inner| inner.tabs.get(id).is_some_and(|t| t.takeover)).unwrap_or(false)
}

pub(crate) fn takeover_ids(app: &AppHandle) -> Vec<String> {
    let mut ids = with(app, |inner| {
        inner
            .tabs
            .iter()
            .filter(|(_, t)| t.takeover)
            .map(|(id, _)| id.clone())
            .collect::<Vec<_>>()
    })
    .unwrap_or_default();
    ids.sort();
    ids
}

/// Webview hooks: remember the page title, and refresh the panel on loads.
pub(crate) fn title_changed(app: &AppHandle, label: &str, title: String) {
    let Some(id) = label.strip_prefix("muse-") else { return };
    with(app, |inner| {
        inner.tabs.entry(id.to_string()).or_default().title = Some(title);
    });
    changed(app);
}

pub(crate) fn page_loaded(app: &AppHandle) {
    changed(app);
}

#[tauri::command]
pub(crate) async fn get_tabs_status(app: AppHandle) -> Result<Vec<TabStatus>, String> {
    let mut known: Vec<String> = app
        .state::<super::AppState>()
        .known_ids
        .lock()
        .map_err(|e| e.to_string())?
        .iter()
        .cloned()
        .collect();
    known.sort();
    // Read URLs before taking the tabs lock (no lock is held across calls).
    let urls: Vec<String> = known
        .iter()
        .map(|id| {
            super::webview_for(&app, id)
                .and_then(|wv| wv.url().map_err(|e| e.to_string()))
                .map(|u| u.to_string())
                .unwrap_or_default()
        })
        .collect();
    let now = Instant::now();
    with(&app, |inner| {
        // Forget removed accounts.
        inner.tabs.retain(|id, _| known.contains(id));
        if inner.muse_tab.as_ref().is_some_and(|id| !known.contains(id)) {
            inner.muse_tab = None;
        }
        known
            .iter()
            .zip(urls)
            .map(|(id, url)| {
                let tab = inner.tabs.get(id);
                let left = tab
                    .and_then(|t| t.last_action)
                    .map(|at| WORKING_FOR.saturating_sub(now.duration_since(at)))
                    .unwrap_or_default();
                let takeover = tab.is_some_and(|t| t.takeover);
                let working = !takeover && !left.is_zero();
                TabStatus {
                    account_id: id.clone(),
                    url,
                    title: tab.and_then(|t| t.title.clone()),
                    working,
                    working_ms_left: if working { left.as_millis() as u64 } else { 0 },
                    takeover,
                    muse_here: inner.muse_tab.as_deref() == Some(id.as_str()),
                }
            })
            .collect()
    })
    .ok_or_else(|| "could not read tab state".to_string())
}

fn set_takeover(app: &AppHandle, ids: &[String], on: bool) {
    with(app, |inner| {
        for id in ids {
            let tab = inner.tabs.entry(id.clone()).or_default();
            tab.takeover = on;
            // Taking over ends "working" at once; Done starts from Idle.
            tab.last_action = None;
        }
    });
    changed(app);
}

/// "Take over": the bridge refuses actions on this tab until `release_tab`.
#[tauri::command]
pub(crate) fn take_over_tab(app: AppHandle, account_id: String) {
    set_takeover(&app, &[super::sanitize_id(&account_id)], true);
}

/// "Done": hand the tab back to Muse.
#[tauri::command]
pub(crate) fn release_tab(app: AppHandle, account_id: String) {
    set_takeover(&app, &[super::sanitize_id(&account_id)], false);
}

/// "Take over all" (on = true) / "Resume all" (on = false).
#[tauri::command]
pub(crate) async fn set_all_takeover(app: AppHandle, on: bool) -> Result<(), String> {
    let ids: Vec<String> = app
        .state::<super::AppState>()
        .known_ids
        .lock()
        .map_err(|e| e.to_string())?
        .iter()
        .cloned()
        .collect();
    set_takeover(&app, &ids, on);
    Ok(())
}
