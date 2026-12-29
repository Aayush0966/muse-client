// The outbound tool channel (docs/outbound-channel.md): Muse calls the relay
// over HTTPS and the relay passes each call down one WebSocket the app opened
// for that account. This file holds the relay's messages, the tool list, and
// the per-account desk that admits or refuses each call. Tools themselves run
// through apptools::run, like every other path.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter};
use tokio::sync::mpsc;
use wreq::ws::message::Message;

/// The only tools the relay runs. Anything else is `unknown_method`.
pub const METHODS: &[&str] = &[
    "ping", "open", "read_tab", "list_tabs", "close_tab", "click", "type", "inspect", "screenshot", "attention", "ask_muse",
    "read_file", "show_image", "list_dir", "write_file", "edit_file", "run_command", "git_status", "git_diff",
    "desktop_help", "desktop_screenshot", "desktop_windows", "desktop_controls", "desktop_focus", "desktop_click", "desktop_type", "desktop_key",
    "shell_run", "shell_poll", "shell_kill", "shell_list", "ask_cosmo",
    "workflow_list", "workflow_run", "workflow_status", "workflow_stop", "workflow_get", "workflow_save", "workflow_help",
];
/// Tools that touch files or programs, inside the folders the user allowed.
#[cfg(test)]
const COMPUTER: &[&str] = &["read_file", "show_image", "list_dir", "write_file", "edit_file", "run_command", "git_status", "git_diff"];
/// Tools that drive the real desktop: they need Desktop access on.
const DESKTOP: &[&str] = &["desktop_help", "desktop_screenshot", "desktop_windows", "desktop_controls", "desktop_focus", "desktop_click", "desktop_type", "desktop_key"];
/// The full shell (shell.rs): needs the Full shell switch. They run in
/// shell.rs, never in apptools::run, so no other path (chat blocks) can
/// reach them.
const SHELL: &[&str] = &["shell_run", "shell_poll", "shell_kill", "shell_list"];

/// Calls running or waiting per account, and per minute.
pub const MOST_RUNNING: usize = 2;
pub const MOST_WAITING: usize = 16;
pub const MOST_PER_MINUTE: usize = 60;
/// Answered ids remembered, so a repeat is refused.
const REMEMBERED: usize = 256;
/// How long one call may take. The approval prompt alone may wait 120 s.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(130);
/// A larger screenshot is left out, to stay under Cloudflare's 1 MiB
/// WebSocket message limit.
const MOST_IMAGE: usize = 900 * 1024;

/// A message from the relay.
#[derive(Deserialize, Debug, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Incoming {
    Call {
        id: String,
        tool: String,
        #[serde(default)]
        params: Value,
    },
    /// A rotate or revoke went through.
    Ok {
        #[serde(rename = "for")]
        done: String,
    },
}

/// A relay message, or None for anything else (heartbeat, unknown types).
pub fn incoming(text: &str) -> Option<Incoming> {
    serde_json::from_str(text).ok()
}

/// Why a call was not run, as the code sent back to Muse.
#[derive(Debug, Clone, PartialEq)]
pub enum Refusal {
    BadRequest(String),
    UnknownMethod,
    /// A gate said no; the text says which.
    Refused(String),
    Busy,
    Duplicate,
    Timeout,
    /// The tool ran and failed, a user denial included.
    Failed(String),
}

impl Refusal {
    pub fn code(&self) -> &'static str {
        match self {
            Refusal::BadRequest(_) => "bad_request",
            Refusal::UnknownMethod => "unknown_method",
            Refusal::Refused(_) => "refused",
            Refusal::Busy => "busy",
            Refusal::Duplicate => "duplicate",
            Refusal::Timeout => "timeout",
            Refusal::Failed(_) => "failed",
        }
    }

    fn message(&self) -> String {
        match self {
            Refusal::BadRequest(m) | Refusal::Refused(m) | Refusal::Failed(m) => m.clone(),
            Refusal::UnknownMethod => format!("the app runs only these tools: {}", METHODS.join(", ")),
            Refusal::Busy => "too many calls at once; wait for the running ones and retry".into(),
            Refusal::Duplicate => "this id was already used".into(),
            Refusal::Timeout => "the call took too long".into(),
        }
    }
}

/// The first message on a new socket: what this app can do.
pub fn hello(app_version: &str) -> String {
    json!({"type": "hello", "app": app_version, "tools_hash": tools_hash(), "tools": METHODS}).to_string()
}

pub fn tools_hash() -> String {
    let mut names = METHODS.to_vec();
    names.sort_unstable();
    crate::gateway::apptools::fingerprint(&names.join(","))
}

/// The answer to a call.
pub fn result(id: &str, outcome: Result<Value, Refusal>) -> String {
    match outcome {
        Ok(value) => json!({"type": "result", "id": id, "ok": true, "result": value}),
        Err(refusal) => json!({"type": "result", "id": id, "ok": false, "error": {"code": refusal.code(), "message": refusal.message()}}),
    }
    .to_string()
}

/// What a finished tool run sends back.
pub fn payload(text: String, image: Option<String>) -> Value {
    match image {
        Some(image) if image.len() > MOST_IMAGE => {
            json!({"text": format!("{text}\n(screenshot left out: {} KiB is over the relay's {} KiB limit; read_tab instead)", image.len() / 1024, MOST_IMAGE / 1024)})
        }
        Some(image) => json!({"text": text, "image": image}),
        None => json!({"text": text}),
    }
}

/// The tool a name stands for, if the relay may run it.
pub fn method(tool: &str) -> Option<&'static str> {
    let tool = match tool {
        "open_tab" | "new_tab" => "open",
        other => other,
    };
    METHODS.iter().find(|m| **m == tool).copied()
}

/// The apptools request for a call: `{"tool": method, ...params}`. Params may
/// not pick the account or the agent: the slot decides.
pub fn request(method: &str, params: &Value) -> Result<Value, Refusal> {
    let mut params = match params {
        Value::Null => serde_json::Map::new(),
        Value::Object(o) => o.clone(),
        _ => return Err(Refusal::BadRequest("params must be a JSON object".into())),
    };
    for key in ["tool", "account_id", "agent", "pages_only", "error"] {
        params.remove(key);
    }
    params.insert("tool".into(), json!(method));
    Ok(Value::Object(params))
}

/// The switches a call is checked against, read from the app at call time.
#[derive(Clone, Copy)]
pub struct Gates {
    /// Settings: the relay for this account (off by default).
    pub enabled: bool,
    /// The account's open chat is in Work mode.
    pub work: bool,
    /// Settings: Desktop access, needed for desktop tools only.
    pub desktop: bool,
    /// Settings: Full shell, needed for the shell tools only.
    pub shell: bool,
}

/// One account's calls: open (running or waiting), and recently answered.
#[derive(Default)]
pub struct Desk {
    open: HashSet<String>,
    answered: VecDeque<String>,
    started: VecDeque<Instant>,
}

