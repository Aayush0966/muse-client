// Page tabs: websites opened under an account, beside its Muse chat.
//
// Every account has one "chat" tab (its muse.ai webview, id = account id).
// A page tab is another child webview, id "page-<n>", that belongs to one
// account and shares that account's profile directory, so it has the same
// cookies and logins. Muse opening a website (the open tool)
// always creates a NEW page tab, in the background; the tab it was opened
// from (usually the chat) is never navigated.
//
// The chat is always on screen. The page the user picked (`shown`) opens
// beside it, on the right: from the chat's Activity panel, which lists the
// pages and what Muse does in them. Nothing opens there by itself. Locking follows lib.rs: never two locks at
// once, and no lock held while calling Tauri.
//
// SLEEP: a page tab nobody has looked at or used for SLEEP_AFTER gives up
// its webview (the biggest memory cost) and keeps only its URL. It wakes,
// at the same URL, when it is shown or Muse acts on it. Page tabs
// are saved to <app_data>/pages.json and come back asleep after a restart.
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager, WebviewUrl};
use url::Url;

use super::AppState;

pub(crate) const PAGE_PREFIX: &str = "page-";

#[derive(Clone)]
pub(crate) struct Page {
    pub(crate) id: String,
    pub(crate) account: String,
    /// None is the main chat. Set at creation even for background actions.
    pub(crate) session: Option<String>,
    /// Some(url) while the tab is asleep: no webview, just where it was.
    pub(crate) asleep: Option<String>,
    /// Last URL seen while awake, so saving still works after the
    /// webview is closed (exit) or before it reports a URL.
    pub(crate) last_url: Option<String>,
    /// When the tab was last on screen or used by Muse.
    pub(crate) last_active: Instant,
    /// Consecutive eval/snapshot failures indicating a wedged/unresponsive tab.
    pub(crate) unresponsive_count: u8,
    /// True when the tab was put to sleep due to a crash or unresponsiveness.
    pub(crate) broken: bool,
    /// When the tab entered the sleeping state.
    pub(crate) asleep_since: Option<Instant>,
}

/// A hidden, idle page tab is put to sleep (or closed if blank/broken) after this long.
const SLEEP_AFTER: Duration = Duration::from_secs(60);
/// A broken/crashed tab that stays asleep and untouched for this long is closed cleanly.
const BROKEN_CLOSE_AFTER: Duration = Duration::from_secs(60);
const SAVE_FILE: &str = "pages.json";
/// Whether `pages.json` needs to be written on the next periodic flush.
static DIRTY: AtomicBool = AtomicBool::new(false);
/// The saved file has been read (or was absent): saving may overwrite it.
/// Before that, save() is a no-op so a partial first account sync can
/// never clobber last session's tabs.
static LOADED: AtomicBool = AtomicBool::new(false);
/// Saved tabs whose account has not synced yet. They stay here (and in
/// every save) until their account appears, instead of being dropped
/// because the first sync was partial.
static PENDING: Mutex<Vec<SavedTab>> = Mutex::new(Vec::new());
/// Serialises the one-time read of pages.json.
static LOAD_LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone, PartialEq, Eq, Debug)]
struct SavedTab {
    account: String,
    session: Option<String>,
    url: String,
}

impl Page {
    pub(crate) fn belongs_to(&self, account: &str, session: Option<&str>) -> bool {
        self.account == account && self.session.as_deref() == session
    }

    fn new(id: String, account: String, session: Option<String>, asleep: Option<String>) -> Self {
        let last_url = asleep.clone();
        let now = Instant::now();
        let asleep_since = asleep.as_ref().map(|_| now);
        Page {
            id,
            account,
            session,
            asleep,
            last_url,
            last_active: now,
            unresponsive_count: 0,
            broken: false,
            asleep_since,
        }
    }
}

pub(crate) fn is_page_id(id: &str) -> bool {
    id.starts_with(PAGE_PREFIX)
}

/// All page tabs, in tab order (each account's tabs in its own order).
pub(crate) fn all(app: &AppHandle) -> Vec<Page> {
    app.state::<AppState>()
        .pages
        .lock()
        .map(|p| p.clone())
        .unwrap_or_default()
}

/// The account a tab belongs to: a chat tab is its own account.
pub(crate) fn account_of(app: &AppHandle, tab: &str) -> Option<String> {
    if is_page_id(tab) {
        all(app).into_iter().find(|p| p.id == tab).map(|p| p.account)
    } else {
        let known = app.state::<AppState>().known_ids.lock().ok()?.contains(tab);
        known.then(|| tab.to_string())
    }
}

pub(crate) fn in_current_chat(app: &AppHandle, account: &str, tab: &str) -> bool {
    let session = super::gateway::service::current_session(app, account);
    all(app).iter().any(|p| p.id == tab && p.belongs_to(account, session.as_deref()))
}

/// The page the user has open beside an account's chat, or the chat's own id
/// when there is none.
pub(crate) fn shown_tab(app: &AppHandle, account: &str) -> String {
    let picked = app
        .state::<AppState>()
        .shown
        .lock()
        .ok()
        .and_then(|s| s.get(account).cloned());
    match picked {
        Some(tab) if in_current_chat(app, account, &tab) => tab,
        _ => account.to_string(),
    }
}

