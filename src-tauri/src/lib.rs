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
// MEMORY: an account's webview is only created the first time it is shown
// (or the bridge acts in it), and idle page tabs sleep (pages.rs), so a
// second account costs nothing until it's used.
//
// Checked with `cargo check` on Linux. Locking note: no function below ever
// holds two AppState locks at once, and no lock is held while calling a
// function that locks again (the `creating` guard only serialises webview
// creation and is never taken on the main thread).

mod agents;
mod bridge;
mod pages;
mod tabs;
mod tray;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Mutex;
use std::sync::atomic::AtomicU64;
use std::time::Duration;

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
    #[serde(default)]
    label: Option<String>,
}

/// run_command stops a program after this long unless told otherwise.
const COMMAND_TIMEOUT_SECS: u64 = 60;
/// Output beyond this is cut, so one noisy command can't eat memory.
const MAX_COMMAND_OUTPUT: usize = 1024 * 1024;
const MAX_READ_BYTES: u64 = 10 * 1024 * 1024;

#[derive(Default)]
struct AppState {
    /// Every account. Its chat webview exists only once it was needed.
    known_ids: Mutex<HashSet<String>>,
    /// Account id -> the name the user gave it in the sidebar.
    labels: Mutex<HashMap<String, String>>,
    /// Held while a webview is created, so two callers can't race.
    creating: Mutex<()>,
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
    pages::touch(app, &on_screen);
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
                tabs::page_loaded(wv.app_handle(), wv.label(), payload.url().as_str());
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

/// Create an account's chat webview if it doesn't exist yet (hidden).
/// Blocks on the main thread: never call it from the main thread.
pub(crate) fn ensure_chat(app: &tauri::AppHandle, id: &str) -> Result<(), String> {
    let id = sanitize_id(id);
    let known = app
        .state::<AppState>()
        .known_ids
        .lock()
        .map_err(|e| e.to_string())?
        .contains(&id);
    if !known {
        return Err(format!("account {id} does not exist"));
    }
    let state = app.state::<AppState>();
    let _guard = state.creating.lock().map_err(|e| e.to_string())?;
    if app.get_webview(&webview_label(&id)).is_some() {
        return Ok(());
    }
    let window = app.get_window("main").ok_or("main window is gone")?;
    let url: Url = MUSE_URL.parse().map_err(|e: url::ParseError| e.to_string())?;
    let bounds = content_bounds(&window)?;
    let wv = window
        .add_child(tab_builder(app, &id, &id, url)?, bounds.position, bounds.size)
        .map_err(|e| e.to_string())?;
    let _ = wv.hide();
    Ok(())
}

/// Make sure a tab has a webview: create an account's chat on first use,
/// or wake a sleeping page tab. Never call it from the main thread.
pub(crate) fn ensure_tab(app: &tauri::AppHandle, id: &str) -> Result<(), String> {
    if pages::is_page_id(id) {
        pages::wake(app, id)
    } else {
        ensure_chat(app, id)
    }
}

/// The name the user gave an account, or its id.
pub(crate) fn account_label(app: &tauri::AppHandle, id: &str) -> String {
    app.state::<AppState>()
        .labels
        .lock()
        .ok()
        .and_then(|l| l.get(id).cloned())
        .unwrap_or_else(|| id.to_string())
}

/// Record the account list and close webviews of removed accounts. Webviews
/// are NOT created here: an account loads the first time it is shown.
#[tauri::command]
async fn sync_accounts(app: tauri::AppHandle, accounts: Vec<AccountMeta>) -> Result<(), String> {
    let wanted: HashSet<String> = accounts.iter().map(|a| sanitize_id(&a.id)).collect();
    {
        let state = app.state::<AppState>();
        let _sync = state.syncing_accounts.lock().await;
        let known = state.known_ids.lock().map_err(|e| e.to_string())?.clone();
        for id in known.iter().filter(|id| !wanted.contains(*id)) {
            pages::close_account(&app, id);
            if let Some(wv) = app.get_webview(&webview_label(id)) {
                wv.close().map_err(|e| e.to_string())?;
            }
        }
        *state.known_ids.lock().map_err(|e| e.to_string())? = wanted.clone();
        *state.labels.lock().map_err(|e| e.to_string())? = accounts
            .iter()
            .map(|a| {
                let id = sanitize_id(&a.id);
                let label = a.label.clone().filter(|l| !l.trim().is_empty()).unwrap_or(id.clone());
                (id, label)
            })
            .collect();
        state
            .visible_ids
            .lock()
            .map_err(|e| e.to_string())?
            .retain(|id| wanted.contains(id));
    }
    let ids: Vec<String> = wanted.into_iter().collect();
    pages::restore(&app, &ids);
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
    // First time on screen: create the chat (and wake the tab it shows).
    for id in &ids {
        ensure_chat(&app, id)?;
        let shown = pages::shown_tab(&app, id);
        if shown != *id {
            pages::wake(&app, &shown)?;
        }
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
    agents::set_skills(&app, &sanitize_id(&id), skills.clone());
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
/// stdout. Runs as the user, on this machine. It never blocks the app: the
/// program runs asynchronously, is stopped after `timeout_secs` (default 60,
/// max 600), and its output is cut at 1 MiB. A non-zero exit is an error
/// carrying the command's stderr.
#[tauri::command]
async fn run_command(
    program: String,
    args: Vec<String>,
    timeout_secs: Option<u64>,
) -> Result<String, String> {
    run_program(program, args, timeout_secs).await
}

pub(crate) async fn run_program(
    program: String,
    args: Vec<String>,
    timeout_secs: Option<u64>,
) -> Result<String, String> {
    let timeout = Duration::from_secs(timeout_secs.unwrap_or(COMMAND_TIMEOUT_SECS).clamp(1, 600));
    let child = tokio::process::Command::new(&program)
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("failed to run {program}: {e}"))?;
    let output = tokio::time::timeout(timeout, child.wait_with_output())
        .await
        .map_err(|_| format!("{program} was stopped after {}s", timeout.as_secs()))?
        .map_err(|e| format!("failed to run {program}: {e}"))?;
    let text = |bytes: &[u8]| {
        let mut out = String::from_utf8_lossy(&bytes[..bytes.len().min(MAX_COMMAND_OUTPUT)]).to_string();
        if bytes.len() > MAX_COMMAND_OUTPUT {
            out.push_str("\n… (output cut at 1 MiB)");
        }
        out
    };
    if output.status.success() {
        Ok(text(&output.stdout))
    } else {
        let stderr = text(&output.stderr);
        Err(if stderr.trim().is_empty() {
            format!("command exited with status {}", output.status)
        } else {
            stderr
        })
    }
}

/// Read a text file from the local machine (up to 10 MiB).
#[tauri::command]
async fn read_file(path: String) -> Result<String, String> {
    let meta = tokio::fs::metadata(&path)
        .await
        .map_err(|e| format!("failed to read {path}: {e}"))?;
    if meta.len() > MAX_READ_BYTES {
        return Err(format!("{path} is larger than 10 MiB"));
    }
    tokio::fs::read_to_string(&path)
        .await
        .map_err(|e| format!("failed to read {path}: {e}"))
}

/// Write a text file on the local machine.
#[tauri::command]
async fn write_file(path: String, content: String) -> Result<(), String> {
    tokio::fs::write(&path, content)
        .await
        .map_err(|e| format!("failed to write {path}: {e}"))
}

/// A desktop notification on any OS (tauri-plugin-notification).
pub(crate) fn notify_user(app: &tauri::AppHandle, title: &str, body: &str) -> Result<(), String> {
    use tauri_plugin_notification::NotificationExt;
    app.notification()
        .builder()
        .title(title)
        .body(body)
        .show()
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn notify(app: tauri::AppHandle, title: String, body: String) -> Result<(), String> {
    notify_user(&app, &title, &body)
}

/// Ctrl+Shift+M (Cmd+Shift+M on macOS) shows or hides Muse from anywhere.
#[cfg(desktop)]
fn register_hotkey(app: &tauri::App) -> Result<(), String> {
    use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};
    #[cfg(target_os = "macos")]
    let modifier = Modifiers::SUPER;
    #[cfg(not(target_os = "macos"))]
    let modifier = Modifiers::CONTROL;
    let toggle = Shortcut::new(Some(modifier | Modifiers::SHIFT), Code::KeyM);
    app.handle()
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(move |app, shortcut, event| {
                    if shortcut == &toggle && event.state() == ShortcutState::Pressed {
                        tray::toggle_window(app);
                    }
                })
                .build(),
        )
        .map_err(|e| e.to_string())?;
    app.global_shortcut().register(toggle).map_err(|e| e.to_string())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default();
    builder
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .manage(AppState::default())
        .manage(tabs::Tabs::default())
        .manage(agents::Agents::default())
        .setup(|app| {
            // Localhost bridge (BRIDGE.md). Never blocks startup.
            agents::load(app.handle());
            bridge::start(app.handle().clone());
            let handle = app.handle().clone();
            if let Some(window) = app.get_window("main") {
                window.on_window_event(move |event| match event {
                    tauri::WindowEvent::Resized(_)
                    | tauri::WindowEvent::ScaleFactorChanged { .. } => {
                        let _ = layout_visible(&handle);
                    }
                    tauri::WindowEvent::Focused(true) => tabs::seen_on_screen(&handle),
                    _ => {}
                });
            }
            // Put idle hidden page tabs to sleep, once a minute.
            let sleeper = app.handle().clone();
            std::thread::Builder::new()
                .name("muse-tab-sleep".into())
                .spawn(move || loop {
                    std::thread::sleep(Duration::from_secs(60));
                    pages::sleep_idle(&sleeper);
                })
                .map_err(|e| e.to_string())?;
            // System tray and the global hotkey: best effort, never fatal.
            if let Err(e) = tray::build(app) {
                eprintln!("tray unavailable: {e}");
            }
            #[cfg(desktop)]
            if let Err(e) = register_hotkey(app) {
                eprintln!("global hotkey unavailable: {e}");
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
            notify,
            agents::get_agent_config,
            agents::set_plugin_enabled,
            agents::open_agent_folder,
            agents::get_notes,
            agents::clear_inbox
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
