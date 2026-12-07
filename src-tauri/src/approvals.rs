// Things waiting for the user's yes or no: a tool set to "Ask", or an agent
// calling /ask. The request blocks the agent's bridge call until the user
// answers in the app or on the notification, and counts as "no" after two
// minutes. Only the app's own interface and notifications can answer.
use std::collections::VecDeque;
use std::sync::{Mutex, mpsc};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde_json::json;
use tauri::{AppHandle, Emitter, Manager};

const TIMEOUT: Duration = Duration::from_secs(120);
const MAX_PENDING: usize = 8;
const MAX_HISTORY: usize = 60;
/// A longer detail isn't fully readable in a notification, so it can only be
/// allowed from the app.
const NOTIFICATION_DETAIL: usize = 180;
const CHANGED_EVENT: &str = "approvals://changed";

#[derive(Serialize, Clone)]
pub(crate) struct Request {
    pub(crate) id: u64,
    pub(crate) account: Option<String>,
    pub(crate) title: String,
    /// Exactly what will happen: the command line, or the agent's question.
    pub(crate) detail: String,
    /// Set for tools, so "Always allow" can be offered.
    pub(crate) tool: Option<String>,
    pub(crate) at: u64,
}

#[derive(Serialize, Clone)]
pub(crate) struct Entry {
    pub(crate) account: Option<String>,
    pub(crate) text: String,
    pub(crate) outcome: &'static str,
    pub(crate) at: u64,
}

#[derive(Default)]
struct Inner {
    next: u64,
    pending: Vec<(Request, mpsc::SyncSender<bool>)>,
    history: VecDeque<Entry>,
}

#[derive(Default)]
pub(crate) struct Approvals(Mutex<Inner>);

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn changed(app: &AppHandle) {
    let _ = app.emit(CHANGED_EVENT, ());
    super::tabs::changed(app);
}

pub(crate) fn waiting(app: &AppHandle) -> bool {
    app.state::<Approvals>().0.lock().is_ok_and(|i| !i.pending.is_empty())
}

/// Add a line to the activity list (newest first).
pub(crate) fn record(app: &AppHandle, account: Option<&str>, text: String, outcome: &'static str) {
    if let Ok(mut inner) = app.state::<Approvals>().0.lock() {
        inner.history.push_front(Entry { account: account.map(String::from), text, outcome, at: now() });
        inner.history.truncate(MAX_HISTORY);
    }
    let _ = app.emit(CHANGED_EVENT, ());
}

/// Ask the user and wait for the answer. Never call it on the main thread.
pub(crate) fn ask(
    app: &AppHandle,
    account: Option<&str>,
    title: &str,
    detail: &str,
    tool: Option<&str>,
) -> Result<bool, String> {
    let (tx, rx) = mpsc::sync_channel(1);
    let request = {
        let state = app.state::<Approvals>();
        let mut inner = state.0.lock().map_err(|e| e.to_string())?;
        if inner.pending.len() >= MAX_PENDING {
            return Err("too many requests are already waiting for the user".into());
        }
        inner.next += 1;
        let request = Request {
            id: inner.next,
            account: account.map(String::from),
            title: title.to_string(),
            detail: detail.to_string(),
            tool: tool.map(String::from),
            at: now(),
        };
        inner.pending.push((request.clone(), tx));
        request
    };
    super::bridge::publish("approval", json!({"id": request.id, "account_id": account, "title": title}));
    changed(app);
    super::notify::approval(
        app,
        &request,
        request.detail.chars().count() <= NOTIFICATION_DETAIL,
    );
    let allowed = rx.recv_timeout(TIMEOUT);
    if allowed.is_err() {
        if let Ok(mut inner) = app.state::<Approvals>().0.lock() {
            inner.pending.retain(|(r, _)| r.id != request.id);
        }
        record(app, account, title.to_string(), "no answer");
        changed(app);
    }
    Ok(allowed.unwrap_or(false))
}

/// The user's answer. A request that already ended is ignored.
pub(crate) fn answer(app: &AppHandle, id: u64, allow: bool, always: bool) {
    let found = app.state::<Approvals>().0.lock().ok().and_then(|mut inner| {
        let at = inner.pending.iter().position(|(r, _)| r.id == id)?;
        Some(inner.pending.remove(at))
    });
    let Some((request, tx)) = found else { return };
    if allow && always {
        if let (Some(account), Some(tool)) = (&request.account, &request.tool) {
            super::agents::store_permission(app, account, tool, super::agents::Permission::Allow);
        }
    }
    let _ = tx.try_send(allow);
    record(
        app,
        request.account.as_deref(),
        request.title,
        if allow { "allowed" } else { "denied" },
    );
    changed(app);
}

#[tauri::command]
pub(crate) fn get_approvals(app: AppHandle) -> Result<serde_json::Value, String> {
    let state = app.state::<Approvals>();
    let inner = state.0.lock().map_err(|e| e.to_string())?;
    Ok(json!({
        "pending": inner.pending.iter().map(|(r, _)| r.clone()).collect::<Vec<_>>(),
        "history": inner.history,
    }))
}

#[tauri::command]
pub(crate) fn answer_approval(app: AppHandle, id: u64, allow: bool, always: bool) {
    answer(&app, id, allow, always);
}
