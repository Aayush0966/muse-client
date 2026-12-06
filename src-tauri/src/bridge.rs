// Opt-in, authenticated localhost bridge for Muse webview actions (BRIDGE.md).
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use serde_json::{Value, json};
use tauri::{AppHandle, Manager};

pub(crate) const PORT: u16 = 8899;
const MAX_HEADER_BYTES: usize = 16 * 1024;
const MAX_BODY_BYTES: usize = 4 * 1024 * 1024;
const EVAL_TIMEOUT: Duration = Duration::from_secs(5);
const PAGE_JS: &str = include_str!("bridge.js");
/// Requests served at once (each on its own thread), so a long /wait no
/// longer holds up the other agent.
const MAX_CONNECTIONS: usize = 16;
/// Open /events streams at once.
const MAX_SUBSCRIBERS: usize = 8;
const EVENT_PING: Duration = Duration::from_secs(15);

static CONNECTIONS: AtomicUsize = AtomicUsize::new(0);
static EVENT_ID: AtomicU64 = AtomicU64::new(0);
static SUBSCRIBERS: Mutex<Vec<mpsc::SyncSender<String>>> = Mutex::new(Vec::new());

/// Send an event to every /events stream. Never blocks: a stream that has
/// fallen 256 events behind, or closed, is dropped.
pub(crate) fn publish(kind: &str, data: Value) {
    let Ok(mut subs) = SUBSCRIBERS.lock() else { return };
    if subs.is_empty() {
        return;
    }
    let id = EVENT_ID.fetch_add(1, Ordering::Relaxed) + 1;
    let frame = format!("id: {id}\nevent: {kind}\ndata: {data}\n\n");
    subs.retain(|tx| tx.try_send(frame.clone()).is_ok());
}

/// "listening on 127.0.0.1:8899" or "off: <reason>", set once at startup.
static STATUS: OnceLock<String> = OnceLock::new();

/// Sidebar status line.
#[tauri::command]
pub(crate) fn bridge_status() -> String {
    STATUS.get().cloned().unwrap_or_else(|| "off".into())
}

/// Bind and spawn the listener thread. Never fails the app: on error the
/// bridge is simply off. The thread ends with the process when the app quits.
pub(crate) fn start(app: AppHandle) {
    let Ok(token) = std::env::var("MUSE_CLIENT_BRIDGE_TOKEN") else {
        return;
    };
    if token.len() != 64 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
        let _ = STATUS.set("off (invalid bridge token)".into());
        return;
    }
    let port = match std::env::var("MUSE_CLIENT_BRIDGE_PORT") {
        Ok(value) => match value.parse::<u16>() {
            Ok(port) if port >= 1024 => port,
            _ => {
                let _ = STATUS.set("off (invalid bridge port)".into());
                return;
            }
        },
        Err(_) => PORT,
    };
    let addr = format!("127.0.0.1:{port}");
    let listener = match TcpListener::bind(&addr) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("Muse bridge: could not listen on {addr}: {e} (bridge disabled)");
            let _ = STATUS.set(format!("off ({addr} unavailable)"));
            return;
        }
    };
    let spawned = std::thread::Builder::new()
        .name("muse-bridge".into())
        .spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                if CONNECTIONS.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
                    CONNECTIONS.fetch_sub(1, Ordering::SeqCst);
                    let _ = respond(
                        &mut stream,
                        503,
                        &json!({"ok": false, "error": "bridge is busy; retry"}),
                    );
                    continue;
                }
                let (app, token) = (app.clone(), token.clone());
                let spawned = std::thread::Builder::new()
                    .name("muse-bridge-conn".into())
                    .spawn(move || {
                        let _ = serve(&app, stream, &token, port);
                        CONNECTIONS.fetch_sub(1, Ordering::SeqCst);
                    });
                if spawned.is_err() {
                    CONNECTIONS.fetch_sub(1, Ordering::SeqCst);
                }
            }
        });
    match spawned {
        Ok(_) => {
            eprintln!("Muse bridge: listening on http://{addr}");
            let _ = STATUS.set(format!("listening on {addr}"));
        }
        Err(e) => {
            eprintln!("Muse bridge: could not start thread: {e}");
            let _ = STATUS.set("off (thread failed)".into());
        }
    }
}