/// Normalise a user or agent URL: bare domains get https://, and only
/// public http(s) URLs without credentials are accepted.
pub(crate) fn web_url(raw: &str) -> Result<Url, String> {
    let raw = raw.trim();
    let full = if raw.contains("://") { raw.to_string() } else { format!("https://{raw}") };
    let url = Url::parse(&full).map_err(|_| "invalid URL".to_string())?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err("only HTTP and HTTPS websites can be opened".into());
    }
    Ok(url)
}

/// Where a new page tab of `account` goes in `pages`: directly below the
/// tab `below` (the chat or one of the account's page tabs), else at the end.
fn insert_at(pages: &[Page], account: &str, below: Option<&str>) -> usize {
    let at = match below {
        // Below the chat: before the account's first page tab.
        Some(tab) if tab == account => pages.iter().position(|p| p.account == account),
        Some(tab) => pages
            .iter()
            .position(|p| p.id == tab && p.account == account)
            .map(|i| i + 1),
        None => None,
    };
    at.unwrap_or(pages.len())
}

/// Create a page tab under `account`, directly below the tab `below` if
/// given (else last). It starts hidden unless `show`. It only ever creates
/// a webview; no existing tab is touched.
/// Blocks until the webview exists: never call it on the main thread
/// (Window::add_child waits for the main thread).
pub(crate) fn open_url(
    app: &AppHandle,
    account: &str,
    session: Option<&str>,
    webview_url: WebviewUrl,
    actor: Option<&str>,
    show: bool,
    below: Option<&str>,
    focus: bool,
) -> Result<String, String> {
    let account = super::sanitize_id(account);
    if is_page_id(&account) || account_of(app, &account).is_none() {
        return Err(format!("account {account} has no webview"));
    }
    let window = app.get_window("main").ok_or("main window is gone")?;
    let state = app.state::<AppState>();
    let id = next_id(app);
    let bounds = super::content_bounds(&window, &id)?;
    let wv = window
        .add_child(
            super::tab_builder(app, &id, &account, webview_url)?,
            bounds.position,
            bounds.size,
        )
        .map_err(|e| e.to_string())?;
    super::configure_webview(&wv);
    let _ = wv.hide();
    {
        let mut pages = state.pages.lock().map_err(|e| e.to_string())?;
        let at = insert_at(&pages, &account, below);
        pages.insert(at, Page::new(id.clone(), account.clone(), session.map(str::to_owned), None));
    }
    // Shown in a pane that is not on screen still counts as unseen.
    let on_screen = show
        && state.visible_ids.lock().is_ok_and(|v| v.contains(&account));
    super::tabs::page_opened(app, &id, actor, !on_screen);
    if show {
        self::show(app, &id)?;
        if focus {
            let _ = wv.set_focus();
        }
    } else {
        super::layout_visible(app)?;
    }
    save(app);
    Ok(id)
}

pub(crate) fn open(
    app: &AppHandle,
    account: &str,
    url: Url,
    actor: Option<&str>,
    show: bool,
    below: Option<&str>,
) -> Result<String, String> {
    let session = super::gateway::service::current_session(app, account);
    open_url(app, account, session.as_deref(), WebviewUrl::External(url), actor, show, below, false)
}

/// Open a new built-in New Tab page directly below the tab `account`'s pane
/// currently shows, show it, and focus it so the user can type right away.
pub(crate) fn open_blank(app: &AppHandle, account: &str) -> Result<String, String> {
    let account = super::sanitize_id(account);
    let below = shown_tab(app, &account);
    let session = super::gateway::service::current_session(app, &account);
    open_url(app, &account, session.as_deref(), blank_url(app), None, true, Some(&below), true)
}

/// Use the same isolated New Tab document for user and Muse-created tabs.
pub(crate) fn blank_url(app: &AppHandle) -> WebviewUrl {
    let theme = super::sanitize_id(&super::agents::settings(app).theme);
    let url = if theme == "wallpaper" {
        match super::wallpaper::compact_query(app) {
            Some(c) => format!("newtab.html?theme={theme}&c={c}"),
            None => format!("newtab.html?theme={theme}"),
        }
    } else {
        format!("newtab.html?theme={theme}")
    };
    WebviewUrl::App(url.into())
}

fn next_id(app: &AppHandle) -> String {
    let n = app.state::<AppState>().next_page.fetch_add(1, Ordering::Relaxed) + 1;
    format!("{PAGE_PREFIX}{n}")
}

/// Mark tabs as in use now (on screen, or acted on by Muse).
pub(crate) fn touch(app: &AppHandle, ids: &[String]) {
    if let Ok(mut pages) = app.state::<AppState>().pages.lock() {
        let now = Instant::now();
        for page in pages.iter_mut().filter(|p| ids.contains(&p.id)) {
            page.last_active = now;
        }
    }
}

/// Record a timeout/failure on a page tab so idle cleanup treats it as broken.
pub(crate) fn mark_unresponsive(app: &AppHandle, id: &str) {
    if !is_page_id(id) {
        return;
    }
    if let Ok(mut pages) = app.state::<AppState>().pages.lock() {
        if let Some(p) = pages.iter_mut().find(|p| p.id == id) {
            p.unresponsive_count = p.unresponsive_count.saturating_add(1);
        }
    }
}

