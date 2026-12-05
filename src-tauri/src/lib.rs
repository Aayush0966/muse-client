// Muse client — Phases 1–4.
//
// One window: a React sidebar (the main webview) plus one child webview per
// Muse account, each loading https://muse.ai.
//
// SESSION ISOLATION (Phase 1, the important part): every account's webview
// is created with its own `data_directory` (<app_data>/profiles/<account-id>).
// Tauri/wry keys the underlying WebKit WebContext by data_directory, and on
// Linux each WebContext gets its own WebsiteDataManager (separate base
// data/cache directories) plus its own persistent cookie store
// (<dir>/cookies). So two accounts never share cookies, local storage, or
// cache — each is a fully separate Muse login.
//
// PHASE 2: split view (two accounts side by side) via `set_visible_accounts`,
// and per-account skill preferences injected into the account's webview
// session storage (`set_account_skills`).
// PHASE 3: browser control (navigate/reload/back/forward on a webview) and
// computer control (run a command, read/write files, desktop notification)
// via Tauri commands. No SSH — the app runs on the laptop and talks to the
// OS directly. There is no MCP server; the Tauri commands are the surface,
// and an MCP server is a possible future step.
// BRIDGE: bridge.rs serves those same commands as JSON on 127.0.0.1:8899
// for an agent reaching the laptop over SSH (see BRIDGE.md).
// PAGE TABS (pages.rs): websites open in extra webviews nested under their
// account (same profile), beside the chat rather than replacing it.
// PHASE 4: system tray (Show / Quit). Keyboard shortcuts, the update check,
// and file attach live in the React shell.
//
// NOTE: this Rust is UNCOMPILED (no cargo check was run, per the user's
// no-heavy-tests instruction). In particular the tray/menu code and the
// split-view layout should be verified with `cargo check` before trusting
// them. Locking note: no function below ever holds two AppState locks at
// once, and no lock is held while calling a function that locks again.

mod bridge;
mod pages;
mod tabs;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::AtomicU64;

use serde::Deserialize;
use tauri::{
    LogicalPosition, LogicalSize, Manager, Position, Rect, Size, WebviewUrl, Window,
};
use tauri::webview::WebviewBuilder;
use url::Url;

// Width of the React sidebar in logical pixels.
// Must match SIDEBAR_WIDTH_PX in src/App.tsx.
const SIDEBAR_WIDTH: f64 = 220.0;
// Height of the tab strip the shell draws above each pane.
// Must match TABSTRIP_HEIGHT_PX in src/App.tsx.
const TABSTRIP_HEIGHT: f64 = 34.0;
const MUSE_URL: &str = "https://muse.ai";

#[derive(Deserialize, Clone)]
struct AccountMeta {
    id: String,
}

#[derive(Default)]
struct AppState {
    /// Accounts that currently have a webview.
    known_ids: Mutex<HashSet<String>>,
    syncing_accounts: tauri::async_runtime::Mutex<()>,
    /// Currently visible account id (the "active" one).
    active_id: Mutex<Option<String>>,
    /// Currently visible account ids, in layout order.
    /// 1 entry = single view, 2 entries = split view.
    visible_ids: Mutex<Vec<String>>,
    /// Page tabs (pages.rs), in the order they were opened.
    pages: Mutex<Vec<pages::Page>>,
    /// Account id -> the page tab its pane shows. Absent = the chat.
    shown: Mutex<HashMap<String, String>>,
    next_page: AtomicU64,
}

fn webview_label(id: &str) -> String {
    format!("muse-{id}")
}

/// Keep only filesystem-safe characters for use as a directory name.
fn sanitize_id(id: &str) -> String {
    let clean: String = id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    if clean.is_empty() {
        "account".to_string()
    } else {
        clean
    }
}

fn profile_dir(app: &tauri::AppHandle, id: &str) -> Result<PathBuf, String> {
    let base = app.path().app_data_dir().map_err(|e| e.to_string())?;
    Ok(base.join("profiles").join(sanitize_id(id)))
}

/// Bounds of the content area (everything right of the sidebar), in logical pixels.
fn content_bounds(window: &Window) -> Result<Rect, String> {
    let size = window.inner_size().map_err(|e| e.to_string())?;
    let scale = window.scale_factor().map_err(|e| e.to_string())?;
    let logical = size.to_logical::<f64>(scale);
    let width = (logical.width - SIDEBAR_WIDTH).max(1.0);
    Ok(Rect {
        position: Position::Logical(LogicalPosition::new(SIDEBAR_WIDTH, TABSTRIP_HEIGHT)),
        size: Size::Logical(LogicalSize::new(width, (logical.height - TABSTRIP_HEIGHT).max(1.0))),
    })
}

