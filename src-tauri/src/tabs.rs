// Per-tab state for the bar and the Now screen. A tab
// is an account's chat (id = account id) or a page tab (pages.rs). Kept per
// tab: when Muse last acted on it ("Muse is working"), whether the
// user has taken it over (Muse is then refused there; browser.rs),
// whether Muse opened it and the user has not looked yet, and a "Muse
// needs you" request. In memory only; it resets when the app restarts.
//
// No polling loop: every change emits `tabs://changed`, and the app
// re-reads `get_tabs_status`, scheduling one re-read for when a "working"
// state expires.
use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

/// A tab shows "Muse is working" this long after Muse's last action there.
const WORKING_FOR: Duration = Duration::from_secs(5);
/// How long an idle "Last here" mark stays on a tab.
const LAST_HERE_FOR: Duration = Duration::from_secs(10 * 60);
const MONITOR_INTERVAL: Duration = Duration::from_millis(1000);
pub(crate) const TAKEOVER_ERROR: &str = "tab is in user takeover";
const CHANGED_EVENT: &str = "tabs://changed";

#[derive(Default)]
struct Tab {
    // A small, in-memory trail per page. Never record typed input.
    browser_steps: Vec<(u64, String)>,
    active: BTreeMap<u64, (String, &'static str)>,
    recent: HashMap<String, (Instant, &'static str)>,
    /// Picks an account's default tab.
    last_used: Option<Instant>,
    /// Whether the account's Muse is busy, as its chat reports it.
    web_working: bool,
    /// Unified phase from the gateway (progress::Phase), the one status
    /// every surface renders. Empty until first sample = reconnecting.
    phase: &'static str,
    working_since_ms: Option<i64>,
    activity: Option<String>,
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
}

#[derive(Default)]
struct Inner {
    tabs: HashMap<String, Tab>,
    next_action: u64,
    /// Per-Muse tab Muse acted on most recently, and when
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
    browser_steps: Vec<(u64, String)>,
    acting: bool,
    /// The account id for a chat tab, "page-<n>" for a page tab.
    tab_id: String,
    /// "chat" or "page".
    kind: &'static str,
    /// The account the tab belongs to.
    account_id: String,
    url: String,
    title: Option<String>,
    working: bool,
    /// Unified phase: idle/working/waiting/reconnecting/error.
    phase: &'static str,
    working_since_ms: Option<i64>,
    activity: Option<String>,
    /// Milliseconds until `working` turns false (0 when not working).
    working_ms_left: u64,
    takeover: bool,
    muse_here: bool,
    /// Account id of the Muse currently marked as here on this tab.
    muse_by: Option<String>,
    muses: Vec<MuseActivity>,
    /// Assistant/Muse name extracted from this account's Muse chat, if found.
    muse_name: Option<String>,
    /// A page: open beside the chat. A chat: no page is open.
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
    /// A chat tab's account has a login.
    signed_in: bool,
    /// Changes with the Muse's picture (chat tabs).
    avatar: Option<String>,
}

impl TabStatus {
    pub(crate) fn is_page_of(&self, account: &str) -> bool {
        self.kind == "page" && self.account_id == account
    }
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

fn with<T>(app: &AppHandle, f: impl FnOnce(&mut Inner) -> T) -> Option<T> {
    let state = app.state::<Tabs>();
    let mut inner = state.0.lock().ok()?;
    Some(f(&mut inner))
}

/// Called before Muse acts on `id`: refuses while the user has
/// the tab, otherwise records the action. Check and record happen under
/// one lock, so a takeover cannot slip in between them.
pub(crate) fn begin_action(
    app: &AppHandle,
    id: &str,
    action: &'static str,
) -> Result<Action, &'static str> {
    let actor = super::pages::account_of(app, id).unwrap_or_else(|| id.to_string());
    let token = with(app, |inner| {
        let tab = inner.tabs.entry(id.to_string()).or_default();
        if tab.takeover {
            return Err(TAKEOVER_ERROR);
        }
        inner.next_action += 1;
        tab.active.insert(inner.next_action, (actor.clone(), action));
        if super::pages::is_page_id(id) && action != "Opening page" {
            if tab.browser_steps.len() == 5 {
                tab.browser_steps.remove(0);
            }
            tab.browser_steps.push((inner.next_action, action.to_string()));
        }
        tab.last_used = Some(Instant::now());
        inner.muse_tabs.insert(actor.clone(), (id.to_string(), Instant::now()));
        Ok(inner.next_action)
    })
    .ok_or("could not read tab state")??;
    super::pages::touch(app, &[id.to_string()]);
    changed(app);
    Ok(Action { app: app.clone(), tab: id.to_string(), token })
}

/// Keep the action visible while it runs, including slow page loads and waits.
pub(crate) struct Action {
    app: AppHandle,
    tab: String,
    token: u64,
}

impl Action {
    /// Drop emits the change. Track the action token so overlapping clicks
    /// retain their original order even if the second finishes first.
    pub(crate) fn click_result<E>(&self, result: &Result<serde_json::Value, E>) {
        let label = match result {
            Err(_) => "Click failed".into(),
            Ok(value) => {
                let Some(clicked) = value.get("clicked") else { return };
                let text = clicked["text"].as_str().unwrap_or_default().trim();
                if text.is_empty() {
                    format!("Clicked {}", clicked["tag"].as_str().unwrap_or("element"))
                } else {
                    let label: String = crate::debug::redact(text).chars().take(72).collect();
                    format!("Clicked “{label}”")
                }
            }
        };
        with(&self.app, |inner| {
            if let Some((_, line)) = inner.tabs.get_mut(&self.tab)
                .and_then(|tab| tab.browser_steps.iter_mut().find(|(token, _)| *token == self.token))
            {
                *line = label;
            }
        });
    }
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

/// Refuses to open a new tab while the user has paused every tab.
pub(crate) fn may_open(app: &AppHandle) -> Result<(), &'static str> {
    match with(app, |inner| inner.all_paused) {
        Some(false) => Ok(()),
        Some(true) => Err(TAKEOVER_ERROR),
        None => Err("could not read tab state"),
    }
}

/// A new page tab: `unseen` marks one opened in the background.
pub(crate) fn page_opened(app: &AppHandle, id: &str, actor: Option<&str>, unseen: bool) {
    let by_muse = actor.is_some();
    with(app, |inner| {
        let tab = inner.tabs.entry(id.to_string()).or_default();
        tab.by_muse = by_muse;
        tab.unseen = unseen;
        if let Some(actor) = actor {
            // Includes blank tabs and popups opened by links, even though
            // these do not wait for the new document before returning.
            inner.next_action += 1;
            tab.browser_steps.push((inner.next_action, "Opening page".into()));
            tab.recent.insert(actor.to_string(), (Instant::now(), "Opening page"));
            inner.muse_tabs.insert(actor.to_string(), (id.to_string(), Instant::now()));
        }
    });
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
        if tab != account && super::in_view(app, &account, &account) {
            seen(app, &account);
        }
    }
}

pub(crate) fn forget(app: &AppHandle, id: &str) {
    with(app, |inner| {
        inner.tabs.remove(id);
        inner.muse_tabs.retain(|_, (tab, _)| tab != id);
    });
    changed(app);
}

fn apply_web_status(
    inner: &mut Inner,
    id: &str,
    phase: crate::gateway::progress::Phase,
    since: Option<i64>,
    activity: Option<String>,
    muse_name: Option<String>,
) -> (bool, bool) {
    let tab = inner.tabs.entry(id.to_string()).or_default();
    let web_working = phase.active();
    let working_changed = tab.web_working != web_working;
    let mut diff = working_changed || tab.phase != phase.as_str() || tab.activity != activity;
    tab.web_working = web_working;
    tab.phase = phase.as_str();
    tab.working_since_ms = since;
    tab.activity = activity;
    if let Some(name) = muse_name {
        if tab.muse_name.as_deref() != Some(name.as_str()) {
            tab.muse_name = Some(name);
            diff = true;
        }
    }
    (diff, working_changed)
}

fn set_web_status(
    app: &AppHandle,
    id: &str,
    phase: crate::gateway::progress::Phase,
    since: Option<i64>,
    activity: Option<String>,
    muse_name: Option<String>,
) {
    let (did_change, working_changed) =
        with(app, |inner| apply_web_status(inner, id, phase, since, activity, muse_name))
            .unwrap_or((false, false));
    if working_changed {
    }
    if did_change {
        changed(app);
    }
}

/// Immediately push an account's updated status into the tab bar / Now screen
/// without waiting for the background monitor interval.
pub(crate) fn sync_account_status(
    app: &AppHandle,
    id: &str,
    phase: crate::gateway::progress::Phase,
    since: Option<i64>,
    activity: Option<String>,
    muse_name: Option<String>,
) {
    set_web_status(app, id, phase, since, activity, muse_name);
}

/// A "finished" notification is only worth it for work that took a while.
const WORTH_REPORTING: Duration = Duration::from_secs(8);
/// Idle samples in a row before the work counts as finished.
const SETTLED: u8 = 3;

/// Feed one sample of the chat into its tab; true when work that took a
/// while has just finished. Reconnecting or waiting holds an in-flight run
/// without starting a fake one on boot.
fn track(tab: &mut Tab, phase: crate::gateway::progress::Phase, now: Instant) -> bool {
    match phase {
        crate::gateway::progress::Phase::Working => {
            tab.web_since.get_or_insert(now);
            tab.idle_samples = 0;
            false
        }
        crate::gateway::progress::Phase::WaitingInput | crate::gateway::progress::Phase::Reconnecting => false,
        crate::gateway::progress::Phase::Error => {
            tab.web_since = None;
            tab.idle_samples = 0;
            false
        }
        crate::gateway::progress::Phase::Idle => {
            if let Some(since) = tab.web_since {
                tab.idle_samples = tab.idle_samples.saturating_add(1);
                if tab.idle_samples >= SETTLED {
                    tab.web_since = None;
                    tab.idle_samples = 0;
                    return now.duration_since(since) >= WORTH_REPORTING;
                }
            }
            false
        }
    }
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
        && super::in_view(app, &account, id)
}

/// An explicit stop must not turn the next idle samples into a completion.
pub(crate) fn cancel_completion(app: &AppHandle, id: &str) {
    with(app, |inner| {
        if let Some(tab) = inner.tabs.get_mut(id) {
            tab.web_since = None;
            tab.idle_samples = 0;
        }
    });
}

fn sample_attention(app: &AppHandle, id: &str, phase: crate::gateway::progress::Phase) {
    let (finished, settled, name) = with(app, |inner| {
        let tab = inner.tabs.entry(id.to_string()).or_default();
        let was_busy = tab.web_since.is_some();
        let finished = track(tab, phase, Instant::now());
        let settled = was_busy && tab.web_since.is_none() && matches!(phase, crate::gateway::progress::Phase::Idle);
        (finished, settled, tab.muse_name.clone())
    })
    .unwrap_or((false, false, None));
    if settled {
        // Short tasks deserve the same in-app checkmark without a desktop notification.
        let _ = app.emit_to(tauri::EventTarget::webview("main"), "app://settled", id);
    }
    if finished {
        // The Now screen lists what was finished today.
        let task = super::gateway::service::last_request(app, id);
        let _ = app.emit_to(tauri::EventTarget::webview("main"), "app://finished", serde_json::json!({"account_id": id, "title": task}));
    }
    // A Muse waiting for an answer is announced by approvals.rs instead.
    if finished
        && super::agents::settings(app).notify_finished
        && !watching(app, id)
        && !super::pill::tells(app, id)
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
                let (phase, since, activity, name) = super::gateway::service::status(&app, &id);
                set_web_status(&app, &id, phase, since, activity, name);
                sample_attention(&app, &id, phase);
                super::muse_tabs::tick(&app, &id, phase.active() || phase == super::gateway::progress::Phase::Reconnecting);
            }
        });
}

