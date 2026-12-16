// Opt-in, authenticated localhost bridge for Muse webview actions (BRIDGE.md).
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use serde_json::{Value, json};
use tauri::{AppHandle, Manager};

use super::approvals::ApprovalMode;

pub(crate) const PORT: u16 = 8899;
const MAX_HEADER_BYTES: usize = 16 * 1024;
const MAX_BODY_BYTES: usize = 4 * 1024 * 1024;
const EVAL_TIMEOUT: Duration = Duration::from_secs(5);
const PAGE_JS: &str = include_str!("bridge.js");
/// Requests served at once (each on its own thread), so a long /wait no
/// longer holds up the other agent.
const MAX_CONNECTIONS: usize = 32;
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
            crate::debug::error(&format!("Muse bridge: could not listen on {addr}: {e} (bridge disabled)"));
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
            crate::debug::error(&format!("Muse bridge: could not start thread: {e}"));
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

fn read_chunked_body<R: BufRead>(reader: &mut R) -> Result<Vec<u8>, (u16, String)> {
    let bad = |m: &str| (400, m.to_string());
    let mut out = Vec::new();
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader
            .by_ref()
            .take(128)
            .read_line(&mut line)
            .map_err(|e| bad(&format!("read error: {e}")))?;
        if n == 0 || !line.ends_with('\n') {
            return Err(bad("incomplete chunk header"));
        }
        let hex = line.trim().split(';').next().unwrap_or("").trim();
        let size = usize::from_str_radix(hex, 16).map_err(|_| bad("bad chunk size"))?;
        if size == 0 {
            loop {
                line.clear();
                let n = reader
                    .by_ref()
                    .take(1024)
                    .read_line(&mut line)
                    .map_err(|e| bad(&format!("read error: {e}")))?;
                if n == 0 || line == "\n" || line == "\r\n" {
                    break;
                }
            }
            return Ok(out);
        }
        if out.len().saturating_add(size) > MAX_BODY_BYTES {
            return Err((413, "body too large".into()));
        }
        let start = out.len();
        out.resize(start + size, 0);
        reader
            .read_exact(&mut out[start..])
            .map_err(|e| bad(&format!("short chunk body: {e}")))?;
        let mut crlf = [0u8; 2];
        reader
            .read_exact(&mut crlf)
            .map_err(|e| bad(&format!("bad chunk terminator: {e}")))?;
        if &crlf != b"\r\n" {
            return Err(bad("missing CRLF after chunk"));
        }
    }
}

fn read_request(stream: &mut TcpStream) -> Result<Request, (u16, String)> {
    let bad = |m: &str| (400, m.to_string());
    let mut reader = BufReader::new(&*stream);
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

    if headers
        .iter()
        .any(|(k, v)| k == "expect" && v.eq_ignore_ascii_case("100-continue"))
    {
        let mut out: &TcpStream = *reader.get_ref();
        let _ = out.write_all(b"HTTP/1.1 100 Continue\r\n\r\n");
        let _ = out.flush();
    }

    let is_chunked = headers
        .iter()
        .any(|(k, v)| k == "transfer-encoding" && v.to_ascii_lowercase().contains("chunked"));
    let body = if is_chunked {
        read_chunked_body(&mut reader)?
    } else {
        let len: usize = headers
            .iter()
            .find(|(k, _)| k == "content-length")
            .map(|(_, v)| v.parse().map_err(|_| bad("bad Content-Length")))
            .transpose()?
            .unwrap_or(0);
        if len > MAX_BODY_BYTES {
            return Err((413, "body too large".into()));
        }
        let mut body = vec![0; len];
        reader
            .read_exact(&mut body)
            .map_err(|e| bad(&format!("short body: {e}")))?;
        body
    };

    Ok(Request { method, path, headers, body })
}

fn allowed_host(host: &str, port: u16) -> bool {
    let ok_default = [
        format!("127.0.0.1:{port}"),
        format!("localhost:{port}"),
        "127.0.0.1".to_string(),
        "localhost".to_string(),
        format!("[::1]:{port}"),
        "[::1]".to_string(),
    ];
    if ok_default.iter().any(|h| h.eq_ignore_ascii_case(host)) {
        return true;
    }
    if let Ok(extra) = std::env::var("MUSE_CLIENT_BRIDGE_HOSTS") {
        if extra
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .any(|h| h.eq_ignore_ascii_case(host))
        {
            return true;
        }
    }
    false
}