impl Desk {
    /// Admit a call, or say why not. An admitted call holds its id until
    /// `finish`.
    pub fn admit(&mut self, id: &str, tool: &str, params: &Value, gates: Gates, now: Instant) -> Result<(&'static str, Value), Refusal> {
        if !gates.enabled {
            return Err(Refusal::Refused("the relay is off for this account in the Muse app".into()));
        }
        let well_formed = (8..=64).contains(&id.len()) && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
        if !well_formed {
            return Err(Refusal::BadRequest("id must be 8 to 64 characters of A-Z a-z 0-9 _ -".into()));
        }
        if self.open.contains(id) || self.answered.iter().any(|a| a == id) {
            return Err(Refusal::Duplicate);
        }
        let method = method(tool).ok_or(Refusal::UnknownMethod)?;
        // ask_cosmo is a chat send, not an app tool: no Work mode needed.
        if method != "ask_cosmo" && !gates.work {
            return Err(Refusal::Refused("This relay requires Work mode in all active chats. For a Work chat, use its scoped muse-app block instead.".into()));
        }
        if DESKTOP.contains(&method) && !gates.desktop {
            return Err(Refusal::Refused("Desktop access is off in the Muse app Settings".into()));
        }
        if SHELL.contains(&method) && !gates.shell {
            return Err(Refusal::Refused("Full shell is off in the Muse app Settings".into()));
        }
        if self.open.len() >= MOST_RUNNING + MOST_WAITING {
            return Err(Refusal::Busy);
        }
        while self.started.front().is_some_and(|at| now.saturating_duration_since(*at) >= Duration::from_secs(60)) {
            self.started.pop_front();
        }
        if self.started.len() >= MOST_PER_MINUTE {
            return Err(Refusal::Busy);
        }
        let request = request(method, params)?;
        self.started.push_back(now);
        self.open.insert(id.to_string());
        Ok((method, request))
    }

    /// The call is answered: its id stays remembered.
    pub fn finish(&mut self, id: &str) {
        if self.open.remove(id) {
            if self.answered.len() >= REMEMBERED {
                self.answered.pop_front();
            }
            self.answered.push_back(id.to_string());
        }
    }

    #[cfg(test)]
    fn open_calls(&self) -> usize {
        self.open.len()
    }
}

// ------------------------------------------------------------ pairing ----

/// Where the agent finds its caller secret on the Muse computer, relative to
/// the gateway's file root (fs.write lands it at /.muse-client/...).
pub const HEADERS_FILE: &str = ".muse-client/relay.headers";
const CHANGED_EVENT: &str = "relay://changed";
const PING_EVERY: Duration = Duration::from_secs(30);
const DEAD_AFTER: Duration = Duration::from_secs(75);
const MOST_BACKOFF: Duration = Duration::from_secs(60);

/// One account's relay pairing, kept in accounts/<id>/relay.json (mode 600).
/// The secrets never leave this file except as the Authorization header to
/// the relay, and the caller secret as the headers file on the Muse computer.
#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
struct Pairing {
    url: String,
    slot: String,
    app_secret: String,
    /// Empty once revoked.
    caller_secret: String,
    /// Limited secret: ask_cosmo only (Discord bot). Empty until made.
    ask_secret: String,
    /// Dedicated side chat for ask_cosmo, once started.
    ask_session: String,
    enabled: bool,
}

fn pairing_file(id: &str) -> PathBuf {
    crate::gateway::login::config_dir().join("accounts").join(crate::sanitize_id(id)).join("relay.json")
}

fn load(id: &str) -> Option<Pairing> {
    serde_json::from_str(&std::fs::read_to_string(pairing_file(id)).ok()?).ok()
}

fn store(id: &str, pairing: &Pairing) -> Result<(), String> {
    let text = serde_json::to_string_pretty(pairing).map_err(|e| e.to_string())?;
    crate::gateway::login::write_private(&pairing_file(id), text).map_err(|e| format!("could not save the pairing: {e}"))
}

fn random_hex(bytes: usize) -> String {
    let mut buffer = vec![0u8; bytes];
    getrandom::fill(&mut buffer).expect("the system random source works");
    buffer.iter().map(|b| format!("{b:02x}")).collect()
}

