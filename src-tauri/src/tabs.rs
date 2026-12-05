// Per-tab state for the sidebar Tabs panel and the pane tab strips. A tab
// is an account's chat (id = account id) or a page tab (pages.rs). Kept per
// tab: when the bridge last acted on it ("Muse is working"), whether the
// user has taken it over (the bridge then refuses to act on it; BRIDGE.md),
// whether Muse opened it and the user has not looked yet, and a "Muse
// needs you" request. In memory only; it resets when the app restarts.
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
    /// Like last_action, but never cleared: picks an account's default tab.
    last_used: Option<Instant>,
    takeover: bool,
    title: Option<String>,
    by_muse: bool,
    unseen: bool,
    attention: Option<String>,
}

#[derive(Default)]
struct Inner {
    tabs: HashMap<String, Tab>,
    /// The tab the bridge acted on most recently.
    muse_tab: Option<String>,
    /// "Take over all": Muse may not open new tabs either.
    all_paused: bool,
}

#[derive(Default)]
pub(crate) struct Tabs(Mutex<Inner>);

#[derive(Serialize)]
pub(crate) struct TabStatus {
    /// The account id for a chat tab, "page-<n>" for a page tab.
    tab_id: String,
    /// "chat" or "page".
    kind: &'static str,
    /// The account the tab belongs to.
    account_id: String,
    url: String,
    title: Option<String>,
    working: bool,
    /// Milliseconds until `working` turns false (0 when not working).
    working_ms_left: u64,
    takeover: bool,
    muse_here: bool,
    /// The tab its account's pane shows.
    shown: bool,
    /// Muse opened this tab.
    by_muse: bool,
    /// Muse opened it and the user has not opened it since.
    unseen: bool,
    /// "Muse needs you" message, until the user opens the tab.
    attention: Option<String>,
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
        tab.last_used = tab.last_action;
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

/// Refuses to open a new tab while the user has paused every tab.
pub(crate) fn may_open(app: &AppHandle) -> Result<(), &'static str> {
    match with(app, |inner| inner.all_paused) {
        Some(false) => Ok(()),
        Some(true) => Err(TAKEOVER_ERROR),
        None => Err("could not read tab state"),
    }
}

/// A new page tab: `unseen` marks one opened in the background.
pub(crate) fn page_opened(app: &AppHandle, id: &str, by_muse: bool, unseen: bool) {
    with(app, |inner| {
        let tab = inner.tabs.entry(id.to_string()).or_default();
        tab.by_muse = by_muse;
        tab.unseen = unseen;
    });
    changed(app);
}

/// The user opened the tab: clear "new" and "Muse needs you".
pub(crate) fn seen(app: &AppHandle, id: &str) {
    with(app, |inner| {
        if let Some(tab) = inner.tabs.get_mut(id) {
            tab.unseen = false;
            tab.attention = None;
        }
    });
    changed(app);
}

pub(crate) fn forget(app: &AppHandle, id: &str) {
    with(app, |inner| {
        inner.tabs.remove(id);
        if inner.muse_tab.as_deref() == Some(id) {
            inner.muse_tab = None;
        }
    });
    changed(app);
}

/// Muse asks the user to look at a tab.
pub(crate) fn request_attention(app: &AppHandle, id: &str, message: String) {
    with(app, |inner| {
        inner.tabs.entry(id.to_string()).or_default().attention = Some(message);
    });
    changed(app);
}

/// The bridge acted on this tab within the last few seconds.
pub(crate) fn is_working(app: &AppHandle, id: &str) -> bool {
    with(app, |inner| {
        inner.tabs.get(id).and_then(|t| t.last_action).is_some_and(|at| at.elapsed() < WORKING_FOR)
    })
    .unwrap_or(false)
}