// ---------------------------------------------------------------- HTTP ----

struct Request {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }
}

fn read_request(stream: &TcpStream) -> Result<Request, (u16, String)> {
    let bad = |m: &str| (400, m.to_string());
    let mut reader = BufReader::new(stream);
    let mut head_len = 0usize;
    let mut line = String::new();

    let mut next_line = |line: &mut String| -> Result<(), (u16, String)> {
        line.clear();
        let n = reader
            .by_ref()
            .take((MAX_HEADER_BYTES - head_len.min(MAX_HEADER_BYTES)) as u64)
            .read_line(line)
            .map_err(|e| bad(&format!("read error: {e}")))?;
        head_len += n;
        if n == 0 || !line.ends_with('\n') {
            return Err(bad("incomplete or oversized request head"));
        }
        Ok(())
    };

    next_line(&mut line)?;
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let target = parts.next().unwrap_or("").to_string();
    let path = target.split('?').next().unwrap_or("").to_string();

    let mut headers = Vec::new();
    loop {
        next_line(&mut line)?;
        let l = line.trim_end_matches(['\r', '\n']);
        if l.is_empty() {
            break;
        }
        if let Some((k, v)) = l.split_once(':') {
            headers.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
        }
    }

    let len: usize = headers
        .iter()
        .find(|(k, _)| k == "content-length")
        .map(|(_, v)| v.parse().map_err(|_| bad("bad Content-Length")))
        .transpose()?
        .unwrap_or(0);
    if headers.iter().any(|(k, _)| k == "transfer-encoding") {
        return Err(bad("chunked bodies are not supported; send Content-Length"));
    }
    if len > MAX_BODY_BYTES {
        return Err((413, "body too large".into()));
    }
    let mut body = vec![0; len];
    reader
        .read_exact(&mut body)
        .map_err(|e| bad(&format!("short body: {e}")))?;

    Ok(Request { method, path, headers, body })
}

/// Refuse requests that a web page (rather than curl over SSH) could send.
fn reject_browser(req: &Request, port: u16) -> Result<(), String> {
    if req.header("origin").is_some()
        || req.headers.iter().any(|(k, _)| k.starts_with("sec-fetch-"))
    {
        return Err("browser requests are not allowed".into());
    }
    let host = req.header("host").unwrap_or("");
    let ok_host = [format!("127.0.0.1:{port}"), format!("localhost:{port}")];
    if !ok_host.iter().any(|h| h.eq_ignore_ascii_case(host)) {
        return Err(format!("Host must be 127.0.0.1:{port}"));
    }
    let ctype = req.header("content-type").unwrap_or("");
    let stream = req.method == "GET" && req.path == "/events";
    if !stream && !ctype.to_ascii_lowercase().starts_with("application/json") {
        return Err("Content-Type: application/json is required".into());
    }
    Ok(())
}

fn respond(stream: &mut TcpStream, status: u16, body: &Value) -> std::io::Result<()> {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        413 => "Payload Too Large",
        503 => "Service Unavailable",
        _ => "Error",
    };
    let body = body.to_string();
    write!(
        stream,
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )?;
    stream.flush()
}

fn token_matches(value: &str, expected: &str) -> bool {
    if value.len() != expected.len() {
        return false;
    }
    value.bytes().zip(expected.bytes()).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0
}

/// GET /events: a Server-Sent Events stream of what happens in the app
/// (tabs opening, loading, titles, takeovers, handoffs, notes...), so agents
/// wait for changes instead of polling /list_tabs.
fn stream_events(app: &AppHandle, mut stream: TcpStream) -> std::io::Result<()> {
    let (tx, rx) = mpsc::sync_channel::<String>(256);
    {
        let mut subs = SUBSCRIBERS.lock().map_err(|_| std::io::Error::other("lock"))?;
        if subs.len() >= MAX_SUBSCRIBERS {
            drop(subs);
            return respond(&mut stream, 503, &json!({"ok": false, "error": "too many event streams"}));
        }
        subs.push(tx);
    }
    stream.set_write_timeout(Some(Duration::from_secs(30)))?;
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: keep-alive\r\n\r\n"
    )?;
    // Start with where things stand, so a client never has to poll.
    let tabs = tauri::async_runtime::block_on(super::tabs::get_tabs_status(app.clone()))
        .map(|t| json!(t))
        .unwrap_or(json!([]));
    write!(
        stream,
        "event: hello\ndata: {}\n\n",
        json!({"tabs": tabs, "account_ids": known_ids(app), "visible_ids": visible_ids(app)})
    )?;
    stream.flush()?;
    loop {
        match rx.recv_timeout(EVENT_PING) {
            Ok(frame) => stream.write_all(frame.as_bytes())?,
            Err(mpsc::RecvTimeoutError::Timeout) => stream.write_all(b": ping\n\n")?,
            Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
        }
        stream.flush()?;
    }
}

