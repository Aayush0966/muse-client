// Things waiting for the user's yes or no: a tool set to "Ask", or an agent
// asking with the ask tool. The request blocks the tool call until the user
// answers in the app or on the notification, and counts as "no" after two
// minutes. Only the app's own interface and notifications can answer.
// The light chat adds Muse's own approvals (gateway/service.rs) to the same
// list; their answer goes back to the Muse server.
use std::sync::{Mutex, mpsc};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::json;
use tauri::{AppHandle, Emitter, Manager};

const TIMEOUT: Duration = Duration::from_secs(120);
const MAX_PENDING: usize = 8;
const CHANGED_EVENT: &str = "approvals://changed";

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ApprovalMode {
    #[default]
    Ask,
    Routine,
    /// Runtime-only full-access mode for pill sessions: auto-approves all
    /// non-destructive actions (safe commands, file edits/writes, desktop
    /// control, browser tools, non-destructive server actions) while still
    /// prompting for genuinely destructive or breaking actions.
    #[serde(skip)]
    NonDestructive,
    All,
}

impl ApprovalMode {
    pub(crate) fn auto_approves(self, routine: bool) -> bool {
        matches!(self, Self::All | Self::NonDestructive) || (self == Self::Routine && routine)
    }

    pub(crate) fn auto_approves_destructive(self) -> bool {
        self == Self::All
    }
}

#[derive(Serialize, Clone, PartialEq)]
pub(crate) struct Request {
    pub(crate) id: u64,
    pub(crate) account: Option<String>,
    pub(crate) title: String,
    /// Exactly what will happen: the command line, or the agent's question.
    pub(crate) detail: String,
    /// Set for tools, so "Always allow" can be offered.
    pub(crate) tool: Option<String>,
    /// Whether "Always" can be offered.
    pub(crate) always: bool,
    /// Whether "Allow for this session" can be offered: the screens send it as
    /// `always` (full shell, shell.rs). It is never saved.
    pub(crate) session: bool,
    /// A workflow's stop for the user (workflows/): only an answer to this very
    /// question counts, never a chat set to "Approve all".
    pub(crate) gate: bool,
    pub(crate) at: u64,
    /// When it stops waiting and counts as a no, in seconds; the cards count
    /// down to it. A Muse approval may have none.
    pub(crate) expires_at: Option<u64>,
}

/// What the user said to a question from a tool on this computer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Answer {
    No,
    Once,
    /// Yes, and the same request again this session (only when offered).
    Session,
}

/// Where an answer goes.
enum Reply {
    /// A tool call waiting on this computer.
    Local(mpsc::SyncSender<Answer>),
    /// An approval held by the Muse server.
    Muse(Box<crate::gateway::chat::Approval>),
}

#[derive(Default)]
struct Inner {
    next: u64,
    pending: Vec<(Request, Reply)>,
}

#[derive(Default)]
pub(crate) struct Approvals(Mutex<Inner>);

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// The user came to the app or left it: the pill shows a question only while
/// the app does not.
pub(crate) fn moved(app: &AppHandle) {
    crate::pill::sync_approvals(app);
    let _ = app.emit(CHANGED_EVENT, ());
}

fn changed(app: &AppHandle) {
    moved(app);
    super::tabs::changed(app);
    // The chats show these questions too.
    crate::gateway::service::publish_all(app);
}

/// Every request currently waiting for the user (local tools and Muse server).
pub(crate) fn pending(app: &AppHandle) -> Vec<Request> {
    app.state::<Approvals>()
        .0
        .lock()
        .map(|inner| inner.pending.iter().map(|(r, _)| r.clone()).collect())
        .unwrap_or_default()
}

/// Questions from tools on this computer waiting for `account`.
pub(crate) fn local_for(app: &AppHandle, account: &str) -> Vec<Request> {
    app.state::<Approvals>()
        .0
        .lock()
        .map(|inner| {
            inner
                .pending
                .iter()
                .filter(|(r, reply)| matches!(reply, Reply::Local(_)) && r.account.as_deref() == Some(account))
                .map(|(r, _)| r.clone())
                .collect()
        })
        .unwrap_or_default()
}

/// This request still waits for an answer.
pub(crate) fn is_waiting(app: &AppHandle, id: u64) -> bool {
    app.state::<Approvals>().0.lock().is_ok_and(|i| i.pending.iter().any(|(r, _)| r.id == id))
}

pub(crate) fn waiting(app: &AppHandle) -> bool {
    app.state::<Approvals>().0.lock().is_ok_and(|i| !i.pending.is_empty())
}