/// What the relay stores instead of a secret.
pub fn hash(secret: &str) -> String {
    Sha256::digest(secret.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

/// The relay's base URL: https anywhere, or http on this computer for
/// `wrangler dev`. No user, query or fragment.
fn check_url(url: &str) -> Result<String, String> {
    let parsed = url::Url::parse(url.trim()).map_err(|_| "the relay URL is not a URL".to_string())?;
    let local = matches!(parsed.host_str(), Some("127.0.0.1" | "localhost"));
    let fine = (parsed.scheme() == "https" || (parsed.scheme() == "http" && local))
        && parsed.username().is_empty()
        && parsed.password().is_none()
        && parsed.query().is_none()
        && parsed.fragment().is_none()
        && parsed.host_str().is_some();
    if !fine {
        return Err("the relay URL must be https:// (or http://127.0.0.1 for a local test), with no user, query or #".into());
    }
    let url = parsed.as_str().trim_end_matches('/').to_string();
    // It goes inside the enroll command's quotes: shell-safe characters only.
    if !url.chars().all(|c| c.is_ascii_alphanumeric() || ".:/_-".contains(c)) {
        return Err("the relay URL may hold only letters, digits and . : / _ -".into());
    }
    Ok(url)
}

fn socket_url(base: &str) -> String {
    let rest = base.strip_prefix("https://").map(|r| format!("wss://{r}")).or_else(|| base.strip_prefix("http://").map(|r| format!("ws://{r}")));
    format!("{}/v1/app", rest.unwrap_or_default())
}

/// The command the user runs once to enroll the slot. It holds hashes only
/// and asks for ADMIN_SECRET at a hidden prompt; printf is a shell builtin
/// and curl reads the header from stdin, so the secret is never in any
/// process's arguments, the shell history or a file. Runs the same pasted
/// into fish, bash or zsh: the outer shell sees one single-quoted string.
fn enroll_command(pairing: &Pairing) -> String {
    format!(
        concat!(
            "sh -c 'trap \"stty echo\" EXIT; trap \"exit 130\" INT TERM; ",
            "printf \"ADMIN_SECRET: \" >&2; stty -echo 2>/dev/null; IFS= read -r s; stty echo 2>/dev/null; printf \"\\n\" >&2; ",
            "printf \"Authorization: Bearer %s\\n\" \"$s\" | curl -sS -X PUT -H @- -H \"Content-Type: application/json\" ",
            "-d \"{{\\\"app_hash\\\":\\\"{app}\\\",\\\"caller_hash\\\":\\\"{caller}\\\",\\\"ask_hash\\\":\\\"{ask}\\\"}}\" ",
            "-w \"\\nHTTP %{{http_code}}\\n\" {url}/v1/admin/slots/{slot}'"
        ),
        app = hash(&pairing.app_secret),
        caller = hash(&pairing.caller_secret),
        ask = hash(&pairing.ask_secret),
        url = pairing.url,
        slot = pairing.slot,
    )
}

pub(crate) fn ask_session(id: &str) -> String {
    load(id).map(|p| p.ask_session).unwrap_or_default()
}

pub(crate) fn store_ask_session(id: &str, session: &str) -> Result<(), String> {
    let mut pairing = load(id).ok_or("not paired")?;
    pairing.ask_session = session.to_string();
    store(id, &pairing)
}

fn headers_text(pairing: &Pairing) -> String {
    format!("Authorization: Bearer {}\nX-Muse-Slot: {}\n", pairing.caller_secret, pairing.slot)
}

// ------------------------------------------------------------- status ----

#[derive(Serialize, Clone)]
pub(crate) struct Status {
    /// off, connecting, connected or disconnected.
    pub state: &'static str,
    pub since: u64,
    pub error: Option<String>,
    pub calls: u64,
}

static STATUS: Mutex<Option<HashMap<String, Status>>> = Mutex::new(None);
static RUNNERS: Mutex<Option<HashMap<String, mpsc::UnboundedSender<Control>>>> = Mutex::new(None);

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn status_of(id: &str) -> Status {
    STATUS.lock().ok().and_then(|s| s.as_ref()?.get(id).cloned()).unwrap_or(Status { state: "off", since: 0, error: None, calls: 0 })
}

fn set_state(app: &AppHandle, id: &str, state: &'static str, error: Option<String>) {
    if let Ok(mut all) = STATUS.lock() {
        let entry = all.get_or_insert_with(HashMap::new).entry(id.to_string()).or_insert(Status { state: "off", since: 0, error: None, calls: 0 });
        if entry.state != state {
            entry.since = now_secs();
        }
        entry.state = state;
        if error.is_some() || state == "connected" {
            entry.error = error;
        }
    }
    let _ = app.emit(CHANGED_EVENT, ());
}

fn count_call(id: &str) {
    if let Ok(mut all) = STATUS.lock()
        && let Some(entry) = all.as_mut().and_then(|a| a.get_mut(id))
    {
        entry.calls += 1;
    }
}

/// One line per account for the Debugger report. Never a URL or secret.
pub(crate) fn debug_line(id: &str) -> Option<String> {
    let pairing = load(id)?;
    let s = status_of(id);
    Some(format!(
        "relay {}, {} since {}{}, {} calls{}",
        if pairing.enabled { "on" } else { "off" },
        s.state,
        crate::debug::stamp(s.since),
        s.error.map(|e| format!(", last error: {e}")).unwrap_or_default(),
        s.calls,
        if pairing.caller_secret.is_empty() { ", caller revoked" } else { "" },
    ))
}

// ------------------------------------------------------------- runner ----

enum Control {
    Stop,
    Rotate,
    Revoke,
}

enum Ended {
    Stop,
    /// Reconnect at once (new secrets).
    Again,
    Lost(String),
}

/// Start the relay for every enabled account in `ids`; stop the others.
pub(crate) fn sync(app: &AppHandle, ids: &HashSet<String>) {
    let running: Vec<String> = RUNNERS.lock().ok().and_then(|r| r.as_ref().map(|r| r.keys().cloned().collect())).unwrap_or_default();
    // An enabled pairing keeps its runner even before the frontend syncs
    // accounts (ask_cosmo must work with the window untouched).
    for id in running.iter().filter(|id| !ids.contains(*id) && !load(id).is_some_and(|p| p.enabled)) {
        stop(id);
    }
    for id in ids {
        if load(id).is_some_and(|p| p.enabled) {
            start(app, id);
        }
    }
}

/// Start runners for every enabled pairing on disk (app setup, before the
/// frontend syncs accounts).
pub(crate) fn sync_paired(app: &AppHandle) {
    let dir = crate::gateway::login::config_dir().join("accounts");
    let mut ids = HashSet::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            if let Some(id) = entry.file_name().to_str() {
                ids.insert(id.to_string());
            }
        }
    }
    sync(app, &ids);
}

fn start(app: &AppHandle, id: &str) {
    let Ok(mut runners) = RUNNERS.lock() else { return };
    let runners = runners.get_or_insert_with(HashMap::new);
    if runners.get(id).is_some_and(|tx| !tx.is_closed()) {
        return;
    }
    let (tx, rx) = mpsc::unbounded_channel();
    runners.insert(id.to_string(), tx);
    tauri::async_runtime::spawn(run(app.clone(), id.to_string(), rx));
}

fn stop(id: &str) {
    if let Some(tx) = RUNNERS.lock().ok().and_then(|mut r| r.as_mut()?.remove(id)) {
        let _ = tx.send(Control::Stop);
    }
}

fn control(id: &str, command: Control) -> Result<(), String> {
    if status_of(id).state != "connected" {
        return Err("the relay is not connected for this account".into());
    }
    let tx = RUNNERS.lock().ok().and_then(|r| r.as_ref()?.get(id).cloned()).ok_or("the relay is not running")?;
    tx.send(command).map_err(|_| "the relay is not running".to_string())
}

/// 1, 2, 4 … 60 s, each ±20 %.
fn backoff(attempt: u32) -> Duration {
    let base = Duration::from_secs(1u64 << attempt.min(6)).min(MOST_BACKOFF);
    let mut byte = [0u8; 1];
    let _ = getrandom::fill(&mut byte);
    let factor = 0.8 + f64::from(byte[0]) / 255.0 * 0.4;
    base.mul_f64(factor)
}

async fn run(app: AppHandle, id: String, mut control: mpsc::UnboundedReceiver<Control>) {
    let Ok(client) = wreq::Client::builder().build() else {
        set_state(&app, &id, "off", Some("could not start a web client".into()));
        return;
    };
    // Survives reconnects, so ids stay single use and running calls finish.
    let shared = Arc::new(Shared { desk: Mutex::new(Desk::default()), running: Arc::new(tokio::sync::Semaphore::new(MOST_RUNNING)) });
    let mut attempt = 0;
    while let Some(pairing) = load(&id).filter(|p| p.enabled) {
        set_state(&app, &id, "connecting", None);
        let opened = Instant::now();
        match session(&app, &id, &client, &pairing, &shared, &mut control).await {
            Ended::Stop => break,
            Ended::Again => {
                attempt = 0;
                continue;
            }
            Ended::Lost(error) => {
                crate::debug::error(&format!("relay: {error}"));
                set_state(&app, &id, "disconnected", Some(error));
            }
        }
        attempt = if opened.elapsed() > Duration::from_secs(60) { 0 } else { attempt + 1 };
        tokio::select! {
            _ = tokio::time::sleep(backoff(attempt)) => {}
            command = control.recv() => if matches!(command, None | Some(Control::Stop)) { break },
        }
    }
    set_state(&app, &id, "off", None);
}

