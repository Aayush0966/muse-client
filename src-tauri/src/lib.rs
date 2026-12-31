// Muse client — Phases 1–4.
//
// One window: the React interface (the main webview) plus one child webview per
// Muse account, showing the chat page (gateway/), which talks to Muse
// directly. muse.ai itself is only loaded to sign in.
//
// SESSION ISOLATION (Phase 1, the important part): every account's webview
// is created with its own `data_directory` (<app_data>/profiles/<account-id>).
// Tauri/wry keys the underlying WebKit WebContext by data_directory, and on
// Linux each WebContext gets its own WebsiteDataManager (separate base
// data/cache directories) plus its own persistent cookie store
// (<dir>/cookies). So two accounts never share cookies, local storage, or
// cache — each is a fully separate Muse login.
//
// PHASE 2: per-account skill preferences injected into the account's webview
// session storage (`set_account_skills`).
// PHASE 3: browser control (navigate/reload/back/forward on a webview) and
// computer control (run a command, read/write files, desktop notification)
// via Tauri commands. No SSH — the app runs on the laptop and talks to the
// OS directly. There is no MCP server; the Tauri commands are the surface,
// and an MCP server is a possible future step.
// BROWSER TOOLS: browser.rs runs what Muse asks for in its own page tabs.
// PAGE TABS (pages.rs): websites open in extra webviews nested under their
// account (same profile), beside the chat rather than replacing it.
// PHASE 4: system tray (Show / Quit). Keyboard shortcuts, the update check,
// and file attach live in the React shell.
//
// MEMORY: an account's webview is only created the first time it is shown
// (or Muse acts in it), and idle page tabs sleep (pages.rs), so a
// second account costs nothing until it's used.
//
// Checked with `cargo check` on Linux. Locking note: no function below ever
// holds two AppState locks at once, and no lock is held while calling a
// function that locks again (the `webview_lifecycle` guard only serialises
// webview creation/sleep/close and is never taken on the main thread).

mod agents;
mod approvals;
mod browser;
mod computer;
mod desktop;
mod debug;
mod gateway;
mod widgets;
mod library;
mod wallpaper;
mod wayland_pointer;
mod meet;
mod muse_tabs;
mod notify;
mod pages;
mod pill;
mod quick;
mod relay;
mod run;
mod shell;
mod tabs;
mod tray;
mod update;
mod workflows;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use serde::Deserialize;
use tauri::{
    Emitter, LogicalPosition, LogicalSize, Manager, Position, Rect, Size, WebviewUrl, Window,
};
use tauri::webview::WebviewBuilder;
use url::Url;

// Height of the bar across the top of the window. Must match --top in
// src/tokens.css.
const TOP_BAR: f64 = 64.0;
// Height of the toolbar the shell draws above a page tab. The chat has its
// own header, so it starts right under the bar.
// Must match TOOLBAR_HEIGHT_PX in src/storage.ts.
const TOOLBAR_HEIGHT: f64 = 48.0;
// A page opens beside the chat, with this gap to drag between them. In a
// window narrower than BESIDE there is no room, so it covers the chat.
// Both must match src/storage.ts.
const GUTTER: f64 = 10.0;
const BESIDE: f64 = 900.0;
/// The chat's part of the window while a page is open beside it.
const SPLIT: f64 = 0.44;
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
/// Maximum UTF-8 payload accepted by native `copy_text`.
const MAX_CLIPBOARD_BYTES: usize = 4 * 1024 * 1024;

#[derive(Default)]
struct AppState {
    #[cfg(target_os = "linux")]
    content_size: Mutex<Option<(f64, f64)>>,
    /// Every account. Its chat webview exists only once it was needed.
    known_ids: Mutex<HashSet<String>>,
    /// Account id -> the name the user gave it in Settings.
    labels: Mutex<HashMap<String, String>>,
    /// Held while a webview is created, put to sleep, or closed, so two callers can't race.
    pub(crate) webview_lifecycle: Mutex<()>,
    syncing_accounts: tauri::async_runtime::Mutex<()>,
    /// Currently visible account id (the "active" one).
    active_id: Mutex<Option<String>>,
    /// The account on screen (at most one entry; split view was removed).
    visible_ids: Mutex<Vec<String>>,
    /// Page tabs (pages.rs), in the order they were opened.
    pages: Mutex<Vec<pages::Page>>,
    /// Account id -> the page tab open beside its chat. Absent = none.
    shown: Mutex<HashMap<String, String>>,
    /// The chat's part of the window beside a page; None until dragged.
    split: Mutex<Option<f64>>,
    next_page: AtomicU64,
    /// The interface is showing a screen or dialog of its own, so every
    /// pane is hidden (they are drawn above the interface).
    covered: AtomicBool,
}

fn webview_label(id: &str) -> String {
    format!("muse-{id}")
}

pub(crate) fn is_muse_url(url: &Url) -> bool {
    url.scheme() == "https"
        && url
            .host_str()
            .is_some_and(|h| h == "muse.ai" || h.ends_with(".muse.ai"))
}

/// Whether WebKitGTK can build an audio sink: `libgstautodetect.so` must be
/// findable in a GStreamer plugin directory. Under the AppImage that
/// directory is missing (the AppImage sets GST_PLUGIN_SYSTEM_PATH_1_0 to
/// $APPDIR/usr/lib/gstreamer-1.0 but bundles no plugins), so the media
/// player's `createAudioSink()` gets NULL and RELEASE_ASSERTs (SIGABRT)
/// the web process on any page with <video> or <audio>.
#[cfg(target_os = "linux")]
fn gstreamer_autodetect_in(
    system_path: Option<&str>,
    plugin_path: Option<&str>,
    in_appimage: bool,
    extra_defaults: &[std::path::PathBuf],
) -> bool {
    use std::path::PathBuf;
    let mut dirs: Vec<PathBuf> = Vec::new();
    let has_system_override = system_path.is_some_and(|p| !p.is_empty());
    if let Some(paths) = system_path {
        dirs.extend(std::env::split_paths(paths).filter(|p| !p.as_os_str().is_empty()));
    }
    if let Some(paths) = plugin_path {
        dirs.extend(std::env::split_paths(paths).filter(|p| !p.as_os_str().is_empty()));
    }
    // GStreamer only searches default system directories when
    // GST_PLUGIN_SYSTEM_PATH_1_0 is unset/empty. Inside an AppImage, host
    // plugins are also ABI-incompatible with the bundled libgstreamer.
    if !has_system_override && !in_appimage {
        dirs.extend(extra_defaults.iter().cloned());
    }
    dirs.iter().any(|d| d.join("libgstautodetect.so").is_file())
}

#[cfg(target_os = "linux")]
fn gstreamer_autodetect_available() -> bool {
    use std::path::PathBuf;
    let system_path = std::env::var("GST_PLUGIN_SYSTEM_PATH_1_0")
        .ok()
        .or_else(|| std::env::var("GST_PLUGIN_SYSTEM_PATH").ok());
    let plugin_path = std::env::var("GST_PLUGIN_PATH_1_0")
        .ok()
        .or_else(|| std::env::var("GST_PLUGIN_PATH").ok());
    let in_appimage = std::env::var_os("APPDIR").is_some();
    let defaults = [
        PathBuf::from("/usr/lib/gstreamer-1.0"),
        PathBuf::from("/usr/lib/x86_64-linux-gnu/gstreamer-1.0"),
        PathBuf::from("/usr/lib64/gstreamer-1.0"),
        PathBuf::from("/usr/lib/aarch64-linux-gnu/gstreamer-1.0"),
    ];
    gstreamer_autodetect_in(
        system_path.as_deref(),
        plugin_path.as_deref(),
        in_appimage,
        &defaults,
    )
}