/// Bounds for the i-th visible webview when `count` webviews share the
/// content area. One webview fills the area; two split it evenly, with the
/// second pane taking the remainder so rounding never leaves a gap.
fn pane_bounds(window: &Window, index: usize, count: usize) -> Result<Rect, String> {
    let full = content_bounds(window)?;
    if count <= 1 {
        return Ok(full);
    }
    let (x0, y0, w, h) = match (&full.position, &full.size) {
        (Position::Logical(p), Size::Logical(s)) => (p.x, p.y, s.width, s.height),
        _ => return Ok(full),
    };
    let half = (w / 2.0).floor();
    let (x, width) = if index == 0 {
        (x0, half)
    } else {
        (x0 + half, w - half)
    };
    Ok(Rect {
        position: Position::Logical(LogicalPosition::new(x, y0)),
        size: Size::Logical(LogicalSize::new(width, h)),
    })
}

/// Lay out the visible panes (1 = single, 2 = split). Each pane shows its
/// account's shown tab (the chat or a page tab, pages.rs); every other
/// tab is hidden.
fn layout_visible(app: &tauri::AppHandle) -> Result<(), String> {
    let visible = app
        .state::<AppState>()
        .visible_ids
        .lock()
        .map_err(|e| e.to_string())?
        .clone();
    let mut every: Vec<String> = app
        .state::<AppState>()
        .known_ids
        .lock()
        .map_err(|e| e.to_string())?
        .iter()
        .cloned()
        .collect();
    every.extend(pages::all(app).into_iter().map(|p| p.id));
    let Some(window) = app.get_window("main") else {
        return Ok(());
    };
    let count = visible.len().max(1);
    let mut on_screen = Vec::new();
    for (i, account) in visible.iter().enumerate() {
        let tab = pages::shown_tab(app, account);
        if let Some(wv) = app.get_webview(&webview_label(&tab)) {
            let bounds = pane_bounds(&window, i, count)?;
            wv.set_bounds(bounds).map_err(|e| e.to_string())?;
            let _ = wv.show();
        }
        on_screen.push(tab);
    }
    for other in every {
        if !on_screen.contains(&other) {
            if let Some(wv) = app.get_webview(&webview_label(&other)) {
                let _ = wv.hide();
            }
        }
    }
    Ok(())
}

/// The builder for any tab's webview: account `account`'s chat (id =
/// account) or one of its page tabs. Every tab of an account shares the
/// account's profile directory, so logins carry over.
fn tab_builder(
    app: &tauri::AppHandle,
    id: &str,
    account: &str,
    url: Url,
) -> Result<WebviewBuilder<tauri::Wry>, String> {
    let dir = profile_dir(app, account)?;
    let builder = WebviewBuilder::new(webview_label(id), WebviewUrl::External(url))
        .data_directory(dir)
        // Tabs panel: page titles and loads (tabs.rs).
        .on_document_title_changed(|wv, title| {
            tabs::title_changed(wv.app_handle(), wv.label(), title)
        })
        .on_page_load(|wv, payload| {
            if matches!(payload.event(), tauri::webview::PageLoadEvent::Finished) {
                tabs::page_loaded(wv.app_handle());
            }
        });
    // Links that open a new window become a page tab under the same
    // account. Sized popups (OAuth sign-in windows) keep the default
    // behaviour so `window.opener` flows still work.
    let (handle, source, owner) = (app.clone(), id.to_string(), account.to_string());
    Ok(builder.on_new_window(move |url, features| {
        if features.size().is_some() || !matches!(url.scheme(), "http" | "https") {
            return tauri::webview::NewWindowResponse::Allow;
        }
        let (app, source, owner) = (handle.clone(), source.clone(), owner.clone());
        // add_child waits for the main thread, which is running this
        // callback: create the tab from a worker instead.
        tauri::async_runtime::spawn(async move {
            // A link the bridge clicked opens in the background; a link the
            // user clicked in the tab on screen opens in front.
            let by_muse = tabs::is_working(&app, &source);
            let on_screen = !by_muse
                && app
                    .state::<AppState>()
                    .visible_ids
                    .lock()
                    .is_ok_and(|v| v.contains(&owner))
                && pages::shown_tab(&app, &owner) == source;
            if let Err(e) = pages::open(&app, &owner, url, by_muse, on_screen, None) {
                eprintln!("Muse: could not open tab: {e}");
            }
        });
        tauri::webview::NewWindowResponse::Deny
    }))
}

/// Find a tab's webview: an account id (its chat) or a page tab id.
fn webview_for(app: &tauri::AppHandle, id: &str) -> Result<tauri::Webview, String> {
    let id = sanitize_id(id);
    app.get_webview(&webview_label(&id))
        .ok_or_else(|| format!("no webview for account {id}"))
}