/// Open the app's socket to the relay and say hello. Errors never carry the
/// URL or headers: only what happened.
async fn dial(client: &wreq::Client, pairing: &Pairing, version: &str) -> Result<wreq::ws::WebSocket, String> {
    let request = client
        .websocket(socket_url(&pairing.url))
        .header("Authorization", format!("Bearer {}", pairing.app_secret))
        .header("X-Muse-Slot", pairing.slot.as_str())
        .header("X-Muse-App", format!("{version}+{}", tools_hash()));
    let response = match tokio::time::timeout(Duration::from_secs(20), request.send()).await {
        Err(_) => return Err("the relay did not answer".into()),
        Ok(Err(_)) => return Err("could not reach the relay".into()),
        Ok(Ok(response)) => response,
    };
    match response.status().as_u16() {
        101 => {}
        401 => return Err("the relay refused the app secret: enroll the slot, or pair again".into()),
        429 => return Err("the relay is refusing this address for a while (too many failed logins)".into()),
        status => return Err(format!("the relay answered HTTP {status}")),
    }
    let mut socket = response.into_websocket().await.map_err(|_| "the relay closed the socket".to_string())?;
    socket.send(Message::text(hello(version))).await.map_err(|_| "the relay closed the socket".to_string())?;
    Ok(socket)
}

/// One connection, from dial to close.
async fn session(
    app: &AppHandle,
    id: &str,
    client: &wreq::Client,
    pairing: &Pairing,
    shared: &Arc<Shared>,
    control: &mut mpsc::UnboundedReceiver<Control>,
) -> Ended {
    let version = app.package_info().version.to_string();
    let mut socket = match dial(client, pairing, &version).await {
        Ok(socket) => socket,
        Err(error) => return Ended::Lost(error),
    };
    set_state(app, id, "connected", None);
    deploy_headers(app, id, pairing.clone());
    // Limited ask_cosmo secret: make one for old pairings, then tell the
    // relay its hash over this authenticated socket (no admin secret).
    let mut pairing = pairing.clone();
    if pairing.ask_secret.is_empty() {
        pairing.ask_secret = random_hex(32);
        if store(id, &pairing).is_err() {
            return Ended::Lost("could not save the ask secret".into());
        }
    }
    let ask_enroll = json!({"type": "ask_enroll", "ask_hash": hash(&pairing.ask_secret)});
    if socket.send(Message::text(ask_enroll.to_string())).await.is_err() {
        return Ended::Lost("the relay closed the socket".into());
    }
    let pairing = &pairing;

    let mut rotating: Option<Pairing> = None;
    // Answers of tools that ran off this task.
    let (done, mut answers) = mpsc::unbounded_channel::<String>();
    let mut ping = tokio::time::interval(PING_EVERY);
    ping.tick().await;
    let mut heard = Instant::now();
    let (mut wall, mut mono) = (SystemTime::now(), Instant::now());
    loop {
        tokio::select! {
            message = socket.next() => {
                let text = match message {
                    Some(Ok(Message::Text(text))) => text,
                    Some(Ok(Message::Close(_))) | Some(Err(_)) | None => return Ended::Lost("the relay closed the socket".into()),
                    Some(Ok(_)) => { heard = Instant::now(); continue }
                };
                heard = Instant::now();
                match incoming(text.as_str()) {
                    Some(Incoming::Call { id: call, tool, params }) => {
                        if let Some(answer) = take_call(app, id, shared, pairing, call, tool, params, done.clone())
                            && socket.send(Message::text(answer)).await.is_err()
                        {
                            return Ended::Lost("the relay closed the socket".into());
                        }
                    }
                    Some(Incoming::Ok { done }) if done == "rotate" => {
                        let Some(next) = rotating.take() else { continue };
                        if let Err(error) = store(id, &next) {
                            return Ended::Lost(error);
                        }
                        crate::gateway::service::context_changed(app);
                        let _ = socket.close(1000u16, "bye").await;
                        return Ended::Again;
                    }
                    Some(Incoming::Ok { done }) if done == "revoke" => {
                        let mut revoked = pairing.clone();
                        revoked.caller_secret.clear();
                        if let Err(error) = store(id, &revoked) {
                            return Ended::Lost(error);
                        }
                        remove_headers(app, id);
                        crate::gateway::service::context_changed(app);
                        let _ = app.emit(CHANGED_EVENT, ());
                    }
                    _ => {}
                }
            }
            command = control.recv() => match command {
                None | Some(Control::Stop) => {
                    let _ = socket.close(1000u16, "bye").await;
                    return Ended::Stop;
                }
                Some(Control::Rotate) => {
                    let next = Pairing { app_secret: random_hex(32), caller_secret: random_hex(32), ..pairing.clone() };
                    let message = json!({"type": "rotate", "app_hash": hash(&next.app_secret), "caller_hash": hash(&next.caller_secret), "ask_hash": hash(&next.ask_secret)});
                    rotating = Some(next);
                    if socket.send(Message::text(message.to_string())).await.is_err() {
                        return Ended::Lost("the relay closed the socket".into());
                    }
                }
                Some(Control::Revoke) => {
                    if socket.send(Message::text(json!({"type": "revoke"}).to_string())).await.is_err() {
                        return Ended::Lost("the relay closed the socket".into());
                    }
                }
            },
            Some(answer) = answers.recv() => {
                if socket.send(Message::text(answer)).await.is_err() {
                    return Ended::Lost("the relay closed the socket".into());
                }
            }
            _ = ping.tick() => {
                // A suspended laptop: the wall clock jumped, the link is gone.
                let slept = SystemTime::now().duration_since(wall).unwrap_or_default().saturating_sub(mono.elapsed());
                (wall, mono) = (SystemTime::now(), Instant::now());
                if slept > PING_EVERY * 2 {
                    return Ended::Lost("the computer slept".into());
                }
                if heard.elapsed() > DEAD_AFTER {
                    return Ended::Lost("no answer from the relay for 75 s".into());
                }
                if socket.send(Message::text("ping")).await.is_err() {
                    return Ended::Lost("the relay closed the socket".into());
                }
            }
        }
    }
}

/// The account's calls, shared by its sockets over time.
struct Shared {
    desk: Mutex<Desk>,
    running: Arc<tokio::sync::Semaphore>,
}