/// Refuse requests that a web page (rather than curl/tunnels) could send.
fn reject_browser(req: &Request, port: u16) -> Result<(), String> {
    if req.header("origin").is_some()
        || req.headers.iter().any(|(k, _)| k.starts_with("sec-fetch-"))
    {
        return Err("browser requests are not allowed".into());
    }
    let host = req.header("host").unwrap_or("");
    if !allowed_host(host, port) {
        return Err(format!("Host must be 127.0.0.1:{port}"));
    }
    let ctype = req.header("content-type").unwrap_or("");
    let stream = req.method == "GET" && req.path == "/events";
    let empty_body = req.body.iter().all(u8::is_ascii_whitespace);
    if !stream && !empty_body && !ctype.to_ascii_lowercase().starts_with("application/json") {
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
    stream.flush()?;
    let _ = stream.shutdown(std::net::Shutdown::Write);
    Ok(())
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
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    stream.set_write_timeout(Some(Duration::from_secs(35)))?;
    let fail = |code: u16, msg: String| (code, json!({"ok": false, "error": msg}));
    let mut path = String::new();

    let (code, body) = match read_request(&mut stream) {
        Err((code, msg)) => fail(code, msg),
        Ok(req) => {
            path = req.path.chars().take(80).collect();
            if let Err(msg) = reject_browser(&req, port) {
                fail(403, msg)
            } else if !req.header("authorization")
                .and_then(|value| value.strip_prefix("Bearer "))
                .is_some_and(|value| token_matches(value, token))
            {
                fail(403, "bridge authentication required".into())
            } else if let Some(msg) = ssh_refusal(app, None) {
                fail(403, msg)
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
                    Ok(args) if let Some(msg) = ssh_refusal(app, Some(&args)) => fail(403, msg),
                    Ok(args) => match dispatch(app, req.path.trim_start_matches('/'), &args, ApprovalMode::Ask) {
                        Ok(result) => (200, json!({"ok": true, "result": result})),
                        Err(Error::NotFound(m)) => fail(404, m),
                        Err(Error::Bad(m)) => fail(400, m),
                        Err(Error::Forbidden(m)) => fail(403, m),
                        Err(Error::Takeover) => fail(409, super::tabs::TAKEOVER_ERROR.into()),
                        Err(Error::Conflict(m)) => fail(409, m),
                    },
                }
            }
        }
    };
    if code != 200 {
        crate::debug::error(&format!("Muse bridge: {path} {code}: {}", body["error"].as_str().unwrap_or_default()));
    } else {
        crate::debug::action(&format!("bridge {path}"));
    }
    respond(&mut stream, code, &body)
}

pub(crate) const SSH_OFF: &str = "SSH access is off in the Muse app. The user can turn it on in Settings (SSH access) or by typing /ssh on in a Work chat.";

/// Why the bridge refuses SSH-driven requests, if it does. SSH access is the
/// user's switch (off by default) and works only for an account whose open
/// chat is in Work mode: the account named by account_id or tab_id, else the
/// calling agent's account (tab actions default to it, never to whichever
/// account happens to be active), else the active one.
fn ssh_refusal(app: &AppHandle, args: Option<&Value>) -> Option<String> {
    if !super::agents::settings(app).ssh_access {
        return Some(SSH_OFF.into());
    }
    let args = args?;
    let account = opt_str(args, "account_id")
        .map(super::sanitize_id)
        .or_else(|| {
            let tab = super::sanitize_id(opt_str(args, "tab_id")?);
            if super::pages::is_page_id(&tab) { super::pages::account_of(app, &tab) } else { Some(tab) }
        })
        .or_else(|| {
            let agent = super::sanitize_id(opt_str(args, "agent")?);
            known_ids(app).contains(&agent).then_some(agent)
        })
        .or_else(|| active_id(app))?;
    (!super::gateway::service::work_mode_now(app, &account)).then(|| {
        format!(
            "SSH access works in Work mode only: the open chat of {} is in Chat mode. The user can switch it to Work in the app.",
            super::account_label(app, &account)
        )
    })
}

// ------------------------------------------------------------ actions ----

enum Error {
    NotFound(String),
    Bad(String),
    /// The caller may not act in that account (cross-account isolation).
    Forbidden(String),
    /// The user has taken the tab over in the sidebar (tabs.rs).
    Takeover,
    /// Another agent claimed the tab, or a similar clash.
    Conflict(String),
}

