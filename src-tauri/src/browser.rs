// Browser tools: what Muse may do in the page tabs of its own account, from a
// muse-app block in its chat or through the relay. Page actions run one
// fixed bundled helper (browser.js); no caller-supplied script is evaluated.
// Muse only ever acts in its own account's page tabs, never in a chat.
use std::sync::mpsc;
use std::time::Duration;

use serde_json::{Value, json};
use tauri::AppHandle;

use super::approvals::ApprovalMode;

const EVAL_TIMEOUT: Duration = Duration::from_secs(5);
const PAGE_JS: &str = include_str!("browser.js");


enum Error {
    NotFound(String),
    Bad(String),
    /// The caller may not act in that account (cross-account isolation).
    Forbidden(String),
    /// The user has taken the tab over in the sidebar (tabs.rs).
    Takeover,
}

impl Error {
    fn message(self) -> String {
        match self {
            Error::NotFound(m) | Error::Bad(m) | Error::Forbidden(m) => m,
            Error::Takeover => super::tabs::TAKEOVER_ERROR.to_string(),
        }
    }
}

impl From<String> for Error {
    fn from(s: String) -> Self {
        Error::Bad(s)
    }
}

fn str_arg<'a>(args: &'a Value, key: &str) -> Result<&'a str, Error> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| Error::Bad(format!("missing string field \"{key}\"")))
}

fn opt_str<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str).filter(|s| !s.is_empty())
}


/// The tab to act on: `tab_id` if it is one of `account`'s tabs, otherwise
/// the tab of `account` used most recently, else its chat.
fn target_tab(app: &AppHandle, args: &Value, account: &str, session: Option<&str>) -> Result<(String, String), Error> {
    if let Some(tab) = opt_str(args, "tab_id") {
        let tab = super::sanitize_id(tab);
        return match super::pages::account_of(app, &tab) {
            Some(owner) if owner == account => Ok((tab, owner)),
            Some(_) => Err(Error::Forbidden(format!("{tab} is not one of your tabs"))),
            None => Err(Error::NotFound(format!("no tab {tab}"))),
        };
    }
    let mut candidates = vec![account.to_string()];
    candidates.extend(super::pages::all(app).into_iter().filter(|p| p.belongs_to(account, session)).map(|p| p.id));
    let tab = super::tabs::last_used(app, &candidates).unwrap_or_else(|| account.to_string());
    Ok((tab, account.to_string()))
}


fn takeover_error(e: &'static str) -> Error {
    match e {
        super::tabs::TAKEOVER_ERROR => Error::Takeover,
        other => Error::Bad(other.into()),
    }
}


fn wants_wait(args: &Value) -> bool {
    args.get("wait").and_then(Value::as_bool) == Some(true)
        || opt_str(args, "wait_selector").is_some()
        || opt_str(args, "wait_text").is_some()
        || args.get("wait_idle_ms").and_then(Value::as_u64).is_some()
}

/// Safeguard for every site Muse opens: create a new tab directly below the
/// tab the account's pane shows (the user's chat, usually). The tab it was
/// opened from is not navigated, reloaded or closed; it stays right above.
/// Agent-opened tabs stay in the background, whatever the call asks for: the
/// user opens one from the chat's Activity panel to look at it.
/// Attention never moves the view either: it only marks the tab and notifies,
/// so a finished task never yanks the user out of the chat (or out of the
/// input they are typing in). The user opens the tab when ready.
fn open_below(
    app: &AppHandle,
    account: &str,
    session: Option<&str>,
    url: Option<url::Url>,
    args: &Value,
) -> Result<Value, Error> {
    super::tabs::may_open(app).map_err(takeover_error)?;
    let below = if super::gateway::service::current_session(app, account).as_deref() == session {
        super::pages::shown_tab(app, account)
    } else {
        account.to_string()
    };
    let Some(url) = url else {
        let tab = super::pages::open_url(
            app, account, session, super::pages::blank_url(app), Some(account), false, Some(&below), false,
        )?;
        return Ok(json!({"tab_id": tab, "account_id": account, "opened": true, "title": "New tab"}));
    };
    let tab = super::pages::open_url(
        app, account, session, tauri::WebviewUrl::External(url.clone()), Some(account), false, Some(&below), false,
    )?;
    let _action = super::tabs::begin_action(app, &tab, "Opening page").map_err(takeover_error)?;
    let mut out = json!({
        "tab_id": tab,
        "account_id": account,
        "url": url.to_string(),
        "opened": true,
        "below_tab_id": below,
    });
    // Keep the opening action visible throughout the wait. The tab already
    // exists on timeout, so give Muse its ID to avoid duplicate retries.
    let explicit_wait = wants_wait(args);
    let default_wait = json!({"timeout_ms": 12000});
    match wait_tab(app, &tab, if explicit_wait { args } else { &default_wait }, None) {
        Ok(page) if explicit_wait => out["waited"] = page,
        Ok(page) => out["title"] = page["title"].clone(),
        Err(error) => out["wait_error"] = json!(error.message()),
    }
    Ok(out)
}