/// Configure media/WebRTC, low-RAM WebKitGTK cache/compositing settings, and
/// crash recovery for page tabs on Linux WebKitGTK.
pub(crate) fn configure_webview(wv: &tauri::Webview) {
    #[cfg(target_os = "linux")]
    {
        let app = wv.app_handle().clone();
        let tab_id = wv.label().strip_prefix("muse-").map(str::to_owned);
        // Without a usable GStreamer audio sink, any page with <video> or
        // <audio> SIGABRTs the web process (see gstreamer_autodetect_available).
        // Disable media instead of crashing; the page still loads and works.
        let media_ok = gstreamer_autodetect_available();
        let _ = wv.with_webview(move |platform_wv| {
            use gtk::glib::object::ObjectExt;
            use webkit2gtk::{SettingsExt, WebContextExt, WebViewExt};
            let wk_wv = platform_wv.inner();
            if let Some(ctx) = WebViewExt::context(&wk_wv) {
                ctx.set_cache_model(webkit2gtk::CacheModel::DocumentViewer);
            }
            if let Some(settings) = WebViewExt::settings(&wk_wv) {
                settings.set_hardware_acceleration_policy(webkit2gtk::HardwareAccelerationPolicy::OnDemand);
                settings.set_enable_smooth_scrolling(true);
                settings.set_enable_page_cache(false);
                settings.set_enable_media_stream(media_ok);
                settings.set_enable_webaudio(media_ok);
                settings.set_enable_mediasource(media_ok);
                settings.set_media_playback_requires_user_gesture(false);
                if settings.find_property("enable-media").is_some() {
                    settings.set_property("enable-media", media_ok);
                }
                if settings.find_property("enable-webrtc").is_some() {
                    settings.set_property("enable-webrtc", true);
                }
            }
            if let Some(id) = tab_id.filter(|id| pages::is_page_id(id)) {
                wk_wv.connect_web_process_terminated(move |_, reason| {
                    let app = app.clone();
                    let id = id.clone();
                    let reason_text = format!("{reason:?}");
                    tauri::async_runtime::spawn_blocking(move || {
                        pages::handle_process_terminated(&app, &id, &reason_text);
                    });
                });
            }
        });
    }
    #[cfg(not(target_os = "linux"))]
    let _ = wv;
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

/// On Linux the GTK webview container excludes decorations. Its size is
/// the source of truth for the panes, including when tiling changes the window.
#[cfg(target_os = "linux")]
fn track_content_size(window: &Window) {
    use gtk::prelude::*;
    let Ok(vbox) = window.default_vbox() else { return };
    let Some(container) = vbox.children().into_iter().find_map(|child| {
        child.downcast::<gtk::Fixed>().ok()
    }) else { return };
    let app = window.app_handle().clone();
    let save_size = move |allocation: &gtk::Allocation| {
        let (width, height) = (allocation.width(), allocation.height());
        if width <= 1 || height <= 1 { return; }
        let next = (f64::from(width), f64::from(height));
        let changed = if let Ok(mut size) = app.state::<AppState>().content_size.lock() {
            let changed = *size != Some(next);
            *size = Some(next);
            changed
        } else { false };
        if changed {
            let handle = app.clone();
            // Moving children can queue another GTK allocation. Defer until
            // this allocation is complete and ignore duplicate dimensions.
            gtk::glib::idle_add_local_once(move || {
                if let Err(error) = layout_visible(&handle) {
                    crate::debug::error(&format!("Muse pane layout: {error}"));
                }
            });
        }
    };
    save_size(&container.allocation());
    container.connect_size_allocate(move |_, allocation| save_size(allocation));
}

/// The account on screen.
#[cfg(target_os = "linux")]
fn focused_account(app: &tauri::AppHandle) -> Option<String> {
    app.state::<AppState>().visible_ids.lock().ok()?.first().cloned()
}

/// Pick the account whose chat dictation should be toggled: explicit request
/// (if known), else the account currently on screen, else the active account,
/// else the first known signed-in account. Never returns a page tab id.
fn resolve_mic_account(app: &tauri::AppHandle, requested: Option<&str>) -> Option<String> {
    let known = app.state::<AppState>().known_ids.lock().ok()?.clone();
    if let Some(id) = requested.map(sanitize_id).filter(|id| known.contains(id)) {
        return Some(id);
    }
    if let Some(id) = app
        .state::<AppState>()
        .visible_ids
        .lock()
        .ok()
        .and_then(|v| v.first().cloned())
        .filter(|id| known.contains(id))
    {
        return Some(id);
    }
    if let Some(id) = app
        .state::<AppState>()
        .active_id
        .lock()
        .ok()
        .and_then(|a| a.clone())
        .filter(|id| known.contains(id))
    {
        return Some(id);
    }
    let mut ids: Vec<String> = known.into_iter().collect();
    ids.sort();
    ids.iter()
        .find(|id| gateway::service::signed_in(id))
        .cloned()
        .or_else(|| ids.into_iter().next())
}

/// Toggle dictation in the active account's chat webview. Emits
/// `chat://toggle-mic` ONLY to that chat webview (never broadcast, never to
/// untrusted web pages). Keeps any right-side split browser page open when the
/// chat is already in view; switches to the chat first when covered or hidden.
fn trigger_chat_mic(app: &tauri::AppHandle, requested: Option<&str>) -> Result<(), String> {
    let account = resolve_mic_account(app, requested).ok_or("no active account")?;
    let label = webview_label(&account);
    let covered = app.state::<AppState>().covered.load(Ordering::Relaxed);
    let on_screen = !covered
        && app
            .state::<AppState>()
            .visible_ids
            .lock()
            .ok()
            .is_some_and(|v| v.first().map(String::as_str) == Some(account.as_str()))
        && in_view(app, &account, &account);
    if on_screen {
        if let Some(wv) = app.get_webview(&label) {
            let _ = wv.set_focus();
            return app
                .emit_to(tauri::EventTarget::webview(label), "chat://toggle-mic", ())
                .map_err(|e| e.to_string());
        }
    }
    // Chat is covered (Settings/Now) or hidden behind a narrow full-width page:
    // ask the shell to bring the chat into view first, then toggle its mic.
    let _ = app.emit_to(tauri::EventTarget::webview("main"), "quick://open", account.clone());
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        let _ = ensure_chat(&handle, &account);
        for _ in 0..16 {
            let ready = !handle.state::<AppState>().covered.load(Ordering::Relaxed)
                && in_view(&handle, &account, &account)
                && handle.get_webview(&label).is_some();
            if ready {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        if let Some(wv) = handle.get_webview(&label) {
            let _ = wv.set_focus();
        }
        let _ = handle.emit_to(tauri::EventTarget::webview(label), "chat://toggle-mic", ());
    });
    Ok(())
}

/// Toggle dictation in the active Muse's chat. Allowed only for the main
/// interface webview (Command Palette & non-Linux Ctrl+M/Cmd+M fallback).
#[tauri::command]
async fn toggle_chat_mic(app: tauri::AppHandle, account: Option<String>) -> Result<(), String> {
    trigger_chat_mic(&app, account.as_deref())
}

/// Only the app's own local screens (`main`, `quick`, or account chat pages
/// `/chat.html` — never external page tabs `muse-p*`) may write the clipboard.
pub(crate) fn is_local_app_webview(label: &str, url: Option<&Url>) -> bool {
    if label == "main" {
        return true;
    }
    let Some(u) = url else { return false };
    if u.scheme() == "https" {
        return false;
    }
    if label == quick::LABEL {
        return u.path() == "/quick.html";
    }
    label
        .strip_prefix("muse-")
        .is_some_and(|id| !pages::is_page_id(id) && u.path() == "/chat.html")
}

fn validate_clipboard_text(text: &str) -> Result<(), String> {
    if text.len() > MAX_CLIPBOARD_BYTES {
        return Err("text is too large for the clipboard".into());
    }
    Ok(())
}

#[cfg(target_os = "linux")]
async fn copy_via_wl_copy(text: &str) -> Result<(), String> {
    use tokio::io::AsyncWriteExt;

    let session_env = desktop::session_env();
    let on_wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
        || session_env.iter().any(|kv| kv.starts_with("WAYLAND_DISPLAY="));
    if !on_wayland {
        return Err("not on Wayland".into());
    }
    let mut cmd = tokio::process::Command::new("wl-copy");
    if text.is_empty() {
        cmd.arg("--clear").stdin(Stdio::null());
    } else {
        cmd.args(["--type", "text/plain;charset=utf-8"]).stdin(Stdio::piped());
    }
    // Never pipe stdout/stderr: wl-copy forks a background daemon that inherits
    // open FDs, which would hang waiting for EOF.
    cmd.stdout(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true);
    for kv in session_env {
        if let Some((k, v)) = kv.split_once('=') {
            if std::env::var_os(k).is_none() {
                cmd.env(k, v);
            }
        }
    }
    let mut child = cmd.spawn().map_err(|e| format!("wl-copy unavailable: {e}"))?;
    if !text.is_empty() {
        let mut stdin = child.stdin.take().ok_or("wl-copy stdin unavailable")?;
        tokio::time::timeout(Duration::from_secs(2), async {
            stdin.write_all(text.as_bytes()).await?;
            stdin.flush().await
        })
        .await
        .map_err(|_| "wl-copy write timed out".to_string())?
        .map_err(|e| format!("wl-copy write failed: {e}"))?;
        drop(stdin);
    }
    let status = tokio::time::timeout(Duration::from_secs(2), child.wait())
        .await
        .map_err(|_| "wl-copy timed out".to_string())?
        .map_err(|e| format!("wl-copy wait failed: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("wl-copy exited with {status}"))
    }
}

#[cfg(target_os = "linux")]
async fn copy_via_gtk(app: &tauri::AppHandle, text: String) -> Result<(), String> {
    let (tx, rx) = std::sync::mpsc::channel();
    app.run_on_main_thread(move || {
        let clipboard = gtk::Clipboard::get(&gtk::gdk::SELECTION_CLIPBOARD);
        clipboard.set_text(&text);
        clipboard.store();
        let _ = tx.send(());
    })
    .map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn_blocking(move || rx.recv_timeout(Duration::from_secs(2)))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|_| "clipboard did not answer".to_string())
}

/// Write UTF-8 text to the system clipboard reliably on Linux Wayland/Hyprland
/// (preferring `wl-copy` so clipboard ownership persists across apps without
/// blocking, with GTK clipboard fallback). On non-Linux, returns an error so
/// JS falls back to `navigator.clipboard.writeText`.
#[tauri::command]
async fn copy_text(app: tauri::AppHandle, webview: tauri::Webview, text: String) -> Result<(), String> {
    let url = webview.url().ok();
    if !is_local_app_webview(webview.label(), url.as_ref()) {
        return Err("only local app screens may write the clipboard".into());
    }
    validate_clipboard_text(&text)?;
    #[cfg(target_os = "linux")]
    {
        if copy_via_wl_copy(&text).await.is_ok() {
            return Ok(());
        }
        return copy_via_gtk(&app, text).await;
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (app, text);
        Err("native clipboard copy is only supported on Linux".into())
    }
}

/// Intercept Ctrl+K, Ctrl+M, Ctrl+1..9, Ctrl+W, Ctrl+Tab, and Alt+1..9 across
/// the GTK window (including inside child webviews).
#[cfg(target_os = "linux")]
fn install_shortcuts(window: &Window) {
    use gtk::gdk;
    use gtk::prelude::*;
    let Ok(gtk_win) = window.gtk_window() else { return };
    let app = window.app_handle().clone();
    gtk_win.connect_key_press_event(move |_, ev| {
        let state = ev.state();
        let ctrl = state.contains(gdk::ModifierType::CONTROL_MASK);
        let alt = state.contains(gdk::ModifierType::MOD1_MASK);
        let shift = state.contains(gdk::ModifierType::SHIFT_MASK);
        let super_key = state.contains(gdk::ModifierType::SUPER_MASK);
        let key = ev.keyval();
        // Ctrl+K, Ctrl+M, Ctrl+1..9, and Ctrl+W belong to the interface even
        // while a right-side page webview or top bar has keyboard focus.
        if ctrl && !alt && !shift && !super_key {
            if let Some(c) = key.to_unicode() {
                if c.eq_ignore_ascii_case(&'k') {
                    let _ = app.emit("app://palette", ());
                    return gtk::glib::Propagation::Stop;
                }
                if c.eq_ignore_ascii_case(&'m') {
                    let _ = trigger_chat_mic(&app, None);
                    return gtk::glib::Propagation::Stop;
                }
                if c.eq_ignore_ascii_case(&'w') {
                    if let Some(tab) = focused_account(&app).and_then(|account| open_page(&app, &account)) {
                        let handle = app.clone();
                        tauri::async_runtime::spawn(async move {
                            if let Err(e) = pages::close(&handle, &tab) {
                                crate::debug::error(&format!("Muse: could not close tab: {e}"));
                            }
                        });
                        return gtk::glib::Propagation::Stop;
                    }
                }
                if let Some(n @ 1..=9) = c.to_digit(10) {
                    let _ = app.emit("app://account", n - 1);
                    return gtk::glib::Propagation::Stop;
                }
            }
        }
        // Alt+1..9 switches open chat tabs inside the active Muse.
        if alt && !ctrl && !shift && !super_key {
            if let Some(n @ 1..=9) = key.to_unicode().and_then(|c| c.to_digit(10)) {
                if let Some(account) = focused_account(&app) {
                    if gateway::service::switch_tab(&app, &account, (n - 1) as usize) {
                        return gtk::glib::Propagation::Stop;
                    }
                }
            }
        }
        let is_tab =
            key == gdk::keys::constants::Tab || key == gdk::keys::constants::ISO_Left_Tab;
        if ctrl && !alt && !shift && !super_key && is_tab {
            let account = focused_account(&app).or_else(|| {
                app.state::<AppState>()
                    .active_id
                    .lock()
                    .ok()
                    .and_then(|a| a.clone())
            });
            if let Some(account) = account {
                let handle = app.clone();
                tauri::async_runtime::spawn(async move {
                    match pages::open_blank(&handle, &account) {
                        Ok(tab) => notify::select(&handle, &tab),
                        Err(e) => crate::debug::error(&format!("Muse: could not open new tab: {e}")),
                    }
                });
            }
            return gtk::glib::Propagation::Stop;
        }
        gtk::glib::Propagation::Proceed
    });
}

/// Whether a window this wide has room for a page beside the chat.
fn beside(width: f64, zoom: f64) -> bool {
    width / zoom >= BESIDE
}

/// The page tab open beside this account's chat, if one is.
fn open_page(app: &tauri::AppHandle, account: &str) -> Option<String> {
    Some(pages::shown_tab(app, account)).filter(|tab| tab != account)
}

/// Whether `tab` can be seen when its account is on screen: the page that is
/// open, and the chat unless a page covers it for lack of room.
pub(crate) fn in_view(app: &tauri::AppHandle, account: &str, tab: &str) -> bool {
    match open_page(app, account) {
        None => tab == account,
        Some(page) if page == tab => true,
        Some(_) => {
            tab == account
                && app
                    .get_window("main")
                    .and_then(|w| room(&w).ok())
                    .is_some_and(|room| beside(room.0, agents::settings(app).zoom()))
        }
    }
}

/// Where a tab goes, in logical pixels: under the bar, and under the toolbar
/// too if it is a page tab.
fn content_bounds(window: &Window, tab: &str) -> Result<Rect, String> {
    let app = window.app_handle();
    let page = pages::is_page_id(tab);
    let split = (page || open_page(app, tab).is_some())
        .then(|| app.state::<AppState>().split.lock().ok().and_then(|s| *s).unwrap_or(SPLIT));
    let (left, top, width, height) = pane(room(window)?, agents::settings(app).zoom(), page, split);
    Ok(Rect {
        position: Position::Logical(LogicalPosition::new(left, top)),
        size: Size::Logical(LogicalSize::new(width, height)),
    })
}

/// The window's inside, in logical pixels.
fn room(window: &Window) -> Result<(f64, f64), String> {
    #[cfg(target_os = "linux")]
    if let Some(size) = window.state::<AppState>().content_size.lock().ok().and_then(|size| *size) {
        return Ok(size);
    }
    let size = window.inner_size().map_err(|e| e.to_string())?;
    let scale = window.scale_factor().map_err(|e| e.to_string())?;
    let logical = size.to_logical::<f64>(scale);
    Ok((logical.width, logical.height))
}

/// Left, top, width and height of a tab. The bar and toolbar are drawn by the
/// zoomed interface, so they grow with it. `split`: the chat's part of the
/// window while a page is open beside it.
fn pane(room: (f64, f64), zoom: f64, page: bool, split: Option<f64>) -> (f64, f64, f64, f64) {
    let top = (TOP_BAR + if page { TOOLBAR_HEIGHT } else { 0.0 }) * zoom;
    let height = (room.1 - top).max(1.0);
    let Some(split) = split.filter(|_| beside(room.0, zoom)) else {
        return (0.0, top, room.0.max(1.0), height);
    };
    let chat = (room.0 * split).round();
    if page {
        let left = chat + GUTTER * zoom;
        (left, top, (room.0 - left).max(1.0), height)
    } else {
        (0.0, top, chat.max(1.0), height)
    }
}

/// Text size: zoom the interface and every chat, but not websites.
fn apply_zoom(app: &tauri::AppHandle) {
    let zoom = agents::settings(app).zoom();
    let chats: Vec<String> = app.state::<AppState>().known_ids.lock().map(|ids| ids.iter().map(|id| webview_label(id)).collect()).unwrap_or_default();
    for label in std::iter::once("main".to_string()).chain(chats) {
        if let Some(wv) = app.get_webview(&label) {
            let _ = wv.set_zoom(zoom);
        }
    }
}

/// Lay out the panes: the visible account's chat, and beside it the page that
/// is open (pages.rs). Every other tab is hidden.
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
    let covered = app.state::<AppState>().covered.load(Ordering::Relaxed);
    let mut on_screen = Vec::new();
    for account in visible.iter().take(1) {
        for tab in [Some(account.clone()), open_page(app, account)].into_iter().flatten() {
            if !in_view(app, account, &tab) {
                continue;
            }
            if let Some(wv) = app.get_webview(&webview_label(&tab)) {
                wv.set_bounds(content_bounds(&window, &tab)?).map_err(|e| e.to_string())?;
                let _ = if covered { wv.hide() } else { wv.show() };
            }
            on_screen.push(tab);
        }
    }
    pages::touch(app, &on_screen);
    gateway::service::mic_only_for(app, if covered { &[] } else { &on_screen });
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
pub(crate) fn tab_builder(
    app: &tauri::AppHandle,
    id: &str,
    account: &str,
    url: WebviewUrl,
) -> Result<WebviewBuilder<tauri::Wry>, String> {
    let dir = profile_dir(app, account)?;
    // Every tab of the account (chat, page tabs, and sized popups the
    // engine creates from them) shares this one profile directory, so
    // cookies and localStorage (e.g. Discord's auth token) are the
    // account's. Never change this path: it would orphan every login.
    let (title_app, title_id) = (app.clone(), id.to_string());
    let builder = WebviewBuilder::new(webview_label(id), url)
        .data_directory(dir)
        .general_autofill_enabled(true)
        // Tabs panel: page titles and loads (tabs.rs). A title change
        // also catches SPA route changes (no page load fires), so it
        // re-saves the tab list, debounced.
        .on_document_title_changed(move |wv, title| {
            tabs::title_changed(wv.app_handle(), wv.label(), title);
            if pages::is_page_id(&title_id) {
                pages::save_debounced(&title_app);
            }
        })
        .on_page_load(|wv, payload| {
            if matches!(payload.event(), tauri::webview::PageLoadEvent::Finished) {
                tabs::page_loaded(wv.app_handle(), wv.label());
            }
        });
    // Save the tab list after navigations too (debounced; the delay
    // lets the reported URL catch up). Full loads already save via
    // tabs::page_loaded; this covers redirects and history moves.
    let (nav_app, nav_id) = (app.clone(), id.to_string());
    let builder = builder.on_navigation(move |_url| {
        if pages::is_page_id(&nav_id) {
            pages::touch(&nav_app, std::slice::from_ref(&nav_id));
            pages::mark_healthy(&nav_app, &nav_id);
            pages::save_debounced(&nav_app);
        }
        true
    });
    // Grant microphone & autoplay permissions for https://muse.ai so voice
    // calls and dictation work (Linux WebKitGTK defaults permissions to Deny).
    let builder = builder.on_permission_request(|wv, kind| {
        use tauri::webview::{PermissionKind, PermissionResponse};
        let allowed = wv.url().is_ok_and(|u| is_muse_url(&u));
        if !allowed {
            return PermissionResponse::Default;
        }
        match kind {
            PermissionKind::Microphone | PermissionKind::Camera | PermissionKind::Autoplay => PermissionResponse::Allow,
            _ => PermissionResponse::Default,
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
        let actor = tabs::working_actor(&handle, &source);
        let session = if pages::is_page_id(&source) {
            let Some(parent) = pages::all(&handle).into_iter().find(|p| p.id == source) else {
                return tauri::webview::NewWindowResponse::Deny;
            };
            parent.session
        } else {
            gateway::service::current_session(&handle, &owner)
        };
        let (app, source, owner) = (handle.clone(), source.clone(), owner.clone());
        // add_child waits for the main thread, which is running this
        // callback: create the tab from a worker instead.
        tauri::async_runtime::spawn(async move {
            // A link Muse clicked opens in the background; a link the
            // user clicked in the tab on screen opens in front.
            let on_screen = actor.is_none()
                && app
                    .state::<AppState>()
                    .visible_ids
                    .lock()
                    .is_ok_and(|v| v.contains(&owner))
                && pages::shown_tab(&app, &owner) == source;
            if let Err(e) = pages::open_url(
                &app, &owner, session.as_deref(), tauri::WebviewUrl::External(url), actor.as_deref(), on_screen, None, false,
            ) {
                crate::debug::error(&format!("Muse: could not open tab: {e}"));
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
    let _guard = state.webview_lifecycle.lock().map_err(|e| e.to_string())?;
    if app.get_webview(&webview_label(&id)).is_some() {
        return Ok(());
    }
    let window = app.get_window("main").ok_or("main window is gone")?;
    // The Gadget proof of concept stands a public page in for the chat.
    if cfg!(target_os = "linux") && std::env::var("MUSE_CLIENT_GADGET").as_deref() == Ok("1") {
        let url: Url = "https://example.com/".parse().map_err(|e: url::ParseError| e.to_string())?;
        let bounds = content_bounds(&window, &id)?;
        let wv = window
            .add_child(tab_builder(app, &id, &id, WebviewUrl::External(url))?, bounds.position, bounds.size)
            .map_err(|e| e.to_string())?;
        let _ = wv.hide();
        return Ok(());
    }
    open_chat(&window, &id)
}

/// The chat page. It shares the interface's web context (no profile of its
/// own, as it holds no cookies) and can never leave that page.
fn open_chat(window: &Window, id: &str) -> Result<(), String> {
    #[allow(unused_mut)]
    let mut builder = WebviewBuilder::new(webview_label(id), WebviewUrl::App("chat.html".into()))
        // So files can be dropped on the page.
        .disable_drag_drop_handler()
        // Also sees frame loads: widgets come from widget://.
        .on_navigation(|url| {
            url.scheme() == "widget"
                || url.host_str() == Some("widget.localhost")
                || (url.path() == "/chat.html" && url.scheme() != "https")
        })
        .on_new_window(|_, _| tauri::webview::NewWindowResponse::Deny);
    // Run in the interface's web process: each extra one costs about 150 MB.
    // Commands are still checked against this webview's own label.
    #[cfg(target_os = "linux")]
    if let Some(shell) = shell_view(window) {
        builder = builder.with_related_view(shell);
    }
    let bounds = content_bounds(window, id)?;
    let wv = window
        .add_child(builder, bounds.position, bounds.size)
        .map_err(|e| e.to_string())?;
    // Use on-demand hardware compositing + smooth scrolling so scrolling over
    // fixed backgrounds stays smooth, while disabling back/forward page cache
    // on static chat.html to keep RAM low.
    #[cfg(target_os = "linux")]
    let _ = wv.with_webview(|platform| {
        use webkit2gtk::{SettingsExt, WebContextExt, WebViewExt};
        let wk_wv = platform.inner();
        if let Some(ctx) = WebViewExt::context(&wk_wv) {
            ctx.set_cache_model(webkit2gtk::CacheModel::DocumentViewer);
        }
        if let Some(settings) = WebViewExt::settings(&wk_wv) {
            settings.set_hardware_acceleration_policy(webkit2gtk::HardwareAccelerationPolicy::OnDemand);
            settings.set_enable_smooth_scrolling(true);
            settings.set_enable_page_cache(false);
        }
    });
    let _ = wv.set_zoom(agents::settings(window.app_handle()).zoom());
    let _ = wv.hide();
    Ok(())
}

/// The interface's own WebKit view. Never call it from the main thread.
#[cfg(target_os = "linux")]
fn shell_view(window: &Window) -> Option<webkit2gtk::WebView> {
    struct Moved(webkit2gtk::WebView);
    // SAFETY: the view is only carried to the webview builder, which Tauri
    // reads back on the main thread; no method is called on it here.
    unsafe impl Send for Moved {}
    let (tx, rx) = std::sync::mpsc::channel();
    window
        .app_handle()
        .get_webview("main")?
        .with_webview(move |platform| {
            let _ = tx.send(Moved(platform.inner()));
        })
        .ok()?;
    rx.recv_timeout(Duration::from_secs(5)).ok().map(|moved| moved.0)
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
            gateway::service::forget(&app, id);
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
    gateway::service::sync(&app, &wanted);
    relay::sync(&app, &wanted);
    pill::sync_accounts(&app);
    let ids: Vec<String> = wanted.into_iter().collect();
    pages::restore(&app, &ids);
    layout_visible(&app)?;
    pill::sync_accounts(&app);
    Ok(())
}

/// Show one account and hide the rest. Only the first known id is used; it
/// becomes the active account.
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
        .take(1)
        .collect();
    let switched = {
        let state = app.state::<AppState>();
        let mut visible = state
            .visible_ids
            .lock()
            .map_err(|e| e.to_string())?;
        let switched = *visible != ids;
        *visible = ids.clone();
        switched
    };
    if switched {
        tabs::clear_idle_presence(&app);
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
    layout_visible(&app)?;
    if switched {
        gateway::service::resume_chat(&app);
    }
    pill::sync_accounts(&app);
    Ok(())
}

/// Hide every pane while the interface shows a screen of its own, or bring
/// them back.
#[tauri::command]
async fn set_covered(app: tauri::AppHandle, covered: bool) -> Result<(), String> {
    let was_covered = app.state::<AppState>().covered.swap(covered, Ordering::Relaxed);
    layout_visible(&app)?;
    if was_covered && !covered {
        gateway::service::resume_chat(&app);
    }
    if covered {
        if let Some(main) = app.get_webview("main") {
            let _ = main.set_focus();
        }
    }
    Ok(())
}

/// The user dragged the edge between the chat and the page beside it.
#[tauri::command]
async fn set_split(app: tauri::AppHandle, chat: f64) -> Result<(), String> {
    if !chat.is_finite() {
        return Err("not a size".into());
    }
    *app.state::<AppState>().split.lock().map_err(|e| e.to_string())? = Some(chat.clamp(0.28, 0.72));
    layout_visible(&app)?;
    pill::sync_accounts(&app);
    Ok(())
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
async fn set_account_skills(app: tauri::AppHandle, id: String) -> Result<(), String> {
    let skills = agents::enabled_skills(&app, &sanitize_id(&id));
    let wv = match webview_for(&app, &id) {
        Ok(wv) => wv,
        // Webview not created yet; /skills still reports the choice.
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
    let clean = sanitize_id(&id);
    if pages::is_page_id(&clean) {
        pages::touch(&app, &[clean]);
    }
    let wv = webview_for(&app, &id)?;
    wv.navigate(pages::web_url(&url)?).map_err(|e| e.to_string())
}

/// Reload an account's webview.
#[tauri::command]
async fn browser_reload(app: tauri::AppHandle, id: String) -> Result<(), String> {
    let clean = sanitize_id(&id);
    if pages::is_page_id(&clean) {
        pages::touch(&app, &[clean]);
    }
    webview_for(&app, &id)?
        .reload()
        .map_err(|e| e.to_string())
}

/// Go back in an account's webview history (via the page's history object;
/// the Webview type exposes no native back/forward).
#[tauri::command]
async fn browser_back(app: tauri::AppHandle, id: String) -> Result<(), String> {
    let clean = sanitize_id(&id);
    if pages::is_page_id(&clean) {
        pages::touch(&app, &[clean]);
    }
    webview_for(&app, &id)?
        .eval("history.back()")
        .map_err(|e| e.to_string())
}

/// Go forward in an account's webview history.
#[tauri::command]
async fn browser_forward(app: tauri::AppHandle, id: String) -> Result<(), String> {
    let clean = sanitize_id(&id);
    if pages::is_page_id(&clean) {
        pages::touch(&app, &[clean]);
    }
    webview_for(&app, &id)?
        .eval("history.forward()")
        .map_err(|e| e.to_string())
}

/// Environment variables a program run for Muse must not see.
fn secret_env(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    name.starts_with("MUSE_CLIENT_")
        || ["TOKEN", "SECRET", "PASSWORD", "PASSWD", "API_KEY", "APIKEY", "CREDENTIAL", "PRIVATE_KEY", "COOKIE"]
            .iter()
            .any(|word| name.contains(word))
}

/// Like `run_program_codes`, in `cwd` and without secret-looking
/// environment variables: for Muse's computer tools (computer.rs).
pub(crate) async fn run_program_in(
    program: String,
    args: Vec<String>,
    timeout_secs: Option<u64>,
    ok_codes: &[i32],
    cwd: Option<PathBuf>,
) -> Result<String, String> {
    spawn_program(program, args, timeout_secs, ok_codes, Some(cwd)).await
}

/// `scrubbed`: Some(cwd) runs there without secret environment variables.
async fn spawn_program(
    program: String,
    args: Vec<String>,
    timeout_secs: Option<u64>,
    ok_codes: &[i32],
    scrubbed: Option<Option<PathBuf>>,
) -> Result<String, String> {
    let timeout = Duration::from_secs(timeout_secs.unwrap_or(COMMAND_TIMEOUT_SECS).clamp(1, 600));
    let mut command = tokio::process::Command::new(&program);
    if let Some(cwd) = scrubbed {
        if let Some(cwd) = cwd {
            command.current_dir(cwd);
        }
        for (name, _) in std::env::vars_os() {
            if name.to_str().is_none_or(secret_env) {
                command.env_remove(name);
            }
        }
    }
    let child = command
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
    if output.status.code().is_some_and(|c| ok_codes.contains(&c)) {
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

/// A desktop notification on any OS (tauri-plugin-notification).
/// notify.rs uses this off Linux, where notifications carry no buttons.
#[cfg(not(target_os = "linux"))]
pub(crate) fn notify_user(app: &tauri::AppHandle, title: &str, body: &str) -> Result<(), String> {
    use tauri_plugin_notification::NotificationExt;
    app.notification()
        .builder()
        .title(title)
        .body(body)
        .show()
        .map_err(|e| e.to_string())
}

/// Ctrl+Shift+M (Cmd+Shift+M on macOS) shows or hides Muse from anywhere;
/// Ctrl+Shift+Space opens quick ask (quick.rs).
#[cfg(desktop)]
fn register_hotkey(app: &tauri::App) -> Result<(), String> {
    use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};
    #[cfg(target_os = "macos")]
    let modifier = Modifiers::SUPER;
    #[cfg(not(target_os = "macos"))]
    let modifier = Modifiers::CONTROL;
    let toggle = Shortcut::new(Some(modifier | Modifiers::SHIFT), Code::KeyM);
    let ask = Shortcut::new(Some(modifier | Modifiers::SHIFT), Code::Space);
    app.handle()
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(move |app, shortcut, event| {
                    if event.state() != ShortcutState::Pressed {
                        return;
                    }
                    if shortcut == &toggle {
                        tray::toggle_window(app);
                    } else if shortcut == &ask {
                        quick::toggle(app);
                    }
                })
                .build(),
        )
        .map_err(|e| e.to_string())?;
    // Quick ask is a bonus: another program holding the keys must not cost
    // the show/hide hotkey.
    if let Err(e) = app.global_shortcut().register(ask) {
        crate::debug::error(&format!("quick ask hotkey unavailable: {e}"));
    }
    app.global_shortcut().register(toggle).map_err(|e| e.to_string())
}

/// Set once the graceful-exit sequence has started, so the exit it
/// finally requests is let through instead of intercepted again.
static EXITING: AtomicBool = AtomicBool::new(false);

/// Quit without losing web storage. Page tabs keep logins in the
/// account profile (cookies + localStorage, e.g. Discord's token),
/// and WebKit flushes localStorage asynchronously: a bare exit drops
/// whatever had not reached disk yet. So: save the tab list, close
/// every tab webview (chat and page) and any sign-in window, give the
/// engine a bounded moment to flush, then exit with the original code
/// (preserving app.restart()'s relaunch code). Runs on its own thread
/// from the ExitRequested handler; the wait is fixed, so quit can
/// never hang on a stuck webview.
fn graceful_exit(app: tauri::AppHandle, code: Option<i32>) {
    pill::shut(&app);
    pages::save(&app);
    gateway::call::shut(&app);
    gateway::signin::close(&app, None);
    let mut ids: Vec<String> = app
        .state::<AppState>()
        .known_ids
        .lock()
        .map(|known| known.iter().cloned().collect())
        .unwrap_or_default();
    ids.extend(pages::all(&app).into_iter().map(|p| p.id));
    let mut closed = 0;
    for id in ids {
        if let Some(wv) = app.get_webview(&webview_label(&id)) {
            if wv.close().is_ok() {
                closed += 1;
            }
        }
    }
    let _ = closed;
    // Bounded flush wait: the shell webview's own storage (account
    // list) flushes asynchronously too, and it stays open until exit.
    std::thread::sleep(Duration::from_secs(1));
    app.exit(code.unwrap_or(0));
}

/// Whether startup should disable WebKitGTK's DMA-BUF renderer.
///
/// DMA-BUF is the broken path with NVIDIA's driver on Wayland (blank
/// windows, and Hyprland's explicit-sync protocol error), so it stays off
/// there; it also saves about 90 MB per web process. On Mesa (AMD/Intel)
/// forcing it off is itself a known blank-window cause on current
/// WebKitGTK: the fallback EGL path can abort before first paint, leaving
/// a black window that takes no input. Leave Mesa on WebKit's own default.
/// Any renderer variable the user set wins over this decision.
#[cfg(target_os = "linux")]
fn disable_dmabuf_renderer(user_set_renderer: bool, nvidia_driver: bool) -> bool {
    !user_set_renderer && nvidia_driver
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(target_os = "linux")]
    {
        let user_set_renderer = [
            "WEBKIT_DISABLE_DMABUF_RENDERER",
            "WEBKIT_DISABLE_COMPOSITING_MODE",
            "WEBKIT_DMABUF_RENDERER_FORCE_SHM",
            "__NV_DISABLE_EXPLICIT_SYNC",
        ]
        .iter()
        .any(|name| std::env::var_os(name).is_some());
        // The proprietary and open NVIDIA kernel modules both register here.
        let nvidia_driver = std::path::Path::new("/sys/module/nvidia").exists();
        if disable_dmabuf_renderer(user_set_renderer, nvidia_driver) {
            // SAFETY: this is the first thing the app does, on its only thread.
            unsafe { std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1") };
        }
    }
    let builder = tauri::Builder::default();
    // One process only: a second launch must not open the same profile
    // directories (two WebKit contexts on one profile can corrupt or
    // overwrite each other's storage, and the tray-hidden first copy
    // made that easy to hit). A second launch just focuses the
    // running window.
    #[cfg(desktop)]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
        if let Some(window) = app.get_window("main") {
            let _ = window.unminimize();
            let _ = window.show();
            let _ = window.set_focus();
        }
    }));
    builder
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .manage(AppState::default())
        .manage(tabs::Tabs::default())
        .manage(agents::Agents::default())
        .manage(wallpaper::WallpaperState::default())
        .manage(approvals::Approvals::default())
        .manage(update::Updater::default())
        .manage(gateway::service::Light::default())
        .manage(gateway::service::Mic::default())
        .manage(gateway::call::VoiceCalls::default())
        .manage(meet::Meetings::default())
        .manage(pill::Pill::default())
        .manage(workflows::Workflows::default())
        // Widgets load from widget://, not srcdoc: a srcdoc document
        // inherits the window's policy (no inline scripts) and stays
        // blank. Served documents carry their own policy instead.
        .register_uri_scheme_protocol("widget", |_, request| {
            crate::widgets::widget_serve::serve(&request)
        })
        .setup(|app| {
            // Persistent diagnostics first, so startup/login failures land
            // in the log even if everything after this misbehaves.
            debug::init(app.handle());
            agents::load(app.handle());
            workflows::load(app.handle());
            apply_zoom(app.handle());
            relay::sync_paired(app.handle());
            // Shell jobs that outlived the last run get their timeout watch back.
            shell::resume();
            // Live chat status & Muse identity monitor (tabs.rs).
            tabs::start_monitor(app.handle().clone());
            // Keep wallpaper-adaptive theme fresh when selected.
            let wp_handle = app.handle().clone();
            std::thread::spawn(move || {
                loop {
                    wallpaper::poll_if_changed(&wp_handle);
                    std::thread::sleep(std::time::Duration::from_secs(30));
                }
            });
            let handle = app.handle().clone();
            if let Some(main_wv) = app.get_webview("main") {
                #[cfg(target_os = "linux")]
                let _ = main_wv.with_webview(|platform| {
                    use webkit2gtk::{SettingsExt, WebContextExt, WebViewExt};
                    let wk_wv = platform.inner();
                    if let Some(ctx) = WebViewExt::context(&wk_wv) {
                        ctx.set_cache_model(webkit2gtk::CacheModel::DocumentViewer);
                    }
                    if let Some(settings) = WebViewExt::settings(&wk_wv) {
                        settings.set_hardware_acceleration_policy(webkit2gtk::HardwareAccelerationPolicy::OnDemand);
                        settings.set_enable_smooth_scrolling(true);
                        settings.set_enable_page_cache(false);
                    }
                });
            }
            if let Some(window) = app.get_window("main") {
                #[cfg(target_os = "linux")]
                track_content_size(&window);
                #[cfg(target_os = "linux")]
                install_shortcuts(&window);
                window.on_window_event(move |event| match event {
                    tauri::WindowEvent::Resized(_)
                    | tauri::WindowEvent::ScaleFactorChanged { .. } => {
                        let _ = layout_visible(&handle);
                    }
                    tauri::WindowEvent::Focused(true) => {
                        tabs::clear_idle_presence(&handle);
                        tabs::seen_on_screen(&handle);
                    }
                    // A sign-in window left open must not keep the app running.
                    tauri::WindowEvent::Destroyed => {
                        gateway::signin::close(&handle, None);
                        quick::close(&handle);
                        pill::shut(&handle);
                    }
                    tauri::WindowEvent::CloseRequested { api, .. }
                        if agents::settings(&handle).keep_running =>
                    {
                        api.prevent_close();
                        if let Some(window) = handle.get_window("main") {
                            let _ = window.hide();
                        }
                    }
                    _ => {}
                });
            }
            // Put idle/broken hidden page tabs to sleep or close them every 15s.
            let sleeper = app.handle().clone();
            std::thread::Builder::new()
                .name("muse-tab-sleep".into())
                .spawn(move || loop {
                    std::thread::sleep(Duration::from_secs(15));
                    pages::sleep_idle(&sleeper);
                    pages::save_if_dirty(&sleeper);
                })
                .map_err(|e| e.to_string())?;
            // System tray and the global hotkey: best effort, never fatal.
            if let Err(e) = tray::build(app) {
                crate::debug::error(&format!("tray unavailable: {e}"));
            }
            #[cfg(desktop)]
            if let Err(e) = register_hotkey(app) {
                crate::debug::error(&format!("global hotkey unavailable: {e}"));
            }
            pill::start(app.handle());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            debug::debug_report,
            debug::debug_export_logs,
            meet::meet_state,
            meet::meet_join,
            meet::meet_set,
            meet::meet_say,
            meet::meet_leave,
            meet::meet_clear,
            tabs::get_tabs_status,
            tabs::take_over_tab,
            tabs::release_tab,
            tabs::veil_tab,
            tabs::set_all_takeover,
            pages::open_tab,
            pages::open_new_tab,
            pages::close_tab,
            pages::show_tab,
            sync_accounts,
            set_visible_accounts,
            relay::relay_status,
            relay::relay_pair,
            relay::relay_enable,
            relay::relay_rotate,
            relay::relay_revoke,
            relay::relay_unpair,
            shell::shell_stop_all,
            set_account_skills,
            browser_navigate,
            browser_reload,
            browser_back,
            browser_forward,
            set_covered,
            set_split,
            toggle_chat_mic,
            copy_text,
            pages::chat_pages,
            pages::chat_page_show,
            pages::chat_page_close,
            browser::chat_page_look,
            browser::page_look,
            approvals::get_approvals,
            approvals::answer_approval,
            notify::test_notification,
            agents::reset_permissions,
            update::update_state,
            update::update_run,
            update::update_restart,
            agents::get_skills,
            agents::set_skill_enabled,
            agents::get_settings,
            agents::set_settings,
            wallpaper::get_wallpaper_theme,
            wallpaper::refresh_wallpaper_theme,
            agents::open_agent_folder,
            gateway::service::desk_chats,
            gateway::service::desk_switch,
            workflows::workflow_titles,
            workflows::workflow_list,
            workflows::workflow_save,
            workflows::workflow_delete,
            workflows::workflow_versions,
            workflows::workflow_check,
            workflows::workflow_ready,
            workflows::workflow_start,
            workflows::workflow_retry,
            workflows::workflow_stop,
            workflows::workflow_answer,
            workflows::workflow_runs,
            workflows::workflow_run_get,
            workflows::workflow_look,
            workflows::workflow_pick,
            workflows::workflow_change,
            workflows::workflow_record_start,
            workflows::workflow_record_state,
            workflows::workflow_record_mark,
            workflows::workflow_record_stop,
            gateway::service::subscribe,
            gateway::service::send_message,
            gateway::service::start_task,
            gateway::service::get_history,
            gateway::service::chat_sessions,
            gateway::service::chat_switch,
            gateway::service::chat_close,
            gateway::service::chat_decide,
            gateway::service::chat_always_allow,
            gateway::service::chat_save_page,
            gateway::rules::approval_rules,
            gateway::rules::approval_rule_remove,
            quick::quick_accounts,
            quick::quick_ask,
            quick::quick_status,
            quick::quick_open,
            quick::quick_hide,
            gateway::service::chat_approval_mode,
            gateway::service::chat_work_mode,
            widgets::widget_state_load,
            widgets::widget_state_save,
            run::code_run,
            gateway::service::chat_file,
            gateway::service::chat_file_stream,
            gateway::service::chat_save,
            gateway::service::chat_open,
            gateway::service::light_status,
            gateway::service::light_sign_in,
            gateway::service::light_sign_out,
            gateway::service::sign_in_web,
            gateway::service::chat_sign_in,
            gateway::service::chat_sign_in_web,
            gateway::service::chat_open_file,
            gateway::service::muse_avatar,
            gateway::service::muse_usage,
            gateway::service::muse_memory_status,
            gateway::service::muse_memory_sync,
            gateway::service::muse_memory_reset,
            gateway::service::dictate_warm,
            gateway::service::dictate_start,
            gateway::service::dictate_stop,
            gateway::call::call_state,
            gateway::call::call_start,
            gateway::call::call_stop,
            gateway::call::call_mute,
            gateway::service::gateway_raw,
            gateway::service::muse_skills,
            gateway::service::muse_skill_add,
            gateway::service::muse_skill_remove,
            gateway::service::chat_stop,
            gateway::service::widget_state_backend,
            gateway::service::chat_new,
            gateway::service::chat_new_temporary,
            gateway::service::chat_rename,
            gateway::service::chat_delete,
            gateway::service::chat_search,
            gateway::service::chat_library,
            gateway::service::chat_local_decide,
            gateway::service::chat_clipboard_image,
            pill::pill_status,
            pill::pill_config_get,
            pill::pill_config_set,
            pill::pill_toggle,
            pill::pill_restart,
            pill::pill_download_kws,
            pill::pill_set_mute,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app, event| match event {
            // Every quit path lands here: tray Quit (app.exit), last
            // window closing, app.restart(). Intercept the first one
            // and shut the webviews down gracefully (graceful_exit)
            // so profile storage reaches disk; let the exit that
            // sequence requests through untouched.
            tauri::RunEvent::ExitRequested { api, code, .. } => {
                if !EXITING.swap(true, Ordering::Relaxed) {
                    api.prevent_exit();
                    let app = app.clone();
                    std::thread::spawn(move || graceful_exit(app, code));
                }
            }
            // Last resort if exit bypassed the handler: the tab list
            // still saves (last_url/pending make it safe even with
            // the webviews already gone).
            tauri::RunEvent::Exit => {
                pill::shut(app);
                pages::save(app);
                gateway::call::shut(app);
                meet::shut(app);
            }
            _ => {}
        });
}

#[cfg(test)]
mod tests {
    use super::{is_muse_url, pane};

    #[test]
    fn panes_leave_room_for_the_zoomed_interface() {
        // A chat starts under the bar; a page tab under its toolbar as well.
        assert_eq!(pane((1200.0, 800.0), 1.0, false, None), (0.0, 64.0, 1200.0, 736.0));
        assert_eq!(pane((1200.0, 800.0), 1.25, false, None), (0.0, 80.0, 1200.0, 720.0));
        // Never a negative size, even before the window has one.
        assert_eq!(pane((0.0, 0.0), 1.0, true, Some(0.5)), (0.0, 112.0, 1.0, 1.0));
    }

    #[test]
    fn a_page_opens_beside_the_chat_where_there_is_room() {
        assert_eq!(pane((1200.0, 800.0), 1.0, false, Some(0.4)), (0.0, 64.0, 480.0, 736.0));
        assert_eq!(pane((1200.0, 800.0), 1.0, true, Some(0.4)), (490.0, 112.0, 710.0, 688.0));
        // Large text needs more: there the page covers the chat.
        assert_eq!(pane((1100.0, 800.0), 1.25, true, Some(0.4)), (0.0, 140.0, 1100.0, 660.0));
        assert_eq!(pane((800.0, 600.0), 1.0, true, Some(0.4)), (0.0, 112.0, 800.0, 488.0));
    }

    #[test]
    fn split_panes_never_overlap_and_preserve_css_min_width_across_zooms() {
        for zoom in [0.8, 1.0, 1.25, 1.5] {
            let width = 900.0 * zoom;
            let chat = pane((width, 800.0), zoom, false, Some(0.28));
            let page = pane((width, 800.0), zoom, true, Some(0.28));
            // Chat and page panes never overlap and leave room for the zoomed gutter.
            assert!(page.0 >= chat.0 + chat.2 + 10.0 * zoom - 0.5);
            assert!(chat.2 >= 1.0 && page.2 >= 1.0);
            // Effective CSS viewport width at minimum split (0.28) stays >= 252 CSS px.
            assert!((chat.2 / zoom - 252.0).abs() <= 1.0, "zoom={zoom} css_w={}", chat.2 / zoom);
        }
    }

    #[test]
    fn toggle_chat_mic_is_restricted_to_main_capability_only() {
        assert!(include_str!("../capabilities/default.json").contains("allow-toggle-chat-mic"));
        assert!(!include_str!("../capabilities/light-chat.json").contains("allow-toggle-chat-mic"));
        assert!(!include_str!("../capabilities/quick.json").contains("allow-toggle-chat-mic"));
    }

    #[test]
    fn copy_text_allowed_across_all_three_local_capabilities() {
        assert!(include_str!("../capabilities/default.json").contains("allow-copy-text"));
        assert!(include_str!("../capabilities/light-chat.json").contains("allow-copy-text"));
        assert!(include_str!("../capabilities/quick.json").contains("allow-copy-text"));
    }

    #[test]
    fn copy_text_guards_local_webviews_and_size_cap() {
        let local_chat = Url::parse("tauri://localhost/chat.html").unwrap();
        let dev_chat = Url::parse("http://localhost:1420/chat.html").unwrap();
        let local_quick = Url::parse("tauri://localhost/quick.html").unwrap();
        let ext_https = Url::parse("https://example.com/chat.html").unwrap();

        assert!(super::is_local_app_webview("main", None));
        assert!(super::is_local_app_webview("quick", Some(&local_quick)));
        assert!(super::is_local_app_webview("muse-acc1", Some(&local_chat)));
        assert!(super::is_local_app_webview("muse-acc1", Some(&dev_chat)));

        // External page tabs and remote HTTPS origins must be refused.
        assert!(!super::is_local_app_webview("muse-page-1", Some(&local_chat)));
        assert!(!super::is_local_app_webview("muse-acc1", Some(&ext_https)));
        assert!(!super::is_local_app_webview("quick", Some(&ext_https)));
        assert!(!super::is_local_app_webview("other", Some(&local_chat)));

        assert!(super::validate_clipboard_text("").is_ok());
        assert!(super::validate_clipboard_text("https://example.com/path?a=1").is_ok());
        assert!(super::validate_clipboard_text(&"x".repeat(super::MAX_CLIPBOARD_BYTES + 1)).is_err());
    }

    /// Every registered command must be declared in build.rs COMMANDS
    /// and allowed by some capability, or Tauri ACL silently blocks it
    /// at runtime ("Command X not allowed by ACL" — widget_state_backend
    /// and debug_export_logs shipped that way in v0.2.17).
    #[test]
    fn every_command_is_declared_and_allowed() {
        let build = include_str!("../build.rs");
        let commands: Vec<&str> = build
            .split("const COMMANDS")
            .nth(1)
            .unwrap()
            .split("];")
            .next()
            .unwrap()
            .lines()
            .filter_map(|l| l.trim().strip_prefix('"')?.split('"').next())
            .collect();
        let lib = include_str!("lib.rs");
        let handler = lib.split("generate_handler![").nth(1).unwrap().split("])").next().unwrap();
        let caps = format!(
            "{}{}{}",
            include_str!("../capabilities/default.json"),
            include_str!("../capabilities/light-chat.json"),
            include_str!("../capabilities/quick.json")
        );
        for line in handler.lines() {
            let name = line.trim().trim_end_matches(',').rsplit("::").next().unwrap_or("");
            if name.is_empty() || !name.chars().all(|c| c.is_ascii_lowercase() || c == '_') {
                continue;
            }
            assert!(commands.contains(&name), "{name} missing from build.rs COMMANDS");
            let perm = format!("allow-{}", name.replace('_', "-"));
            assert!(caps.contains(&perm), "{name} missing capability {perm}");
        }
    }
    use url::Url;

    #[test]
    fn muse_url_allows_only_https_muse_origins() {
        assert!(is_muse_url(&Url::parse("https://muse.ai/").unwrap()));
        assert!(is_muse_url(&Url::parse("https://app.muse.ai/c/123").unwrap()));
        assert!(!is_muse_url(&Url::parse("http://muse.ai/").unwrap()));
        assert!(!is_muse_url(&Url::parse("https://evilmuse.ai/").unwrap()));
        assert!(!is_muse_url(&Url::parse("https://example.com/").unwrap()));
    }
}

#[cfg(all(test, target_os = "linux"))]
mod dmabuf_tests {
    use super::{disable_dmabuf_renderer, gstreamer_autodetect_in};

    #[test]
    fn dmabuf_off_only_for_nvidia_without_user_override() {
        assert!(disable_dmabuf_renderer(false, true));
        assert!(!disable_dmabuf_renderer(false, false));
        assert!(!disable_dmabuf_renderer(true, true));
        assert!(!disable_dmabuf_renderer(true, false));
    }

    #[test]
    fn gstreamer_probe_ignores_host_dirs_under_appimage_override() {
        let tmp = std::env::temp_dir().join(format!("muse-gst-test-{}", std::process::id()));
        let host_dir = tmp.join("host");
        let empty_dir = tmp.join("appimage-empty");
        let _ = std::fs::create_dir_all(&host_dir);
        let _ = std::fs::create_dir_all(&empty_dir);
        std::fs::write(host_dir.join("libgstautodetect.so"), b"").unwrap();

        let defaults = [host_dir.clone()];
        // Native launch (no override, not AppImage): finds host plugin.
        assert!(gstreamer_autodetect_in(None, None, false, &defaults));
        // AppImage with missing plugin dir: must NOT fall back to host_dir.
        assert!(!gstreamer_autodetect_in(
            Some(&format!("{}:", empty_dir.display())),
            None,
            true,
            &defaults,
        ));
        // AppImage with bundled plugin dir containing libgstautodetect.so: returns true.
        assert!(gstreamer_autodetect_in(
            Some(&host_dir.display().to_string()),
            None,
            true,
            &[],
        ));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