/// Of `candidates`, the tab the bridge used most recently, if any.
pub(crate) fn last_used(app: &AppHandle, candidates: &[String]) -> Option<String> {
    with(app, |inner| {
        candidates
            .iter()
            .filter_map(|id| inner.tabs.get(id).and_then(|t| t.last_used).map(|at| (at, id)))
            .max()
            .map(|(_, id)| id.clone())
    })
    .flatten()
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
    // Labels are "muse-<tab id>" (lib.rs webview_label).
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
    let mut accounts: Vec<String> = app
        .state::<super::AppState>()
        .known_ids
        .lock()
        .map_err(|e| e.to_string())?
        .iter()
        .cloned()
        .collect();
    accounts.sort();
    // (tab id, account, kind, shown): each chat, then its page tabs.
    let pages = super::pages::all(&app);
    let mut list: Vec<(String, String, &'static str, bool)> = Vec::new();
    for account in &accounts {
        let shown = super::pages::shown_tab(&app, account);
        list.push((account.clone(), account.clone(), "chat", shown == *account));
        for page in pages.iter().filter(|p| p.account == *account) {
            list.push((page.id.clone(), account.clone(), "page", shown == page.id));
        }
    }
    // Read URLs before taking the tabs lock (no lock is held across calls).
    let urls: Vec<String> = list
        .iter()
        .map(|(id, ..)| {
            super::webview_for(&app, id)
                .and_then(|wv| wv.url().map_err(|e| e.to_string()))
                .map(|u| u.to_string())
                .unwrap_or_default()
        })
        .collect();
    let now = Instant::now();
    with(&app, |inner| {
        // Forget closed tabs and removed accounts.
        inner.tabs.retain(|id, _| list.iter().any(|(t, ..)| t == id));
        if inner.muse_tab.as_ref().is_some_and(|id| !list.iter().any(|(t, ..)| t == id)) {
            inner.muse_tab = None;
        }
        list.iter()
            .zip(urls)
            .map(|((id, account, kind, shown), url)| {
                let tab = inner.tabs.get(id);
                let left = tab
                    .and_then(|t| t.last_action)
                    .map(|at| WORKING_FOR.saturating_sub(now.duration_since(at)))
                    .unwrap_or_default();
                let takeover = tab.is_some_and(|t| t.takeover);
                let working = !takeover && !left.is_zero();
                TabStatus {
                    tab_id: id.clone(),
                    kind,
                    account_id: account.clone(),
                    url,
                    title: tab.and_then(|t| t.title.clone()),
                    working,
                    working_ms_left: if working { left.as_millis() as u64 } else { 0 },
                    takeover,
                    muse_here: inner.muse_tab.as_deref() == Some(id.as_str()),
                    shown: *shown,
                    by_muse: tab.is_some_and(|t| t.by_muse),
                    unseen: tab.is_some_and(|t| t.unseen),
                    attention: tab.and_then(|t| t.attention.clone()),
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
            if on {
                tab.attention = None;
            }
        }
    });
    changed(app);
}

/// "Take over": the bridge refuses actions on this tab until `release_tab`.
/// `tab_id` is an account id (its chat) or a page tab id.
#[tauri::command]
pub(crate) fn take_over_tab(app: AppHandle, tab_id: String) {
    set_takeover(&app, &[super::sanitize_id(&tab_id)], true);
}

/// "Done": hand the tab back to Muse.
#[tauri::command]
pub(crate) fn release_tab(app: AppHandle, tab_id: String) {
    set_takeover(&app, &[super::sanitize_id(&tab_id)], false);
}

/// "Take over all" (on = true) / "Resume all" (on = false).
#[tauri::command]
pub(crate) async fn set_all_takeover(app: AppHandle, on: bool) -> Result<(), String> {
    let mut ids: Vec<String> = app
        .state::<super::AppState>()
        .known_ids
        .lock()
        .map_err(|e| e.to_string())?
        .iter()
        .cloned()
        .collect();
    ids.extend(super::pages::all(&app).into_iter().map(|p| p.id));
    with(&app, |inner| inner.all_paused = on);
    set_takeover(&app, &ids, on);
    Ok(())
}