/// Clear responsiveness failure counters once a page loads, navigates, or answers eval.
pub(crate) fn mark_healthy(app: &AppHandle, id: &str) {
    if !is_page_id(id) {
        return;
    }
    if let Ok(mut pages) = app.state::<AppState>().pages.lock() {
        if let Some(p) = pages.iter_mut().find(|p| p.id == id) {
            p.unresponsive_count = 0;
            p.broken = false;
        }
    }
}

/// Whether `tab` is currently visible on screen (window not covered, account visible, tab shown).
pub(crate) fn is_on_screen(app: &AppHandle, tab: &str) -> bool {
    let state = app.state::<AppState>();
    if state.covered.load(Ordering::Relaxed) {
        return false;
    }
    let visible: Vec<String> = state
        .visible_ids
        .lock()
        .map(|v| v.clone())
        .unwrap_or_default();
    visible.iter().any(|a| shown_tab(app, a) == tab)
}

fn on_screen_tabs(app: &AppHandle) -> Vec<String> {
    let state = app.state::<AppState>();
    if state.covered.load(Ordering::Relaxed) {
        return Vec::new();
    }
    let visible: Vec<String> = state
        .visible_ids
        .lock()
        .map(|v| v.clone())
        .unwrap_or_default();
    visible.iter().map(|a| shown_tab(app, a)).collect()
}

fn is_protected(app: &AppHandle, id: &str, on_screen: &[String]) -> bool {
    on_screen.iter().any(|s| s == id)
        || super::tabs::in_takeover(app, id)
        || super::tabs::wants_attention(app, id)
        || super::workflows::uses(app, id)
        || super::tabs::working_actor(app, id).is_some()
        || super::gateway::signin::is_signin_tab(id)
}

#[derive(Debug, PartialEq, Eq)]
enum IdleAction {
    Keep,
    Sleep { url: String, broken: bool },
    Close,
}

/// Pure decision helper for idle/broken page tab lifecycle.
fn classify_idle_tab(
    page: &Page,
    protected: bool,
    live_url: Option<&str>,
    now: Instant,
) -> IdleAction {
    if protected {
        return IdleAction::Keep;
    }
    if page.asleep.is_some() {
        if page.broken
            && page
                .asleep_since
                .is_some_and(|since| now.saturating_duration_since(since) >= BROKEN_CLOSE_AFTER)
        {
            return IdleAction::Close;
        }
        return IdleAction::Keep;
    }
    if now.saturating_duration_since(page.last_active) < SLEEP_AFTER {
        return IdleAction::Keep;
    }
    let recoverable = live_url
        .filter(|u| web_url(u).is_ok())
        .map(str::to_owned)
        .or_else(|| page.last_url.as_deref().filter(|u| web_url(u).is_ok()).map(str::to_owned));
    match recoverable {
        Some(url) => IdleAction::Sleep {
            url,
            broken: page.broken || page.unresponsive_count > 0,
        },
        None => IdleAction::Close,
    }
}

/// Handle a WebKitGTK web-process crash on a page tab: sleep it (if it has a
/// recoverable URL so clicking it reloads cleanly) or close it if blank/broken.
#[cfg(target_os = "linux")]
pub(crate) fn handle_process_terminated(app: &AppHandle, tab: &str, reason: &str) {
    if !is_page_id(tab) {
        return;
    }
    crate::debug::error(&format!("Muse page tab {tab} web process terminated ({reason})"));
    let state = app.state::<AppState>();
    let Ok(_life) = state.webview_lifecycle.lock() else { return };
    let Some(page) = all(app).into_iter().find(|p| p.id == tab) else { return };
    if page.asleep.is_some() {
        return;
    }
    let live_url = app
        .get_webview(&super::webview_label(tab))
        .and_then(|wv| wv.url().ok())
        .map(|u| u.to_string());
    let recoverable = live_url
        .as_deref()
        .filter(|u| web_url(u).is_ok())
        .map(str::to_owned)
        .or_else(|| page.last_url.as_deref().filter(|u| web_url(u).is_ok()).map(str::to_owned));

    if let Some(wv) = app.get_webview(&super::webview_label(tab)) {
        let _ = wv.close();
    }
    match recoverable {
        Some(url) => {
            let now = Instant::now();
            let account = page.account.clone();
            if let Ok(mut pages) = state.pages.lock() {
                if let Some(p) = pages.iter_mut().find(|p| p.id == tab) {
                    p.last_url = Some(url.clone());
                    p.asleep = Some(url);
                    p.asleep_since = Some(now);
                    p.broken = true;
                    p.unresponsive_count = p.unresponsive_count.saturating_add(1);
                }
            }
            let was_shown = state.shown.lock().is_ok_and(|mut shown| {
                if shown.get(&account).map(String::as_str) == Some(tab) {
                    shown.remove(&account);
                    true
                } else {
                    false
                }
            });
            drop(_life);
            if was_shown {
                let _ = super::layout_visible(app);
            }
            DIRTY.store(true, Ordering::Relaxed);
            super::tabs::changed(app);
        }
        None => {
            let account = page.account.clone();
            if let Ok(mut pages) = state.pages.lock() {
                pages.retain(|p| p.id != tab);
            }
            if let Ok(mut shown) = state.shown.lock() {
                if shown.get(&account).map(String::as_str) == Some(tab) {
                    shown.remove(&account);
                }
            }
            drop(_life);
            let _ = super::layout_visible(app);
            super::tabs::forget(app, tab);
            DIRTY.store(true, Ordering::Relaxed);
        }
    }
}

