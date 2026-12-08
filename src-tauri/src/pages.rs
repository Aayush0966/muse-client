// Page tabs: websites opened under an account, beside its Muse chat.
//
// Every account has one "chat" tab (its muse.ai webview, id = account id).
// A page tab is another child webview, id "page-<n>", that belongs to one
// account and shares that account's profile directory, so it has the same
// cookies and logins. Muse opening a website (bridge /navigate or /open_tab)
// always creates a NEW page tab directly below the tab the account's pane
// was showing, and shows it; the tab it was opened from (usually the chat)
// is never navigated and stays right above it.
//
// Each visible pane shows one tab of its account: the chat unless the user
// picked a page tab (`shown`). Locking follows lib.rs: never two locks at
// once, and no lock held while calling Tauri.
//
// SLEEP: a page tab nobody has looked at or used for SLEEP_AFTER gives up
// its webview (the biggest memory cost) and keeps only its URL. It wakes,
// at the same URL, when it is shown or the bridge acts on it. Page tabs
// are saved to <app_data>/pages.json and come back asleep after a restart.
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager, WebviewUrl};
use url::Url;

use super::AppState;

pub(crate) const PAGE_PREFIX: &str = "page-";

#[derive(Clone)]
pub(crate) struct Page {
    pub(crate) id: String,
    pub(crate) account: String,
    /// Some(url) while the tab is asleep: no webview, just where it was.
    pub(crate) asleep: Option<String>,
    /// When the tab was last on screen or used by the bridge.
    pub(crate) last_active: Instant,
}

/// A hidden, idle page tab is put to sleep after this long.
const SLEEP_AFTER: Duration = Duration::from_secs(10 * 60);
const SAVE_FILE: &str = "pages.json";
static RESTORED: AtomicBool = AtomicBool::new(false);