/// Take one call: the desk's checks, then the tool. A refusal or ping is
/// answered at once; a tool runs off the socket task and its answer arrives
/// through `done`.
#[allow(clippy::too_many_arguments)]
fn take_call(app: &AppHandle, id: &str, shared: &Arc<Shared>, pairing: &Pairing, call: String, tool: String, params: Value, done: mpsc::UnboundedSender<String>) -> Option<String> {
    let started = Instant::now();
    let gates = Gates {
        enabled: pairing.enabled,
        work: crate::gateway::service::work_mode_now(app, id),
        desktop: crate::agents::settings(app).desktop_access,
        shell: crate::agents::settings(app).shell_access,
    };
    let admitted = match shared.desk.lock() {
        Ok(mut desk) => desk.admit(&call, &tool, &params, gates, Instant::now()),
        Err(_) => Err(Refusal::Failed("the app's call desk is broken; restart the app".into())),
    };
    let request = match admitted {
        Err(refusal) => return Some(finish(id, shared, &call, &tool, &params, Err(refusal), started)),
        Ok(("ping", _)) => return Some(finish(id, shared, &call, &tool, &params, Ok(payload("pong".into(), None)), started)),
        Ok((_, request)) => request,
    };
    let (app, account, shared) = (app.clone(), id.to_string(), shared.clone());
    if tool == "ask_cosmo" {
        tauri::async_runtime::spawn(async move {
            let text = request["text"].as_str().unwrap_or_default().trim().to_string();
            let outcome = if text.is_empty() || text.chars().count() > 4000 {
                Err(Refusal::BadRequest("text must be 1 to 4000 characters".into()))
            } else {
                match tokio::time::timeout(Duration::from_secs(110), crate::gateway::service::ask_cosmo(&app, &account, &text)).await {
                    Err(_) => Err(Refusal::Timeout),
                    Ok(Ok(reply)) => Ok(payload(reply, None)),
                    Ok(Err(e)) => Err(Refusal::Failed(e)),
                }
            };
            let _ = done.send(finish(&account, &shared, &call, &tool, &params, outcome, started));
        });
        return None;
    }
    let owner = crate::gateway::service::relay_session(&app, &account);
    tauri::async_runtime::spawn(async move {
        let running = shared.running.clone();
        let work = async {
            // The permit moves into the blocking run, so a timed-out call
            // still holds its place until the tool really stops.
            let permit = running.acquire_owned().await.map_err(|_| Refusal::Failed("the app is shutting down".into()))?;
            // A call may have waited behind other tools while the user switched modes.
            if !crate::gateway::service::work_mode_now(&app, &account) {
                return Err(Refusal::Refused("Work mode is no longer active for this relay call".into()));
            }
            let (app, account) = (app.clone(), account.clone());
            let params_for_tokens = params.to_string();
            tokio::task::spawn_blocking(move || {
                let _permit = permit;
                crate::pill::on_tool_step(&app, &account, &crate::gateway::apptools::pill_step(&request));
                let outcome = if crate::shell::is_tool(request["tool"].as_str().unwrap_or_default()) {
                    // The shell is never reached through apptools::run.
                    match crate::shell::run_app(&app, &account, &request, started) {
                        Ok(text) => crate::gateway::apptools::Outcome { ok: true, text, image: None },
                        Err(text) => crate::gateway::apptools::Outcome { ok: false, text, image: None },
                    }
                } else {
                    // The open chat's approval mode, not always Ask: "Approve all
                    // in chat" covers relay calls too.
                    let mode = crate::gateway::service::approval_mode_now(&app, &account);
                    crate::gateway::apptools::run(&app, &account, owner.as_ref().map(|s| s.as_deref()), &request, mode, true)
                };
                if crate::pill::in_turn(&app, &account) {
                    crate::pill::record_relay_tool(
                        &app,
                        &account,
                        &params_for_tokens,
                        &outcome.text,
                        outcome.image.as_deref(),
                    );
                }
                outcome
            })
            .await
            .map_err(|_| Refusal::Failed("the tool stopped unexpectedly".into()))
        };
        let outcome = match tokio::time::timeout(CALL_TIMEOUT, work).await {
            Err(_) => Err(Refusal::Timeout),
            Ok(Err(refusal)) => Err(refusal),
            Ok(Ok(outcome)) if outcome.ok => Ok(payload(outcome.text, outcome.image)),
            Ok(Ok(outcome)) => Err(Refusal::Failed(outcome.text)),
        };
        let _ = done.send(finish(&account, &shared, &call, &tool, &params, outcome, started));
    });
    None
}

/// Close the call on the desk, log it (sizes and time only) and make the answer.
fn finish(id: &str, shared: &Shared, call: &str, tool: &str, params: &Value, outcome: Result<Value, Refusal>, started: Instant) -> String {
    if let Ok(mut desk) = shared.desk.lock() {
        desk.finish(call);
    }
    let code = outcome.as_ref().map_or_else(|r| r.code(), |_| "ok");
    let answer = result(call, outcome);
    count_call(id);
    crate::debug::action(&format!("relay {tool} {code} {}B {}B {}ms", params.to_string().len(), answer.len(), started.elapsed().as_millis()));
    answer
}

/// Put the caller secret where the agent reads it. Best effort: the relay
/// works without it, and the next connection tries again.
fn deploy_headers(app: &AppHandle, id: &str, pairing: Pairing) {
    if pairing.caller_secret.is_empty() {
        return;
    }
    let (app, id) = (app.clone(), id.to_string());
    tauri::async_runtime::spawn(async move {
        let written = async {
            let gateway = crate::gateway::service::connected(&app, &id).await?;
            gateway
                .call("fs.write", json!({"path": HEADERS_FILE, "text": headers_text(&pairing), "overwrite": true, "append": false, "create_parent": true}))
                .await
        }
        .await;
        if let Err(error) = written {
            crate::debug::error(&format!("relay: could not write the caller file on the Muse computer: {:?}", error.kind));
        }
    });
}

fn remove_headers(app: &AppHandle, id: &str) {
    let (app, id) = (app.clone(), id.to_string());
    tauri::async_runtime::spawn(async move {
        if let Ok(gateway) = crate::gateway::service::connected(&app, &id).await {
            let _ = gateway.call("fs.delete", json!({"path": HEADERS_FILE})).await;
        }
    });
}

// -------------------------------------------------------------- skill ----

/// The relay URL to tell this account's Muse about: paired, on, and with a
/// live caller secret.
pub(crate) fn skill_url(id: &str) -> Option<String> {
    load(id).filter(|p| p.enabled && !p.caller_secret.is_empty()).map(|p| p.url)
}

/// How Muse calls the app through the relay. Never the secret: Muse reads
/// it from the headers file through curl, not into the chat. The shell's
/// tools are described only while Full shell is on.
pub(crate) fn skill_section(url: &str, shell: bool) -> String {
    let section = format!(
        r#"
## Calling the app through the relay

Call the app over HTTPS through the relay (preferred whenever the relay is configured). Same tools (browser, ask_muse, computer), same Work mode rules:

```
curl -sS -H @"$HOME/{HEADERS_FILE}" -H 'Content-Type: application/json'   -d '{{"id":"<new id>","tool":"list_tabs","params":{{}}}}' {url}/v1/call
```

- id: 8 to 64 letters, digits, - or _, new for every call. A used id is refused.
- Answer: {{"id","ok":true,"result":{{"text","image"?}}}} or {{"id","ok":false,"error":{{"code","message"}}}}. Codes: refused (with the reason, e.g. a switch off or Chat mode), busy, timeout, failed, bad_request, unknown_method, duplicate.
- HTTP 503: the app is offline; tell the user. 401 or 429: stop and tell the user, do not retry.
- Is the app there: curl -sS -H @"$HOME/{HEADERS_FILE}" {url}/v1/status
- Start with {{"tool":"ping"}} once per chat. Calls can take up to two minutes when the user is asked to approve.
- `$HOME/{HEADERS_FILE}` holds the user's secret. Use it only through curl -H @file as above: never read, print, copy or send it anywhere else.
"#
    );
    if shell { section + crate::shell::HELP } else { section }
}