/// Give a sleeping tab its webview back, at the URL it had. No-op when
/// awake. Blocks on the main thread: never call it from the main thread.
pub(crate) fn wake(app: &AppHandle, tab: &str) -> Result<(), String> {
    let label = super::webview_label(tab);
    // Fast path when already awake with a live webview.
    if all(app).iter().any(|p| p.id == tab && p.asleep.is_none()) && app.get_webview(&label).is_some() {
        return Ok(());
    }
    let state = app.state::<AppState>();
    let _guard = state.webview_lifecycle.lock().map_err(|e| e.to_string())?;
    let Some(page) = all(app).into_iter().find(|p| p.id == tab) else {
        return Err(format!("no tab {tab}"));
    };
    if page.asleep.is_none() && app.get_webview(&label).is_some() {
        return Ok(());
    }
    let raw = page.asleep.clone().or_else(|| page.last_url.clone());
    if app.get_webview(&label).is_none() {
        let webview_url = match raw.as_deref().and_then(|u| web_url(u).ok()) {
            Some(url) => WebviewUrl::External(url),
            None => blank_url(app),
        };
        let window = app.get_window("main").ok_or("main window is gone")?;
        let bounds = super::content_bounds(&window, tab)?;
        let wv = window
            .add_child(super::tab_builder(app, tab, &page.account, webview_url)?, bounds.position, bounds.size)
            .map_err(|e| e.to_string())?;
        super::configure_webview(&wv);
        let _ = wv.hide();
    }
    if let Ok(mut pages) = state.pages.lock() {
        if let Some(p) = pages.iter_mut().find(|p| p.id == tab) {
            if let Some(raw) = raw {
                p.last_url = Some(raw);
            }
            p.asleep = None;
            p.asleep_since = None;
            p.broken = false;
            p.unresponsive_count = 0;
            p.last_active = Instant::now();
        }
    }
    drop(_guard);
    super::tabs::changed(app);
    Ok(())
}

/// Put hidden page tabs that nobody used for SLEEP_AFTER to sleep, and cleanly
/// close blank/broken idle tabs (or broken sleeping tabs left untouched).
pub(crate) fn sleep_idle(app: &AppHandle) {
    let on_screen = on_screen_tabs(app);
    // Refresh last_active for tabs currently visible on screen so the 60s
    // countdown only starts after the user leaves the tab.
    if !on_screen.is_empty() {
        touch(app, &on_screen);
    }
    let now = Instant::now();
    let candidates: Vec<String> = all(app)
        .into_iter()
        .filter(|p| {
            let protected = is_protected(app, &p.id, &on_screen);
            if protected {
                return false;
            }
            if p.asleep.is_some() {
                p.broken
                    && p.asleep_since
                        .is_some_and(|since| now.saturating_duration_since(since) >= BROKEN_CLOSE_AFTER)
            } else {
                now.saturating_duration_since(p.last_active) >= SLEEP_AFTER
            }
        })
        .map(|p| p.id)
        .collect();

    let state = app.state::<AppState>();
    for id in candidates {
        let Ok(_life) = state.webview_lifecycle.lock() else { break };
        // Re-verify under the lifecycle lock so a concurrent wake/show/action
        // can never race with closing the webview.
        let Some(page) = all(app).into_iter().find(|p| p.id == id) else {
            continue;
        };
        let on_screen = on_screen_tabs(app);
        let protected = is_protected(app, &id, &on_screen);
        let label = super::webview_label(&id);
        let live_url = if page.asleep.is_none() {
            app.get_webview(&label)
                .and_then(|wv| wv.url().ok())
                .map(|u| u.to_string())
        } else {
            None
        };
        let now = Instant::now();
        match classify_idle_tab(&page, protected, live_url.as_deref(), now) {
            IdleAction::Keep => {}
            IdleAction::Sleep { url, broken } => {
                // Close the webview BEFORE marking asleep and releasing `_life`
                // so a racing `wake()` can never observe a dying webview.
                if let Some(wv) = app.get_webview(&label) {
                    let _ = wv.close();
                }
                if let Ok(mut pages) = state.pages.lock() {
                    if let Some(p) = pages.iter_mut().find(|p| p.id == id) {
                        p.last_url = Some(url.clone());
                        p.asleep = Some(url);
                        p.asleep_since = Some(now);
                        p.broken = broken;
                        p.unresponsive_count = 0;
                    }
                }
                drop(_life);
                DIRTY.store(true, Ordering::Relaxed);
                super::tabs::changed(app);
            }
            IdleAction::Close => {
                if let Some(wv) = app.get_webview(&label) {
                    let _ = wv.close();
                }
                let account = page.account.clone();
                if let Ok(mut pages) = state.pages.lock() {
                    pages.retain(|p| p.id != id);
                }
                if let Ok(mut shown) = state.shown.lock() {
                    if shown.get(&account).map(String::as_str) == Some(id.as_str()) {
                        shown.remove(&account);
                    }
                }
                drop(_life);
                super::tabs::forget(app, &id);
                DIRTY.store(true, Ordering::Relaxed);
            }
        }
    }
}