pub(crate) fn waiting_for(app: &AppHandle, account: &str) -> bool {
    app.state::<Approvals>()
        .0
        .lock()
        .is_ok_and(|i| i.pending.iter().any(|(request, _)| request.account.as_deref() == Some(account)))
}

/// Ask the user and wait for the answer. Never call it on the main thread.
pub(crate) fn ask(
    app: &AppHandle,
    account: Option<&str>,
    title: &str,
    detail: &str,
    tool: Option<&str>,
    auto_approve: bool,
) -> Result<bool, String> {
    if auto_approve {
        return Ok(true);
    }
    Ok(ask_with(app, account, title, detail, tool, false)? != Answer::No)
}

/// Like `ask`, never skipped, and the user may also answer "for this
/// session" when `session` is set.
pub(crate) fn ask_with(
    app: &AppHandle,
    account: Option<&str>,
    title: &str,
    detail: &str,
    tool: Option<&str>,
    session: bool,
) -> Result<Answer, String> {
    let (tx, rx) = mpsc::sync_channel(1);
    let request = {
        let state = app.state::<Approvals>();
        let mut inner = state.0.lock().map_err(|e| e.to_string())?;
        if inner.pending.iter().filter(|(q, r)| matches!(r, Reply::Local(_)) && !q.gate).count() >= MAX_PENDING {
            return Err("too many requests are already waiting for the user".into());
        }
        inner.next += 1;
        let request = Request {
            id: inner.next,
            account: account.map(String::from),
            title: title.to_string(),
            detail: detail.to_string(),
            tool: tool.map(String::from),
            always: tool.is_some() && account.is_some(),
            session,
            gate: false,
            at: now(),
            expires_at: Some(now() + TIMEOUT.as_secs()),
        };
        inner.pending.push((request.clone(), Reply::Local(tx)));
        request
    };
    changed(app);
    super::notify::approval(app, &request, true, true);
    let allowed = rx.recv_timeout(TIMEOUT);
    if allowed.is_err() {
        if let Ok(mut inner) = app.state::<Approvals>().0.lock() {
            inner.pending.retain(|(r, _)| r.id != request.id);
        }
        changed(app);
    }
    Ok(allowed.unwrap_or(Answer::No))
}

/// A workflow stops here until the user answers, the run is `stopped`, or
/// `wait` is over. `at` hears the question's id. Never on the main thread.
pub(crate) fn gate(
    app: &AppHandle,
    account: &str,
    title: &str,
    detail: &str,
    wait: Duration,
    stopped: &dyn Fn() -> bool,
    at: &mut dyn FnMut(u64),
) -> Result<bool, String> {
    let (tx, rx) = mpsc::sync_channel(1);
    let request = {
        let state = app.state::<Approvals>();
        let mut inner = state.0.lock().map_err(|e| e.to_string())?;
        inner.next += 1;
        let request = Request {
            id: inner.next,
            account: Some(account.to_string()),
            title: title.to_string(),
            detail: detail.to_string(),
            tool: None,
            always: false,
            session: false,
            gate: true,
            at: now(),
            expires_at: Some(now() + wait.as_secs()),
        };
        inner.pending.push((request.clone(), Reply::Local(tx)));
        request
    };
    at(request.id);
    changed(app);
    super::notify::approval(app, &request, true, true);
    let started = std::time::Instant::now();
    let answer = loop {
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(answer) => break Some(answer != Answer::No),
            Err(mpsc::RecvTimeoutError::Timeout) if !stopped() && started.elapsed() < wait => {}
            Err(_) => break None,
        }
    };
    if answer.is_none() {
        if let Ok(mut inner) = app.state::<Approvals>().0.lock() {
            inner.pending.retain(|(r, _)| r.id != request.id);
        }
        changed(app);
    }
    answer.ok_or_else(|| "nobody answered".to_string())
}

/// The user's answer. A request that already ended is ignored.
pub(crate) fn answer(app: &AppHandle, id: u64, allow: bool, always: bool) {
    let (request, reply) = {
        let state = app.state::<Approvals>();
        let Ok(mut inner) = state.0.lock() else { return };
        let Some(at) = inner.pending.iter().position(|(r, _)| r.id == id) else { return };
        match &inner.pending[at] {
            // Keep a server question visible until the decision succeeds.
            (request, Reply::Muse(approval)) => (request.clone(), Reply::Muse(approval.clone())),
            _ => inner.pending.remove(at),
        }
    };
    let tx = match reply {
        Reply::Local(tx) => tx,
        Reply::Muse(approval) => {
            if let Some(option) = approval.pick(allow, always).cloned() {
                answer_muse(app, request, *approval, option);
            } else if let Some(account) = &request.account {
                crate::notify::select(app, account);
            }
            return;
        }
    };
    if allow && always {
        if let (Some(account), Some(tool)) = (&request.account, &request.tool) {
            super::agents::store_permission(app, account, tool, super::agents::Permission::Allow);
        }
    }
    let reply = match (allow, always && request.session) {
        (false, _) => Answer::No,
        (true, true) => Answer::Session,
        (true, false) => Answer::Once,
    };
    let _ = tx.try_send(reply);
    changed(app);
}