/// Ensure a child webview exists for every account and close webviews for
/// accounts that were removed. New webviews start hidden; the visible ones
/// are shown by `set_visible_accounts`.
#[tauri::command]
async fn sync_accounts(
    app: tauri::AppHandle,
    window: Window,
    accounts: Vec<AccountMeta>,
) -> Result<(), String> {
    let url: Url = MUSE_URL.parse().map_err(|e: url::ParseError| e.to_string())?;
    let wanted: HashSet<String> = accounts.iter().map(|a| sanitize_id(&a.id)).collect();

    {
        let state = app.state::<AppState>();
        let _sync = state.syncing_accounts.lock().await;
        // Never hold known_ids while Tauri waits for the UI thread.
        let mut known = state.known_ids.lock().map_err(|e| e.to_string())?.clone();

        // Close webviews for removed accounts. (Their profile data stays on disk.)
        for id in known
            .iter()
            .filter(|id| !wanted.contains(*id))
            .cloned()
            .collect::<Vec<_>>()
        {
            pages::close_account(&app, &id);
            if let Some(wv) = app.get_webview(&webview_label(&id)) {
                wv.close().map_err(|e| e.to_string())?;
            }
            known.remove(&id);
            state.known_ids.lock().map_err(|e| e.to_string())?.remove(&id);
        }

        // Create webviews for new accounts.
        for account in &accounts {
            let id = sanitize_id(&account.id);
            if known.contains(&id) {
                continue;
            }
            let bounds = content_bounds(&window)?;
            let (w, h) = match bounds.size {
                Size::Logical(s) => (s.width, s.height),
                Size::Physical(s) => (s.width as f64, s.height as f64),
            };
            let builder = tab_builder(&app, &id, &id, url.clone())?;
            let wv = window
                .add_child(
                    builder,
                    LogicalPosition::new(SIDEBAR_WIDTH, TABSTRIP_HEIGHT),
                    LogicalSize::new(w, h),
                )
                .map_err(|e| e.to_string())?;
            // Start hidden; set_visible_accounts shows the visible ones.
            let _ = wv.hide();
            known.insert(id.clone());
            state.known_ids.lock().map_err(|e| e.to_string())?.insert(id);
        }
    }

    // Prune the visible list to accounts that still exist, then re-lay out.
    let known = app
        .state::<AppState>()
        .known_ids
        .lock()
        .map_err(|e| e.to_string())?
        .clone();
    {
        let state = app.state::<AppState>();
        let mut visible = state
            .visible_ids
            .lock()
            .map_err(|e| e.to_string())?;
        visible.retain(|id| known.contains(id));
    }
    layout_visible(&app)
}

/// Show the given accounts (1 = single view, 2 = split view) and hide the
/// rest. Unknown ids are ignored. The first id becomes the active account.
#[tauri::command]
async fn set_visible_accounts(app: tauri::AppHandle, ids: Vec<String>) -> Result<(), String> {
    let known = app
        .state::<AppState>()
        .known_ids
        .lock()
        .map_err(|e| e.to_string())?
        .clone();
    let ids: Vec<String> = ids
        .into_iter()
        .map(|id| sanitize_id(&id))
        .filter(|id| known.contains(id))
        .collect();
    {
        let state = app.state::<AppState>();
        let mut visible = state
            .visible_ids
            .lock()
            .map_err(|e| e.to_string())?;
        *visible = ids.clone();
    }
    if let Some(first) = ids.first() {
        let state = app.state::<AppState>();
        let mut active = state
            .active_id
            .lock()
            .map_err(|e| e.to_string())?;
        *active = Some(first.clone());
    }
    layout_visible(&app)
}

/// Show one account's webview and hide the others. (Kept for compatibility;
/// the shell now uses `set_visible_accounts`.)
#[tauri::command]
async fn set_active_account(app: tauri::AppHandle, id: String) -> Result<(), String> {
    set_visible_accounts(app, vec![id]).await
}

/// Store an account's enabled skill names inside that account's webview
/// session storage, so the preference lives with the session.
//
// MECHANISM + LIMIT: Muse's skills are server-side, so the client cannot
// hard-enforce which skills the server offers. This records the user's
// per-account skill choice in the webview's own localStorage (key
// "muse-client.skills") as the session's skill preference, and it is also
// kept in the shell's localStorage. It is a preference + injection hook,
// not server-side enforcement.
#[tauri::command]
async fn set_account_skills(
    app: tauri::AppHandle,
    id: String,
    skills: Vec<String>,
) -> Result<(), String> {
    let wv = match webview_for(&app, &id) {
        Ok(wv) => wv,
        // Webview not created yet; the shell keeps the preference.
        Err(_) => return Ok(()),
    };
    let json = serde_json::to_string(&skills).map_err(|e| e.to_string())?;
    let js = format!("try{{localStorage.setItem('muse-client.skills',{json})}}catch(e){{}}");
    let _ = wv.eval(js);
    Ok(())
}

