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
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager};

/// A tab shows "Muse is working" this long after the last bridge action.
const WORKING_FOR: Duration = Duration::from_secs(5);
const MONITOR_INTERVAL: Duration = Duration::from_millis(1000);
const STATUS_PROBE_TIMEOUT: Duration = Duration::from_millis(500);
const STATUS_JS: &str = include_str!("muse_status.js");
pub(crate) const TAKEOVER_ERROR: &str = "tab is in user takeover";
pub(crate) const CLAIMED_ERROR: &str = "tab is claimed by the other Muse";
const CHANGED_EVENT: &str = "tabs://changed";

#[derive(Default)]
struct Tab {
    last_action: Option<Instant>,
    /// Like last_action, but never cleared: picks an account's default tab.
    last_used: Option<Instant>,
    /// Live working signal extracted from the https://muse.ai chat DOM.
    web_working: bool,
    /// When the current stretch of web work began, and how many samples in a
    /// row have been idle since.
    web_since: Option<Instant>,
    idle_samples: u8,
    /// The permission question the chat is showing, if any.
    approval: Option<String>,
    /// The last question notified, so a re-render doesn't notify twice.
    notified: Option<(String, Instant)>,
    /// Assistant/Muse name extracted from the account's https://muse.ai chat.
    muse_name: Option<String>,
    takeover: bool,
    title: Option<String>,
    by_muse: bool,
    unseen: bool,
    attention: Option<String>,
    /// A chat's title changed while nobody was looking at it.
    unread: bool,
    /// The agent (account id) that claimed this tab (agents.rs).
    claimed_by: Option<String>,
}

#[derive(Default)]
struct Inner {
    tabs: HashMap<String, Tab>,
    /// Per-Muse tab the bridge acted on most recently (`muse_account_id -> tab_id`).
    muse_tabs: HashMap<String, String>,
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
    /// Account id of the Muse currently marked as here on this tab.
    muse_by: Option<String>,
    /// Assistant/Muse name extracted from this account's Muse chat, if found.
    muse_name: Option<String>,
    /// The tab its account's pane shows.
    shown: bool,
    /// Muse opened this tab.
    by_muse: bool,
    /// Muse opened it and the user has not opened it since.
    unseen: bool,
    /// "Muse needs you" message, until the user opens the tab.
    attention: Option<String>,
    /// A page tab sleeping to save memory; it wakes when used.
    asleep: bool,
    /// The chat changed while the user was not looking (tray dot).
    unread: bool,
    /// The agent (account id) that claimed the tab, if any.
    claimed_by: Option<String>,
    /// The chat is waiting for the user to allow something.
    approval: Option<String>,
    /// A chat tab showing the light chat rather than the website.
    light: bool,
}

pub(crate) fn changed(app: &AppHandle) {
    let _ = app.emit(CHANGED_EVENT, ());
    super::tray::refresh(app, needs_user(app));
}

/// Something in a tab is waiting for the user: a new tab Muse opened, a
/// "Muse needs you" request, or a chat that changed out of sight.
pub(crate) fn needs_user(app: &AppHandle) -> bool {
    super::approvals::waiting(app)
        || with(app, |inner| {
            inner
                .tabs
                .values()
                .any(|t| t.unread || t.attention.is_some() || t.approval.is_some() || t.unseen)
        })
        .unwrap_or(false)
}

fn event(kind: &str, data: serde_json::Value) {
    super::bridge::publish(kind, data);
}

fn with<T>(app: &AppHandle, f: impl FnOnce(&mut Inner) -> T) -> Option<T> {
    let state = app.state::<Tabs>();
    let mut inner = state.0.lock().ok()?;
    Some(f(&mut inner))
}