// ----------------------------------------------------------- commands ----

#[derive(Serialize)]
pub(crate) struct View {
    paired: bool,
    enabled: bool,
    url: String,
    slot: String,
    revoked: bool,
    /// Hashes only: safe to show and copy.
    enroll: String,
    status: Status,
}

#[tauri::command]
pub(crate) fn relay_status(account: String) -> View {
    let id = crate::sanitize_id(&account);
    let status = status_of(&id);
    match load(&id) {
        None => View { paired: false, enabled: false, url: String::new(), slot: String::new(), revoked: false, enroll: String::new(), status },
        Some(p) => View { paired: true, enabled: p.enabled, revoked: p.caller_secret.is_empty(), enroll: enroll_command(&p), url: p.url, slot: p.slot, status },
    }
}

/// Make the slot id and both secrets. The relay stays off until enabled.
#[tauri::command]
pub(crate) fn relay_pair(app: AppHandle, account: String, url: String) -> Result<(), String> {
    let id = crate::sanitize_id(&account);
    if load(&id).is_some() {
        return Err("this account is already paired; unpair it first".into());
    }
    let pairing = Pairing { url: check_url(&url)?, slot: random_hex(8), app_secret: random_hex(32), caller_secret: random_hex(32), ask_secret: random_hex(32), ask_session: String::new(), enabled: false };
    store(&id, &pairing)?;
    let _ = app.emit(CHANGED_EVENT, ());
    Ok(())
}

#[tauri::command]
pub(crate) fn relay_enable(app: AppHandle, account: String, on: bool) -> Result<(), String> {
    let id = crate::sanitize_id(&account);
    let mut pairing = load(&id).ok_or("pair this account first")?;
    pairing.enabled = on;
    store(&id, &pairing)?;
    if on { start(&app, &id) } else { stop(&id) }
    crate::gateway::service::context_changed(&app);
    let _ = app.emit(CHANGED_EVENT, ());
    Ok(())
}

/// New app and caller secrets, swapped over the app's own socket.
#[tauri::command]
pub(crate) fn relay_rotate(account: String) -> Result<(), String> {
    control(&crate::sanitize_id(&account), Control::Rotate)
}

/// The caller secret stops working at once; rotate makes a new one.
#[tauri::command]
pub(crate) fn relay_revoke(account: String) -> Result<(), String> {
    control(&crate::sanitize_id(&account), Control::Revoke)
}