pub(crate) fn save_if_dirty(app: &AppHandle) {
    if DIRTY.swap(false, Ordering::AcqRel) {
        save(app);
    }
}

fn save_path(app: &AppHandle) -> Option<std::path::PathBuf> {
    app.path().app_data_dir().ok().map(|d| d.join(SAVE_FILE))
}

/// Remember every page tab's account and URL, for the next start.
/// Tabs whose account has not synced yet (PENDING) are written back too,
/// so saving can never drop them. Written via a temp file + rename, so
/// being killed mid-write cannot truncate pages.json.
pub(crate) fn save(app: &AppHandle) {
    if !LOADED.load(Ordering::Relaxed) {
        return; // Never overwrite the saved tabs before they were read back.
    }
    // Refresh last_url from live webviews first (no lock held while
    // asking Tauri), so the list below survives the webviews closing.
    let live: Vec<(String, String)> = all(app)
        .into_iter()
        .filter(|p| p.asleep.is_none())
        .filter_map(|p| {
            let url = app
                .get_webview(&super::webview_label(&p.id))
                .and_then(|wv| wv.url().ok())
                .map(|u| u.to_string())?;
            web_url(&url).ok()?;
            Some((p.id, url))
        })
        .collect();
    if !live.is_empty() {
        if let Ok(mut pages) = app.state::<AppState>().pages.lock() {
            for page in pages.iter_mut() {
                if let Some((_, url)) = live.iter().find(|(id, _)| *id == page.id) {
                    page.last_url = Some(url.clone());
                }
            }
        }
    }
    let mut list: Vec<serde_json::Value> = all(app)
        .into_iter()
        .filter(|p| !super::gateway::signin::is_signin_tab(&p.id))
        .filter_map(|p| {
            let url = p.asleep.clone().or(p.last_url.clone())?;
            web_url(&url).ok()?;
            Some(serde_json::json!({"account": p.account, "session": p.session, "url": url}))
        })
        .collect();
    if let Ok(pending) = PENDING.lock() {
        for tab in pending.iter() {
            list.push(serde_json::json!({"account": tab.account, "session": tab.session, "url": tab.url}));
        }
    }
    let Some(path) = save_path(app) else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, serde_json::Value::Array(list).to_string()).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
}

static SAVE_GEN: AtomicU64 = AtomicU64::new(0);
static SAVE_SCHEDULED: AtomicBool = AtomicBool::new(false);

/// Save soon, coalescing bursts (navigation, title changes, SPA route
/// changes that never fire a page load) on a single tokio task instead of
/// spawning an OS thread per event.
pub(crate) fn save_debounced(app: &AppHandle) {
    SAVE_GEN.fetch_add(1, Ordering::AcqRel);
    DIRTY.store(true, Ordering::Relaxed);
    if SAVE_SCHEDULED.swap(true, Ordering::AcqRel) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            let generation = SAVE_GEN.load(Ordering::Acquire);
            tokio::time::sleep(Duration::from_secs(2)).await;
            if SAVE_GEN.load(Ordering::Acquire) != generation {
                continue;
            }
            SAVE_SCHEDULED.store(false, Ordering::Release);
            // Re-check in case another event arrived right before we cleared SAVE_SCHEDULED.
            if SAVE_GEN.load(Ordering::Acquire) != generation && !SAVE_SCHEDULED.swap(true, Ordering::AcqRel) {
                continue;
            }
            let handle = app.clone();
            let _ = tauri::async_runtime::spawn_blocking(move || {
                DIRTY.store(false, Ordering::Relaxed);
                save(&handle);
            })
            .await;
            break;
        }
    });
}

/// Split saved tabs into those to restore now (their account exists and
/// no identical tab is already open) and those to keep pending (their
/// account has not synced yet). Pure, for tests.
fn merge_restore(
    pending: Vec<SavedTab>,
    accounts: &[String],
    existing: &[SavedTab],
) -> (Vec<SavedTab>, Vec<SavedTab>) {
    let mut create = Vec::new();
    let mut keep = Vec::new();
    for tab in pending {
        if !accounts.contains(&tab.account) {
            keep.push(tab);
        } else if !existing.contains(&tab)
            && !create.contains(&tab)
        {
            create.push(tab);
        }
        // Already open: drop the saved copy, the live tab is the truth.
    }
    (create, keep)
}

