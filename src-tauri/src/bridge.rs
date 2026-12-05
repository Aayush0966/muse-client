// Opt-in, authenticated localhost bridge for Muse webview actions (BRIDGE.md).
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::OnceLock;
use std::sync::mpsc;
use std::time::Duration;

use serde_json::{Value, json};
use tauri::{AppHandle, Manager};

pub(crate) const PORT: u16 = 8899;
const MAX_HEADER_BYTES: usize = 16 * 1024;
const MAX_BODY_BYTES: usize = 4 * 1024 * 1024;
const EVAL_TIMEOUT: Duration = Duration::from_secs(5);
const PAGE_JS: &str = include_str!("bridge.js");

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
                if let Ok(stream) = stream {
                    let _ = serve(&app, stream, &token, port);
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
    if !ctype.to_ascii_lowercase().starts_with("application/json") {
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
/// otherwise the active account.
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

/// Run the bundled bridge.js helper in a webview with `data` as its argument
/// and return the object it produces. Only fixed operations exist; no
/// caller-supplied script is ever evaluated.
fn page(app: &AppHandle, id: &str, data: Value) -> Result<Value, Error> {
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
const TAB_ACTIONS: &[&str] = &[
    "navigate", "back", "forward", "reload", "read_tab", "click", "type", "scroll",
];

fn dispatch(app: &AppHandle, action: &str, args: &Value) -> Result<Value, Error> {
    if TAB_ACTIONS.contains(&action) {
        // Resolve the tab once and act on exactly that id, so the takeover
        // check cannot pass for one tab while the action lands on another.
        let id = target_account(app, args)?;
        super::tabs::begin_action(app, &id).map_err(|e| match e {
            super::tabs::TAKEOVER_ERROR => Error::Takeover,
            other => Error::Bad(other.into()),
        })?;
        let result = act_on_tab(app, action, args, &id);
        if result.is_ok() {
            super::tabs::finish_action(app, &id);
        }
        return result;
    }
    match action {
        "get_active_tab" => {
            let id = active_id(app).ok_or_else(|| Error::NotFound("no active account".into()))?;
            let wv = super::webview_for(app, &id).map_err(Error::NotFound)?;
            let url = wv.url().map(|u| u.to_string()).unwrap_or_default();
            let title = page(app, &id, json!({"op": "info"}))
                .ok()
                .and_then(|v| v["title"].as_str().map(String::from));
            Ok(json!({
                "account_id": id,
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
        _ => Err(Error::NotFound(format!("unknown endpoint /{action}"))),
    }
}

fn act_on_tab(app: &AppHandle, action: &str, args: &Value, target: &str) -> Result<Value, Error> {
    let a = app.clone();
    match action {
        "navigate" => {
            let id = target.to_string();
            let url = str_arg(args, "url")?.to_string();
            let destination = if url.contains("://") { url.trim().to_string() } else {
                format!("https://{}", url.trim())
            };
            let parsed = url::Url::parse(&destination).map_err(|_| Error::Bad("invalid URL".into()))?;
            if !matches!(parsed.scheme(), "http" | "https") || parsed.host().is_none()
                || !parsed.username().is_empty() || parsed.password().is_some()
            {
                return Err(Error::Bad("navigate accepts HTTP or HTTPS websites only".into()));
            }
            block(super::browser_navigate(a, id.clone(), parsed.to_string()))?;
            Ok(json!({"account_id": id, "navigation_requested": true}))
        }
        "back" | "forward" | "reload" => {
            let id = target.to_string();
            match action {
                "back" => block(super::browser_back(a, id.clone()))?,
                "forward" => block(super::browser_forward(a, id.clone()))?,
                _ => block(super::browser_reload(a, id.clone()))?,
            }
            Ok(json!({"account_id": id}))
        }
        "read_tab" => {
            let id = target.to_string();
            let max = args
                .get("max_chars")
                .and_then(Value::as_u64)
                .unwrap_or(20_000)
                .clamp(1, 200_000);
            let mut v = page(app, &id, json!({"op": "read", "max_chars": max}))?;
            v["account_id"] = json!(id);
            Ok(v)
        }
        "click" => {
            let id = target.to_string();
            let selector = opt_str(args, "selector");
            let text = opt_str(args, "text");
            if selector.is_none() && text.is_none() {
                return Err(Error::Bad("give \"selector\" or \"text\"".into()));
            }
            let mut v = page(
                app,
                &id,
                json!({"op": "click", "selector": selector, "text_match": text}),
            )?;
            v["account_id"] = json!(id);
            Ok(v)
        }
        "type" => {
            let id = target.to_string();
            let text = str_arg(args, "text")?;
            let mut v = page(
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
            v["account_id"] = json!(id);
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
            let mut v = page(
                app,
                &id,
                json!({"op": "scroll", "pixels": pixels, "up": direction == "up", "to": to}),
            )?;
            v["account_id"] = json!(id);
            Ok(v)
        }
        _ => Err(Error::NotFound(format!("unknown endpoint /{action}"))),
    }
}
