// The things a widget may ask the app to do. A fixed list, each argument
// checked again here (the page already checked), and every one that changes
// anything forced through the user's approval prompt: this path never uses
// the chat's "approve all" setting. Read-only tools run as they do for Muse.
use crate::approvals::ApprovalMode;
use crate::gateway::{apptools, service};
use serde_json::{Map, Value, json};
use std::collections::HashSet;
use std::sync::{LazyLock, Mutex};
use tauri::AppHandle;

/// Tool name, then the arguments that may be passed on, by kind.
const TOOLS: &[(&str, &[(&str, Kind)])] = &[
    ("read_file", &[("path", Kind::Text), ("offset", Kind::Number)]),
    ("list_dir", &[("path", Kind::Text), ("offset", Kind::Number)]),
    ("git_status", &[("repo", Kind::Text)]),
    ("git_diff", &[("repo", Kind::Text), ("path", Kind::Text), ("staged", Kind::Flag)]),
    ("run_command", &[("argv", Kind::List), ("command", Kind::Text), ("cwd", Kind::Text), ("timeout_secs", Kind::Number)]),
    ("write_file", &[("path", Kind::Text), ("content", Kind::Text)]),
    ("edit_file", &[("path", Kind::Text), ("old", Kind::Text), ("new", Kind::Text), ("all", Kind::Flag)]),
];

#[derive(Clone, Copy)]
enum Kind {
    Text,
    Number,
    Flag,
    List,
}

const MOST_TEXT: usize = 100_000;

/// One action at a time per account: a second click waits for the first answer.
static BUSY: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);

struct Busy(String);
impl Drop for Busy {
    fn drop(&mut self) {
        if let Ok(mut set) = BUSY.lock() {
            set.remove(&self.0);
        }
    }
}

fn tool_request(action: &Value) -> Result<Value, String> {
    let name = action["tool"].as_str().ok_or("no tool named")?;
    let (_, args) = TOOLS.iter().find(|(n, _)| *n == name).ok_or_else(|| format!("\"{}\" is not a tool a widget may ask for", name.chars().take(30).collect::<String>()))?;
    let mut request = Map::new();
    request.insert("tool".into(), json!(name));
    for (key, kind) in *args {
        let value = &action[*key];
        let ok = match kind {
            Kind::Text => value.as_str().is_some_and(|s| s.len() <= MOST_TEXT),
            Kind::Number => value.as_f64().is_some_and(f64::is_finite),
            Kind::Flag => value.is_boolean(),
            Kind::List => value.as_array().is_some_and(|a| a.len() <= 40 && a.iter().all(|v| v.as_str().is_some_and(|s| s.len() <= 400))),
        };
        if ok {
            request.insert((*key).into(), value.clone());
        }
    }
    if name == "run_command" && !request.contains_key("argv") && !request.contains_key("command") {
        return Err("run_command needs argv or command".into());
    }
    Ok(Value::Object(request))
}

/// Stopping a process is an ordinary `kill` through the computer tools, so it
/// shows the user the exact command and always asks.
fn kill_request(action: &Value) -> Result<Value, String> {
    let pid = action["pid"].as_u64().filter(|p| (2..=4_194_304).contains(p)).ok_or("kill_process needs a process id")?;
    if pid == u64::from(std::process::id()) {
        return Err("this app will not stop itself".into());
    }
    same_process(pid, action["name"].as_str())?;
    stop_command(pid)
}

/// The id may have been reused since the list was drawn: it must still be what the user saw.
#[cfg(target_os = "linux")]
fn same_process(pid: u64, name: Option<&str>) -> Result<(), String> {
    let Some(name) = name.filter(|n| !n.is_empty()) else { return Ok(()) };
    let now = std::fs::read_to_string(format!("/proc/{pid}/comm")).map_err(|_| "that process is gone".to_string())?;
    let now = now.trim();
    let short: String = name.chars().take(15).collect();
    if now != short && !name.starts_with(now) {
        return Err(format!("process {pid} is now \"{now}\", not \"{name}\". Refresh and try again."));
    }
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn same_process(_pid: u64, _name: Option<&str>) -> Result<(), String> {
    Ok(())
}

#[cfg(unix)]
fn stop_command(pid: u64) -> Result<Value, String> {
    Ok(json!({"tool": "run_command", "argv": ["kill", "-TERM", pid.to_string()]}))
}

#[cfg(not(unix))]
fn stop_command(_pid: u64) -> Result<Value, String> {
    Err("stopping a process from here works on Linux and macOS".into())
}

pub(super) async fn run(app: AppHandle, account: String, session: Option<String>, action: Value) -> Result<Value, String> {
    let request = match (action["tool"].is_string(), action["app"].as_str()) {
        (true, _) => tool_request(&action)?,
        (false, Some("kill_process")) => kill_request(&action)?,
        _ => return Err("not an action a widget may ask for".into()),
    };
    {
        let mut busy = BUSY.lock().map_err(|_| "busy".to_string())?;
        if !busy.insert(account.clone()) {
            return Err("another action is waiting for an answer; answer it first".into());
        }
    }
    let _busy = Busy(account.clone());
    let work = service::work_mode_of(&app, &account, session.as_deref());
    // Blocks while the user decides: a worker thread, never the async runtime.
    let outcome = tauri::async_runtime::spawn_blocking(move || apptools::run(&app, &account, &request, ApprovalMode::Ask, work))
        .await
        .map_err(|e| e.to_string())?;
    Ok(json!({ "ok": outcome.ok, "text": outcome.text }))
}