/// Bring back last session's page tabs, asleep, for accounts that exist.
/// Safe to call on every account sync: tabs for accounts that have not
/// synced yet stay pending (and stay in pages.json via save) until a
/// later sync brings their account, instead of being dropped because
/// the first sync was partial.
pub(crate) fn restore(app: &AppHandle, accounts: &[String]) {
    if !LOADED.load(Ordering::Relaxed) {
        let _load = LOAD_LOCK.lock();
        if LOADED.load(Ordering::Relaxed) {
            return restore(app, accounts);
        }
        let saved: Vec<SavedTab> = save_path(app)
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str::<Vec<serde_json::Value>>(&s).ok())
            .map(|list| {
                list.iter()
                    .filter_map(|v| {
                        let account = super::sanitize_id(v.get("account")?.as_str()?);
                        let url = v.get("url")?.as_str()?;
                        web_url(url).ok()?;
                        let session = v.get("session").and_then(|s| s.as_str()).map(str::to_owned);
                        Some(SavedTab { account, session, url: url.to_string() })
                    })
                    .take(50)
                    .collect()
            })
            .unwrap_or_default();
        if let Ok(mut pending) = PENDING.lock() {
            *pending = saved;
        }
        // Only now may save() overwrite the file: pending holds
        // everything that was in it.
        LOADED.store(true, Ordering::Relaxed);
    }
    let pending = PENDING.lock().map(|p| p.clone()).unwrap_or_default();
    if pending.is_empty() {
        return;
    }
    let existing: Vec<SavedTab> = all(app)
        .into_iter()
        .filter_map(|p| {
            let url = p.asleep.clone().or(p.last_url.clone())?;
            Some(SavedTab { account: p.account, session: p.session, url })
        })
        .collect();
    let (create, keep) = merge_restore(pending, accounts, &existing);
    if let Ok(mut pending) = PENDING.lock() {
        *pending = keep;
    }
    if create.is_empty() {
        return;
    }
    let restored: Vec<Page> = create
        .into_iter()
        .map(|tab| Page::new(next_id(app), tab.account, tab.session, Some(tab.url)))
        .collect();
    if let Ok(mut pages) = app.state::<AppState>().pages.lock() {
        pages.extend(restored);
    }
    super::tabs::changed(app);
}

/// Pure helper: given the current `pages` list and a `tab` being closed, return
/// `(account, neighbor)` where `neighbor` is the next (or previous) remaining
/// page tab for that same account, or `None` if it was the last one.
fn neighbor_after_close(pages: &[Page], tab: &str) -> Option<(String, Option<String>)> {
    let source = pages.iter().find(|p| p.id == tab)?;
    let account = source.account.clone();
    let mine: Vec<&str> = pages.iter().filter(|p| p.belongs_to(&account, source.session.as_deref())).map(|p| p.id.as_str()).collect();
    let pos = mine.iter().position(|id| *id == tab)?;
    let remaining: Vec<&str> = mine.into_iter().filter(|id| *id != tab).collect();
    let next = remaining
        .get(pos)
        .or_else(|| pos.checked_sub(1).and_then(|i| remaining.get(i)))
        .map(|s| (*s).to_string());
    Some((account, next))
}

/// Close a page tab. If it was the tab on screen, switch to its neighboring
/// page tab for that account, or fall back to the chat when none remain.
pub(crate) fn close(app: &AppHandle, tab: &str) -> Result<(), String> {
    if !is_page_id(tab) {
        return Err("only page tabs can be closed; the chat tab stays".into());
    }
    let state = app.state::<AppState>();
    let (was_shown, next) = {
        let _life = state.webview_lifecycle.lock().map_err(|e| e.to_string())?;
        let (account, next) = {
            let mut pages = state.pages.lock().map_err(|e| e.to_string())?;
            let Some((account, next)) = neighbor_after_close(&pages, tab) else {
                return Err(format!("no tab {tab}"));
            };
            pages.retain(|p| p.id != tab);
            (account, next)
        };
        let was_shown = {
            let mut shown = state.shown.lock().map_err(|e| e.to_string())?;
            if shown.get(&account).map(String::as_str) == Some(tab) {
                if let Some(ref next_id) = next {
                    shown.insert(account.clone(), next_id.clone());
                } else {
                    shown.remove(&account);
                }
                true
            } else {
                false
            }
        };
        if let Some(wv) = app.get_webview(&super::webview_label(tab)) {
            wv.close().map_err(|e| e.to_string())?;
        }
        super::gateway::signin::forget_tab(tab);
        (was_shown, next)
    };
    if was_shown {
        if let Some(ref next_id) = next {
            let _ = wake(app, next_id);
            super::tabs::seen(app, next_id);
        }
    }
    super::layout_visible(app)?;
    super::tabs::forget(app, tab);
    save(app);
    Ok(())
}

/// Close every page tab of a removed account.
pub(crate) fn close_account(app: &AppHandle, account: &str) {
    // The account is really gone (it was known, now removed): its saved
    // tabs go too. Accounts that simply have not synced yet never reach
    // here, so their pending tabs survive a partial first sync.
    if let Ok(mut pending) = PENDING.lock() {
        pending.retain(|tab| tab.account != account);
    }
    let ids: Vec<String> = all(app)
        .into_iter()
        .filter(|p| p.account == account)
        .map(|p| p.id)
        .collect();
    for id in ids {
        let _ = close(app, &id);
    }
    if let Ok(mut shown) = app.state::<AppState>().shown.lock() {
        shown.remove(account);
    }
}