/// Run the bundled browser.js helper in a webview with `data` as its argument
/// and return the object it produces. Only fixed operations exist; no
/// caller-supplied script is ever evaluated.
fn page(app: &AppHandle, id: &str, data: Value) -> Result<Value, Error> {
    // Chats take messages directly, loaded or not.
    if data["op"] == "compose" {
        let text = data["text"].as_str().unwrap_or_default();
        let done = if data["submit"] == true {
            tauri::async_runtime::block_on(super::gateway::service::send(app, id, text, None))
        } else {
            super::gateway::service::compose(app, id, text)
        };
        return done.map(|()| json!({"composed": true, "submitted": data["submit"] == true}))
            .map_err(|e| Error::Bad(e.to_string()));
    }
    // An account not opened yet, or a sleeping tab, comes to life first.
    super::ensure_tab(app, id).map_err(Error::NotFound)?;
    let wv = super::webview_for(app, id).map_err(Error::NotFound)?;
    let (tx, rx) = mpsc::sync_channel(1);
    wv.eval_with_callback(format!("({PAGE_JS})({data})"), move |raw| {
        let _ = tx.try_send(raw);
    })
    .map_err(|e| Error::Bad(format!("eval failed: {e}")))?;
    let raw = match rx.recv_timeout(EVAL_TIMEOUT) {
        Ok(raw) => {
            super::pages::mark_healthy(app, id);
            raw
        }
        Err(_) => {
            super::pages::mark_unresponsive(app, id);
            return Err(Error::Bad("webview did not respond (page still loading?)".into()));
        }
    };
    let mut v: Value =
        serde_json::from_str(&raw).map_err(|_| Error::Bad("invalid result from page".into()))?;
    // Some engines return the JSON result as a JSON-encoded string.
    if let Some(s) = v.as_str() {
        v = serde_json::from_str(s).map_err(|_| Error::Bad("invalid result from page".into()))?;
    }
    match v.get("error").and_then(Value::as_str) {
        Some(e) => Err(Error::Bad(e.to_string())),
        None if v.is_object() => Ok(v),
        None => Err(Error::Bad("unexpected result from page".into())),
    }
}

pub(crate) fn clear_cursor(app: &AppHandle, id: &str) {
    if let Ok(webview) = super::webview_for(app, id) {
        let _ = webview.eval("document.getElementById('muse-client-cursor')?.remove()");
    }
}

fn block<T>(f: impl std::future::Future<Output = Result<T, String>>) -> Result<T, Error> {
    tauri::async_runtime::block_on(f).map_err(Error::Bad)
}

/// Endpoints that act on one tab. They are refused while the user has taken
/// that tab over, and they light the tab's "Muse is working" indicator.
/// (/navigate is not one unless in_place is set: see open_new_tab.)
const TAB_ACTIONS: &[&str] = &[
    "back",
    "forward",
    "reload",
    "read_tab",
    "inspect",
    "click",
    "type",
    "select",
    "press_key",
    "key",
    "scroll",
    "wait",
    "screenshot",
];

fn action_label(action: &str) -> &'static str {
    match action {
        "back" | "forward" | "reload" => "Navigating",
        "read_tab" | "inspect" => "Reading page",
        "click" => "Clicking",
        "type" => "Typing",
        "select" => "Selecting",
        "press_key" | "key" => "Pressing a key",
        "scroll" => "Scrolling",
        "wait" => "Waiting for page",
        "screenshot" => "Taking a screenshot",
        _ => "Working",
    }
}