/// Navigate an account's webview to a URL. Bare domains get https:// added.
#[tauri::command]
async fn browser_navigate(app: tauri::AppHandle, id: String, url: String) -> Result<(), String> {
    let wv = webview_for(&app, &id)?;
    wv.navigate(pages::web_url(&url)?).map_err(|e| e.to_string())
}

/// Reload an account's webview.
#[tauri::command]
async fn browser_reload(app: tauri::AppHandle, id: String) -> Result<(), String> {
    webview_for(&app, &id)?
        .reload()
        .map_err(|e| e.to_string())
}

/// Go back in an account's webview history (via the page's history object;
/// the Webview type exposes no native back/forward).
#[tauri::command]
async fn browser_back(app: tauri::AppHandle, id: String) -> Result<(), String> {
    webview_for(&app, &id)?
        .eval("history.back()")
        .map_err(|e| e.to_string())
}

/// Go forward in an account's webview history.
#[tauri::command]
async fn browser_forward(app: tauri::AppHandle, id: String) -> Result<(), String> {
    webview_for(&app, &id)?
        .eval("history.forward()")
        .map_err(|e| e.to_string())
}

/// Run a local program with explicit args (no shell parsing) and return its
/// stdout. Runs as the user, on this machine — no SSH. A non-zero exit is
/// an error carrying the command's stderr. Note: this blocks while the
/// command runs; keep commands short.
#[tauri::command]
async fn run_command(program: String, args: Vec<String>) -> Result<String, String> {
    let output = std::process::Command::new(&program)
        .args(&args)
        .output()
        .map_err(|e| format!("failed to run {program}: {e}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    if output.status.success() {
        Ok(stdout)
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).to_string();
        Err(if stderr.trim().is_empty() {
            format!("command exited with status {}", output.status)
        } else {
            stderr
        })
    }
}

/// Read a text file from the local machine.
#[tauri::command]
async fn read_file(path: String) -> Result<String, String> {
    std::fs::read_to_string(&path).map_err(|e| format!("failed to read {path}: {e}"))
}

/// Write a text file on the local machine.
#[tauri::command]
async fn write_file(path: String, content: String) -> Result<(), String> {
    std::fs::write(&path, content).map_err(|e| format!("failed to write {path}: {e}"))
}

/// Show a desktop notification via notify-send (Linux). Errors if
/// notify-send is not installed.
#[tauri::command]
async fn notify(title: String, body: String) -> Result<(), String> {
    let status = std::process::Command::new("notify-send")
        .arg(&title)
        .arg(&body)
        .status()
        .map_err(|e| format!("failed to run notify-send: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("notify-send exited with status {status}"))
    }
}

/// Build the system tray icon with a Show / Quit menu. Best effort: if the
// tray cannot be created (for example no system tray is running), the app
// still starts and works.
fn build_tray(app: &tauri::App) -> Result<(), String> {
    use tauri::menu::MenuBuilder;
    use tauri::tray::TrayIconBuilder;
    let menu = MenuBuilder::new(app)
        .text("show", "Show Muse")
        .text("quit", "Quit")
        .build()
        .map_err(|e| e.to_string())?;
    let mut builder = TrayIconBuilder::new()
        .menu(&menu)
        .tooltip("Muse")
        .on_menu_event(|app, event| match event.id().as_ref() {
            "show" => {
                if let Some(window) = app.get_window("main") {
                    let _ = window.show();
                    let _ = window.set_focus();
                }
            }
            "quit" => app.exit(0),
            _ => {}
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app).map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default();
    builder
        .plugin(tauri_plugin_opener::init())
        .manage(AppState::default())
        .manage(tabs::Tabs::default())
        .setup(|app| {
            // Localhost bridge (BRIDGE.md). Never blocks startup.
            bridge::start(app.handle().clone());
            let handle = app.handle().clone();
            if let Some(window) = app.get_window("main") {
                window.on_window_event(move |event| {
                    if matches!(
                        event,
                        tauri::WindowEvent::Resized(_)
                            | tauri::WindowEvent::ScaleFactorChanged { .. }
                    ) {
                        let _ = layout_visible(&handle);
                    }
                });
            }
            // System tray (Phase 4). Best effort — a failure here must not
            // stop the app from starting.
            if let Err(e) = build_tray(app) {
                eprintln!("tray unavailable: {e}");
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            bridge::bridge_status,
            tabs::get_tabs_status,
            tabs::take_over_tab,
            tabs::release_tab,
            tabs::set_all_takeover,
            pages::open_tab,
            pages::close_tab,
            pages::show_tab,
            sync_accounts,
            set_active_account,
            set_visible_accounts,
            set_account_skills,
            browser_navigate,
            browser_reload,
            browser_back,
            browser_forward,
            run_command,
            read_file,
            write_file,
            notify
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