impl Error {
    fn message(self) -> String {
        match self {
            Error::NotFound(m) | Error::Bad(m) | Error::Forbidden(m) | Error::Conflict(m) => m,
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
/// otherwise the calling agent's own account — never the active account,
/// which may be the other Muse's. `check_caller` has already refused an
/// `account_id` naming another account for tab actions.
fn target_account(app: &AppHandle, args: &Value, agent: &str) -> Result<String, Error> {
    match opt_str(args, "account_id") {
        Some(id) => {
            let id = super::sanitize_id(id);
            if known_ids(app).contains(&id) {
                Ok(id)
            } else {
                Err(Error::NotFound(format!("account {id} has no webview")))
            }
        }
        None => Ok(agent.to_string()),
    }
}

/// The tab to act on, and its account: `tab_id` if given; otherwise the
/// tab of the target account that the bridge used most recently (so after
/// /navigate opens a page tab, later calls act in it), else its chat.
fn target_tab(app: &AppHandle, args: &Value, agent: &str) -> Result<(String, String), Error> {
    if let Some(tab) = opt_str(args, "tab_id") {
        let tab = super::sanitize_id(tab);
        let account = super::pages::account_of(app, &tab)
            .ok_or_else(|| Error::NotFound(format!("no tab {tab}")))?;
        if opt_str(args, "account_id").is_some_and(|a| super::sanitize_id(a) != account) {
            return Err(Error::Bad(format!("tab {tab} belongs to account {account}")));
        }
        return Ok((tab, account));
    }
    let account = target_account(app, args, agent)?;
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
/// claims and plugin toggles apply to it. Required (and checked against the
/// known accounts) for tab actions; see `check_caller`.
fn agent_of(args: &Value) -> Option<String> {
    opt_str(args, "agent").map(super::sanitize_id)
}

/// Actions that are cross-account by design: handing work to the other
/// Muse, calling it to a tab, claiming a tab, listing accounts, and the
/// shared notes. `agent` stays optional for these, as before.
const CROSS_ACCOUNT_ACTIONS: &[&str] = &[
    "accounts",
    "handoff",
    "call_muse",
    "claim",
    "release_claim",
    "notes",
    "note_get",
    "note_set",
    "note_append",
    "note_delete",
];

/// Actions that touch no tab and reveal no tab state. (`run_plugin` steps
/// are bridge calls of their own and go through `check_caller` one by one.)
const NON_TAB_ACTIONS: &[&str] = &["plugins", "run_plugin", "ask", "skills", "skill"];

/// Everything else is tab-scoped — navigate/open_tab, the TAB_ACTIONS,
/// close_tab, attention, list_tabs, get_active_tab, set_visible_accounts,
/// inbox, and any action added later (fail closed) — and may only act in
/// the calling agent's own account.
fn is_tab_scoped(action: &str) -> bool {
    !CROSS_ACCOUNT_ACTIONS.contains(&action) && !NON_TAB_ACTIONS.contains(&action)
}

/// Cross-account tab isolation, as a pure check. The bridge token is shared
/// by both Muses, so `agent` is self-asserted; what this enforces is that a
/// caller must name a known account and then stays inside it: the default
/// target is that account (never the active one), and an explicit target in
/// the other account is refused. `target` is the account the request names
/// (`account_id`, or `tab_id`'s account), if any; a target that is no known
/// account passes here and gets its usual 404 downstream. Returns the
/// validated caller for tab-scoped actions, `None` for the cross-account
/// and non-tab actions where `agent` is optional (an unknown one counts as
/// none, as before).
fn check_caller(
    action: &str,
    agent: Option<&str>,
    known: &[String],
    target: Option<&str>,
) -> Result<Option<String>, String> {
    if !is_tab_scoped(action) {
        return Ok(agent
            .filter(|a| known.iter().any(|k| k == a))
            .map(String::from));
    }
    let Some(agent) = agent else {
        return Err(format!(
            "give \"agent\": your account id (see /accounts); /{action} only works in your own account's tabs"
        ));
    };
    if !known.iter().any(|k| k == agent) {
        return Err(format!(
            "unknown agent {agent}: give \"agent\": your account id (see /accounts)"
        ));
    }
    if let Some(target) = target {
        if target != agent && known.iter().any(|k| k == target) {
            return Err(format!(
                "account {target} belongs to the other Muse; /{action} only works in your own account's tabs (use /handoff or /call_muse to involve them)"
            ));
        }
    }
    Ok(Some(agent.to_string()))
}

/// The account a request explicitly names: `account_id`, else `tab_id`'s
/// account. `None` means "my own account" (the caller), never the active one.
fn explicit_target(app: &AppHandle, args: &Value) -> Option<String> {
    if let Some(id) = opt_str(args, "account_id") {
        return Some(super::sanitize_id(id));
    }
    let tab = super::sanitize_id(opt_str(args, "tab_id")?);
    super::pages::account_of(app, &tab)
}

/// /navigate and /open_tab: open `url` in a NEW page tab of the target
/// account (`tab_id` only names the account), unless `/navigate` sets
/// `"in_place": true` on an existing **page** tab (the chat tab is never navigated).
fn open_new_tab(app: &AppHandle, action: &str, args: &Value, agent: &str) -> Result<Value, Error> {
    let url = super::pages::web_url(str_arg(args, "url")?)?;
    if action == "navigate" && args.get("in_place").and_then(Value::as_bool) == Some(true) {
        let (tab, account) = target_tab(app, args, agent)?;
        if !super::pages::is_page_id(&tab) {
            return Err(Error::Bad(
                "the chat tab is never navigated by Muse; use a page tab".into(),
            ));
        }
        let _action = super::tabs::begin_action(app, &tab, Some(agent), "Navigating").map_err(takeover_error)?;
        super::ensure_tab(app, &tab).map_err(Error::NotFound)?;
        let prev_url = super::webview_for(app, &tab)
            .ok()
            .and_then(|wv| wv.url().ok())
            .map(|u| u.to_string());
        block(super::browser_navigate(app.clone(), tab.clone(), url.to_string()))?;
        let mut out = json!({
            "tab_id": tab,
            "account_id": account,
            "url": url.to_string(),
            "in_place": true,
        });
        if wants_wait(args) {
            let not_url = prev_url.filter(|u| u != url.as_str());
            out["waited"] = wait_tab(app, &tab, args, not_url.as_deref())?;
        }
        return Ok(out);
    }
    let account = match opt_str(args, "tab_id") {
        Some(_) => target_tab(app, args, agent)?.1,
        None => target_account(app, args, agent)?,
    };
    open_below(app, &account, url, Some(agent.to_string()), args)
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
/// Agent-opened tabs stay in the background: the user's view only moves when
/// the call explicitly asks to be shown (`"show": true` or `"focus": true`).
/// Attention never moves the view either: it only marks the tab and notifies,
/// so a finished task never yanks the user out of the chat (or out of the
/// input they are typing in). The user opens the tab when ready.
fn open_below(
    app: &AppHandle,
    account: &str,
    url: url::Url,
    agent: Option<String>,
    args: &Value,
) -> Result<Value, Error> {
    super::tabs::may_open(app).map_err(takeover_error)?;
    let below = super::pages::shown_tab(app, account);
    let asked = args.get("show").and_then(Value::as_bool) == Some(true)
        || args.get("focus").and_then(Value::as_bool) == Some(true);
    let show = asked && !super::tabs::in_takeover(app, &below);
    let actor = super::tabs::actor_for(app, account, agent.as_deref());
    let tab = super::pages::open(app, account, url.clone(), Some(&actor), show, Some(&below))?;
    let _action = super::tabs::begin_action(app, &tab, agent.as_deref(), "Opening page").map_err(takeover_error)?;
    let mut out = json!({
        "tab_id": tab,
        "account_id": account,
        "url": url.to_string(),
        "opened": true,
        "below_tab_id": below,
        "shown": show,
    });
    if wants_wait(args) {
        out["waited"] = wait_tab(app, &tab, args, None)?;
    }
    Ok(out)
}

fn summon_muse(
    app: &AppHandle,
    tab: &str,
    agent: &str,
    message: Option<String>,
    deliver_chat: bool,
) -> Result<Value, Error> {
    if !known_ids(app).contains(&agent.to_string()) {
        return Err(Error::NotFound(format!("account {agent} does not exist")));
    }
    super::pages::account_of(app, tab).ok_or_else(|| Error::NotFound(format!("no tab {tab}")))?;
    super::ensure_tab(app, tab).map_err(Error::NotFound)?;
    super::tabs::summon(app, tab, agent);

    let url = super::webview_for(app, tab)
        .ok()
        .and_then(|wv| wv.url().ok())
        .map(|u| u.to_string())
        .unwrap_or_default();
    let title = page(app, tab, json!({"op": "info"}))
        .ok()
        .and_then(|v| v["title"].as_str().map(String::from))
        .unwrap_or_default();

    let note = message
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);
    let label = if title.is_empty() {
        if url.is_empty() { tab.to_string() } else { url.clone() }
    } else if url.is_empty() {
        title.clone()
    } else {
        format!("{title}: {url}")
    };
    let prompt = match &note {
        Some(m) => format!("[Called to tab {tab} ({label})] {m}"),
        None => format!("[Called to tab {tab} ({label})] Please look at this tab and help here."),
    };
    let item = super::agents::handoff(app, None, agent, &prompt)?;
    publish(
        "tab_called",
        json!({
            "tab_id": tab,
            "account_id": agent,
            "url": url,
            "title": title,
            "message": note,
        }),
    );

    let mut delivered_to_chat = false;
    let mut chat_error: Option<String> = None;
    if deliver_chat && !super::tabs::in_takeover(app, agent) {
        match page(app, agent, json!({"op": "compose", "text": prompt, "submit": true})) {
            Ok(_) => delivered_to_chat = true,
            Err(Error::Bad(e)) | Err(Error::NotFound(e)) | Err(Error::Forbidden(e)) | Err(Error::Conflict(e)) => {
                chat_error = Some(e);
            }
            Err(Error::Takeover) => {}
        }
    }

    Ok(json!({
        "tab_id": tab,
        "account_id": agent,
        "handoff_id": item.id,
        "delivered_to_chat": delivered_to_chat,
        "chat_error": chat_error,
    }))
}

#[tauri::command]
pub(crate) async fn call_muse_to_tab(
    app: AppHandle,
    tab_id: String,
    account_id: String,
    message: Option<String>,
) -> Result<Value, String> {
    let tab = super::sanitize_id(&tab_id);
    let account = super::sanitize_id(&account_id);
    tauri::async_runtime::spawn_blocking(move || summon_muse(&app, &tab, &account, message, true))
        .await
        .map_err(|e| e.to_string())?
        .map_err(Error::message)
}

/// Type `text` into an account's Muse chat, and send it if `submit`.
#[tauri::command]
pub(crate) async fn send_to_chat(
    app: AppHandle,
    account_id: String,
    text: String,
    submit: bool,
) -> Result<(), String> {
    let account = super::sanitize_id(&account_id);
    tauri::async_runtime::spawn_blocking(move || {
        page(&app, &account, json!({"op": "compose", "text": text, "submit": submit}))
            .map(|_| ())
            .map_err(Error::message)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Run the bundled bridge.js helper in a webview with `data` as its argument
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

/// What a request written in the chat (gateway/apptools.rs) may call.
const APP_ACTIONS: &[&str] = &[
    "open_tab", "read_tab", "inspect", "click", "type", "select", "press_key", "scroll", "wait", "screenshot", "back",
    "forward", "reload", "close_tab", "list_tabs", "attention", "ask", "notes", "note_get", "note_set", "note_append", "handoff",
    "accounts",
];

pub(crate) fn is_app_action(action: &str) -> bool {
    APP_ACTIONS.contains(&action)
}

/// The page tab of `account` that was last worked in.
fn last_page(app: &AppHandle, account: &str) -> Option<String> {
    let pages: Vec<String> = super::pages::all(app).into_iter().filter(|p| p.account == account).map(|p| p.id).collect();
    super::tabs::last_used(app, &pages).or_else(|| pages.last().cloned())
}

/// A request Muse wrote in its chat. It gets the checks of a bridge call, and
/// can only act for its own account and in page tabs, never in a chat (where
/// it could type and send as the user).
pub(crate) fn app_call(app: &AppHandle, account: &str, action: &str, mut args: Value, mode: ApprovalMode) -> Result<Value, String> {
    if !is_app_action(action) {
        return Err(format!("there is no tool named {action}"));
    }
    if !args.is_object() {
        args = json!({});
    }
    args["account_id"] = json!(account);
    args["agent"] = json!(account);
    args["pages_only"] = json!(true);
    let on_a_tab = TAB_ACTIONS.contains(&action) || matches!(action, "attention" | "close_tab");
    if on_a_tab {
        let tab = match opt_str(&args, "tab_id") {
            Some(tab) => super::sanitize_id(tab),
            None => last_page(app, account).ok_or("open a page first")?,
        };
        if !super::pages::is_page_id(&tab) || super::pages::account_of(app, &tab).as_deref() != Some(account) {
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
    let mut result = dispatch(app, action, &args, mode).map_err(Error::message)?;
    if action == "list_tabs" {
        if let Some(tabs) = result["tabs"].as_array_mut() {
            tabs.retain(|t| t["account_id"] == account && t["kind"] == "page");
        }
    }
    // A page just opened is more use once it has loaded.
    if action == "open_tab" {
        if let Some(tab) = result["tab_id"].as_str().map(String::from) {
            if let Ok(page) = wait_tab(app, &tab, &json!({"timeout_ms": 12000}), None) {
                result["title"] = page["title"].clone();
            }
        }
    }
    Ok(result)
}

/// A saved tool asked for in the chat, under the account's permissions.
pub(crate) fn app_plugin(
    app: &AppHandle,
    account: &str,
    name: &str,
    params: serde_json::Map<String, Value>,
    mode: ApprovalMode,
) -> Result<Value, String> {
    let mut args = json!({"name": name, "params": params, "agent": account, "pages_only": true});
    if let Some(tab) = last_page(app, account) {
        args["tab_id"] = json!(tab);
    }
    dispatch(app, "run_plugin", &args, mode).map_err(Error::message)
}

fn dispatch(app: &AppHandle, action: &str, args: &Value, mode: ApprovalMode) -> Result<Value, Error> {
    // Cross-account tab isolation: a tab action must name a known agent and
    // stays in that account (see check_caller). In-chat and relay calls
    // arrive with agent already pinned to their own account (app_call).
    let known = known_ids(app);
    let caller = check_caller(
        action,
        agent_of(args).as_deref(),
        &known,
        explicit_target(app, args).as_deref(),
    )
    .map_err(Error::Forbidden)?;
    // Tab-scoped actions always have a validated caller; the rest may not.
    let own = caller.as_deref().unwrap_or_default();
    // Safeguard: opening a website never replaces the Muse chat.
    // /navigate (without in_place) and /open_tab create a new tab below the one on screen.
    if action == "open_tab" || action == "navigate" {
        return open_new_tab(app, action, args, own);
    }
    if TAB_ACTIONS.contains(&action) {
        // Resolve the tab once and act on exactly that id, so the takeover
        // check cannot pass for one tab while the action lands on another.
        let (tab, account) = target_tab(app, args, own)?;
        if args["pages_only"] == true && !super::pages::is_page_id(&tab) {
            return Err(Error::Bad("open a page first".into()));
        }
        let work = super::tabs::begin_action(app, &tab, Some(own), action_label(action))
            .map_err(takeover_error)?;
        let result = act_on_tab(app, action, args, &tab, &account, &work.actor);
        return result.map(|mut v| {
            v["tab_id"] = json!(tab);
            v["account_id"] = json!(account);
            v
        });
    }
    match action {
        "list_tabs" => {
            // Only the caller's own tabs; the other Muse's stay invisible.
            let mut tabs = json!(block(super::tabs::get_tabs_status(app.clone()))?);
            if let Some(tabs) = tabs.as_array_mut() {
                tabs.retain(|t| t["account_id"] == own);
            }
            Ok(json!({"tabs": tabs}))
        }
        "close_tab" => {
            let tab = match opt_str(args, "tab_id") {
                Some(t) => super::sanitize_id(t),
                None => target_tab(app, args, own)?.0,
            };
            if let Some(account) = super::pages::account_of(app, &tab) {
                if account != own {
                    return Err(Error::Forbidden(format!(
                        "tab {tab} belongs to the other Muse; /close_tab only works in your own account's tabs"
                    )));
                }
            }
            if super::tabs::in_takeover(app, &tab) {
                return Err(Error::Takeover);
            }
            super::pages::close(app, &tab).map_err(Error::Bad)?;
            Ok(json!({"tab_id": tab, "closed": true}))
        }
        "call_muse" => {
            // Cross-account by design (allowlisted in check_caller): any tab
            // may be named, and the Muse called need not be the caller. With
            // no tab or account named, the called Muse's own tab is the
            // target — never whichever account is active.
            let agent = agent_of(args).or_else(|| opt_str(args, "to_account_id").map(super::sanitize_id));
            let named = opt_str(args, "tab_id").is_some() || opt_str(args, "account_id").is_some();
            let known_agent = agent.clone().filter(|a| known.contains(a));
            if !named && known_agent.is_none() {
                return Err(Error::Bad(
                    "give \"tab_id\", \"account_id\" or \"agent\": the Muse to call".into(),
                ));
            }
            let (tab, tab_account) = target_tab(app, args, known_agent.as_deref().unwrap_or_default())?;
            let agent = agent.unwrap_or(tab_account);
            if !known.contains(&agent) {
                return Err(Error::NotFound(format!("account {agent} does not exist")));
            }
            let message = opt_str(args, "message").map(String::from);
            let deliver = args.get("deliver").and_then(Value::as_bool).unwrap_or(true);
            summon_muse(app, &tab, &agent, message, deliver)
        }
        "attention" => {
            let message: String = str_arg(args, "message")?.chars().take(300).collect();
            let (tab, account) = target_tab(app, args, own)?;
            super::tabs::request_attention(app, &tab, message.clone());
            // Never switch the pane here. The tab gets a badge and a
            // desktop notification; the user opens it when ready.
            // Switching used to yank the user out of the chat (and out of
            // the input they were typing in) whenever a task finished.
            // Desktop notification, best effort.
            super::notify::tab(app, "Muse needs you", &message, &tab);
            Ok(json!({"tab_id": tab, "account_id": account}))
        }
        "get_active_tab" => {
            // Scoped to the caller: the other Muse's chat url/title and
            // takeover tabs are not the caller's to see, whichever account
            // the sidebar has active.
            let id = own.to_string();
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
                "takeover_ids": super::tabs::takeover_ids(app)
                    .into_iter()
                    .filter(|t| super::pages::account_of(app, t).as_deref() == Some(own))
                    .collect::<Vec<_>>(),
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
            // A caller may arrange its own view (split with the other Muse
            // included), but may not hide itself and show only the other.
            if !ids.iter().any(|id| id == own) {
                return Err(Error::Forbidden(
                    "your own account must stay visible; /set_visible_accounts cannot show only the other Muse".into(),
                ));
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
        _ => agent_action(app, action, args, mode),
    }
}

/// Endpoints for two agents working side by side (agents.rs).
fn agent_action(app: &AppHandle, action: &str, args: &Value, mode: ApprovalMode) -> Result<Value, Error> {
    // An id that is no account counts as no id, so it can't dodge a choice.
    let agent = agent_of(args).filter(|a| known_ids(app).contains(a));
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
            // Own messages only: check_caller already required a known agent
            // and refused another account's id; keep the same rule here.
            let account = agent.clone().ok_or_else(|| {
                Error::Forbidden("give \"agent\": your account id; /inbox only reads your own messages".into())
            })?;
            if let Some(id) = opt_str(args, "account_id") {
                if super::sanitize_id(id) != account {
                    return Err(Error::Forbidden(
                        "that inbox belongs to the other Muse; /inbox only reads your own messages".into(),
                    ));
                }
            }
            let take = args.get("take").and_then(Value::as_bool).unwrap_or(false);
            Ok(json!({"account_id": account, "messages": super::agents::inbox(app, &account, take)?}))
        }
        "notes" => Ok(json!({"notes": super::agents::notes(app)?})),
        "note_get" => {
            let key = str_arg(args, "key")?;
            let (key, note) = super::agents::note_get(app, key)?
                .ok_or_else(|| Error::NotFound(format!("no note {key}")))?;
            // Pull-based: one markdown section instead of the whole note.
            match opt_str(args, "section") {
                Some(section) => {
                    let value = super::agents::note_section(&note.value, section)
                        .ok_or_else(|| Error::NotFound(format!("no section {section} in note {key}")))?;
                    Ok(json!({"key": key, "section": section, "value": value, "by": note.by, "at": note.at}))
                }
                None => Ok(json!({"key": key, "value": note.value, "by": note.by, "at": note.at})),
            }
        }
        "note_set" => {
            let key = str_arg(args, "key")?;
            let if_at = args.get("if_at").and_then(Value::as_u64);
            let key = super::agents::note_set(app, key, str_arg(args, "value")?, agent.as_deref(), if_at)?;
            Ok(json!({"key": key, "saved": true}))
        }
        "note_append" => {
            let key = str_arg(args, "key")?;
            let text = args.get("text").or_else(|| args.get("value")).and_then(Value::as_str)
                .ok_or_else(|| Error::Bad("give \"text\"".into()))?;
            let key = super::agents::note_append(app, key, text, agent.as_deref())?;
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
                    let permission = super::agents::permission(app, agent.as_deref(), p);
                    let mut v = p.describe();
                    v["permission"] = json!(permission);
                    v["enabled"] = json!(permission != super::agents::Permission::Off);
                    v
                })
                .collect();
            Ok(json!({"plugins": plugins, "errors": errors}))
        }
        "run_plugin" => {
            use super::agents::Permission;
            let name = str_arg(args, "name")?;
            let plugin = super::agents::find_plugin(app, name).map_err(Error::NotFound)?;
            let permission = super::agents::permission(app, agent.as_deref(), &plugin);
            if permission == Permission::Off {
                return Err(Error::Bad(format!("plugin {name} is turned off for this account")));
            }
            let params = args.get("params").and_then(Value::as_object).cloned().unwrap_or_default();
            super::agents::check_params(&plugin, &params)?;
            if permission == Permission::Ask {
                let detail = match &plugin.command {
                    Some(spec) => super::agents::command_line(spec, &params)?.join(" "),
                    None => format!("{} {}", plugin.description, Value::Object(params.clone())),
                };
                let title = if plugin.title.is_empty() { name } else { &plugin.title };
                let auto = mode.auto_approves(mode == ApprovalMode::Routine && plugin.is_routine(&params));
                if !super::approvals::ask(app, agent.as_deref(), title, &detail, Some(name), auto)? {
                    return Err(Error::Conflict("the user did not allow it".into()));
                }
            }
            publish("plugin", json!({"name": name, "agent": agent}));
            if let Some(spec) = &plugin.command {
                let output = super::agents::run_command_plugin(spec, &params)?;
                return Ok(json!({"name": name, "output": output}));
            }
            let pinned = agent.as_deref().filter(|_| args["pages_only"] == true);
            run_steps(app, &plugin, &params, agent.as_deref(), opt_str(args, "tab_id"), pinned)
        }
        "ask" => {
            let message: String = str_arg(args, "message")?.chars().take(600).collect();
            let title: String = message.chars().take(80).collect();
            let allowed = super::approvals::ask(app, agent.as_deref(), &title, &message, None, mode.auto_approves(false))?;
            Ok(json!({"allowed": allowed}))
        }
        "skills" => {
            let mut skills = super::agents::skills_for(app, agent.as_deref())?;
            // Folder skills are long: an agent loads one with /skill when it
            // needs it.
            for skill in &mut skills {
                if skill["files"].as_array().is_some_and(|f| !f.is_empty()) {
                    skill["content"] = Value::Null;
                }
            }
            Ok(json!({"skills": skills}))
        }
        "skill" => {
            let name = str_arg(args, "name")?;
            if let Some(file) = args.get("file").and_then(Value::as_str) {
                let content = super::agents::skill_extra(app, name, file).map_err(Error::NotFound)?;
                return Ok(json!({"name": name, "file": file, "content": content}));
            }
            let content = super::agents::skill_text(app, name).map_err(Error::NotFound)?;
            Ok(json!({"name": name, "content": content, "files": super::agents::skill_files(app, name)}))
        }
        _ => Err(Error::NotFound(format!("unknown endpoint /{action}"))),
    }
}

/// A browser-steps plugin: each step is a bridge call. The tab a step lands
/// in carries on to the next step unless that step names its own.
fn run_steps(
    app: &AppHandle,
    plugin: &super::agents::Plugin,
    params: &serde_json::Map<String, Value>,
    agent: Option<&str>,
    start_tab: Option<&str>,
    // Every step stays in this account's page tabs.
    pinned: Option<&str>,
) -> Result<Value, Error> {
    let mut results = Vec::new();
    let mut tab: Option<String> = start_tab.map(String::from);
    for (i, step) in plugin.steps.iter().enumerate() {
        // No nesting, and nothing that waits on or speaks for the user.
        if matches!(step.call.as_str(), "run_plugin" | "handoff" | "note_delete" | "ask") {
            return Err(Error::Bad(format!("step {i}: /{} is not allowed in a plugin", step.call)));
        }
        let mut call_args = super::agents::fill(&step.args, params);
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
        // The plugin caller's identity carries into every step; a step may
        // not assert a different (or any) agent of its own.
        match agent {
            Some(a) => call_args["agent"] = json!(a),
            None => {
                if let Some(call_args) = call_args.as_object_mut() {
                    call_args.remove("agent");
                }
            }
        }
        if let Some(account) = pinned {
            call_args["account_id"] = json!(account);
            call_args["pages_only"] = json!(true);
        }
        let result = dispatch(app, &step.call, &call_args, ApprovalMode::Ask).map_err(|e| match e {
            Error::Bad(m) => Error::Bad(format!("step {i} (/{}): {m}", step.call)),
            other => other,
        })?;
        if let Some(t) = result.get("tab_id").and_then(Value::as_str) {
            tab = Some(t.to_string());
        }
        results.push(json!({"call": step.call, "result": result}));
    }
    Ok(json!({"name": plugin.name, "steps": results, "tab_id": tab}))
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
    use std::io::BufReader;

    #[test]
    fn base64_matches_the_standard() {
        assert_eq!(super::base64(b""), "");
        assert_eq!(super::base64(b"f"), "Zg==");
        assert_eq!(super::base64(b"fo"), "Zm8=");
        assert_eq!(super::base64(b"foo"), "Zm9v");
        assert_eq!(super::base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn chunked_body_decodes_cleanly() {
        let raw = b"4\r\nWiki\r\n5\r\npedia\r\n0\r\n\r\n";
        let mut r = BufReader::new(&raw[..]);
        assert_eq!(super::read_chunked_body(&mut r).unwrap(), b"Wikipedia");
    }

    #[test]
    fn host_check_allows_local_hosts() {
        assert!(super::allowed_host("127.0.0.1:8899", 8899));
        assert!(super::allowed_host("localhost:8899", 8899));
        assert!(super::allowed_host("127.0.0.1", 8899));
        assert!(super::allowed_host("localhost", 8899));
        assert!(!super::allowed_host("evil.example", 8899));
    }

    fn known() -> Vec<String> {
        vec!["a".into(), "b".into()]
    }

    /// Every action that opens, reads, drives, closes or reveals a tab.
    const TAB_SCOPED: &[&str] = &[
        "navigate", "open_tab", "back", "forward", "reload", "read_tab", "inspect", "click",
        "type", "select", "press_key", "key", "scroll", "wait", "screenshot", "close_tab",
        "attention", "list_tabs", "get_active_tab", "set_visible_accounts", "inbox",
    ];

    #[test]
    fn tab_actions_refuse_a_missing_or_unknown_agent() {
        for action in TAB_SCOPED {
            assert!(super::check_caller(action, None, &known(), None).is_err(), "{action} with no agent");
            assert!(
                super::check_caller(action, Some("mallory"), &known(), None).is_err(),
                "{action} with an unknown agent"
            );
            // Naming a target does not substitute for naming yourself.
            assert!(
                super::check_caller(action, None, &known(), Some("a")).is_err(),
                "{action} with a target but no agent"
            );
        }
    }

    #[test]
    fn default_target_is_the_agent_never_the_active_account() {
        // No explicit target: the validated caller is the default account
        // dispatch acts on. There is no active-account input to fall back
        // to, and naming the other account (active or not) is refused.
        for action in TAB_SCOPED {
            assert_eq!(
                super::check_caller(action, Some("a"), &known(), None),
                Ok(Some("a".into())),
                "{action} defaults to the caller"
            );
            assert!(
                super::check_caller(action, Some("a"), &known(), Some("b")).is_err(),
                "{action} naming the other account"
            );
        }
    }

    #[test]
    fn other_accounts_tab_is_rejected_own_tab_is_ok() {
        // `target` here is tab_id's account, resolved by explicit_target.
        for action in ["open_tab", "navigate", "read_tab", "click", "type", "screenshot", "close_tab", "attention"] {
            assert!(
                super::check_caller(action, Some("a"), &known(), Some("b")).is_err(),
                "{action} on the other Muse's tab"
            );
            assert_eq!(
                super::check_caller(action, Some("a"), &known(), Some("a")),
                Ok(Some("a".into())),
                "{action} on its own tab"
            );
        }
    }

    #[test]
    fn cross_account_actions_pass_without_an_agent() {
        for action in super::CROSS_ACCOUNT_ACTIONS {
            assert_eq!(super::check_caller(action, None, &known(), None), Ok(None), "{action}");
            // Involving the other account is the point of these.
            assert_eq!(
                super::check_caller(action, Some("a"), &known(), Some("b")),
                Ok(Some("a".into())),
                "{action} aimed at the other Muse"
            );
            // An unknown agent counts as none, as before.
            assert_eq!(super::check_caller(action, Some("mallory"), &known(), None), Ok(None), "{action}");
        }
        for action in super::NON_TAB_ACTIONS {
            assert_eq!(super::check_caller(action, None, &known(), None), Ok(None), "{action}");
        }
    }

    #[test]
    fn unknown_target_account_passes_to_its_404() {
        // A target that is no known account is bad input, not the other
        // Muse: dispatch still answers 404 "has no webview" / "no tab".
        assert_eq!(
            super::check_caller("read_tab", Some("a"), &known(), Some("ghost")),
            Ok(Some("a".into()))
        );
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
    actor: &str,
) -> Result<Value, Error> {
    let a = app.clone();
    // A sleeping tab, or an account never opened, comes to life first.
    super::ensure_tab(app, target).map_err(Error::NotFound)?;
    // A chat tab: the user's conversation, which the bridge never moves off.
    let chat = !super::pages::is_page_id(target);
    let interact = |mut data: Value| {
        if !chat {
            data["muse_cursor"] = json!(super::tabs::muse_name(app, actor));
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
                return open_below(app, account, url, agent_of(args), args);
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
            let png = snapshot(&wv)?;
            Ok(json!({"format": "png", "bytes": png.len(), "base64": base64(&png)}))
        }
        _ => Err(Error::NotFound(format!("unknown endpoint /{action}"))),
    }
}