/// A saved workflow acts in the page tab it opened (workflows/). `data` is one
/// of browser.js' fixed operations. Refused while the user has the tab.
pub(crate) fn workflow_act(app: &AppHandle, tab: &str, mut data: Value, doing: &'static str) -> Result<Value, String> {
    let account = workflow_page(app, tab)?;
    let work = super::tabs::begin_action(app, tab, doing).map_err(String::from)?;
    data["muse_cursor"] = json!(super::tabs::muse_name(app, &account));
    let click = data["op"] == "click";
    let result = page(app, tab, data).map_err(Error::message);
    if click {
        work.click_result(&result);
    }
    result
}

/// The same without marking the tab as worked in: only to look.
pub(crate) fn workflow_look(app: &AppHandle, tab: &str, data: Value) -> Result<Value, String> {
    workflow_page(app, tab)?;
    page(app, tab, data).map_err(Error::message)
}

fn workflow_page(app: &AppHandle, tab: &str) -> Result<String, String> {
    if !super::pages::is_page_id(tab) {
        return Err("only page tabs".into());
    }
    super::pages::account_of(app, tab).ok_or_else(|| "the page was closed".to_string())
}

/// The visible part of a page, small, as PNG.
pub(crate) fn workflow_picture(app: &AppHandle, tab: &str) -> Result<Vec<u8>, String> {
    workflow_page(app, tab)?;
    snapshot(&super::webview_for(app, tab)?, Some(900)).map_err(Error::message)
}

/// What a request written in the chat (gateway/apptools.rs) may call.
pub(crate) const APP_ACTIONS: &[&str] = &[
    "open_tab", "read_tab", "inspect", "click", "type", "select", "press_key", "scroll", "wait", "screenshot", "back",
    "forward", "reload", "close_tab", "list_tabs", "attention", "ask",
];

pub(crate) fn is_app_action(action: &str) -> bool {
    APP_ACTIONS.contains(&action)
}

/// Never infer the target of one task from another task's last action.
fn implicit_page(mut ids: impl Iterator<Item = String>) -> Result<String, String> {
    let first = ids.next().ok_or("open a page first")?;
    if ids.next().is_some() {
        return Err("multiple pages are open. Use list_tabs and pass the intended tab_id".into());
    }
    Ok(first)
}

/// A request Muse wrote in its chat or sent through the relay. It can only
/// act for its own account and in page tabs, never in a chat (where
/// it could type and send as the user).
pub(crate) fn app_call(app: &AppHandle, account: &str, session: Option<&str>, action: &str, mut args: Value, mode: ApprovalMode) -> Result<Value, String> {
    if !is_app_action(action) {
        return Err(format!("there is no tool named {action}"));
    }
    if !args.is_object() {
        args = json!({});
    }
    let on_a_tab = TAB_ACTIONS.contains(&action) || matches!(action, "attention" | "close_tab");
    if on_a_tab {
        let tab = match args.get("tab_id") {
            Some(Value::String(id)) => id.clone(),
            Some(_) => return Err("tab_id must be the string returned by open or list_tabs".into()),
            None => implicit_page(super::pages::all(app).into_iter().filter(|p| p.belongs_to(account, session)).map(|p| p.id))?,
        };
        if !super::pages::all(app).iter().any(|p| p.id == tab && p.belongs_to(account, session)) {
            return Err(format!("{tab} is not one of your page tabs"));
        }
        args["tab_id"] = json!(tab);
    }
    if action == "open_tab" {
        // Only names the account, which is already set.
        if let Some(args) = args.as_object_mut() {
            args.remove("tab_id");
        }
    }
    let mut result = dispatch(app, account, session, action, &args, mode).map_err(Error::message)?;
    if action == "list_tabs" {
        if let Some(tabs) = result["tabs"].as_array_mut() {
            tabs.retain(|t| t["account_id"] == account && t["kind"] == "page");
        }
    }
    Ok(result)
}


