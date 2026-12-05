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
use std::sync::atomic::Ordering;

use tauri::{AppHandle, Manager};
use url::Url;

use super::AppState;

pub(crate) const PAGE_PREFIX: &str = "page-";

#[derive(Clone)]
pub(crate) struct Page {
    pub(crate) id: String,
    pub(crate) account: String,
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
pub(crate) fn open(
    app: &AppHandle,
    account: &str,
    url: Url,
    by_muse: bool,
    show: bool,
    below: Option<&str>,
) -> Result<String, String> {
    let account = super::sanitize_id(account);
    if is_page_id(&account) || account_of(app, &account).is_none() {
        return Err(format!("account {account} has no webview"));
    }
    let window = app.get_window("main").ok_or("main window is gone")?;
    let state = app.state::<AppState>();
    let n = state.next_page.fetch_add(1, Ordering::Relaxed) + 1;
    let id = format!("{PAGE_PREFIX}{n}");
    let bounds = super::content_bounds(&window)?;
    let wv = window
        .add_child(
            super::tab_builder(app, &id, &account, url)?,
            bounds.position,
            bounds.size,
        )
        .map_err(|e| e.to_string())?;
    let _ = wv.hide();
    {
        let mut pages = state.pages.lock().map_err(|e| e.to_string())?;
        let at = insert_at(&pages, &account, below);
        pages.insert(at, Page { id: id.clone(), account: account.clone() });
    }
    // Shown in a pane that is not on screen still counts as unseen.
    let on_screen = show
        && state.visible_ids.lock().is_ok_and(|v| v.contains(&account));
    super::tabs::page_opened(app, &id, by_muse, !on_screen);
    if show {
        self::show(app, &id)?;
    } else {
        super::layout_visible(app)?;
    }
    Ok(id)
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
    open(&app, &account_id, web_url(&url)?, false, show, None)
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
            .map(|(id, account)| Page { id: id.to_string(), account: account.to_string() })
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