/// Called by the bridge before it acts on `id`: refuses while the user has
/// the tab, otherwise records the action. Check and record happen under
/// one lock, so a takeover cannot slip in between them.
pub(crate) fn begin_action(
    app: &AppHandle,
    id: &str,
    agent: Option<&str>,
) -> Result<(), &'static str> {
    let actor = agent
        .map(str::to_string)
        .unwrap_or_else(|| super::pages::account_of(app, id).unwrap_or_else(|| id.to_string()));
    let verdict = with(app, |inner| {
        let tab = inner.tabs.entry(id.to_string()).or_default();
        if tab.takeover {
            return Err(TAKEOVER_ERROR);
        }
        if tab.claimed_by.as_deref().is_some_and(|owner| Some(owner) != agent) {
            return Err(CLAIMED_ERROR);
        }
        tab.last_action = Some(Instant::now());
        tab.last_used = tab.last_action;
        inner.muse_tabs.insert(actor, id.to_string());
        Ok(())
    })
    .ok_or("could not read tab state")?;
    verdict?;
    super::pages::touch(app, &[id.to_string()]);
    changed(app);
    Ok(())
}

/// Claim a tab for one agent, so the other Muse's actions on it get 409.
/// Returns the current owner when someone else holds it.
pub(crate) fn claim(app: &AppHandle, id: &str, agent: &str) -> Result<(), String> {
    let result = with(app, |inner| {
        let tab = inner.tabs.entry(id.to_string()).or_default();
        match &tab.claimed_by {
            Some(owner) if owner != agent => Err(owner.clone()),
            _ => {
                tab.claimed_by = Some(agent.to_string());
                Ok(())
            }
        }
    })
    .ok_or_else(|| "could not read tab state".to_string())?;
    if result.is_ok() {
        event("claimed", serde_json::json!({"tab_id": id, "agent": agent}));
        changed(app);
    }
    result.map_err(|owner| format!("tab {id} is claimed by {owner}"))
}

/// Release a claim. Only its owner can, unless `force` (the user).
pub(crate) fn unclaim(app: &AppHandle, id: &str, agent: Option<&str>) -> Result<(), String> {
    let ok = with(app, |inner| match inner.tabs.get_mut(id) {
        Some(tab) if agent.is_none() || tab.claimed_by.as_deref() == agent => {
            tab.claimed_by = None;
            true
        }
        Some(tab) => tab.claimed_by.is_none(),
        None => true,
    })
    .unwrap_or(false);
    if !ok {
        return Err(format!("tab {id} is claimed by another agent"));
    }
    event("released", serde_json::json!({"tab_id": id}));
    changed(app);
    Ok(())
}