fn dispatch(app: &AppHandle, own: &str, session: Option<&str>, action: &str, args: &Value, mode: ApprovalMode) -> Result<Value, Error> {
    if action == "open_tab" {
        let url = match args.get("url") {
            None => None,
            Some(_) => Some(super::pages::web_url(str_arg(args, "url")?)?),
        };
        let opened = open_below(app, own, session, url, args)?;
        // Closed again once Muse's task is done (muse_tabs.rs).
        if let Some(tab) = opened["tab_id"].as_str() {
            super::muse_tabs::opened(own, tab);
        }
        return Ok(opened);
    }
    if TAB_ACTIONS.contains(&action) {
        // Resolve the tab once and act on exactly that id, so the takeover
        // check cannot pass for one tab while the action lands on another.
        let (tab, account) = target_tab(app, args, own, session)?;
        if !super::pages::is_page_id(&tab) {
            return Err(Error::Bad("open a page first".into()));
        }
        let work = super::tabs::begin_action(app, &tab, action_label(action)).map_err(takeover_error)?;
        let result = act_on_tab(app, action, args, &tab, &account, session);
        if action == "click" {
            work.click_result(&result);
        }
        return result.map(|mut v| {
            v["tab_id"] = json!(tab);
            v["account_id"] = json!(account);
            v
        });
    }
    match action {
        "list_tabs" => {
            let mut tabs = json!(super::tabs::status_for(app.clone(), Some((own, session))).map_err(Error::Bad)?);
            if let Some(tabs) = tabs.as_array_mut() {
                tabs.retain(|t| t["account_id"] == own);
                for tab in tabs.iter_mut().filter_map(Value::as_object_mut) {
                    tab.remove("browser_steps");
                }
            }
            Ok(json!({"tabs": tabs}))
        }
        "close_tab" => {
            let (tab, _) = target_tab(app, args, own, session)?;
            if super::tabs::in_takeover(app, &tab) {
                return Err(Error::Takeover);
            }
            super::pages::close(app, &tab).map_err(Error::Bad)?;
            Ok(json!({"tab_id": tab, "closed": true}))
        }
        "attention" => {
            let message: String = str_arg(args, "message")?.chars().take(300).collect();
            let (tab, account) = target_tab(app, args, own, session)?;
            super::tabs::request_attention(app, &tab, message.clone());
            // Never switch the pane: the tab gets a badge and a desktop
            // notification, and the user opens it when ready.
            super::notify::tab(app, "Muse needs you", &message, &tab);
            Ok(json!({"tab_id": tab, "account_id": account}))
        }
        "ask" => {
            let message: String = str_arg(args, "message")?.chars().take(600).collect();
            let title: String = message.chars().take(80).collect();
            let auto = mode.auto_approves_destructive()
                || (mode.auto_approves(false) && !crate::pill::is_destructive_text(&message));
            let allowed = super::approvals::ask(app, Some(own), &title, &message, None, auto)?;
            Ok(json!({"allowed": allowed}))
        }
        _ => Err(Error::NotFound(format!("unknown tool {action}"))),
    }
}

/// Raw ARGB32/RGB24 pixels copied off the GTK main thread so PNG zlib encoding
/// runs on a worker thread instead of stalling UI scrolling and input.
#[cfg(target_os = "linux")]
struct RawSnapshot {
    format: cairo::Format,
    width: i32,
    height: i32,
    stride: i32,
    pixels: Vec<u8>,
}

/// The visible part of a tab as PNG, from WebKitGTK's snapshot API.
#[cfg(target_os = "linux")]
fn snapshot(wv: &tauri::Webview, width: Option<i32>) -> Result<Vec<u8>, Error> {
    let (tx, rx) = mpsc::sync_channel::<Result<RawSnapshot, String>>(1);
    wv.with_webview(move |platform| {
        use webkit2gtk::{SnapshotOptions, SnapshotRegion, WebViewExt};
        let tx2 = tx.clone();
        platform.inner().snapshot(
            SnapshotRegion::Visible,
            SnapshotOptions::NONE,
            None::<&webkit2gtk::gio::Cancellable>,
            move |result| {
                let raw = result.map_err(|e| e.to_string()).and_then(|surface| {
                    let image = cairo::ImageSurface::try_from(surface)
                        .map_err(|_| "snapshot is not an image".to_string())?;
                    let mut image = match width.filter(|w| *w < image.width()) {
                        Some(width) => shrink(&image, width).map_err(|e| e.to_string())?,
                        None => image,
                    };
                    image.flush();
                    let format = image.format();
                    let w = image.width();
                    let h = image.height();
                    let stride = image.stride();
                    let pixels = image.data().map_err(|e| e.to_string())?.to_vec();
                    Ok(RawSnapshot { format, width: w, height: h, stride, pixels })
                });
                let _ = tx2.try_send(raw);
            },
        );
    })
    .map_err(|e| Error::Bad(format!("screenshot failed: {e}")))?;
    let raw = rx
        .recv_timeout(Duration::from_secs(10))
        .map_err(|_| Error::Bad("screenshot timed out (is the tab still loading?)".into()))?
        .map_err(|e| Error::Bad(format!("screenshot failed: {e}")))?;
    let surface = cairo::ImageSurface::create_for_data(
        raw.pixels,
        raw.format,
        raw.width,
        raw.height,
        raw.stride,
    )
    .map_err(|e| Error::Bad(format!("screenshot buffer failed: {e}")))?;
    let mut out = Vec::new();
    surface
        .write_to_png(&mut out)
        .map_err(|e| Error::Bad(format!("screenshot encode failed: {e}")))?;
    Ok(out)
}