/// Forget the pairing here. Revoke first, or delete the slot on the relay
/// with the admin secret, so the old secrets are dead there too.
#[tauri::command]
pub(crate) fn relay_unpair(app: AppHandle, account: String) -> Result<(), String> {
    let id = crate::sanitize_id(&account);
    stop(&id);
    remove_headers(&app, &id);
    match std::fs::remove_file(pairing_file(&id)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(format!("could not remove the pairing: {e}")),
        _ => {}
    }
    crate::gateway::service::context_changed(&app);
    let _ = app.emit(CHANGED_EVENT, ());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ON: Gates = Gates { enabled: true, work: true, desktop: true, shell: true };

    fn admit(desk: &mut Desk, id: &str, tool: &str, gates: Gates, now: Instant) -> Result<(&'static str, Value), Refusal> {
        desk.admit(id, tool, &json!({}), gates, now)
    }

    /// A mock relay sends one call; the app answers in the relay's shapes.
    #[test]
    fn a_call_round_trips_in_the_relays_shapes() {
        let mut desk = Desk::default();
        let message = r#"{"type": "call", "id": "call-0001", "tool": "read_tab", "params": {"max_chars": 4000}, "deadline_ms": 1}"#;
        let Some(Incoming::Call { id, tool, params }) = incoming(message) else { panic!("a call") };
        let (method, request) = desk.admit(&id, &tool, &params, ON, Instant::now()).unwrap();
        assert_eq!((method, request), ("read_tab", json!({"tool": "read_tab", "max_chars": 4000})));
        desk.finish(&id);
        let reply: Value = serde_json::from_str(&result(&id, Ok(payload("page text".into(), None)))).unwrap();
        assert_eq!(reply, json!({"type": "result", "id": "call-0001", "ok": true, "result": {"text": "page text"}}));
        let refused: Value = serde_json::from_str(&result("call-0002", Err(Refusal::UnknownMethod))).unwrap();
        assert_eq!((refused["ok"].as_bool(), refused["error"]["code"].as_str()), (Some(false), Some("unknown_method")));
    }

    #[test]
    fn other_relay_messages() {
        assert_eq!(incoming(r#"{"type": "ok", "for": "rotate"}"#), Some(Incoming::Ok { done: "rotate".into() }));
        assert_eq!(incoming(r#"{"type": "call", "id": "call-0001", "tool": "ping"}"#), Some(Incoming::Call { id: "call-0001".into(), tool: "ping".into(), params: Value::Null }));
        for other in ["pong", r#"{"type": "surprise"}"#, r#"{"type": "call"}"#, "[]"] {
            assert_eq!(incoming(other), None, "{other}");
        }
        let hello: Value = serde_json::from_str(&hello("0.2.4")).unwrap();
        assert_eq!((hello["type"].as_str(), hello["app"].as_str()), (Some("hello"), Some("0.2.4")));
        assert_eq!(hello["tools"].as_array().unwrap().len(), METHODS.len());
        assert_eq!(hello["tools_hash"], tools_hash());
    }

    #[test]
    fn params_cannot_pick_the_account_or_tool() {
        let cleaned = request("click", &json!({"text": "Buy", "account_id": "other", "agent": "other", "tool": "run_command"})).unwrap();
        assert_eq!(cleaned, json!({"tool": "click", "text": "Buy"}));
        assert_eq!(request("click", &Value::Null).unwrap(), json!({"tool": "click"}));
        assert!(matches!(request("click", &json!([1])), Err(Refusal::BadRequest(_))));
    }

    #[test]
    fn only_listed_tools() {
        assert_eq!(method("git_diff"), Some("git_diff"));
        assert_eq!(method("ping"), Some("ping"));
        assert_eq!(method("list_tabs"), Some("list_tabs"));
        assert_eq!(method("open_tab"), Some("open"));
        assert_eq!(method("new_tab"), Some("open"));
        assert_eq!(method("close_tab"), Some("close_tab"));
        assert_eq!(method("ask_cosmo"), Some("ask_cosmo"));
        for tool in ["note_set", "handoff", "ask", "muse_client.read_tab", "", "READ_TAB"] {
            assert_eq!(method(tool), None, "{tool}");
        }
    }

    #[test]
    fn the_shell_needs_its_own_switch_and_work_mode() {
        let now = Instant::now();
        let mut desk = Desk::default();
        let why = |desk: &mut Desk, id: &str, tool: &str, g: Gates| match admit(desk, id, tool, g, now) {
            Err(Refusal::Refused(why)) => Some(why),
            Err(other) => panic!("{tool}: {}", other.code()),
            Ok(_) => None,
        };
        for tool in SHELL {
            // Switch off: refused, with the reason, even in Work mode.
            let off = Gates { shell: false, ..ON };
            assert!(why(&mut desk, "shell-0001", tool, off).unwrap().contains("Full shell is off"), "{tool}");
            // Chat mode: refused, even with everything on.
            assert!(why(&mut desk, "shell-0001", tool, Gates { work: false, ..ON }).unwrap().contains("Work mode"), "{tool}");
            // The relay switch off beats both.
            assert!(why(&mut desk, "shell-0001", tool, Gates { enabled: false, ..ON }).unwrap().contains("relay is off"), "{tool}");
            desk.finish("shell-0001");
            desk.answered.clear();
        }
        assert_eq!(method("shell_run"), Some("shell_run"));
        assert_eq!(request("shell_run", &json!({"command": "ls", "account_id": "x", "tool": "ping"})).unwrap(), json!({"tool": "shell_run", "command": "ls"}));
    }

    #[test]
    fn gates_refuse_in_order() {
        let now = Instant::now();
        let mut desk = Desk::default();
        let code = |desk: &mut Desk, id: &str, tool: &str, g: Gates| admit(desk, id, tool, g, now).err().map(|r| r.code());
        assert_eq!(code(&mut desk, "call-0001", "read_tab", Gates { enabled: false, ..ON }), Some("refused"));
        assert_eq!(code(&mut desk, "short", "read_tab", ON), Some("bad_request"));
        assert_eq!(code(&mut desk, "call-0001", "note_set", ON), Some("unknown_method"));
        assert_eq!(code(&mut desk, "call-0001", "ping", Gates { work: false, ..ON }), Some("refused"), "Chat mode refuses every call");
        for (i, tool) in ["ping", "open", "read_tab", "click", "type", "inspect", "screenshot", "attention", "ask_muse", "read_file"].iter().enumerate() {
            let id = format!("browser-{i:03}");
            assert_eq!(code(&mut desk, &id, tool, ON), None, "{tool}");
            desk.finish(&id);
        }
        // Refused calls do not use up their id; admitted ones do.
        assert_eq!(code(&mut desk, "call-0001", "read_tab", ON), None);
        assert_eq!(code(&mut desk, "call-0001", "read_tab", ON), Some("duplicate"));
        desk.finish("call-0001");
        assert_eq!(code(&mut desk, "call-0001", "read_tab", ON), Some("duplicate"));
    }

    #[test]
    fn queue_and_rate_limits() {
        let now = Instant::now();
        let mut desk = Desk::default();
        let id = |i: usize| format!("queued-{i:03}");
        for i in 0..MOST_RUNNING + MOST_WAITING {
            assert!(admit(&mut desk, &id(i), "read_tab", ON, now).is_ok());
        }
        assert_eq!(admit(&mut desk, "one-more", "read_tab", ON, now).err(), Some(Refusal::Busy));
        for i in 0..MOST_RUNNING + MOST_WAITING {
            desk.finish(&id(i));
        }
        assert_eq!(desk.open_calls(), 0);
        // 60 a minute: the 61st waits for the window to move.
        for i in MOST_RUNNING + MOST_WAITING..MOST_PER_MINUTE {
            admit(&mut desk, &id(i), "read_tab", ON, now).unwrap();
            desk.finish(&id(i));
        }
        assert_eq!(admit(&mut desk, "too-late", "read_tab", ON, now).err(), Some(Refusal::Busy));
        assert!(admit(&mut desk, "too-late", "read_tab", ON, now + Duration::from_secs(60)).is_ok());
    }

    #[test]
    fn old_ids_are_forgotten_only_after_many() {
        let now = Instant::now();
        let mut desk = Desk::default();
        let id = |i: usize| format!("remembered-{i:04}");
        for i in 0..=REMEMBERED {
            admit(&mut desk, &id(i), "read_tab", ON, now + Duration::from_secs(i as u64)).unwrap();
            desk.finish(&id(i));
        }
        let later = now + Duration::from_secs(10_000);
        assert_eq!(admit(&mut desk, &id(REMEMBERED), "read_tab", ON, later).err(), Some(Refusal::Duplicate));
        assert!(admit(&mut desk, &id(0), "read_tab", ON, later).is_ok());
    }
    #[test]
    fn pairing_pieces() {
        assert_eq!(hash("abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(random_hex(32).len(), 64);
        assert_ne!(random_hex(8), random_hex(8));
        assert_eq!(check_url("https://relay.example.workers.dev/").unwrap(), "https://relay.example.workers.dev");
        assert_eq!(check_url("http://127.0.0.1:8787").unwrap(), "http://127.0.0.1:8787");
        for bad in ["http://relay.example.com", "https://u:p@relay.example.com", "https://relay.example.com/?secret=x", "ftp://x", "relay"] {
            assert!(check_url(bad).is_err(), "{bad}");
        }
        assert_eq!(socket_url("https://relay.example.com"), "wss://relay.example.com/v1/app");
        assert_eq!(socket_url("http://127.0.0.1:8787"), "ws://127.0.0.1:8787/v1/app");
        let pairing = Pairing { url: "https://r.example".into(), slot: "0123456789abcdef".into(), app_secret: "a".repeat(64), caller_secret: "c".repeat(64), ask_secret: "a".repeat(64), ask_session: String::new(), enabled: false };
        let enroll = enroll_command(&pairing);
        assert!(enroll.contains(&hash(&pairing.app_secret)) && enroll.contains(&hash(&pairing.caller_secret)));
        assert!(enroll.contains("| curl -sS -X PUT -H @-"), "curl reads the admin header from stdin");
        assert!(!enroll.contains("ADMIN_SECRET\"") && !enroll.contains("$ADMIN_SECRET") && !enroll.contains("Bearer $"), "no secret variable on curl's command line");
        assert_eq!(enroll.matches('\'').count(), 2, "one single-quoted script, so fish and bash pass it to sh unchanged");
        assert!(check_url("https://relay.example.com/a'b").is_err() && check_url("https://relay.example.com/$x").is_err());
        assert!(!enroll.contains(&pairing.app_secret) && !enroll.contains(&pairing.caller_secret), "the enroll command holds hashes only");
        assert_eq!(headers_text(&pairing), format!("Authorization: Bearer {}\nX-Muse-Slot: 0123456789abcdef\n", "c".repeat(64)));
    }

    #[test]
    fn backoff_grows_to_a_minute_with_jitter() {
        for (attempt, base) in [(0, 1.0), (1, 2.0), (3, 8.0), (6, 60.0), (20, 60.0)] {
            let wait = backoff(attempt).as_secs_f64();
            assert!(wait >= base * 0.8 - 1e-9 && wait <= base * 1.2 + 1e-9, "attempt {attempt}: {wait}");
        }
    }

    /// The app's socket against `wrangler dev` (relay/README steps):
    /// RELAY_E2E_URL=http://127.0.0.1:8797 RELAY_E2E_ADMIN=<dev admin secret>
    /// cargo test --lib relay_local_e2e -- --ignored --nocapture
    #[tokio::test]
    #[ignore]
    async fn relay_local_e2e() {
        let url = std::env::var("RELAY_E2E_URL").expect("set RELAY_E2E_URL");
        let admin = std::env::var("RELAY_E2E_ADMIN").expect("set RELAY_E2E_ADMIN");
        let pairing = Pairing { url: check_url(&url).unwrap(), slot: random_hex(8), app_secret: random_hex(32), caller_secret: random_hex(32), ask_secret: random_hex(32), ask_session: String::new(), enabled: true };
        let client = wreq::Client::builder().build().unwrap();
        // Enroll with the exact command Settings copies, run by the user's
        // shell (RELAY_E2E_SHELL, default sh), the secret typed on stdin.
        let shell = std::env::var("RELAY_E2E_SHELL").unwrap_or_else(|_| "sh".into());
        let mut run = std::process::Command::new(&shell)
            .arg("-c")
            .arg(enroll_command(&pairing))
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        std::io::Write::write_all(run.stdin.as_mut().unwrap(), format!("{admin}\n").as_bytes()).unwrap();
        let out = String::from_utf8(run.wait_with_output().unwrap().stdout).unwrap();
        assert!(out.contains("\"enrolled\":true") && out.contains("HTTP 200"), "enroll through {shell}: {out}");
        let wrong = Pairing { app_secret: pairing.caller_secret.clone(), ..pairing.clone() };
        assert!(dial(&client, &wrong, "e2e").await.unwrap_err().contains("refused the app secret"), "the caller secret cannot open the app socket");
        let mut socket = dial(&client, &pairing, "e2e").await.unwrap();

        let caller = client
            .post(format!("{}/v1/call", pairing.url))
            .header("Authorization", format!("Bearer {}", pairing.caller_secret))
            .header("X-Muse-Slot", pairing.slot.as_str())
            .header("Content-Type", "application/json")
            .body(json!({"id": "e2e-ping-0001", "tool": "ping", "params": {}}).to_string());
        let started = Instant::now();
        let call = tokio::spawn(async move { caller.send().await.unwrap().text().await.unwrap() });
        let mut desk = Desk::default();
        loop {
            let Some(Ok(Message::Text(text))) = socket.next().await else { panic!("socket closed") };
            if let Some(Incoming::Call { id, tool, params }) = incoming(text.as_str()) {
                let gates = Gates { enabled: true, work: true, desktop: false, shell: false };
                let (method, _) = desk.admit(&id, &tool, &params, gates, Instant::now()).unwrap();
                assert_eq!(method, "ping");
                desk.finish(&id);
                socket.send(Message::text(result(&id, Ok(payload("pong".into(), None))))).await.unwrap();
                break;
            }
        }
        let body: Value = serde_json::from_str(&call.await.unwrap()).unwrap();
        assert_eq!(body, json!({"id": "e2e-ping-0001", "ok": true, "result": {"text": "pong"}}));
        println!("ping through the relay to the Rust client and back: {} ms", started.elapsed().as_millis());
        socket.send(Message::text("ping")).await.unwrap();
        let pong = tokio::time::timeout(Duration::from_secs(5), socket.next()).await.unwrap();
        assert!(matches!(pong, Some(Ok(Message::Text(ref t))) if t.as_str() == "pong"), "heartbeat");
        let _ = socket.close(1000u16, "done").await;
        let removed = client.delete(format!("{}/v1/admin/slots/{}", pairing.url, pairing.slot)).header("Authorization", format!("Bearer {admin}")).send().await.unwrap();
        assert_eq!(removed.status().as_u16(), 200);
    }

    #[test]
    fn every_method_reaches_a_real_tool() {
        for method in METHODS.iter().filter(|m| **m != "ping" && **m != "ask_cosmo") {
            let action = if *method == "open" { "open_tab" } else { method };
            assert!(crate::computer::is_tool(method) || crate::desktop::is_tool(method) || crate::shell::is_tool(method) || crate::workflows::is_tool(method) || (crate::browser::is_app_action(action) || *method == "ask_muse"), "{method}");
            assert_eq!(crate::computer::is_tool(method), COMPUTER.contains(method), "{method}: COMPUTER and computer::TOOLS agree");
            assert_eq!(crate::desktop::is_tool(method), DESKTOP.contains(method), "{method}: DESKTOP and desktop::TOOLS agree");
            assert_eq!(crate::shell::is_tool(method), SHELL.contains(method), "{method}: SHELL and shell::TOOLS agree");
            assert!(!(crate::shell::is_tool(method) && ((crate::browser::is_app_action(action) || *method == "ask_muse") || crate::computer::is_tool(method))), "{method}: the shell is reachable only through the relay");
        }
    }

    #[test]
    fn big_screenshots_are_left_out() {
        let small = payload("ok".into(), Some("A".repeat(1000)));
        assert_eq!(small["image"].as_str().map(str::len), Some(1000));
        let big = payload("ok".into(), Some("A".repeat(MOST_IMAGE + 1)));
        assert!(big.get("image").is_none());
        assert!(big["text"].as_str().unwrap().contains("screenshot left out"));
        let error = request("read_tab", &json!({"error": "made up"})).unwrap();
        assert!(error.get("error").is_none(), "a caller cannot fake a tool error");
    }

    #[test]
    fn the_skill_never_holds_the_secret() {
        let section = skill_section("https://relay.example.workers.dev", false);
        assert!(section.contains("-H @\"$HOME/.muse-client/relay.headers\""));
        assert!(!section.contains("shell_run"), "the shell is not advertised while it is off");
        let with_shell = skill_section("https://relay.example.workers.dev", true);
        assert!(with_shell.contains("shell_run") && with_shell.contains("shell_poll") && !with_shell.contains("Bearer"));
        assert!(section.contains("https://relay.example.workers.dev/v1/call") && section.contains("/v1/status"));
        assert!(!section.contains("Bearer"), "the secret only ever comes from the file");
    }

}
