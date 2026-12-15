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
use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

/// A tab shows "Muse is working" this long after the last bridge action.
const WORKING_FOR: Duration = Duration::from_secs(5);
/// How long an idle "Last here" mark stays on a tab.
const LAST_HERE_FOR: Duration = Duration::from_secs(10 * 60);
const MONITOR_INTERVAL: Duration = Duration::from_millis(1000);
pub(crate) const TAKEOVER_ERROR: &str = "tab is in user takeover";
pub(crate) const CLAIMED_ERROR: &str = "tab is claimed by the other Muse";
const CHANGED_EVENT: &str = "tabs://changed";

#[derive(Default)]
struct Tab {
    active: BTreeMap<u64, (String, &'static str)>,
    recent: HashMap<String, (Instant, &'static str)>,
    /// Picks an account's default tab.
    last_used: Option<Instant>,
    /// Whether the account's Muse is busy, as its chat reports it.
    web_working: bool,
    /// When the current stretch of web work began, and how many samples in a
    /// row have been idle since.
    web_since: Option<Instant>,
    idle_samples: u8,
    /// What the account's Muse is called.
    muse_name: Option<String>,
    takeover: bool,
    /// The page shows the "Muse is working" veil that blocks the user's input.
    veiled: bool,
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
    next_action: u64,
    /// Per-Muse tab the bridge acted on most recently, and when
    /// (`muse_account_id -> (tab_id, at)`). Shown as "Last here".
    muse_tabs: HashMap<String, (String, Instant)>,
    /// "Last here" marks from before this moment are hidden: the user
    /// switched accounts or came back to the window since.
    idle_cleared: Option<Instant>,
    /// "Take over all": Muse may not open new tabs either.
    all_paused: bool,
}

#[derive(Default)]
pub(crate) struct Tabs(Mutex<Inner>);

#[derive(Serialize)]
struct MuseActivity {
    account_id: String,
    name: Option<String>,
    action: Option<&'static str>,
}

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
    muses: Vec<MuseActivity>,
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
    /// A chat tab's account has a login.
    signed_in: bool,
    /// Changes with the Muse's picture (chat tabs).
    avatar: Option<String>,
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
                .any(|t| t.unread || t.attention.is_some() || t.unseen)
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
    action: &'static str,
) -> Result<Action, &'static str> {
    let actor = actor_for(app, id, agent);
    let token = with(app, |inner| {
        let tab = inner.tabs.entry(id.to_string()).or_default();
        if tab.takeover {
            return Err(TAKEOVER_ERROR);
        }
        if tab.claimed_by.as_deref().is_some_and(|owner| Some(owner) != agent) {
            return Err(CLAIMED_ERROR);
        }
        inner.next_action += 1;
        tab.active.insert(inner.next_action, (actor.clone(), action));
        tab.last_used = Some(Instant::now());
        inner.muse_tabs.insert(actor.clone(), (id.to_string(), Instant::now()));
        Ok(inner.next_action)
    })
    .ok_or("could not read tab state")??;
    super::pages::touch(app, &[id.to_string()]);
    changed(app);
    Ok(Action { app: app.clone(), tab: id.to_string(), actor, token })
}

pub(crate) fn actor_for(app: &AppHandle, id: &str, agent: Option<&str>) -> String {
    agent.filter(|actor| super::pages::account_of(app, actor).as_deref() == Some(*actor))
        .map(String::from)
        .unwrap_or_else(|| super::pages::account_of(app, id).unwrap_or_else(|| id.to_string()))
}

/// Keep the action visible while it runs, including slow page loads and waits.
pub(crate) struct Action {
    app: AppHandle,
    tab: String,
    pub(crate) actor: String,
    token: u64,
}

impl Drop for Action {
    fn drop(&mut self) {
        let ended = with(&self.app, |inner| {
            let tab = inner.tabs.get_mut(&self.tab)?;
            let (actor, action) = tab.active.remove(&self.token)?;
            tab.recent.insert(actor, (Instant::now(), action));
            Some(())
        });
        if ended == Some(Some(())) {
            changed(&self.app);
        }
    }
}