/// Muse asks the user to look at a tab.
pub(crate) fn request_attention(app: &AppHandle, id: &str, message: String) {
    with(app, |inner| {
        inner.tabs.entry(id.to_string()).or_default().attention = Some(message.clone());
    });
    changed(app);
}

/// Muse's part in this tab is over for now: it no longer counts as working,
/// so the veil goes and the user can use the page at once.
pub(crate) fn rest(app: &AppHandle, id: &str) {
    with(app, |inner| {
        let tab = inner.tabs.entry(id.to_string()).or_default();
        tab.active.clear();
        tab.recent.clear();
        tab.veiled = false;
    });
    run_veil(app, id, false);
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

/// Of `candidates`, the tab Muse used most recently, if any.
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

/// Muse asked the user to look at this tab and the user has not yet.
pub(crate) fn wants_attention(app: &AppHandle, id: &str) -> bool {
    with(app, |inner| inner.tabs.get(id).is_some_and(|t| t.attention.is_some())).unwrap_or(false)
}


/// Webview hooks: remember the page title, and refresh the panel on loads.
pub(crate) fn title_changed(app: &AppHandle, label: &str, title: String) {
    // Labels are "muse-<tab id>" (lib.rs webview_label).
    let Some(id) = label.strip_prefix("muse-") else { return };
    with(app, |inner| inner.tabs.entry(id.to_string()).or_default().title = Some(title.clone()));
    changed(app);
}

pub(crate) fn page_loaded(app: &AppHandle, label: &str) {
    if let Some(id) = label.strip_prefix("muse-") {
        if super::pages::is_page_id(id) {
            super::pages::touch(app, &[id.to_string()]);
            super::pages::mark_healthy(app, id);
            super::pages::save_debounced(app);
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
    status_for(app, None)
}

pub(crate) fn status_for(app: AppHandle, owner: Option<(&str, Option<&str>)>) -> Result<Vec<TabStatus>, String> {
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
        let session = match owner {
            Some((id, session)) if id == account => session.map(str::to_owned),
            Some(_) => continue,
            None => super::gateway::service::current_session(&app, account),
        };
        for page in pages.iter().filter(|p| p.belongs_to(account, session.as_deref())) {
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
        // Hidden chats still own live pages and their action histories.
        let exists = |id: &String| accounts.contains(id) || pages.iter().any(|p| p.id == *id);
        inner.tabs.retain(|id, _| exists(id));
        inner.muse_tabs.retain(|actor, (tid, _)| accounts.contains(actor) && exists(tid));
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
                let account_tab = inner.tabs.get(account);
                let phase = if *kind == "chat" {
                    match account_tab.map(|t| t.phase) {
                        Some(p) if !p.is_empty() => p,
                        _ => "reconnecting",
                    }
                } else if web_working {
                    "working"
                } else {
                    "idle"
                };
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
                    browser_steps: tab.map(|t| t.browser_steps.clone()).unwrap_or_default(),
                    acting: !takeover && tab.is_some_and(|t| !t.active.is_empty()),
                    signed_in: *kind == "chat" && super::gateway::service::signed_in(account),
                    avatar: if *kind == "chat" { super::gateway::service::avatar(account) } else { None },
                    tab_id: id.clone(),
                    kind,
                    account_id: account.clone(),
                    url,
                    title,
                    working,
                    phase,
                    working_since_ms: account_tab.and_then(|t| t.working_since_ms),
                    activity: account_tab.and_then(|t| t.activity.clone()),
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
            super::browser::clear_cursor(app, id);
            with(app, |inner| inner.tabs.entry(id.clone()).or_default().veiled = false);
            run_veil(app, id, false);
        }
    }
    changed(app);
}

/// Fixed scripts (no data in them). The veil sits over a page tab while Muse
/// works in it: real mouse, touch and key input is swallowed, but Muse's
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

/// "Take over": Muse is refused on this tab until `release_tab`.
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
        assert_eq!(apply_web_status(&mut inner, "acct-1", crate::gateway::progress::Phase::Reconnecting, None, None, None), (true, false));
        assert!(!inner.tabs["acct-1"].web_working);

        assert_eq!(apply_web_status(&mut inner, "acct-1", crate::gateway::progress::Phase::Working, Some(1), None, Some("Veda".into())), (true, true));
        assert_eq!(apply_web_status(&mut inner, "acct-1", crate::gateway::progress::Phase::Working, Some(1), None, None), (false, false));
        assert_eq!(inner.tabs["acct-1"].muse_name.as_deref(), Some("Veda"));
        assert!(inner.tabs["acct-1"].web_working);

        assert_eq!(apply_web_status(&mut inner, "acct-1", crate::gateway::progress::Phase::Idle, None, None, None), (true, true));
        assert!(!inner.tabs["acct-1"].web_working);
        assert_eq!(inner.tabs["acct-1"].muse_name.as_deref(), Some("Veda"));
    }

    #[test]
    fn only_work_that_took_a_while_is_reported() {
        use crate::gateway::progress::Phase;
        let mut tab = Tab::default();
        let start = Instant::now();
        let at = |secs| start + Duration::from_secs(secs);
        // Connecting on startup never fakes a finished task when it goes idle.
        assert!(!track(&mut tab, Phase::Reconnecting, at(0)));
        assert!(!track(&mut tab, Phase::Reconnecting, at(15)));
        assert!(!track(&mut tab, Phase::Idle, at(16)));
        assert!(!track(&mut tab, Phase::Idle, at(17)));
        assert!(!track(&mut tab, Phase::Idle, at(18)));

        assert!(!track(&mut tab, Phase::Working, at(20)));
        assert!(!track(&mut tab, Phase::Idle, at(40)));
        assert!(!track(&mut tab, Phase::Idle, at(41)));
        assert!(track(&mut tab, Phase::Idle, at(42)));
        assert!(!track(&mut tab, Phase::Working, at(50)));
        for second in 51..=53 {
            assert!(!track(&mut tab, Phase::Idle, at(second)), "a short burst");
        }
    }

    #[test]
    fn newtab_urls_are_recognized() {
        assert!(is_newtab_url(&url::Url::parse("tauri://localhost/newtab.html").unwrap()));
        assert!(is_newtab_url(&url::Url::parse("http://localhost:1420/newtab.html").unwrap()));
        assert!(is_newtab_url(&url::Url::parse("tauri://localhost/newtab.html?theme=ruby").unwrap()));
        assert!(!is_newtab_url(&url::Url::parse("https://muse.ai/").unwrap()));
        assert!(!is_newtab_url(&url::Url::parse("https://example.com/newtab.html").unwrap()));
    }

    #[test]
    fn muse_here_is_tracked_per_account() {
        let mut inner = Inner::default();
        let now = Instant::now();
        inner.muse_tabs.insert("acct-1".into(), ("page-1".into(), now));
        inner.muse_tabs.insert("acct-2".into(), ("page-2".into(), now));
        apply_web_status(&mut inner, "acct-2", crate::gateway::progress::Phase::Working, Some(1), None, Some("Scout".into()));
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