/// A page tab went to sleep or woke up (pages.rs).
pub(crate) fn slept(app: &AppHandle, id: &str, asleep: bool) {
    event(if asleep { "tab_asleep" } else { "tab_woke" }, serde_json::json!({"tab_id": id}));
    changed(app);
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

/// Call a specific Muse (`agent`) to work on tab `id`: clears takeover,
/// sets `muse_here` and `last_used` on `id`, and touches sleep timer.
pub(crate) fn summon(app: &AppHandle, id: &str, agent: &str) {
    with(app, |inner| {
        let tab = inner.tabs.entry(id.to_string()).or_default();
        tab.takeover = false;
        tab.attention = None;
        tab.last_used = Some(Instant::now());
        inner.muse_tabs.insert(agent.to_string(), id.to_string());
    });
    super::pages::touch(app, &[id.to_string()]);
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
pub(crate) fn page_opened(app: &AppHandle, id: &str, account: &str, by_muse: bool, unseen: bool) {
    with(app, |inner| {
        let tab = inner.tabs.entry(id.to_string()).or_default();
        tab.by_muse = by_muse;
        tab.unseen = unseen;
        if by_muse {
            inner.muse_tabs.insert(account.to_string(), id.to_string());
        }
    });
    event(
        "tab_opened",
        serde_json::json!({"tab_id": id, "account_id": account, "by_muse": by_muse}),
    );
    changed(app);
}

/// The light chat received something the user has not seen.
pub(crate) fn mark_unread(app: &AppHandle, id: &str) {
    let newly = with(app, |inner| {
        let tab = inner.tabs.entry(id.to_string()).or_default();
        let newly = !tab.unread;
        tab.unread = true;
        newly
    })
    .unwrap_or(false);
    if newly {
        event("unread", serde_json::json!({"tab_id": id}));
        changed(app);
    }
}

/// The user opened the tab: clear "new" and "Muse needs you".
pub(crate) fn seen(app: &AppHandle, id: &str) {
    with(app, |inner| {
        if let Some(tab) = inner.tabs.get_mut(id) {
            tab.unseen = false;
            tab.attention = None;
            tab.unread = false;
        }
    });
    changed(app);
}

/// The window came to the front: whatever is on screen has been seen.
pub(crate) fn seen_on_screen(app: &AppHandle) {
    let visible: Vec<String> = app
        .state::<super::AppState>()
        .visible_ids
        .lock()
        .map(|v| v.clone())
        .unwrap_or_default();
    for account in visible {
        let tab = super::pages::shown_tab(app, &account);
        seen(app, &tab);
    }
}

pub(crate) fn forget(app: &AppHandle, id: &str) {
    with(app, |inner| {
        inner.tabs.remove(id);
        inner.muse_tabs.retain(|_, tab| tab != id);
    });
    event("tab_closed", serde_json::json!({"tab_id": id}));
    changed(app);
}

fn apply_web_status(
    inner: &mut Inner,
    id: &str,
    web_working: bool,
    muse_name: Option<String>,
) -> (bool, bool) {
    let tab = inner.tabs.entry(id.to_string()).or_default();
    let working_changed = tab.web_working != web_working;
    let mut diff = working_changed;
    tab.web_working = web_working;
    if let Some(name) = muse_name {
        if tab.muse_name.as_deref() != Some(name.as_str()) {
            tab.muse_name = Some(name);
            diff = true;
        }
    }
    (diff, working_changed)
}

fn set_web_status(app: &AppHandle, id: &str, web_working: bool, muse_name: Option<String>) {
    let (did_change, working_changed) =
        with(app, |inner| apply_web_status(inner, id, web_working, muse_name))
            .unwrap_or((false, false));
    if working_changed {
        event("tab_working", serde_json::json!({"tab_id": id, "working": web_working}));
    }
    if did_change {
        changed(app);
    }
}

/// A "finished" notification is only worth it for work that took a while.
const WORTH_REPORTING: Duration = Duration::from_secs(8);
/// Idle samples in a row before the work counts as finished.
const SETTLED: u8 = 3;
const RENOTIFY_AFTER: Duration = Duration::from_secs(10 * 60);

#[derive(PartialEq, Debug)]
enum Alert {
    Approval(String),
    Finished,
}

/// Feed one sample of the chat into its tab; says what to tell the user.
fn track(tab: &mut Tab, working: bool, approval: Option<String>, now: Instant) -> Option<Alert> {
    let mut alert = None;
    if working {
        tab.web_since.get_or_insert(now);
        tab.idle_samples = 0;
    } else if let Some(since) = tab.web_since {
        tab.idle_samples = tab.idle_samples.saturating_add(1);
        if tab.idle_samples >= SETTLED {
            tab.web_since = None;
            if approval.is_none() && now.duration_since(since) >= WORTH_REPORTING {
                alert = Some(Alert::Finished);
            }
        }
    }
    if let Some(question) = &approval {
        let repeat = tab
            .notified
            .as_ref()
            .is_some_and(|(q, at)| q == question && now.duration_since(*at) < RENOTIFY_AFTER);
        if !repeat {
            tab.notified = Some((question.clone(), now));
            alert = Some(Alert::Approval(question.clone()));
        }
    }
    tab.approval = approval;
    alert
}

/// The user is looking at this tab right now.
pub(crate) fn watching(app: &AppHandle, id: &str) -> bool {
    let state = app.state::<super::AppState>();
    let focused = app
        .get_window("main")
        .and_then(|w| w.is_focused().ok())
        .unwrap_or(false);
    let account = super::pages::account_of(app, id).unwrap_or_else(|| id.to_string());
    focused
        && !state.covered.load(std::sync::atomic::Ordering::Relaxed)
        && state.visible_ids.lock().is_ok_and(|v| v.contains(&account))
        && super::pages::shown_tab(app, &account) == id
}

fn sample_attention(app: &AppHandle, id: &str, working: bool, approval: Option<String>) {
    let (alert, differs, name) = with(app, |inner| {
        let tab = inner.tabs.entry(id.to_string()).or_default();
        let differs = tab.approval != approval;
        let alert = track(tab, working, approval, Instant::now());
        (alert, differs, tab.muse_name.clone())
    })
    .unwrap_or((None, false, None));
    if differs {
        changed(app);
    }
    let Some(alert) = alert else { return };
    let who = name.unwrap_or_else(|| super::account_label(app, id));
    let settings = super::agents::settings(app);
    match alert {
        Alert::Approval(question) => {
            event("approval_needed", serde_json::json!({"tab_id": id, "message": question}));
            if settings.notify_approvals && !watching(app, id) {
                super::notify::tab(app, &format!("{who} needs your OK"), &question, id);
            }
        }
        Alert::Finished => {
            if settings.notify_finished && !watching(app, id) {
                super::notify::tab(app, &format!("{who} finished"), "Click to see the result.", id);
            }
        }
    }
}

fn is_newtab_url(u: &url::Url) -> bool {
    (u.scheme() == "tauri" && u.path() == "/newtab.html")
        || (u.host_str() == Some("localhost") && u.path() == "/newtab.html")
}

/// Background monitor that extracts live working state and Muse identity from
/// loaded https://muse.ai chat webviews without waking lazy/unopened accounts.
pub(crate) fn start_monitor(app: AppHandle) {
    let _ = std::thread::Builder::new()
        .name("muse-tab-monitor".into())
        .spawn(move || loop {
            std::thread::sleep(MONITOR_INTERVAL);
            let Ok(ids) = app.state::<super::AppState>().known_ids.lock().map(|k| {
                let mut v: Vec<String> = k.iter().cloned().collect();
                v.sort();
                v
            }) else {
                continue;
            };
            for id in ids {
                // The light chat knows its own state, opened or not.
                if super::gateway::service::is_light(&id) {
                    let (working, name) = super::gateway::service::status(&app, &id);
                    set_web_status(&app, &id, working, name);
                    sample_attention(&app, &id, working, None);
                    continue;
                }
                let Ok(wv) = super::webview_for(&app, &id) else {
                    continue;
                };
                let Ok(url) = wv.url() else {
                    continue;
                };
                if !super::is_muse_url(&url) {
                    set_web_status(&app, &id, false, None);
                    sample_attention(&app, &id, false, None);
                    continue;
                }
                let (tx, rx) = mpsc::sync_channel(1);
                if wv
                    .eval_with_callback(format!("({STATUS_JS})()"), move |raw| {
                        let _ = tx.try_send(raw);
                    })
                    .is_err()
                {
                    continue;
                }
                let Ok(raw) = rx.recv_timeout(STATUS_PROBE_TIMEOUT) else {
                    continue;
                };
                let Ok(mut v) = serde_json::from_str::<Value>(&raw) else {
                    continue;
                };
                if let Some(s) = v.as_str() {
                    let Ok(parsed) = serde_json::from_str::<Value>(s) else {
                        continue;
                    };
                    v = parsed;
                }
                if v.get("skip").and_then(Value::as_bool) == Some(true) {
                    continue;
                }
                let working = v.get("working").and_then(Value::as_bool).unwrap_or(false);
                let muse_name = v
                    .get("muse_name")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from);
                set_web_status(&app, &id, working, muse_name);
                let approval = v
                    .get("approval")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|s| s.chars().take(240).collect::<String>());
                sample_attention(&app, &id, working, approval);
            }
        });
}