fn serve(app: &AppHandle, mut stream: TcpStream, token: &str, port: u16) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    stream.set_write_timeout(Some(Duration::from_secs(10)))?;
    let fail = |code: u16, msg: String| (code, json!({"ok": false, "error": msg}));

    let (code, body) = match read_request(&stream) {
        Err((code, msg)) => fail(code, msg),
        Ok(req) => {
            if let Err(msg) = reject_browser(&req, port) {
                fail(403, msg)
            } else if !req.header("authorization")
                .and_then(|value| value.strip_prefix("Bearer "))
                .is_some_and(|value| token_matches(value, token))
            {
                fail(403, "bridge authentication required".into())
            } else if req.method == "GET" && req.path == "/events" {
                return stream_events(app, stream);
            } else if req.method != "POST" {
                fail(405, "use POST".into())
            } else {
                let args: Result<Value, String> = if req.body.iter().all(u8::is_ascii_whitespace) {
                    Ok(json!({}))
                } else {
                    serde_json::from_slice(&req.body).map_err(|e| format!("invalid JSON: {e}"))
                };
                match args {
                    Err(msg) => fail(400, msg),
                    Ok(args) if !args.is_object() => fail(400, "body must be a JSON object".into()),
                    Ok(args) => match dispatch(app, req.path.trim_start_matches('/'), &args) {
                        Ok(result) => (200, json!({"ok": true, "result": result})),
                        Err(Error::NotFound(m)) => fail(404, m),
                        Err(Error::Bad(m)) => fail(400, m),
                        Err(Error::Takeover) => fail(409, super::tabs::TAKEOVER_ERROR.into()),
                        Err(Error::Conflict(m)) => fail(409, m),
                    },
                }
            }
        }
    };
    respond(&mut stream, code, &body)
}

// ------------------------------------------------------------ actions ----