impl Page {
    fn new(id: String, account: String, asleep: Option<String>) -> Self {
        Page { id, account, asleep, last_active: Instant::now() }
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

/// The tab an account's pane shows: a page tab the user opened, or the chat.
pub(crate) fn shown_tab(app: &AppHandle, account: &str) -> String {
    let picked = app
        .state::<AppState>()
        .shown
        .lock()
        .ok()
        .and_then(|s| s.get(account).cloned());
    match picked {
        Some(tab) if account_of(app, &tab).as_deref() == Some(account) => tab,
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
    let bounds = super::content_bounds(&window)?;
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
        pages.insert(at, Page::new(id.clone(), account.clone(), None));
    }
    // Shown in a pane that is not on screen still counts as unseen.
    let on_screen = show
        && state.visible_ids.lock().is_ok_and(|v| v.contains(&account));
    super::tabs::page_opened(app, &id, &account, actor, !on_screen);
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
    open_url(app, account, WebviewUrl::External(url), actor, show, below, false)
}

/// Open a new built-in New Tab page directly below the tab `account`'s pane
/// currently shows, show it, and focus it so the user can type right away.
pub(crate) fn open_blank(app: &AppHandle, account: &str) -> Result<String, String> {
    #[cfg(target_os = "linux")]
    if super::tab_session::requested() {
        return Err("new tabs are disabled in tab-session mode".into());
    }
    let account = super::sanitize_id(account);
    let below = shown_tab(app, &account);
    open_url(
        app,
        &account,
        WebviewUrl::App("newtab.html".into()),
        None,
        true,
        Some(&below),
        true,
    )
}

fn next_id(app: &AppHandle) -> String {
    let n = app.state::<AppState>().next_page.fetch_add(1, Ordering::Relaxed) + 1;
    format!("{PAGE_PREFIX}{n}")
}

/// Mark tabs as in use now (on screen, or acted on by the bridge).
pub(crate) fn touch(app: &AppHandle, ids: &[String]) {
    if let Ok(mut pages) = app.state::<AppState>().pages.lock() {
        let now = Instant::now();
        for page in pages.iter_mut().filter(|p| ids.contains(&p.id)) {
            page.last_active = now;
        }
    }
}

/// Give a sleeping tab its webview back, at the URL it had. No-op when
/// awake. Blocks on the main thread: never call it from the main thread.
pub(crate) fn wake(app: &AppHandle, tab: &str) -> Result<(), String> {
    let Some(page) = all(app).into_iter().find(|p| p.id == tab) else {
        return Err(format!("no tab {tab}"));
    };
    let Some(raw) = page.asleep else { return Ok(()) };
    let state = app.state::<AppState>();
    let _guard = state.creating.lock().map_err(|e| e.to_string())?;
    if app.get_webview(&super::webview_label(tab)).is_none() {
        let url = web_url(&raw)?;
        let window = app.get_window("main").ok_or("main window is gone")?;
        let bounds = super::content_bounds(&window)?;
        let wv = window
            .add_child(super::tab_builder(app, tab, &page.account, WebviewUrl::External(url))?, bounds.position, bounds.size)
            .map_err(|e| e.to_string())?;
        super::configure_webview(&wv);
        let _ = wv.hide();
    }
    if let Ok(mut pages) = app.state::<AppState>().pages.lock() {
        if let Some(p) = pages.iter_mut().find(|p| p.id == tab) {
            p.asleep = None;
            p.last_active = Instant::now();
        }
    }
    super::tabs::slept(app, tab, false);
    Ok(())
}

/// Put hidden page tabs that nobody used for SLEEP_AFTER to sleep.
pub(crate) fn sleep_idle(app: &AppHandle) {
    let visible: Vec<String> = app
        .state::<AppState>()
        .visible_ids
        .lock()
        .map(|v| v.clone())
        .unwrap_or_default();
    let on_screen: Vec<String> = visible.iter().map(|a| shown_tab(app, a)).collect();
    let idle: Vec<String> = all(app)
        .into_iter()
        .filter(|p| {
            p.asleep.is_none()
                && p.last_active.elapsed() >= SLEEP_AFTER
                && !on_screen.contains(&p.id)
                && !super::tabs::in_takeover(app, &p.id)
                && super::tabs::working_actor(app, &p.id).is_none()
        })
        .map(|p| p.id)
        .collect();
    for id in idle {
        let Some(wv) = app.get_webview(&super::webview_label(&id)) else { continue };
        let url = wv.url().map(|u| u.to_string()).unwrap_or_default();
        if url.is_empty() || web_url(&url).is_err() {
            continue;
        }
        if let Ok(mut pages) = app.state::<AppState>().pages.lock() {
            if let Some(p) = pages.iter_mut().find(|p| p.id == id) {
                p.asleep = Some(url);
            }
        }
        let _ = wv.close();
        super::tabs::slept(app, &id, true);
    }
}

fn save_path(app: &AppHandle) -> Option<std::path::PathBuf> {
    app.path().app_data_dir().ok().map(|d| d.join(SAVE_FILE))
}

/// Remember every page tab's account and URL, for the next start.
pub(crate) fn save(app: &AppHandle) {
    if !RESTORED.load(Ordering::Relaxed) {
        return; // Never overwrite the saved tabs before they were read back.
    }
    let list: Vec<serde_json::Value> = all(app)
        .into_iter()
        .filter_map(|p| {
            let url = p.asleep.clone().or_else(|| {
                app.get_webview(&super::webview_label(&p.id))
                    .and_then(|wv| wv.url().ok())
                    .map(|u| u.to_string())
            })?;
            web_url(&url).ok()?;
            Some(serde_json::json!({"account": p.account, "url": url}))
        })
        .collect();
    let Some(path) = save_path(app) else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(path, serde_json::Value::Array(list).to_string());
}

/// Bring back last session's page tabs, asleep, for accounts that exist.
/// Runs once, after the accounts are known.
pub(crate) fn restore(app: &AppHandle, accounts: &[String]) {
    if RESTORED.swap(true, Ordering::Relaxed) {
        return;
    }
    let Some(saved) = save_path(app)
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str::<Vec<serde_json::Value>>(&s).ok())
    else {
        return;
    };
    let restored: Vec<Page> = saved
        .iter()
        .filter_map(|v| {
            let account = super::sanitize_id(v.get("account")?.as_str()?);
            let url = v.get("url")?.as_str()?;
            (accounts.contains(&account) && web_url(url).is_ok())
                .then(|| Page::new(next_id(app), account, Some(url.to_string())))
        })
        .take(50)
        .collect();
    if let Ok(mut pages) = app.state::<AppState>().pages.lock() {
        pages.extend(restored);
    }
    super::tabs::changed(app);
}

/// Close a page tab. Its pane falls back to the chat.
pub(crate) fn close(app: &AppHandle, tab: &str) -> Result<(), String> {
    if !is_page_id(tab) {
        return Err("only page tabs can be closed; the chat tab stays".into());
    }
    let removed = {
        let state = app.state::<AppState>();
        let mut pages = state.pages.lock().map_err(|e| e.to_string())?;
        let before = pages.len();
        pages.retain(|p| p.id != tab);
        before != pages.len()
    };
    if !removed {
        return Err(format!("no tab {tab}"));
    }
    if let Some(wv) = app.get_webview(&super::webview_label(tab)) {
        wv.close().map_err(|e| e.to_string())?;
    }
    super::layout_visible(app)?;
    super::tabs::forget(app, tab);
    save(app);
    Ok(())
}

/// Close every page tab of a removed account.
pub(crate) fn close_account(app: &AppHandle, account: &str) {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn tabs(spec: &[(&str, &str)]) -> Vec<Page> {
        spec.iter()
            .map(|(id, account)| Page::new(id.to_string(), account.to_string(), None))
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
}