/// Muse asks the user to look at a tab.
pub(crate) fn request_attention(app: &AppHandle, id: &str, message: String) {
    with(app, |inner| {
        inner.tabs.entry(id.to_string()).or_default().attention = Some(message.clone());
    });
    event("attention", serde_json::json!({"tab_id": id, "message": message}));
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
    // A chat whose title changes while it's out of sight (or the window is
    // in the background) has something new: that lights the tray dot.
    let chat = !super::pages::is_page_id(id);
    let out_of_sight = chat && {
        let visible = app
            .state::<super::AppState>()
            .visible_ids
            .lock()
            .map(|v| v.contains(&id.to_string()))
            .unwrap_or(false);
        let focused = app
            .get_window("main")
            .and_then(|w| w.is_focused().ok())
            .unwrap_or(false);
        let covered = app
            .state::<super::AppState>()
            .covered
            .load(std::sync::atomic::Ordering::Relaxed);
        covered || !visible || !focused || super::pages::shown_tab(app, id) != id
    };
    let newly_unread = with(app, |inner| {
        let tab = inner.tabs.entry(id.to_string()).or_default();
        let had_title = tab.title.is_some();
        let different = tab.title.as_deref() != Some(title.as_str());
        tab.title = Some(title.clone());
        let unread = had_title && different && out_of_sight && !tab.unread;
        if unread {
            tab.unread = true;
        }
        unread
    })
    .unwrap_or(false);
    event("tab_title", serde_json::json!({"tab_id": id, "title": title}));
    if newly_unread {
        event("unread", serde_json::json!({"tab_id": id}));
    }
    changed(app);
}