enum Error {
    NotFound(String),
    Bad(String),
    /// The user has taken the tab over in the sidebar (tabs.rs).
    Takeover,
    /// Another agent claimed the tab, or a similar clash.
    Conflict(String),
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

fn known_ids(app: &AppHandle) -> Vec<String> {
    let state = app.state::<super::AppState>();
    let mut ids: Vec<String> = state
        .known_ids
        .lock()
        .map(|k| k.iter().cloned().collect())
        .unwrap_or_default();
    ids.sort();
    ids
}

fn active_id(app: &AppHandle) -> Option<String> {
    let state = app.state::<super::AppState>();
    let id = state.active_id.lock().ok().and_then(|a| a.clone());
    id
}

fn visible_ids(app: &AppHandle) -> Vec<String> {
    let state = app.state::<super::AppState>();
    let ids = state.visible_ids.lock().map(|v| v.clone()).unwrap_or_default();
    ids
}

/// The account to act on: `account_id` if given (must have a webview),
/// otherwise the active account. A page tab id names its account.
fn target_account(app: &AppHandle, args: &Value) -> Result<String, Error> {
    match opt_str(args, "account_id") {
        Some(id) => {
            let id = super::sanitize_id(id);
            if known_ids(app).contains(&id) {
                Ok(id)
            } else {
                Err(Error::NotFound(format!("account {id} has no webview")))
            }
        }
        None => active_id(app).ok_or_else(|| Error::NotFound("no active account".into())),
    }
}

/// The tab to act on, and its account: `tab_id` if given; otherwise the
/// tab of the target account that the bridge used most recently (so after
/// /navigate opens a page tab, later calls act in it), else its chat.
fn target_tab(app: &AppHandle, args: &Value) -> Result<(String, String), Error> {
    if let Some(tab) = opt_str(args, "tab_id") {
        let tab = super::sanitize_id(tab);
        let account = super::pages::account_of(app, &tab)
            .ok_or_else(|| Error::NotFound(format!("no tab {tab}")))?;
        if opt_str(args, "account_id").is_some_and(|a| super::sanitize_id(a) != account) {
            return Err(Error::Bad(format!("tab {tab} belongs to account {account}")));
        }
        return Ok((tab, account));
    }
    let account = target_account(app, args)?;
    let mut candidates = vec![account.clone()];
    candidates.extend(
        super::pages::all(app)
            .into_iter()
            .filter(|p| p.account == account)
            .map(|p| p.id),
    );
    let tab = super::tabs::last_used(app, &candidates).unwrap_or_else(|| account.clone());
    Ok((tab, account))
}

fn takeover_error(e: &'static str) -> Error {
    match e {
        super::tabs::TAKEOVER_ERROR => Error::Takeover,
        super::tabs::CLAIMED_ERROR => Error::Conflict(e.into()),
        other => Error::Bad(other.into()),
    }
}

/// The calling agent: the account id of the Muse making the request, so
/// claims and plugin toggles apply to it. Optional.
fn agent_of(args: &Value) -> Option<String> {
    opt_str(args, "agent").map(super::sanitize_id)
}

/// /navigate and /open_tab: open `url` in a NEW page tab of the target
/// account (`tab_id` only names the account). This is the bridge's only way
/// to load a URL: it never loads one into an existing tab.
fn open_new_tab(app: &AppHandle, args: &Value) -> Result<Value, Error> {
    let account = match opt_str(args, "tab_id") {
        Some(_) => target_tab(app, args)?.1,
        None => target_account(app, args)?,
    };
    let url = super::pages::web_url(str_arg(args, "url")?)?;
    open_below(app, &account, url)
}

/// Safeguard for every site Muse opens: create a new tab directly below the
/// tab the account's pane shows (the user's chat, usually) and show it there.
/// The tab it was opened from is not navigated, reloaded or closed; it stays
/// right above. If the user has taken that tab over, the new tab opens in the
/// background instead, so the tab they are working in stays on screen.
fn open_below(app: &AppHandle, account: &str, url: url::Url) -> Result<Value, Error> {
    super::tabs::may_open(app).map_err(takeover_error)?;
    let below = super::pages::shown_tab(app, account);
    let show = !super::tabs::in_takeover(app, &below);
    let tab = super::pages::open(app, account, url.clone(), true, show, Some(&below))?;
    // Muse is here now: the marker moves to the new tab.
    super::tabs::begin_action(app, &tab, None).map_err(takeover_error)?;
    super::tabs::finish_action(app, &tab);
    Ok(json!({
        "tab_id": tab,
        "account_id": account,
        "url": url.to_string(),
        "opened": true,
        "below_tab_id": below,
        "shown": show,
    }))
}

/// Run the bundled bridge.js helper in a webview with `data` as its argument
/// and return the object it produces. Only fixed operations exist; no
/// caller-supplied script is ever evaluated.
fn page(app: &AppHandle, id: &str, data: Value) -> Result<Value, Error> {
    // An account not opened yet, or a sleeping tab, comes to life first.
    super::ensure_tab(app, id).map_err(Error::NotFound)?;
    let wv = super::webview_for(app, id).map_err(Error::NotFound)?;
    let (tx, rx) = mpsc::sync_channel(1);
    wv.eval_with_callback(format!("({PAGE_JS})({data})"), move |raw| {
        let _ = tx.try_send(raw);
    })
    .map_err(|e| Error::Bad(format!("eval failed: {e}")))?;
    let raw = rx
        .recv_timeout(EVAL_TIMEOUT)
        .map_err(|_| Error::Bad("webview did not respond (page still loading?)".into()))?;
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

fn block<T>(f: impl std::future::Future<Output = Result<T, String>>) -> Result<T, Error> {
    tauri::async_runtime::block_on(f).map_err(Error::Bad)
}

/// Endpoints that act on one tab. They are refused while the user has taken
/// that tab over, and they light the tab's "Muse is working" indicator.
/// (/navigate is not one: it always opens a new tab, see open_new_tab.)
const TAB_ACTIONS: &[&str] = &[
    "back", "forward", "reload", "read_tab", "click", "type", "scroll", "wait", "screenshot",
];

fn dispatch(app: &AppHandle, action: &str, args: &Value) -> Result<Value, Error> {
    // Safeguard: opening a website never replaces any tab, the Muse chat
    // above all. /navigate (with or without `tab_id`) and /open_tab always
    // create a new tab below the one on screen.
    if action == "open_tab" || action == "navigate" {
        return open_new_tab(app, args);
    }
    if TAB_ACTIONS.contains(&action) {
        // Resolve the tab once and act on exactly that id, so the takeover
        // check cannot pass for one tab while the action lands on another.
        let (tab, account) = target_tab(app, args)?;
        super::tabs::begin_action(app, &tab, agent_of(args).as_deref()).map_err(takeover_error)?;
        let result = act_on_tab(app, action, args, &tab, &account);
        if result.is_ok() {
            super::tabs::finish_action(app, &tab);
        }
        return result.map(|mut v| {
            v["tab_id"] = json!(tab);
            v["account_id"] = json!(account);
            v
        });
    }
    match action {
        "list_tabs" => {
            let tabs = block(super::tabs::get_tabs_status(app.clone()))?;
            Ok(json!({"tabs": tabs}))
        }
        "close_tab" => {
            let tab = super::sanitize_id(str_arg(args, "tab_id")?);
            if super::tabs::in_takeover(app, &tab) {
                return Err(Error::Takeover);
            }
            super::pages::close(app, &tab).map_err(Error::Bad)?;
            Ok(json!({"tab_id": tab, "closed": true}))
        }
        "attention" => {
            let message: String = str_arg(args, "message")?.chars().take(300).collect();
            let (tab, account) = target_tab(app, args)?;
            super::tabs::request_attention(app, &tab, message.clone());
            // Desktop notification on any OS, best effort.
            let _ = super::notify_user(app, "Muse needs you", &message);
            Ok(json!({"tab_id": tab, "account_id": account}))
        }
        "get_active_tab" => {
            let id = active_id(app).ok_or_else(|| Error::NotFound("no active account".into()))?;
            // An account that was never opened has no page yet; don't load it just to look.
            let wv = super::webview_for(app, &id).ok();
            let url = wv.as_ref().and_then(|wv| wv.url().ok()).map(|u| u.to_string()).unwrap_or_default();
            let title = wv
                .and_then(|_| page(app, &id, json!({"op": "info"})).ok())
                .and_then(|v| v["title"].as_str().map(String::from));
            Ok(json!({
                "account_id": id,
                "shown_tab_id": super::pages::shown_tab(app, &id),
                "url": url,
                "title": title,
                "visible_ids": visible_ids(app),
                "account_ids": known_ids(app),
                "takeover_ids": super::tabs::takeover_ids(app),
            }))
        }
        "set_visible_accounts" => {
            let ids: Vec<String> = args
                .get("ids")
                .and_then(Value::as_array)
                .ok_or_else(|| Error::Bad("missing array field \"ids\"".into()))?
                .iter()
                .map(|v| v.as_str().map(super::sanitize_id))
                .collect::<Option<_>>()
                .ok_or_else(|| Error::Bad("\"ids\" must be strings".into()))?;
            if ids.is_empty() || ids.len() > 2 {
                return Err(Error::Bad("give one id (single view) or two (split view)".into()));
            }
            let known = known_ids(app);
            if let Some(missing) = ids.iter().find(|id| !known.contains(id)) {
                return Err(Error::NotFound(format!("account {missing} has no webview")));
            }
            // Do not hide a tab the user is working in.
            if visible_ids(app)
                .iter()
                .any(|id| !ids.contains(id) && super::tabs::in_takeover(app, id))
            {
                return Err(Error::Takeover);
            }
            block(super::set_visible_accounts(app.clone(), ids.clone()))?;
            // Let the sidebar follow (active account + split toggle).
            use tauri::Emitter;
            let _ = app.emit("bridge://visible-accounts", &ids);
            Ok(json!({"visible_ids": visible_ids(app)}))
        }
        _ => agent_action(app, action, args),
    }
}

/// Endpoints for two agents working side by side (agents.rs).
fn agent_action(app: &AppHandle, action: &str, args: &Value) -> Result<Value, Error> {
    let agent = agent_of(args);
    let account_arg = |key: &str| -> Result<String, Error> {
        let id = super::sanitize_id(str_arg(args, key)?);
        if known_ids(app).contains(&id) {
            Ok(id)
        } else {
            Err(Error::NotFound(format!("account {id} does not exist")))
        }
    };
    match action {
        "accounts" => {
            let visible = visible_ids(app);
            let active = active_id(app);
            let accounts: Vec<Value> = known_ids(app)
                .into_iter()
                .map(|id| {
                    json!({
                        "account_id": id,
                        "label": super::account_label(app, &id),
                        "loaded": super::webview_for(app, &id).is_ok(),
                        "visible": visible.contains(&id),
                        "active": active.as_deref() == Some(id.as_str()),
                    })
                })
                .collect();
            Ok(json!({"accounts": accounts}))
        }
        "handoff" => {
            let to = account_arg("to_account_id")?;
            let message = str_arg(args, "message")?;
            let item = super::agents::handoff(app, agent.as_deref(), &to, message)?;
            let mut delivered = false;
            if opt_str(args, "deliver") == Some("chat") {
                if super::tabs::in_takeover(app, &to) {
                    return Err(Error::Takeover);
                }
                let from = agent
                    .as_deref()
                    .map(|a| super::account_label(app, a))
                    .unwrap_or_else(|| "the other Muse".into());
                let text = format!("[Handoff from {from}] {message}");
                page(app, &to, json!({"op": "compose", "text": text, "submit": true}))?;
                delivered = true;
            }
            Ok(json!({"id": item.id, "to_account_id": to, "delivered_to_chat": delivered}))
        }
        "inbox" => {
            let account = match opt_str(args, "account_id") {
                Some(_) => account_arg("account_id")?,
                None => agent.clone().ok_or_else(|| Error::Bad("give \"account_id\" or \"agent\"".into()))?,
            };
            let take = args.get("take").and_then(Value::as_bool).unwrap_or(false);
            Ok(json!({"account_id": account, "messages": super::agents::inbox(app, &account, take)?}))
        }
        "notes" => Ok(json!({"notes": super::agents::notes(app)?})),
        "note_get" => {
            let key = str_arg(args, "key")?;
            let notes = super::agents::notes(app)?;
            let note = notes.get(key).ok_or_else(|| Error::NotFound(format!("no note {key}")))?;
            Ok(json!({"key": key, "value": note.value, "by": note.by, "at": note.at}))
        }
        "note_set" => {
            let key = str_arg(args, "key")?;
            super::agents::note_set(app, key, str_arg(args, "value")?, agent.as_deref())?;
            Ok(json!({"key": key, "saved": true}))
        }
        "note_delete" => {
            let key = str_arg(args, "key")?;
            Ok(json!({"key": key, "deleted": super::agents::note_delete(app, key)?}))
        }
        "claim" | "release_claim" => {
            let tab = super::sanitize_id(str_arg(args, "tab_id")?);
            super::pages::account_of(app, &tab).ok_or_else(|| Error::NotFound(format!("no tab {tab}")))?;
            let agent = agent.ok_or_else(|| Error::Bad("give \"agent\": your account id".into()))?;
            if action == "claim" {
                super::tabs::claim(app, &tab, &agent).map_err(Error::Conflict)?;
            } else {
                super::tabs::unclaim(app, &tab, Some(&agent)).map_err(Error::Conflict)?;
            }
            Ok(json!({"tab_id": tab, "agent": agent, "claimed": action == "claim"}))
        }
        "plugins" => {
            let (list, errors) = super::agents::plugins(app);
            let plugins: Vec<Value> = list
                .iter()
                .map(|p| {
                    json!({
                        "name": p.name,
                        "description": p.description,
                        "params": p.params,
                        "kind": if p.command.is_some() { "command" } else { "steps" },
                        "enabled": super::agents::plugin_enabled(app, agent.as_deref(), &p.name),
                    })
                })
                .collect();
            Ok(json!({"plugins": plugins, "errors": errors}))
        }
        "run_plugin" => {
            let name = str_arg(args, "name")?;
            let plugin = super::agents::find_plugin(app, name).map_err(Error::NotFound)?;
            if !super::agents::plugin_enabled(app, agent.as_deref(), name) {
                return Err(Error::Bad(format!("plugin {name} is turned off for this account")));
            }
            let params = args.get("params").and_then(Value::as_object).cloned().unwrap_or_default();
            super::agents::check_params(&plugin, &params)?;
            publish("plugin", json!({"name": name, "agent": agent}));
            if let Some(spec) = &plugin.command {
                let output = super::agents::run_command_plugin(spec, &params)?;
                return Ok(json!({"name": name, "output": output}));
            }
            // A macro: each step is a bridge call. The tab a step lands in
            // carries on to the next step unless that step names its own.
            let mut results = Vec::new();
            let mut tab: Option<String> = opt_str(args, "tab_id").map(String::from);
            for (i, step) in plugin.steps.iter().enumerate() {
                if matches!(step.call.as_str(), "run_plugin" | "handoff" | "note_delete") {
                    return Err(Error::Bad(format!("step {i}: /{} is not allowed in a plugin", step.call)));
                }
                let mut call_args = super::agents::fill(&step.args, &params);
                if !call_args.is_object() {
                    call_args = json!({});
                }
                // (For /navigate, a tab_id only names the account, so an explicit
                // account_id wins.)
                let opens = matches!(step.call.as_str(), "navigate" | "open_tab");
                if let (Some(t), None) = (&tab, call_args.get("tab_id")) {
                    if !opens || call_args.get("account_id").is_none() {
                        call_args["tab_id"] = json!(t);
                    }
                }
                if let Some(a) = &agent {
                    call_args["agent"] = json!(a);
                }
                let result = dispatch(app, &step.call, &call_args).map_err(|e| match e {
                    Error::Bad(m) => Error::Bad(format!("step {i} (/{}): {m}", step.call)),
                    other => other,
                })?;
                if let Some(t) = result.get("tab_id").and_then(Value::as_str) {
                    tab = Some(t.to_string());
                }
                results.push(json!({"call": step.call, "result": result}));
            }
            Ok(json!({"name": name, "steps": results, "tab_id": tab}))
        }
        "skills" => Ok(json!({"skills": super::agents::skills_for(app, agent.as_deref())?})),
        "skill" => {
            let name = str_arg(args, "name")?;
            Ok(json!({"name": name, "content": super::agents::skill_text(app, name).map_err(Error::NotFound)?}))
        }
        _ => Err(Error::NotFound(format!("unknown endpoint /{action}"))),
    }
}

/// The visible part of a tab as PNG, from WebKitGTK's snapshot API.
#[cfg(target_os = "linux")]
fn snapshot(wv: &tauri::Webview) -> Result<Vec<u8>, Error> {
    let (tx, rx) = mpsc::sync_channel::<Result<Vec<u8>, String>>(1);
    wv.with_webview(move |platform| {
        use webkit2gtk::{SnapshotOptions, SnapshotRegion, WebViewExt};
        let tx2 = tx.clone();
        platform.inner().snapshot(
            SnapshotRegion::Visible,
            SnapshotOptions::NONE,
            None::<&webkit2gtk::gio::Cancellable>,
            move |result| {
                let png = result.map_err(|e| e.to_string()).and_then(|surface| {
                    let image = cairo::ImageSurface::try_from(surface)
                        .map_err(|_| "snapshot is not an image".to_string())?;
                    let mut out = Vec::new();
                    image.write_to_png(&mut out).map_err(|e| e.to_string())?;
                    Ok(out)
                });
                let _ = tx2.try_send(png);
            },
        );
    })
    .map_err(|e| Error::Bad(format!("screenshot failed: {e}")))?;
    rx.recv_timeout(Duration::from_secs(10))
        .map_err(|_| Error::Bad("screenshot timed out (is the tab still loading?)".into()))?
        .map_err(|e| Error::Bad(format!("screenshot failed: {e}")))
}

#[cfg(not(target_os = "linux"))]
fn snapshot(_wv: &tauri::Webview) -> Result<Vec<u8>, Error> {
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
    fn base64_matches_the_standard() {
        assert_eq!(super::base64(b""), "");
        assert_eq!(super::base64(b"f"), "Zg==");
        assert_eq!(super::base64(b"fo"), "Zm8=");
        assert_eq!(super::base64(b"foo"), "Zm9v");
        assert_eq!(super::base64(b"foobar"), "Zm9vYmFy");
    }
}

fn act_on_tab(
    app: &AppHandle,
    action: &str,
    args: &Value,
    target: &str,
    account: &str,
) -> Result<Value, Error> {
    let a = app.clone();
    // A sleeping tab, or an account never opened, comes to life first.
    super::ensure_tab(app, target).map_err(Error::NotFound)?;
    // A chat tab: the user's conversation, which the bridge never moves off.
    let chat = !super::pages::is_page_id(target);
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
        "wait" => {
            let id = target.to_string();
            let timeout = Duration::from_millis(
                args.get("timeout_ms").and_then(Value::as_u64).unwrap_or(10_000).clamp(100, 30_000),
            );
            let probe = json!({
                "op": "probe",
                "selector": opt_str(args, "selector"),
                "text_match": opt_str(args, "text"),
            });
            let started = std::time::Instant::now();
            loop {
                // A page mid-navigation may not answer; keep polling.
                let last = page(app, &id, probe.clone());
                if let Ok(v) = &last {
                    if v["ready"].as_bool() == Some(true) && v["found"].as_bool() != Some(false) {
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
                std::thread::sleep(Duration::from_millis(300));
            }
        }
        "read_tab" => {
            let id = target.to_string();
            let max = args
                .get("max_chars")
                .and_then(Value::as_u64)
                .unwrap_or(20_000)
                .clamp(1, 200_000);
            let links = args.get("links").and_then(Value::as_bool).unwrap_or(false);
            page(app, &id, json!({"op": "read", "max_chars": max, "links": links}))
        }
        "click" => {
            let id = target.to_string();
            let selector = opt_str(args, "selector");
            let text = opt_str(args, "text");
            if selector.is_none() && text.is_none() {
                return Err(Error::Bad("give \"selector\" or \"text\"".into()));
            }
            let v = page(
                app,
                &id,
                json!({"op": "click", "selector": selector, "text_match": text, "keep_page": chat}),
            )?;
            // In the chat, a link that would leave the page is not clicked;
            // it opens in a new tab below instead.
            if let Some(href) = v.get("open_url").and_then(Value::as_str) {
                let url = super::pages::web_url(href)?;
                return open_below(app, account, url);
            }
            Ok(v)
        }
        "type" => {
            let id = target.to_string();
            let text = str_arg(args, "text")?;
            let v = page(
                app,
                &id,
                json!({
                    "op": "type",
                    "selector": opt_str(args, "selector"),
                    "text": text,
                    "append": args.get("append").and_then(Value::as_bool).unwrap_or(false),
                    "submit": args.get("submit").and_then(Value::as_bool).unwrap_or(false),
                }),
            )?;
            Ok(v)
        }
        "scroll" => {
            let id = target.to_string();
            let pixels = args.get("pixels").and_then(Value::as_i64);
            let direction = opt_str(args, "direction").unwrap_or("down");
            if !matches!(direction, "up" | "down" | "top" | "bottom") {
                return Err(Error::Bad("direction must be up, down, top or bottom".into()));
            }
            let pixels = pixels.map(|p| if direction == "up" { -p.saturating_abs() } else { p });
            let to = matches!(direction, "top" | "bottom").then_some(direction);
            let v = page(
                app,
                &id,
                json!({"op": "scroll", "pixels": pixels, "up": direction == "up", "to": to}),
            )?;
            Ok(v)
        }
        "screenshot" => {
            let id = target.to_string();
            super::ensure_tab(app, &id).map_err(Error::NotFound)?;
            let wv = super::webview_for(app, &id).map_err(Error::NotFound)?;
            let png = snapshot(&wv)?;
            Ok(json!({"format": "png", "bytes": png.len(), "base64": base64(&png)}))
        }
        _ => Err(Error::NotFound(format!("unknown endpoint /{action}"))),
    }
}