/// The top of a picture, `width` wide and in the shape of the Activity
/// panel's look at a page (chat.css .page-look).
#[cfg(target_os = "linux")]
fn shrink(image: &cairo::ImageSurface, width: i32) -> Result<cairo::ImageSurface, cairo::Error> {
    let scale = f64::from(width) / f64::from(image.width());
    let height = ((f64::from(image.height()) * scale) as i32).clamp(1, width * 10 / 16);
    let small = cairo::ImageSurface::create(cairo::Format::Rgb24, width, height)?;
    let draw = cairo::Context::new(&small)?;
    draw.scale(scale, scale);
    draw.set_source_surface(image, 0.0, 0.0)?;
    draw.source().set_filter(cairo::Filter::Bilinear);
    draw.paint()?;
    Ok(small)
}

/// A small picture of one of this chat's pages, for its Activity panel.
#[tauri::command]
pub(crate) async fn chat_page_look(app: AppHandle, webview: tauri::Webview, tab_id: String) -> Result<tauri::ipc::Response, String> {
    let tab = super::pages::own_page(&app, &webview, &tab_id)?;
    let page = super::webview_for(&app, &tab)?;
    let res = tauri::async_runtime::spawn_blocking(move || snapshot(&page, Some(480)))
        .await
        .map_err(|e| e.to_string())?;
    if res.is_err() {
        super::pages::mark_unresponsive(&app, &tab);
    }
    res.map(tauri::ipc::Response::new).map_err(Error::message)
}

/// The same for the app's own screens, of any Muse's page.
#[tauri::command]
pub(crate) async fn page_look(app: AppHandle, tab_id: String) -> Result<tauri::ipc::Response, String> {
    let tab = crate::sanitize_id(&tab_id);
    if !super::pages::is_page_id(&tab) || super::pages::account_of(&app, &tab).is_none() {
        return Err("that page is closed".into());
    }
    let page = super::webview_for(&app, &tab)?;
    let res = tauri::async_runtime::spawn_blocking(move || snapshot(&page, Some(480)))
        .await
        .map_err(|e| e.to_string())?;
    if res.is_err() {
        super::pages::mark_unresponsive(&app, &tab);
    }
    res.map(tauri::ipc::Response::new).map_err(Error::message)
}

#[cfg(not(target_os = "linux"))]
fn snapshot(_wv: &tauri::Webview, _width: Option<i32>) -> Result<Vec<u8>, Error> {
    Err(Error::Bad("screenshots are only supported on Linux for now".into()))
}

fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(T[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}


#[cfg(test)]
mod tests {
    #[test]
    fn tab_inference_requires_exactly_one_page() {
        assert!(super::implicit_page(std::iter::empty()).is_err());
        assert_eq!(super::implicit_page(["page-1".into()].into_iter()).unwrap(), "page-1");
        let error = super::implicit_page(["page-1".into(), "page-2".into()].into_iter()).unwrap_err();
        assert!(error.contains("list_tabs") && error.contains("tab_id"));
    }

    #[test]
    fn base64_matches_the_standard() {
        assert_eq!(super::base64(b""), "");
        assert_eq!(super::base64(b"f"), "Zg==");
        assert_eq!(super::base64(b"fo"), "Zm8=");
        assert_eq!(super::base64(b"foo"), "Zm9v");
        assert_eq!(super::base64(b"foobar"), "Zm9vYmFy");
    }
}


fn wait_tab(
    app: &AppHandle,
    id: &str,
    args: &Value,
    not_url: Option<&str>,
) -> Result<Value, Error> {
    let timeout = Duration::from_millis(
        args.get("timeout_ms")
            .and_then(Value::as_u64)
            .unwrap_or(10_000)
            .clamp(100, 30_000),
    );
    let idle_ms = args
        .get("idle_ms")
        .or_else(|| args.get("wait_idle_ms"))
        .and_then(Value::as_u64)
        .unwrap_or(0)
        .clamp(0, 5_000);
    let selector = opt_str(args, "selector").or_else(|| opt_str(args, "wait_selector"));
    let text_match = opt_str(args, "text").or_else(|| opt_str(args, "wait_text"));
    let gone_selector = opt_str(args, "gone_selector");
    let gone_text = opt_str(args, "gone_text");
    let not_url = not_url.or_else(|| opt_str(args, "not_url"));

    let probe = json!({
        "op": "probe",
        "selector": selector,
        "text_match": text_match,
        "gone_selector": gone_selector,
        "gone_text": gone_text,
        "not_url": not_url,
    });
    let started = std::time::Instant::now();
    let mut last_sig: Option<(String, u64, String, String)> = None;
    let mut stable_since = started;
    loop {
        // A page mid-navigation may not answer; keep polling.
        let last = page(app, id, probe.clone());
        if let Ok(v) = &last {
            let sig = (
                v["url"].as_str().unwrap_or("").to_string(),
                v["text_len"].as_u64().unwrap_or(0),
                v["text_head"].as_str().unwrap_or("").to_string(),
                v["text_tail"].as_str().unwrap_or("").to_string(),
            );
            if last_sig.as_ref() != Some(&sig) {
                last_sig = Some(sig);
                stable_since = std::time::Instant::now();
            }
            let ready = v["ready"].as_bool() == Some(true);
            let satisfied = v["satisfied"].as_bool() != Some(false);
            let url_ok = v["url_changed"].as_bool() != Some(false);
            let idle_ok = idle_ms == 0 || stable_since.elapsed() >= Duration::from_millis(idle_ms);
            if ready && satisfied && url_ok && idle_ok {
                let mut v = v.clone();
                v["waited_ms"] = json!(started.elapsed().as_millis() as u64);
                return Ok(v);
            }
        }
        if started.elapsed() >= timeout {
            return Err(match last {
                Err(Error::Bad(e)) if e.contains("selector") => Error::Bad(e),
                _ => Error::Bad("timed out waiting for the page".into()),
            });
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

fn act_on_tab(
    app: &AppHandle,
    action: &str,
    args: &Value,
    target: &str,
    account: &str,
    session: Option<&str>,
) -> Result<Value, Error> {
    let a = app.clone();
    // A sleeping tab, or an account never opened, comes to life first.
    super::ensure_tab(app, target).map_err(Error::NotFound)?;
    // A chat tab: the user's conversation, which Muse never moves off.
    let chat = !super::pages::is_page_id(target);
    let interact = |mut data: Value| {
        if !chat {
            data["muse_cursor"] = json!(super::tabs::muse_name(app, account));
        }
        page(app, target, data)
    };
    match action {
        "back" | "forward" | "reload" if chat => Err(Error::Bad(
            "the chat tab is never navigated or reloaded by Muse; use a page tab".into(),
        )),
        "back" | "forward" | "reload" => {
            let id = target.to_string();
            match action {
                "back" => block(super::browser_back(a, id.clone()))?,
                "forward" => block(super::browser_forward(a, id.clone()))?,
                _ => block(super::browser_reload(a, id.clone()))?,
            }
            Ok(json!({}))
        }
        "wait" => wait_tab(app, target, args, None),
        "read_tab" | "inspect" => {
            let id = target.to_string();
            let is_inspect = action == "inspect";
            let max = args
                .get("max_chars")
                .and_then(Value::as_u64)
                .unwrap_or(if is_inspect { 3_000 } else { 4_000 })
                .clamp(1, 200_000);
            let structure = args
                .get("structure")
                .and_then(Value::as_bool)
                .unwrap_or(is_inspect);
            let links = args.get("links").and_then(Value::as_bool).unwrap_or(structure);
            let controls = args.get("controls").and_then(Value::as_bool).unwrap_or(structure);
            let forms = args.get("forms").and_then(Value::as_bool).unwrap_or(structure);
            let html = args.get("html").and_then(Value::as_bool).unwrap_or(false);
            page(
                app,
                &id,
                json!({
                    "op": "read",
                    "max_chars": max,
                    "selector": opt_str(args, "selector"),
                    "links": links,
                    "controls": controls,
                    "forms": forms,
                    "structure": structure,
                    "html": html,
                }),
            )
        }
        "click" => {
            let selector = opt_str(args, "selector");
            let text = opt_str(args, "text");
            if selector.is_none() && text.is_none() {
                return Err(Error::Bad("give \"selector\" or \"text\"".into()));
            }
            let v = interact(
                json!({
                    "op": "click",
                    "selector": selector,
                    "text_match": text,
                    "within": opt_str(args, "within"),
                    "near_text": opt_str(args, "near_text"),
                    "index": args.get("index"),
                    "keep_page": chat,
                }),
            )?;
            // In the chat, a link that would leave the page is not clicked;
            // it opens in a new tab below instead.
            if let Some(href) = v.get("open_url").and_then(Value::as_str) {
                let url = super::pages::web_url(href)?;
                return open_below(app, account, session, Some(url), args);
            }
            Ok(v)
        }
        "type" => {
            let text = str_arg(args, "text")?;
            let field_match = opt_str(args, "label")
                .or_else(|| opt_str(args, "placeholder"))
                .or_else(|| opt_str(args, "name"))
                .or_else(|| opt_str(args, "field"))
                .or_else(|| opt_str(args, "target"));
            let v = interact(
                json!({
                    "op": "type",
                    "selector": opt_str(args, "selector"),
                    "text_match": field_match,
                    "within": opt_str(args, "within"),
                    "near_text": opt_str(args, "near_text"),
                    "index": args.get("index"),
                    "text": text,
                    "append": args.get("append").and_then(Value::as_bool).unwrap_or(false),
                    "submit": args.get("submit").and_then(Value::as_bool).unwrap_or(false),
                }),
            )?;
            Ok(v)
        }
        "select" => {
            let field_match = opt_str(args, "label")
                .or_else(|| opt_str(args, "name"))
                .or_else(|| opt_str(args, "field"))
                .or_else(|| opt_str(args, "target"));
            interact(
                json!({
                    "op": "select",
                    "selector": opt_str(args, "selector"),
                    "text_match": field_match,
                    "within": opt_str(args, "within"),
                    "near_text": opt_str(args, "near_text"),
                    "index": args.get("index"),
                    "value": args.get("value"),
                    "option": opt_str(args, "option").or_else(|| opt_str(args, "text")),
                    "option_index": args.get("option_index"),
                }),
            )
        }
        "press_key" | "key" => {
            let key = str_arg(args, "key")?;
            let target_match = opt_str(args, "label").or_else(|| opt_str(args, "text"));
            interact(
                json!({
                    "op": "key",
                    "key": key,
                    "shift": args.get("shift").and_then(Value::as_bool).unwrap_or(false),
                    "ctrl": args.get("ctrl").and_then(Value::as_bool).unwrap_or(false),
                    "alt": args.get("alt").and_then(Value::as_bool).unwrap_or(false),
                    "meta": args.get("meta").and_then(Value::as_bool).unwrap_or(false),
                    "selector": opt_str(args, "selector"),
                    "text_match": target_match,
                    "within": opt_str(args, "within"),
                    "near_text": opt_str(args, "near_text"),
                    "index": args.get("index"),
                }),
            )
        }
        "scroll" => {
            let pixels = args.get("pixels").and_then(Value::as_i64);
            let direction = opt_str(args, "direction").unwrap_or("down");
            if !matches!(direction, "up" | "down" | "top" | "bottom") {
                return Err(Error::Bad("direction must be up, down, top or bottom".into()));
            }
            let pixels = pixels.map(|p| if direction == "up" { -p.saturating_abs() } else { p });
            let to = matches!(direction, "top" | "bottom").then_some(direction);
            interact(json!({"op": "scroll", "pixels": pixels, "up": direction == "up", "to": to}))
        }
        "screenshot" => {
            let id = target.to_string();
            super::ensure_tab(app, &id).map_err(Error::NotFound)?;
            let wv = super::webview_for(app, &id).map_err(Error::NotFound)?;
            let png = snapshot(&wv, None)?;
            Ok(json!({"format": "png", "bytes": png.len(), "base64": base64(&png)}))
        }
        _ => Err(Error::NotFound(format!("unknown endpoint /{action}"))),
    }
}