pub(crate) fn page_loaded(app: &AppHandle, label: &str, url: &str) {
    if let Some(id) = label.strip_prefix("muse-") {
        event("tab_loaded", serde_json::json!({"tab_id": id, "url": url}));
        if super::pages::is_page_id(id) {
            super::pages::save(app);
        }
    }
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
    let asleep: Vec<Option<String>> = list
        .iter()
        .map(|(id, ..)| pages.iter().find(|p| p.id == *id).and_then(|p| p.asleep.clone()))
        .collect();
    let urls: Vec<String> = list
        .iter()
        .zip(&asleep)
        .map(|((id, ..), sleeping)| {
            sleeping.clone().unwrap_or_else(|| {
                super::webview_for(&app, id)
                    .and_then(|wv| wv.url().map_err(|e| e.to_string()))
                    .map(|u| if is_newtab_url(&u) { String::new() } else { u.to_string() })
                    .unwrap_or_default()
            })
        })
        .collect();
    let now = Instant::now();
    with(&app, |inner| {
        // Forget closed tabs and removed accounts.
        inner.tabs.retain(|id, _| list.iter().any(|(t, ..)| t == id));
        inner.muse_tabs.retain(|_, tid| list.iter().any(|(t, ..)| t == tid));
        list.iter()
            .zip(urls)
            .zip(asleep)
            .map(|(((id, account, kind, shown), url), sleeping)| {
                let tab = inner.tabs.get(id);
                let left = tab
                    .and_then(|t| t.last_action)
                    .map(|at| WORKING_FOR.saturating_sub(now.duration_since(at)))
                    .unwrap_or_default();
                let takeover = tab.is_some_and(|t| t.takeover);
                let web_working = tab.is_some_and(|t| t.web_working);
                let working = !takeover && (web_working || !left.is_zero());
                let muse_by = inner
                    .muse_tabs
                    .get(account)
                    .is_some_and(|tid| tid == id)
                    .then(|| account.clone())
                    .or_else(|| {
                        inner
                            .muse_tabs
                            .iter()
                            .find(|(_, tid)| tid.as_str() == id.as_str())
                            .map(|(acc, _)| acc.clone())
                    });
                let muse_owner = muse_by.as_deref().unwrap_or(account.as_str());
                let muse_name = inner.tabs.get(muse_owner).and_then(|t| t.muse_name.clone());
                let title = tab.and_then(|t| t.title.clone()).or_else(|| {
                    if *kind == "page" && url.is_empty() && sleeping.is_none() {
                        Some("New tab".to_string())
                    } else {
                        None
                    }
                });
                TabStatus {
                    light: *kind == "chat" && super::gateway::service::is_light(account),
                    tab_id: id.clone(),
                    kind,
                    account_id: account.clone(),
                    url,
                    title,
                    working,
                    working_ms_left: if !takeover && !left.is_zero() {
                        left.as_millis() as u64
                    } else {
                        0
                    },
                    takeover,
                    muse_here: muse_by.is_some(),
                    muse_by,
                    muse_name,
                    shown: *shown,
                    by_muse: tab.is_some_and(|t| t.by_muse),
                    unseen: tab.is_some_and(|t| t.unseen),
                    attention: tab.and_then(|t| t.attention.clone()),
                    asleep: sleeping.is_some(),
                    unread: tab.is_some_and(|t| t.unread),
                    claimed_by: tab.and_then(|t| t.claimed_by.clone()),
                    approval: tab.and_then(|t| t.approval.clone()),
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
    for id in ids {
        event(if on { "takeover" } else { "handed_back" }, serde_json::json!({"tab_id": id}));
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_status_tracks_changes_and_preserves_muse_name() {
        let mut inner = Inner::default();
        assert_eq!(apply_web_status(&mut inner, "acct-1", true, Some("Veda".into())), (true, true));
        assert_eq!(apply_web_status(&mut inner, "acct-1", true, None), (false, false));
        assert_eq!(inner.tabs["acct-1"].muse_name.as_deref(), Some("Veda"));
        assert!(inner.tabs["acct-1"].web_working);

        assert_eq!(apply_web_status(&mut inner, "acct-1", false, None), (true, true));
        assert!(!inner.tabs["acct-1"].web_working);
        assert_eq!(inner.tabs["acct-1"].muse_name.as_deref(), Some("Veda"));
    }

    #[test]
    fn alerts_once_per_question_and_after_real_work() {
        let mut tab = Tab::default();
        let start = Instant::now();
        let at = |secs| start + Duration::from_secs(secs);
        assert_eq!(track(&mut tab, true, None, at(0)), None);
        assert_eq!(track(&mut tab, false, None, at(20)), None);
        assert_eq!(track(&mut tab, false, None, at(21)), None);
        assert_eq!(track(&mut tab, false, None, at(22)), Some(Alert::Finished));
        let q = Some("Run ls?".to_string());
        assert_eq!(track(&mut tab, false, q.clone(), at(30)), Some(Alert::Approval("Run ls?".into())));
        assert_eq!(track(&mut tab, false, q.clone(), at(31)), None);
        assert_eq!(track(&mut tab, false, None, at(32)), None);
        assert_eq!(track(&mut tab, false, q, at(33)), None);
    }

    #[test]
    fn newtab_urls_are_recognized() {
        assert!(is_newtab_url(&url::Url::parse("tauri://localhost/newtab.html").unwrap()));
        assert!(is_newtab_url(&url::Url::parse("http://localhost:1420/newtab.html").unwrap()));
        assert!(!is_newtab_url(&url::Url::parse("https://muse.ai/").unwrap()));
        assert!(!is_newtab_url(&url::Url::parse("https://example.com/newtab.html").unwrap()));
    }

    #[test]
    fn muse_here_is_tracked_per_account() {
        let mut inner = Inner::default();
        inner.muse_tabs.insert("acct-1".into(), "page-1".into());
        inner.muse_tabs.insert("acct-2".into(), "page-2".into());
        assert_eq!(inner.muse_tabs.get("acct-1").map(String::as_str), Some("page-1"));
        assert_eq!(inner.muse_tabs.get("acct-2").map(String::as_str), Some("page-2"));
        inner.muse_tabs.retain(|_, tab| tab != "page-1");
        assert!(!inner.muse_tabs.contains_key("acct-1"));
        assert_eq!(inner.muse_tabs.get("acct-2").map(String::as_str), Some("page-2"));
    }
}