/// Make `tab` the one its account's pane shows (a chat id shows the chat).
/// Showing a tab marks it seen and clears any "Muse needs you" request.
pub(crate) fn show(app: &AppHandle, tab: &str) -> Result<(), String> {
    let account = account_of(app, tab).ok_or_else(|| format!("no tab {tab}"))?;
    if is_page_id(tab) {
        if !in_current_chat(app, &account, tab) {
            return Err("that page belongs to another chat".into());
        }
        // Touch before wake so any concurrent sleep_idle immediately backs off.
        touch(app, &[tab.to_string()]);
        wake(app, tab)?;
    } else {
        super::ensure_chat(app, tab)?;
    }
    {
        let state = app.state::<AppState>();
        let mut shown = state.shown.lock().map_err(|e| e.to_string())?;
        if tab == account {
            shown.remove(&account);
        } else {
            shown.insert(account, tab.to_string());
        }
    }
    super::tabs::seen(app, tab);
    super::layout_visible(app)
}

#[tauri::command]
pub(crate) async fn open_tab(
    app: AppHandle,
    account_id: String,
    url: String,
    show: bool,
) -> Result<String, String> {
    open(&app, &account_id, web_url(&url)?, None, show, None)
}

#[tauri::command]
pub(crate) async fn open_new_tab(
    app: AppHandle,
    account_id: Option<String>,
) -> Result<String, String> {
    let account = match account_id {
        Some(id) if !id.trim().is_empty() => super::sanitize_id(&id),
        _ => app
            .state::<AppState>()
            .active_id
            .lock()
            .map_err(|e| e.to_string())?
            .clone()
            .ok_or_else(|| "no active account".to_string())?,
    };
    open_blank(&app, &account)
}

#[tauri::command]
pub(crate) async fn close_tab(app: AppHandle, tab_id: String) -> Result<(), String> {
    close(&app, &super::sanitize_id(&tab_id))
}

#[tauri::command]
pub(crate) async fn show_tab(app: AppHandle, tab_id: String) -> Result<(), String> {
    show(&app, &super::sanitize_id(&tab_id))
}

/// The chat page's own pages, for its Activity panel.
#[tauri::command]
pub(crate) async fn chat_pages(app: AppHandle, webview: tauri::Webview) -> Result<Vec<super::tabs::TabStatus>, String> {
    let account = super::gateway::service::own(&webview)?;
    let mut tabs = super::tabs::get_tabs_status(app).await?;
    tabs.retain(|t| t.is_page_of(&account));
    Ok(tabs)
}

pub(crate) fn own_page(app: &AppHandle, webview: &tauri::Webview, tab: &str) -> Result<String, String> {
    let account = super::gateway::service::own(webview)?;
    let tab = super::sanitize_id(tab);
    if is_page_id(&tab) && in_current_chat(app, &account, &tab) {
        Ok(tab)
    } else {
        Err("that page is closed".into())
    }
}

/// Open one of this chat's pages beside it, or none.
#[tauri::command]
pub(crate) async fn chat_page_show(app: AppHandle, webview: tauri::Webview, tab_id: Option<String>) -> Result<(), String> {
    let tab = match tab_id {
        Some(tab) => own_page(&app, &webview, &tab)?,
        None => super::gateway::service::own(&webview)?,
    };
    show(&app, &tab)
}