/// Immediately approve any local tool requests already waiting for `account`
/// (called when the user switches a chat to Approve all).
pub(crate) fn approve_pending_local(app: &AppHandle, account: &str) {
    let senders: Vec<mpsc::SyncSender<Answer>> = {
        let state = app.state::<Approvals>();
        let Ok(mut inner) = state.0.lock() else { return };
        let mut approved = Vec::new();
        let mut i = 0;
        while i < inner.pending.len() {
            let matches = inner.pending[i].0.account.as_deref() == Some(account)
                && !inner.pending[i].0.gate
                && matches!(inner.pending[i].1, Reply::Local(_));
            if matches {
                if let (_, Reply::Local(tx)) = inner.pending.remove(i) {
                    approved.push(tx);
                }
            } else {
                i += 1;
            }
        }
        approved
    };
    if senders.is_empty() {
        return;
    }
    for tx in senders {
        let _ = tx.try_send(Answer::Once);
    }
    changed(app);
}

fn answer_muse(
    app: &AppHandle,
    request: Request,
    approval: crate::gateway::chat::Approval,
    option: crate::gateway::chat::Decision,
) {
    let account = request.account.clone().unwrap_or_default();
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(e) = crate::gateway::service::decide(
            &app, &account, &approval.id, &option.kind, option.scope.as_deref(), Some(&approval),
        ).await {
            crate::debug::error(&format!("Muse approval: {e}"));
            // The press may have come from a notification, with nothing else
            // on screen to say that it did not arrive.
            crate::notify::problem(&app, "Your answer did not reach Muse", "Open the chat to answer again.", &account);
        }
        changed(&app);
    });
}

/// The Muse approvals now waiting for `account`: add new ones, drop the ones
/// answered elsewhere.
pub(crate) fn sync_muse(app: &AppHandle, account: &str, waiting: &[crate::gateway::chat::Approval]) {
    let state = app.state::<Approvals>();
    let mut fresh = Vec::new();
    let mut dropped = false;
    if let Ok(mut inner) = state.0.lock() {
        let before = inner.pending.len();
        inner.pending.retain(|(request, reply)| match reply {
            Reply::Muse(a) => request.account.as_deref() != Some(account) || waiting.contains(a),
            Reply::Local(_) => true,
        });
        dropped = before != inner.pending.len();
        for approval in waiting {
            if inner.pending.iter().any(|(r, reply)| {
                r.account.as_deref() == Some(account) && matches!(reply, Reply::Muse(a) if a.id == approval.id)
            }) {
                continue;
            }
            inner.next += 1;
            let mut detail: Vec<String> = approval.details.iter().map(|(k, v)| format!("{k}: {v}")).collect();
            if !approval.summary.is_empty() {
                detail.insert(0, approval.summary.clone());
            }
            let request = Request {
                id: inner.next,
                account: Some(account.to_string()),
                title: approval.title.clone(),
                detail: detail.join("\n"),
                tool: None,
                always: approval.pick(true, true).is_some(),
                session: false,
                gate: false,
                at: now(),
                expires_at: approval.expires_at_ms.and_then(|ms| u64::try_from(ms / 1000).ok()),
            };
            inner.pending.push((request.clone(), Reply::Muse(Box::new(approval.clone()))));
            fresh.push((request, approval.once().is_some(), approval.pick(false, false).is_some()));
        }
    }
    if !fresh.is_empty() || dropped {
        changed(app);
    }
    for (request, allow, deny) in fresh {
        crate::notify::approval(app, &request, allow, deny);
    }
}

#[tauri::command]
pub(crate) fn get_approvals(app: AppHandle) -> Result<serde_json::Value, String> {
    let in_pill = crate::pill::asking(&app);
    let state = app.state::<Approvals>();
    let inner = state.0.lock().map_err(|e| e.to_string())?;
    Ok(json!({
        "pending": inner.pending.iter().map(|(r, _)| r.clone()).collect::<Vec<_>>(),
        // Being asked in the pill now, so the app need not call for it too.
        "in_pill": in_pill,
    }))
}

#[tauri::command]
pub(crate) fn answer_approval(app: AppHandle, id: u64, allow: bool, always: bool) {
    answer(&app, id, allow, always);
}