pub(crate) fn muse_name(app: &AppHandle, actor: &str) -> String {
    with(app, |inner| inner.tabs.get(actor).and_then(|tab| tab.muse_name.clone()))
        .flatten()
        .unwrap_or_else(|| super::account_label(app, actor))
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

/// Call a specific Muse (`agent`) to work on tab `id`: clears takeover,
/// sets `muse_here` and `last_used` on `id`, and touches sleep timer.
pub(crate) fn summon(app: &AppHandle, id: &str, agent: &str) {
    with(app, |inner| {
        let tab = inner.tabs.entry(id.to_string()).or_default();
        tab.takeover = false;
        tab.attention = None;
        tab.last_used = Some(Instant::now());
        inner.muse_tabs.insert(agent.to_string(), (id.to_string(), Instant::now()));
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
pub(crate) fn page_opened(app: &AppHandle, id: &str, account: &str, actor: Option<&str>, unseen: bool) {
    let by_muse = actor.is_some();
    with(app, |inner| {
        let tab = inner.tabs.entry(id.to_string()).or_default();
        tab.by_muse = by_muse;
        tab.unseen = unseen;
        if let Some(actor) = actor {
            tab.recent.insert(actor.to_string(), (Instant::now(), "Opening page"));
            inner.muse_tabs.insert(actor.to_string(), (id.to_string(), Instant::now()));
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

/// The user switched accounts or came back to the window: idle "Last here"
/// marks go, so a tab never shows a Muse from before the switch. Live work
/// still shows, credited to whoever is doing it.
pub(crate) fn clear_idle_presence(app: &AppHandle) {
    with(app, |inner| inner.idle_cleared = Some(Instant::now()));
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
        inner.muse_tabs.retain(|_, (tab, _)| tab != id);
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

/// Feed one sample of the chat into its tab; true when work that took a
/// while has just finished.
fn track(tab: &mut Tab, working: bool, now: Instant) -> bool {
    if working {
        tab.web_since.get_or_insert(now);
        tab.idle_samples = 0;
    } else if let Some(since) = tab.web_since {
        tab.idle_samples = tab.idle_samples.saturating_add(1);
        if tab.idle_samples >= SETTLED {
            tab.web_since = None;
            return now.duration_since(since) >= WORTH_REPORTING;
        }
    }
    false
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

fn sample_attention(app: &AppHandle, id: &str, working: bool) {
    let (finished, name) = with(app, |inner| {
        let tab = inner.tabs.entry(id.to_string()).or_default();
        (track(tab, working, Instant::now()), tab.muse_name.clone())
    })
    .unwrap_or((false, None));
    // A Muse waiting for an answer is announced by approvals.rs instead.
    if finished
        && super::agents::settings(app).notify_finished
        && !watching(app, id)
        && !super::approvals::waiting_for(app, id)
    {
        let who = name.unwrap_or_else(|| super::account_label(app, id));
        super::notify::tab(app, &format!("{who} finished"), "Click to see the result.", id);
    }
}

fn is_newtab_url(u: &url::Url) -> bool {
    (u.scheme() == "tauri" && u.path() == "/newtab.html")
        || (u.host_str() == Some("localhost") && u.path() == "/newtab.html")
}

/// Follow every account's working state and name, opened or not.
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
                let (working, name) = super::gateway::service::status(&app, &id);
                set_web_status(&app, &id, working, name);
                sample_attention(&app, &id, working);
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

/// The latest Muse action still running or just finished in this tab.
pub(crate) fn working_actor(app: &AppHandle, id: &str) -> Option<String> {
    with(app, |inner| {
        let tab = inner.tabs.get(id)?;
        if tab.takeover { return None }
        tab.active.values().next_back().map(|(actor, _)| actor)
            .or_else(|| tab.recent.iter().filter(|(_, (at, _))| at.elapsed() < WORKING_FOR)
                .max_by_key(|(_, (at, _))| *at).map(|(actor, _)| actor))
            .cloned()
    }).flatten()
}

fn tab_muses(inner: &Inner, id: &str, now: Instant) -> Vec<MuseActivity> {
    let mut actors: HashMap<&str, Option<&'static str>> = inner.muse_tabs.iter()
        .filter(|(_, (tab, at))| {
            tab == id
                && now.saturating_duration_since(*at) < LAST_HERE_FOR
                && inner.idle_cleared.is_none_or(|cleared| *at > cleared)
        })
        .map(|(actor, _)| (actor.as_str(), None))
        .collect();
    if let Some(tab) = inner.tabs.get(id) {
        for (actor, (at, action)) in &tab.recent {
            if now.saturating_duration_since(*at) < WORKING_FOR {
                actors.insert(actor, Some(action));
            }
        }
        for (actor, action) in tab.active.values() {
            actors.insert(actor, Some(action));
        }
    }
    let mut muses: Vec<_> = actors.into_iter().map(|(actor, action)| MuseActivity {
        account_id: actor.to_string(),
        name: inner.tabs.get(actor).and_then(|t| t.muse_name.clone()),
        action,
    }).collect();
    muses.sort_by(|a, b| a.action.is_none().cmp(&b.action.is_none()).then(a.account_id.cmp(&b.account_id)));
    muses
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
    with(app, |inner| inner.tabs.entry(id.to_string()).or_default().title = Some(title.clone()));
    event("tab_title", serde_json::json!({"tab_id": id, "title": title}));
    changed(app);
}

pub(crate) fn page_loaded(app: &AppHandle, label: &str, url: &str) {
    if let Some(id) = label.strip_prefix("muse-") {
        event("tab_loaded", serde_json::json!({"tab_id": id, "url": url}));
        if super::pages::is_page_id(id) {
            super::pages::save(app);
            // A new document starts without the veil: put it back.
            if with(app, |inner| inner.tabs.get(id).is_some_and(|t| t.veiled)).unwrap_or(false) {
                run_veil(app, id, true);
            }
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
    with(&app, |inner| {
        let now = Instant::now();
        // Forget closed tabs and removed accounts.
        inner.tabs.retain(|id, _| list.iter().any(|(t, ..)| t == id));
        inner.muse_tabs.retain(|actor, (tid, _)| accounts.contains(actor) && list.iter().any(|(t, ..)| t == tid));
        for tab in inner.tabs.values_mut() {
            tab.active.retain(|_, (actor, _)| accounts.contains(actor));
            tab.recent.retain(|actor, (at, _)| accounts.contains(actor) && now.duration_since(*at) < WORKING_FOR);
        }
        list.iter()
            .zip(urls)
            .zip(asleep)
            .map(|(((id, account, kind, shown), url), sleeping)| {
                let tab = inner.tabs.get(id);
                let left = tab.into_iter().flat_map(|t| t.recent.values())
                    .map(|(at, _)| WORKING_FOR.saturating_sub(now.duration_since(*at)))
                    .min().unwrap_or_default();
                let takeover = tab.is_some_and(|t| t.takeover);
                let web_working = tab.is_some_and(|t| t.web_working);
                let muses = tab_muses(inner, id, now);
                let working = !takeover && (web_working || muses.iter().any(|m| m.action.is_some()));
                let muse_by = muses.first().map(|m| m.account_id.clone());
                let muse_name = inner.tabs.get(account).and_then(|t| t.muse_name.clone());
                let title = tab.and_then(|t| t.title.clone()).or_else(|| {
                    if *kind == "page" && url.is_empty() && sleeping.is_none() {
                        Some("New tab".to_string())
                    } else {
                        None
                    }
                });
                TabStatus {
                    signed_in: *kind == "chat" && super::gateway::service::signed_in(account),
                    avatar: if *kind == "chat" { super::gateway::service::avatar(account) } else { None },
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
                    muses,
                    muse_name,
                    shown: *shown,
                    by_muse: tab.is_some_and(|t| t.by_muse),
                    unseen: tab.is_some_and(|t| t.unseen),
                    attention: tab.and_then(|t| t.attention.clone()),
                    asleep: sleeping.is_some(),
                    unread: tab.is_some_and(|t| t.unread),
                    claimed_by: tab.and_then(|t| t.claimed_by.clone()),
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
            tab.active.clear();
            tab.recent.clear();
            if on {
                tab.attention = None;
            }
        }
        if on {
            inner.muse_tabs.retain(|_, (tab, _)| !ids.contains(tab));
        }
    });
    for id in ids {
        if on && super::pages::is_page_id(id) {
            super::bridge::clear_cursor(app, id);
            with(app, |inner| inner.tabs.entry(id.clone()).or_default().veiled = false);
            run_veil(app, id, false);
        }
        event(if on { "takeover" } else { "handed_back" }, serde_json::json!({"tab_id": id}));
    }
    changed(app);
}

/// Fixed scripts (no data in them). The veil sits over a page tab while Muse
/// works in it: real mouse, touch and key input is swallowed, but the bridge's
/// own synthetic events (isTrusted false) pass. The user's way out is the
/// "Take over" button in the toolbar, which this page cannot press.
const VEIL_ON: &str = r#"(()=>{try{
if(document.getElementById('muse-client-veil'))return;
const v=document.createElement('div');v.id='muse-client-veil';v.setAttribute('role','status');
const css={position:'fixed',inset:'0',zIndex:'2147483646',background:'rgba(8,10,16,.22)',cursor:'not-allowed',
display:'flex',alignItems:'flex-end',justifyContent:'center',pointerEvents:'auto',touchAction:'none'};
for(const k in css)v.style.setProperty(k.replace(/[A-Z]/g,m=>'-'+m.toLowerCase()),css[k],'important');
const t=document.createElement('div');t.textContent='Muse is working in this tab \u00b7 press Take over to use it yourself';
t.style.cssText='margin:18px;padding:8px 14px;border-radius:999px;font:600 13px system-ui,sans-serif;color:#162342;background:#b6c9ff;box-shadow:0 2px 12px rgba(0,0,0,.35)';
v.append(t);document.documentElement.append(v);
const stop=e=>{if(e.isTrusted){e.preventDefault();e.stopImmediatePropagation();}};
const ev=['keydown','keyup','keypress','mousedown','mouseup','click','dblclick','auxclick','contextmenu','wheel','touchstart','touchmove','touchend','pointerdown','pointerup','dragstart','paste','cut'];
for(const n of ev)window.addEventListener(n,stop,{capture:true,passive:false});
window.__museVeil=()=>{for(const n of ev)window.removeEventListener(n,stop,{capture:true});v.remove();delete window.__museVeil;};
}catch(_){}})()"#;
const VEIL_OFF: &str = "try{window.__museVeil&&window.__museVeil();document.getElementById('muse-client-veil')?.remove()}catch(_){}";

fn run_veil(app: &AppHandle, id: &str, on: bool) {
    if let Ok(webview) = super::webview_for(app, id) {
        let _ = webview.eval(if on { VEIL_ON } else { VEIL_OFF });
    }
}

/// The shell asks for the veil while Muse works in a page tab and drops it on
/// take-over or when the work ends. Only the main window may call this.
#[tauri::command]
pub(crate) fn veil_tab(app: AppHandle, tab_id: String, on: bool) {
    let id = super::sanitize_id(&tab_id);
    if !super::pages::is_page_id(&id) {
        return;
    }
    let was = with(&app, |inner| std::mem::replace(&mut inner.tabs.entry(id.clone()).or_default().veiled, on)).unwrap_or(false);
    if was != on || on {
        run_veil(&app, &id, on);
    }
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
    fn only_work_that_took_a_while_is_reported() {
        let mut tab = Tab::default();
        let start = Instant::now();
        let at = |secs| start + Duration::from_secs(secs);
        assert!(!track(&mut tab, true, at(0)));
        assert!(!track(&mut tab, false, at(20)));
        assert!(!track(&mut tab, false, at(21)));
        assert!(track(&mut tab, false, at(22)));
        assert!(!track(&mut tab, true, at(30)));
        for second in 31..=33 {
            assert!(!track(&mut tab, false, at(second)), "a short burst");
        }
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
        let now = Instant::now();
        inner.muse_tabs.insert("acct-1".into(), ("page-1".into(), now));
        inner.muse_tabs.insert("acct-2".into(), ("page-2".into(), now));
        apply_web_status(&mut inner, "acct-2", true, Some("Scout".into()));
        let page = inner.tabs.entry("page-1".into()).or_default();
        page.recent.insert("acct-1".into(), (now, "Clicking"));
        page.active.insert(1, ("acct-2".into(), "Reading page"));

        let muses = tab_muses(&inner, "page-1", now);
        assert_eq!(muses.len(), 2);
        assert_eq!(muses[0].action, Some("Clicking"));
        assert_eq!(muses[1].name.as_deref(), Some("Scout"));
        assert_eq!(muses[1].action, Some("Reading page"));
        let later = tab_muses(&inner, "page-1", now + WORKING_FOR);
        assert_eq!(later[0].account_id, "acct-2");
        assert_eq!(later[0].action, Some("Reading page"));
        assert_eq!(later[1].account_id, "acct-1");
        assert_eq!(later[1].action, None);
        assert_eq!(tab_muses(&inner, "page-2", now)[0].account_id, "acct-2");
    }

    #[test]
    fn last_here_clears_on_switch_and_expires() {
        let mut inner = Inner::default();
        let now = Instant::now();
        // Cosmo was last in its own page tab; Bona is working in it now.
        inner.muse_tabs.insert("cosmo".into(), ("page-1".into(), now));
        let label = |inner: &Inner, at: Instant| {
            tab_muses(inner, "page-1", at).iter().map(|m| (m.account_id.clone(), m.action)).collect::<Vec<_>>()
        };
        assert_eq!(label(&inner, now), [("cosmo".to_string(), None)]);
        // The user switches accounts: the idle mark goes, live work stays.
        inner.idle_cleared = Some(now + Duration::from_millis(1));
        inner.tabs.entry("page-1".into()).or_default().active.insert(1, ("bona".into(), "Reading page"));
        assert_eq!(label(&inner, now + Duration::from_millis(2)), [("bona".to_string(), Some("Reading page"))]);
        // Nobody working: the tab has no label.
        inner.tabs.get_mut("page-1").unwrap().active.clear();
        assert!(label(&inner, now + Duration::from_millis(2)).is_empty());
        // A mark made after the switch shows, then expires.
        let later = now + Duration::from_secs(1);
        inner.muse_tabs.insert("bona".into(), ("page-1".into(), later));
        assert_eq!(label(&inner, later), [("bona".to_string(), None)]);
        assert!(label(&inner, later + LAST_HERE_FOR).is_empty());
    }
}