#[tauri::command]
pub(crate) async fn chat_page_close(app: AppHandle, webview: tauri::Webview, tab_id: String) -> Result<(), String> {
    let tab = own_page(&app, &webview, &tab_id)?;
    close(&app, &tab)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tabs(spec: &[(&str, &str)]) -> Vec<Page> {
        spec.iter()
            .map(|(id, account)| Page::new(id.to_string(), account.to_string(), None, None))
            .collect()
    }

    #[test]
    fn new_tab_goes_directly_below_its_anchor_in_its_own_account() {
        let p = tabs(&[("page-1", "a"), ("page-2", "b"), ("page-3", "a")]);
        // Below account a's chat: before a's first page, not at the end.
        assert_eq!(insert_at(&p, "a", Some("a")), 0);
        // Below a page tab: right after it.
        assert_eq!(insert_at(&p, "a", Some("page-1")), 1);
        assert_eq!(insert_at(&p, "a", Some("page-3")), 3);
        assert_eq!(insert_at(&p, "b", Some("b")), 1);
        // Another account's tab is never an anchor.
        assert_eq!(insert_at(&p, "a", Some("page-2")), 3);
        // An account with no page tabs yet, or no anchor: at the end.
        assert_eq!(insert_at(&p, "c", Some("c")), 3);
        assert_eq!(insert_at(&p, "a", None), 3);
    }

    fn saved(spec: &[(&str, &str)]) -> Vec<SavedTab> {
        spec.iter()
            .map(|(account, url)| SavedTab {
                account: account.to_string(),
                session: None,
                url: url.to_string(),
            })
            .collect()
    }

    #[test]
    fn restore_keeps_tabs_for_accounts_not_synced_yet() {
        // First sync only knows account a: b's tab must stay pending,
        // not be dropped (and then overwritten by the next save).
        let pending = saved(&[("a", "https://a.example/"), ("b", "https://discord.com/channels/@me")]);
        let (create, keep) = merge_restore(pending, &["a".to_string()], &[]);
        assert_eq!(create, saved(&[("a", "https://a.example/")]));
        assert_eq!(keep, saved(&[("b", "https://discord.com/channels/@me")]));
        // Second sync brings b: its tab restores then.
        let (create, keep) = merge_restore(keep, &["a".into(), "b".into()], &[]);
        assert_eq!(create, saved(&[("b", "https://discord.com/channels/@me")]));
        assert!(keep.is_empty());
    }

    #[test]
    fn restore_does_not_duplicate_an_open_tab() {
        let pending = saved(&[("a", "https://a.example/"), ("a", "https://a.example/")]);
        let existing = saved(&[("a", "https://a.example/")]);
        let (create, keep) = merge_restore(pending, &["a".into()], &existing);
        assert!(create.is_empty());
        assert!(keep.is_empty());
    }

    #[test]
    fn other_conversations_are_never_page_targets_or_neighbors() {
        let mut p = tabs(&[("page-1", "a"), ("page-2", "a"), ("page-3", "a")]);
        p[1].session = Some("other".into());
        assert!(!p[1].belongs_to("a", None));
        assert!(!p[1].belongs_to("b", Some("other")));
        assert!(p[1].belongs_to("a", Some("other")));
        assert_eq!(neighbor_after_close(&p, "page-1").unwrap().1.as_deref(), Some("page-3"));
        assert_eq!(neighbor_after_close(&p, "page-2").unwrap().1, None);
    }

    #[test]
    fn restoring_the_same_site_in_two_chats_keeps_both() {
        let existing = saved(&[("a", "https://a.example/")]);
        let mut other = existing.clone();
        other[0].session = Some("other".into());
        assert_eq!(merge_restore(other.clone(), &["a".into()], &existing).0, other);
    }

    #[test]
    fn closing_a_page_tab_focuses_neighbor_in_same_account() {
        let p = tabs(&[("page-1", "a"), ("page-2", "b"), ("page-3", "a"), ("page-4", "a")]);
        // Closing first or middle tab selects the next tab in the same account.
        assert_eq!(neighbor_after_close(&p, "page-1"), Some(("a".into(), Some("page-3".into()))));
        assert_eq!(neighbor_after_close(&p, "page-3"), Some(("a".into(), Some("page-4".into()))));
        // Closing last tab selects the previous tab in the same account.
        assert_eq!(neighbor_after_close(&p, "page-4"), Some(("a".into(), Some("page-3".into()))));
        // Closing the only tab of an account returns None (falls back to chat).
        assert_eq!(neighbor_after_close(&p, "page-2"), Some(("b".into(), None)));
        assert_eq!(neighbor_after_close(&p, "page-99"), None);
    }

    #[test]
    fn idle_tab_sleep_and_close_policy() {
        let now = Instant::now();
        let old = now - SLEEP_AFTER;
        let fresh = now - Duration::from_secs(30);

        // Fresh idle tab stays awake.
        let mut p = Page::new("page-1".into(), "a".into(), None, None);
        p.last_active = fresh;
        assert_eq!(classify_idle_tab(&p, false, Some("https://example.com"), now), IdleAction::Keep);

        // Protected tab (on-screen, working, takeover, attention, workflow) never sleeps.
        p.last_active = old;
        assert_eq!(classify_idle_tab(&p, true, Some("https://example.com"), now), IdleAction::Keep);

        // Healthy unprotected tab idle >= 60s sleeps at its live URL.
        assert_eq!(
            classify_idle_tab(&p, false, Some("https://example.com"), now),
            IdleAction::Sleep { url: "https://example.com".into(), broken: false }
        );

        // Blank / newtab / failed-load tab with no valid last_url closes cleanly after 60s.
        assert_eq!(classify_idle_tab(&p, false, Some("tauri://localhost/newtab.html"), now), IdleAction::Close);
        assert_eq!(classify_idle_tab(&p, false, Some("about:blank"), now), IdleAction::Close);
        assert_eq!(classify_idle_tab(&p, false, None, now), IdleAction::Close);

        // Unresponsive tab with a valid last_url sleeps as broken after 60s.
        p.last_url = Some("https://stuck.example/".into());
        p.unresponsive_count = 1;
        assert_eq!(
            classify_idle_tab(&p, false, None, now),
            IdleAction::Sleep { url: "https://stuck.example/".into(), broken: true }
        );

        // Healthy sleeping tab stays asleep indefinitely (0 RAM, wakeable).
        let mut healthy_asleep = Page::new("page-2".into(), "a".into(), None, Some("https://ok.example/".into()));
        healthy_asleep.asleep_since = Some(now - Duration::from_secs(300));
        assert_eq!(classify_idle_tab(&healthy_asleep, false, None, now), IdleAction::Keep);

        // Broken sleeping tab closes cleanly if left untouched for BROKEN_CLOSE_AFTER (60s).
        let mut broken_asleep = Page::new("page-3".into(), "a".into(), None, Some("https://stuck.example/".into()));
        broken_asleep.broken = true;
        broken_asleep.asleep_since = Some(now - Duration::from_secs(30));
        assert_eq!(classify_idle_tab(&broken_asleep, false, None, now), IdleAction::Keep);
        broken_asleep.asleep_since = Some(now - BROKEN_CLOSE_AFTER);
        assert_eq!(classify_idle_tab(&broken_asleep, false, None, now), IdleAction::Close);
        // Protected broken sleeping tab is not closed while protected.
        assert_eq!(classify_idle_tab(&broken_asleep, true, None, now), IdleAction::Keep);
    }
}
