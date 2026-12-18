// Widget documents, served to the chat's sandbox frames from the app's own
// widget:// scheme.
//
// Why a scheme at all: a srcdoc document inherits the main window's
// Content-Security-Policy, and that policy (tauri.conf.json) allows scripts
// only from 'self' — no inline scripts. So every inline script in a widget
// was blocked, including the frame's own load reporter, and the frame stayed
// a silent blank box. That is what 0.2.7's sandbox fix ran into: the frame
// itself was fixed, but its scripts still never ran.
//
// A document served from widget:// is a real navigation to another origin,
// so it gets the policy in its own response headers instead of inheriting
// the window's, and its scripts run. The frame stays sandboxed
// (allow-scripts only), so it still cannot reach the chat, the app's
// commands, storage or cookies. The window's policy allows framing this
// scheme (frame-src in tauri.conf.json); nothing else changed there.
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use tauri::Manager;

/// Documents waiting to be served, by id. Capped: a chat can hold many
/// widgets, but each document is small and the oldest are dropped first.
#[derive(Default)]
pub(crate) struct WidgetDocs {
    docs: Mutex<HashMap<String, String>>,
}

const MAX_DOCS: usize = 64;

/// The widget's own content policy, served with the document. Same rules as
/// the sandbox's guarded() meta policy: inline scripts and styles only, no
/// network, no forms, no navigation.
const WIDGET_CSP: &str = "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data: blob:; font-src data:; media-src data: blob:; connect-src 'none'; frame-src 'none'; form-action 'none'; base-uri 'none'; object-src 'none'";

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

fn next_id() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let count = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    format!("w{nanos:x}-{count:x}")
}

/// The URL a frame loads a document from. Windows maps custom schemes to
/// http://<scheme>.localhost; the other platforms use <scheme>://localhost.
fn widget_url(id: &str) -> String {
    #[cfg(target_os = "windows")]
    {
        format!("http://widget.localhost/{id}")
    }
    #[cfg(not(target_os = "windows"))]
    {
        format!("widget://localhost/{id}")
    }
}

/// Store a widget document and return the URL its frame should load.
#[tauri::command]
pub(crate) fn widget_put(app: tauri::AppHandle, html: String) -> Result<String, String> {
    if html.trim().is_empty() {
        return Err("empty widget".into());
    }
    if html.len() > 400_000 {
        return Err("widget too large".into());
    }
    let docs = app.state::<WidgetDocs>();
    let mut docs = docs.docs.lock().map_err(|_| "widget store unavailable")?;
    if docs.len() >= MAX_DOCS {
        docs.clear();
    }
    let id = next_id();
    docs.insert(id.clone(), html);
    Ok(widget_url(&id))
}

fn respond(status: u16, body: Vec<u8>) -> tauri::http::Response<Vec<u8>> {
    tauri::http::Response::builder()
        .status(status)
        .header(tauri::http::header::CONTENT_TYPE, "text/html; charset=utf-8")
        .header("Content-Security-Policy", WIDGET_CSP)
        .body(body)
        .unwrap_or_else(|_| tauri::http::Response::new(Vec::new()))
}

/// Serve one stored document, by the id in the URL path.
pub(crate) fn serve<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    request: tauri::http::Request<Vec<u8>>,
) -> tauri::http::Response<Vec<u8>> {
    let id = request.uri().path().trim_start_matches('/');
    let body = app
        .state::<WidgetDocs>()
        .docs
        .lock()
        .ok()
        .and_then(|docs| docs.get(id).cloned());
    match body {
        Some(html) => respond(200, html.into_bytes()),
        None => respond(404, Vec::new()),
    }
}
