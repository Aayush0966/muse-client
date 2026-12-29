// What Muse is doing right now, from the live subscription: its status line
// and the tools it runs on its own computer. History does not keep these, so
// the app keeps the tool list itself.
use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Status codes that mean Muse is not running a task. Anything else the
/// backend reports is work: a new activity code must never read as "Ready"
/// while Muse is running (that was the sidebar bug).
/// Presence ("online", "available"…), pre-init ("pending_init"…), terminal,
/// and limit codes say the Muse is idle, booting, or blocked — not actively
/// working on a task.
const IDLE: &[&str] = &[
    "", "idle", "done", "ready", "complete", "completed", "finished", "stopped", "cancelled", "canceled", "error",
    "errored", "failed", "aborted", "interrupted", "succeeded", "success", "ended", "terminated", "online",
    "available", "connected", "offline", "away", "inactive", "asleep", "sleeping", "paused", "none", "null",
    "pending_init", "pending_initialization", "uninitialized", "not_initialized", "not_started", "standby",
    "disconnected", "suspended", "hibernating", "shutdown", "shut_down", "shutting_down", "not_found",
    "closed", "exited", "expired", "out_of_credits", "quota_exceeded", "rate_limited", "unknown",
];

/// Status words that only mean Muse is composing its reply (thinking, then
/// writing it out), not running a long background tool or subagent. Once the
/// reply finishes or goes silent with no streaming draft, these clear
/// instead of hanging for hours: a busy "Thinking" left under a finished
/// reply kept the Working indicator up long after the turn ended.
const RESPONDING: &[&str] = &["responding", "is_responding", "replying", "is_replying", "streaming", "thinking", "is_thinking"];

fn normal(word: &str) -> String {
    word.trim().trim_end_matches(['.', '…']).to_lowercase().replace([' ', '-'], "_")
}

pub fn code_busy(code: &str) -> bool {
    !IDLE.contains(&normal(code).as_str())
}

pub fn is_responding_word(word: &str) -> bool {
    RESPONDING.contains(&normal(word).as_str())
}

/// A status line whose words are only a presence or idle word ("Online",
/// "Ready") is not work either, whatever its code says.
pub fn status_busy(code: &str, words: Option<&str>) -> bool {
    code_busy(code) && words.is_none_or(code_busy)
}

/// The one status every surface shows, per chat and per account.
/// Derived in exactly one place (service::phase_of); the sidebar card,
/// header, tab dots, working bar and Stop button only render it.
#[derive(PartialEq, Debug, Clone, Copy)]
pub enum Phase {
    Idle,
    Working,
    WaitingInput,
    Reconnecting,
    Error,
}

impl Phase {
    pub fn as_str(self) -> &'static str {
        match self {
            Phase::Idle => "idle",
            Phase::Working => "working",
            Phase::WaitingInput => "waiting",
            Phase::Reconnecting => "reconnecting",
            Phase::Error => "error",
        }
    }
    /// Account roll-up: the most urgent chat wins.
    fn rank(self) -> u8 {
        match self {
            Phase::Working => 4,
            Phase::WaitingInput => 3,
            Phase::Reconnecting => 2,
            Phase::Error => 1,
            Phase::Idle => 0,
        }
    }
    pub fn worst(phases: impl IntoIterator<Item = Phase>) -> Phase {
        phases.into_iter().max_by_key(|p| p.rank()).unwrap_or(Phase::Idle)
    }
    pub fn active(self) -> bool {
        matches!(self, Phase::Working | Phase::WaitingInput)
    }
}

/// Derive one chat's phase from backend truth. Unknown/offline is
/// Reconnecting, never Ready; only a connected, quiet chat is Idle.
pub fn derive(connection: &str, working: bool, waiting: bool) -> Phase {
    match connection {
        "signed_out" | "expired" => Phase::Error,
        "offline" | "connecting" => Phase::Reconnecting,
        _ if waiting => Phase::WaitingInput,
        _ if working => Phase::Working,
        _ => Phase::Idle,
    }
}
/// Tool entries kept per account.
const MOST: usize = 300;
const MOST_TEXT: usize = 2000;
const MAX_DRAFTS: usize = 8;
const MAX_DRAFT_BYTES: usize = 256 * 1024;
/// A live streaming draft with no delta updates for this long is stale.
pub const DRAFT_ACTIVE_MS: i64 = 45_000;
/// An empty `delta.message_start` that never gets text chunks (e.g. hidden or
/// tool-only turn) expires quickly so it never holds the working indicator up.
pub const DRAFT_EMPTY_TTL_MS: i64 = 15_000;

#[derive(Default, Clone, Debug)]
struct SessionSeq {
    user: i64,
    assistant: i64,
    delta: i64,
}

/// Per-session sequence cursors for `chat.subscribe`: deduplicates replayed
/// user rows, assistant rows, and text deltas independently per chat session,
/// while NEVER dropping idempotent status/tool/approval/session updates.
#[derive(Default, Clone, Debug)]
pub struct SeqCursors {
    sessions: HashMap<Option<String>, SessionSeq>,
}

impl SeqCursors {
    /// Returns false when `record` repeats a sequence already processed on its
    /// session's message/delta cursor. Status and lifecycle events always pass.
    pub fn accept(&mut self, session: &Option<String>, record: &Value) -> bool {
        let Some(seq) = record["seq"].as_i64().filter(|s| *s > 0) else {
            return true;
        };
        let entry = self.sessions.entry(session.clone()).or_default();
        let cursor = match record["event"].as_str() {
            Some("message.user") => &mut entry.user,
            Some("message.assistant") => &mut entry.assistant,
            Some("delta.message_start" | "delta.text_append" | "delta.message_done") => &mut entry.delta,
            // agent.status, task.status, approvals.*, sessions.updated, tool
            // updates, etc. are idempotent state updates and may carry their
            // own seq space; never drop an idle transition.
            _ => return true,
        };
        if seq <= *cursor {
            return false;
        }
        *cursor = seq;
        true
    }
}

/// If `record` explicitly marks a non-thread session, return its `session_id`
/// so the caller can learn the account's main session id.
pub fn main_session_hint(record: &Value) -> Option<String> {
    let payload = &record["payload"];
    let not_thread = payload["is_thread"] == Value::Bool(false) || record["is_thread"] == Value::Bool(false);
    if !not_thread {
        return None;
    }
    text(&payload["session_id"]).or_else(|| text(&record["session_id"])).map(String::from)
}

/// Resolve which chat session a live record belongs to (`None` = main chat).
/// Handles both `payload.is_thread` and top-level `record.is_thread`, plus
/// events like `task.status` that send `session_id` without `is_thread`.
pub fn resolve_session(
    record: &Value,
    main_session_id: Option<&str>,
    is_known_thread: impl Fn(&str) -> bool,
) -> Option<String> {
    let payload = &record["payload"];
    let flag = payload["is_thread"].as_bool().or_else(|| record["is_thread"].as_bool());
    let sid = text(&payload["session_id"]).or_else(|| text(&record["session_id"]));
    match (flag, sid) {
        (Some(false), _) => None,
        (Some(true), Some(id)) => Some(id.to_string()),
        (Some(true), None) => None,
        (None, Some(id)) => {
            if main_session_id == Some(id) {
                None
            } else if is_known_thread(id) || main_session_id.is_some() {
                Some(id.to_string())
            } else {
                None
            }
        }
        (None, None) => None,
    }
}

/// An assistant reply currently streaming over `chat.subscribe`, overlaid onto
/// the chat view until `chat.history` delivers the finalized row.
#[derive(Clone, Debug, PartialEq)]
pub struct LiveDraft {
    pub id: String,
    pub norm_id: String,
    pub session: Option<String>,
    pub text: String,
    pub at_ms: i64,
    pub done: bool,
}

/// Whether a live draft is still actively streaming (unfinished and recently
/// updated on the delta stream).
pub fn draft_live(draft: &LiveDraft, now: i64) -> bool {
    if draft.done {
        return false;
    }
    let limit = if draft.text.trim().is_empty() { DRAFT_EMPTY_TTL_MS } else { DRAFT_ACTIVE_MS };
    now - draft.at_ms < limit
}

fn strip_control(text: &str) -> String {
    text.chars().filter(|&c| !matches!(c as u32, 0x00..=0x08 | 0x0b..=0x1f | 0x7f..=0x9f)).collect()
}

fn draft_wire_id(record: &Value) -> Option<&str> {
    let payload = &record["payload"];
    text(&payload["message_id"]).or_else(|| text(&record["message_id"])).or_else(|| text(&payload["id"]))
}

/// Fold a streaming delta event (`delta.message_start`, `delta.text_append`,
/// `delta.message_done`) into `drafts` using an already-resolved `session`.
pub fn apply_delta_in(
    record: &Value,
    session: Option<String>,
    now: i64,
    drafts: &mut Vec<LiveDraft>,
) -> Option<Effect> {
    let event = record["event"].as_str()?;
    if !matches!(event, "delta.message_start" | "delta.text_append" | "delta.message_done") {
        return None;
    }
    let payload = &record["payload"];
    if payload["role"].as_str() == Some("user") {
        return Some(Effect::Nothing);
    }
    let wire_id = draft_wire_id(record)?;
    let norm_id = super::chat::normalize_assistant_id(wire_id).to_string();
    let pos = drafts.iter().position(|d| d.session == session && d.norm_id == norm_id);
    let idx = match pos {
        Some(i) => i,
        None => {
            if drafts.len() >= MAX_DRAFTS {
                drafts.remove(0);
            }
            drafts.push(LiveDraft {
                id: wire_id.to_string(),
                norm_id,
                session,
                text: String::new(),
                at_ms: now,
                done: false,
            });
            drafts.len() - 1
        }
    };
    let draft = &mut drafts[idx];
    match event {
        "delta.message_start" => {
            draft.at_ms = now;
            Some(Effect::Show)
        }
        "delta.text_append" => {
            let chunk = payload["text"].as_str().unwrap_or("");
            if !draft.done && !chunk.is_empty() {
                let clean = strip_control(chunk);
                if draft.text.len() + clean.len() <= MAX_DRAFT_BYTES {
                    draft.text.push_str(&clean);
                }
                draft.at_ms = now;
                Some(Effect::Show)
            } else {
                Some(Effect::Nothing)
            }
        }
        "delta.message_done" => {
            if let Some(final_text) = payload["display_text"]
                .as_str()
                .or_else(|| payload["content"].as_str().filter(|s| !s.is_empty()))
            {
                let clean = strip_control(final_text);
                if clean.len() <= MAX_DRAFT_BYTES {
                    draft.text = clean;
                }
            }
            draft.done = true;
            draft.at_ms = now;
            Some(Effect::Read)
        }
        _ => None,
    }
}

#[cfg(test)]
pub fn apply_delta(record: &Value, now: i64, drafts: &mut Vec<LiveDraft>) -> Option<Effect> {
    let session = resolve_session(record, None, |_| false);
    apply_delta_in(record, session, now, drafts)
}

/// Overlay live streaming drafts onto `messages` for `session`, updating any
/// unfinished history row with the same normalized ID or appending a live draft
/// bubble when history hasn't returned the message yet.
#[cfg(test)]
pub fn merge_drafts(
    messages: &mut Vec<super::chat::Message>,
    drafts: &[LiveDraft],
    session: &Option<String>,
    stopped_before: impl Fn(i64) -> bool,
) {
    merge_drafts_with_prefix(&[], messages, drafts, session, stopped_before);
}

/// Like `merge_drafts`, when `messages` is only the mutable tail after an
/// immutable `done` `prefix` slice: deduplicates against `prefix` and computes
/// `next_seq` across `prefix` + `messages` without cloning `prefix`.
pub fn merge_drafts_with_prefix(
    prefix: &[super::chat::Message],
    messages: &mut Vec<super::chat::Message>,
    drafts: &[LiveDraft],
    session: &Option<String>,
    stopped_before: impl Fn(i64) -> bool,
) {
    let prefix_max_seq = prefix.iter().map(|m| m.seq).max().unwrap_or(0);
    for draft in drafts {
        if &draft.session != session || stopped_before(draft.at_ms) {
            continue;
        }
        let (clean, _, task_updates) = super::chat::split_requests(&draft.text);
        if clean.is_empty() && task_updates.is_empty() {
            continue;
        }
        if prefix.iter().any(|m| {
            m.role == "assistant"
                && !m.id.is_empty()
                && super::chat::normalize_assistant_id(&m.id) == draft.norm_id
        }) {
            continue;
        }
        if let Some(existing) = messages.iter_mut().find(|m| {
            m.role == "assistant"
                && !m.id.is_empty()
                && super::chat::normalize_assistant_id(&m.id) == draft.norm_id
        }) {
            if !existing.done {
                if clean.len() > existing.text.len() {
                    existing.text = clean;
                }
                if task_updates.len() > existing.task_updates.len() {
                    existing.task_updates = task_updates;
                }
            }
            continue;
        }
        let tail_max_seq = messages.iter().map(|m| m.seq).max().unwrap_or(0);
        let next_seq = prefix_max_seq.max(tail_max_seq) + 1;
        messages.push(super::chat::Message {
            seq: next_seq,
            id: draft.id.clone(),
            role: "assistant",
            text: clean,
            task_updates,
            at_ms: draft.at_ms,
            done: false,
            ..super::chat::Message::default()
        });
    }
}

/// Drop drafts whose authoritative finished message has landed in `messages`,
/// or drafts that have gone stale.
pub fn prune_drafts(drafts: &mut Vec<LiveDraft>, session: &Option<String>, messages: &[super::chat::Message], now: i64) {
    drafts.retain(|d| {
        let ttl = if d.text.trim().is_empty() { DRAFT_EMPTY_TTL_MS } else { DRAFT_ACTIVE_MS };
        if now - d.at_ms > ttl {
            return false;
        }
        if &d.session != session {
            return true;
        }
        let empty = d.text.trim().is_empty();
        !messages.iter().any(|m| {
            m.role == "assistant"
                && m.done
                && ((!m.id.is_empty() && super::chat::normalize_assistant_id(&m.id) == d.norm_id)
                    || ((d.done || empty) && m.at_ms + 5_000 >= d.at_ms))
        })
    });
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
pub struct Activity {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub muse_task: Option<u64>,
    /// None is the main chat.
    pub session: Option<String>,
    pub at_ms: i64,
    pub done_ms: Option<i64>,
    /// "muse" ran on its own computer, "app" on yours, "think" is a
    /// status line Muse showed while thinking.
    pub source: String,
    /// The raw tool name, when there is one.
    #[serde(default)]
    pub name: String,
    pub title: String,
    pub detail: String,
    /// "running", "done" or "failed".
    pub state: String,
    pub output: String,
}

#[derive(Serialize, Clone, PartialEq, Debug)]
pub struct Status {
    pub busy: bool,
    pub text: String,
    pub emoji: Option<String>,
    pub at_ms: i64,
    #[serde(skip)]
    pub code: String,
    #[serde(skip)]
    pub session: Option<String>,
}

impl Status {
    /// True when this status only says Muse is composing/streaming its final
    /// reply text ("is responding"), as opposed to running tools or subagents.
    pub fn is_responding(&self) -> bool {
        is_responding_word(&self.code) || is_responding_word(&self.text)
    }
}

/// What a live record means for the screen.
#[derive(PartialEq, Debug, Clone, Copy)]
pub enum Effect {
    Nothing,
    /// The status or a tool changed.
    Show,
    /// History or approvals have something new.
    Read,
}

pub fn short(text: &str) -> String {
    short_to(text, MOST_TEXT)
}

/// `short` with its own limit: an answer from the other Muse is read in full.
pub fn short_to(text: &str, most: usize) -> String {
    let text = text.trim();
    match text.char_indices().nth(most) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text.to_string(),
    }
}

/// "web_search" becomes "Web search".
fn pretty(name: &str) -> String {
    if name.eq_ignore_ascii_case("zeitgeist") {
        return "Meta search".into();
    }
    let words = name.replace(['_', '-'], " ");
    let mut chars = words.trim().chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => "Tool".into(),
    }
}

fn text(value: &Value) -> Option<&str> {
    value.as_str().map(str::trim).filter(|s| !s.is_empty())
}

/// Requests and results arrive as an object or as JSON in a string.
fn object(value: &Value) -> Value {
    match value {
        Value::String(s) => serde_json::from_str(s).unwrap_or(Value::Null),
        other => other.clone(),
    }
}

pub fn upsert(log: &mut Vec<Activity>, next: Activity) {
    match log.iter_mut().find(|a| a.id == next.id) {
        Some(found) => *found = next,
        None => log.push(next),
    }
    let over = log.len().saturating_sub(MOST);
    log.drain(..over);
}

fn tool(payload: &Value, session: Option<String>, done: bool, now: i64, log: &mut Vec<Activity>) -> Effect {
    let Some(id) = text(&payload["tool_id"]).or_else(|| text(&payload["message_id"])) else {
        return Effect::Nothing;
    };
    let mut entry = log.iter().find(|a| a.id == id).cloned().unwrap_or_else(|| Activity {
        id: id.to_string(),
        session,
        at_ms: payload["started_at_ms"].as_i64().unwrap_or(now),
        source: "muse".into(),
        state: "running".into(),
        ..Activity::default()
    });
    let request = object(&payload["request"]);
    let result = object(&payload["result"]);
    if let Some(id) = request["muse_task"].as_u64().filter(|id| *id > 0) {
        entry.muse_task = Some(id);
    }
    if let Some(name) = text(&payload["name"]) {
        if entry.title.is_empty() {
            entry.title = text(&request["label"]).map(String::from).unwrap_or_else(|| pretty(name));
        }
    }
    if let Some(name) = text(&payload["name"]) {
        entry.name = name.to_string();
    }
    // Muse's summary, then exactly what it ran or opened, one per line.
    let mut parts: Vec<&str> = [&payload["summary"], &request["summary"], &request["detail"]].into_iter().find_map(text).into_iter().collect();
    for key in ["command", "query", "url", "path", "file", "pattern", "text", "title"] {
        if key == "text" && matches!(entry.name.as_str(), "type" | "desktop_type") {
            continue;
        }
        if let Some(part) = text(&request[key]).filter(|part| !parts.contains(part)) {
            parts.push(part);
        }
    }
    if !parts.is_empty() {
        entry.detail = short(&parts.join("\n"));
    }
    if entry.title.is_empty() {
        entry.title = "Tool".into();
    }
    if done {
        let failed = result["success"] == false;
        entry.state = if failed { "failed" } else { "done" }.into();
        entry.done_ms = Some(payload["completed_at_ms"].as_i64().unwrap_or(now));
        let mut parts: Vec<&str> = Vec::new();
        for key in ["error", "summary", "detail", "output", "stdout", "stderr", "text", "message"] {
            if let Some(part) = text(&result[key]).filter(|part| !parts.contains(part)) {
                parts.push(part);
            }
        }
        entry.output = short(&parts.join("\n"));
    }
    upsert(log, entry);
    Effect::Show
}

/// Fold one record of `chat.subscribe` into the status and tool list, using an
/// already-resolved `session`.
pub fn apply_in(
    record: &Value,
    session: Option<String>,
    now: i64,
    status: &mut Option<Status>,
    log: &mut Vec<Activity>,
) -> Effect {
    let Some(event) = record["event"].as_str() else { return Effect::Nothing };
    let payload = &record["payload"];
    match event {
        "agent.status" => {
            let agent_state = text(&payload["status"]).unwrap_or_default();
            let code = text(&payload["activity_code"]).unwrap_or(agent_state);
            let words = text(&payload["activity_text"]).map(String::from);
            // A terminal or non-work status ("idle", "completed", "pending_init", ...)
            // always clears work even if an older activity_code rides along.
            let state_idle = !agent_state.is_empty() && !code_busy(agent_state);
            let busy = !state_idle && status_busy(code, words.as_deref());
            // Keep each new thinking line in the timeline, once.
            if busy {
                if let Some(words) = &words {
                    let last = log.iter().rev().find(|a| a.session == session);
                    if last.map(|a| (a.source.as_str(), a.title.as_str())) != Some(("think", words.as_str())) {
                        log.push(Activity {
                            id: format!("think-{now}-{}", log.len()),
                            session: session.clone(),
                            at_ms: now,
                            done_ms: Some(now),
                            source: "think".into(),
                            title: words.clone(),
                            state: "done".into(),
                            ..Activity::default()
                        });
                        let over = log.len().saturating_sub(MOST);
                        log.drain(..over);
                    }
                }
            }
            let effective = if state_idle { agent_state } else { code };
            *status = Some(Status {
                busy,
                text: words.unwrap_or_else(|| if effective.is_empty() { String::new() } else { pretty(effective) }),
                emoji: text(&payload["activity_emoji"]).map(String::from),
                at_ms: now,
                code: effective.to_string(),
                session,
            });
            Effect::Show
        }
        "task.status" => {
            let task_state = text(&payload["status"]).unwrap_or_default();
            let code = text(&payload["activity_code"]).unwrap_or(task_state);
            let words = text(&payload["activity_text"]).map(String::from);
            // A terminal or non-work task status ("completed", "failed", "pending_init", ...)
            // always ends work even if an older activity_code rides along.
            let task_idle = !task_state.is_empty() && !code_busy(task_state);
            let busy = !task_idle && status_busy(code, words.as_deref());
            let effective = if task_idle { task_state } else { code };
            *status = Some(Status {
                busy,
                text: words.unwrap_or_else(|| if effective.is_empty() { String::new() } else { pretty(effective) }),
                emoji: text(&payload["activity_emoji"]).map(String::from),
                at_ms: now,
                code: effective.to_string(),
                session,
            });
            if busy { Effect::Show } else { Effect::Read }
        }
        "delta.tool_start" => tool(payload, session, false, now, log),
        "delta.tool_done" => tool(payload, session, true, now, log),
        "model_lock.updated" => Effect::Nothing,
        _ => Effect::Read,
    }
}

#[cfg(test)]
pub fn apply(record: &Value, now: i64, status: &mut Option<Status>, log: &mut Vec<Activity>) -> Effect {
    let session = resolve_session(record, None, |_| false);
    apply_in(record, session, now, status, log)
}

/// Tool names that mean Muse is driving its own browser, not searching.
#[cfg(test)]
fn browser_tool(name: &str) -> bool {
    let name = name.to_lowercase();
    !name.contains("search")
        && (name.contains("browser") || name.contains("browse") || name.starts_with("navigate") || name == "open_url" || name.contains("computer_use"))
}

/// A record saying Muse started its own browser: the chat it did it in.
#[cfg(test)]
pub fn own_browser_in(record: &Value, session: Option<String>) -> Option<Option<String>> {
    let payload = &record["payload"];
    (record["event"] == "delta.tool_start" && text(&payload["name"]).is_some_and(browser_tool)).then_some(session)
}

#[cfg(test)]
pub fn own_browser(record: &Value) -> Option<Option<String>> {
    own_browser_in(record, resolve_session(record, None, |_| false))
}

/// Nothing is still running once Muse stopped.
pub fn settle(log: &mut [Activity], session: &Option<String>, now: i64) -> bool {
    let mut changed = false;
    for entry in log.iter_mut().filter(|a| a.source == "muse" && a.state == "running" && &a.session == session) {
        entry.state = "done".into();
        entry.done_ms = Some(now);
        changed = true;
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn status_and_tools_follow_the_live_records() {
        let (mut status, mut log) = (None, Vec::new());
        let mut see = |record: Value| apply(&record, 10, &mut status, &mut log);
        assert_eq!(see(json!({"type": "event", "event": "agent.status",
            "payload": {"activity_code": "working", "activity_text": "Researching trails", "is_thread": false, "session_id": "s"}})), Effect::Show);
        see(json!({"event": "delta.tool_start", "payload": {"tool_id": "t1", "name": "web_search", "request": "{\"summary\":\"hiking\"}", "started_at_ms": 5}}));
        see(json!({"event": "delta.tool_done", "payload": {"tool_id": "t1", "name": "web_search", "result": {"success": false, "error": "offline"}}}));
        assert_eq!(see(json!({"event": "delta.message_done", "payload": {}})), Effect::Read);
        see(json!({"event": "delta.tool_done", "payload": {"tool_id": "t2", "name": "shell",
            "request": {"summary": "Install ffmpeg", "command": "apt install ffmpeg"}, "result": {"stdout": "ok", "stderr": "warn"}}}));
        let status = status.unwrap();
        assert!(status.busy && status.session.is_none() && status.text == "Researching trails");
        assert_eq!(log.len(), 3);
        assert_eq!((log[0].source.as_str(), log[0].title.as_str()), ("think", "Researching trails"));
        assert_eq!((log[1].title.as_str(), log[1].detail.as_str(), log[1].name.as_str()), ("Web search", "hiking", "web_search"));
        assert_eq!((log[1].state.as_str(), log[1].output.as_str(), log[1].at_ms), ("failed", "offline", 5));
        assert_eq!((log[2].detail.as_str(), log[2].output.as_str()), ("Install ffmpeg\napt install ffmpeg", "ok\nwarn"));
    }
}

#[cfg(test)]
mod phase_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn unknown_activity_code_is_working_not_ready() {
        assert!(code_busy("waiting_for_browser"));
        assert!(code_busy("thinking"));
        assert!(!code_busy("idle"));
        assert!(!code_busy(""));
    }

    #[test]
    fn own_browser_is_noticed_but_search_is_not() {
        let start = |name: &str| json!({"event": "delta.tool_start", "payload": {"name": name, "tool_id": "t"}});
        assert_eq!(own_browser(&start("browser_task")), Some(None));
        assert_eq!(own_browser(&start("web_browse")), Some(None));
        assert_eq!(own_browser(&start("web_search")), None);
        assert_eq!(own_browser(&start("shell")), None);
    }

    #[test]
    fn presence_is_not_work() {
        assert!(!code_busy("online"));
        assert!(!code_busy("Online"));
        assert!(!code_busy(" available "));
        assert!(!status_busy("working", Some("online")));
        assert!(!status_busy("working", Some("Ready.")));
        assert!(status_busy("working", Some("Researching trails")));
        assert!(status_busy("thinking", None));
    }

    #[test]
    fn pending_init_and_lifecycle_codes_are_not_work() {
        for code in [
            "pending_init",
            "Pending init",
            "pending-init",
            "pending_initialization",
            "uninitialized",
            "not_initialized",
            "not_started",
            "shutdown",
            "not_found",
            "out_of_credits",
            "rate_limited",
            "disconnected",
            "standby",
        ] {
            assert!(!code_busy(code), "{code} must not count as working");
        }
        // agent.status with pending_init (or status overriding stale activity_code) is idle.
        let (mut status, mut log) = (None, Vec::new());
        apply(
            &json!({"event": "agent.status", "payload": {"activity_code": "pending_init"}}),
            1000,
            &mut status,
            &mut log,
        );
        assert!(!status.as_ref().unwrap().busy);
        assert!(log.is_empty(), "pending_init must not add a thinking step");

        apply(
            &json!({"event": "agent.status", "payload": {"status": "pending_init", "activity_code": "working"}}),
            1100,
            &mut status,
            &mut log,
        );
        assert!(!status.as_ref().unwrap().busy);

        // Legacy agent.status with only `status: "working"` still counts as busy.
        apply(
            &json!({"event": "agent.status", "payload": {"status": "working"}}),
            1200,
            &mut status,
            &mut log,
        );
        assert!(status.as_ref().unwrap().busy);

        // task.status with pending_init on subscribe is idle, not working.
        apply(
            &json!({"event": "task.status", "payload": {"status": "pending_init"}}),
            1300,
            &mut status,
            &mut log,
        );
        assert!(!status.as_ref().unwrap().busy);
    }

    #[test]
    fn offline_is_reconnecting_never_idle() {
        assert_eq!(derive("offline", false, false), Phase::Reconnecting);
        assert_eq!(derive("connecting", true, false), Phase::Reconnecting);
        assert_eq!(derive("expired", false, false), Phase::Error);
        assert_eq!(derive("online", false, false), Phase::Idle);
        assert_eq!(derive("online", true, false), Phase::Working);
        assert_eq!(derive("online", true, true), Phase::WaitingInput);
        assert!(!Phase::Reconnecting.active(), "reconnecting alone is not active work");
        assert!(Phase::Working.active());
        assert!(Phase::WaitingInput.active());
        assert!(!Phase::Idle.active());
        assert!(!Phase::Error.active());
    }

    #[test]
    fn account_rollup_multi_chat() {
        // One chat working, one idle: account is Working.
        assert_eq!(Phase::worst([Phase::Idle, Phase::Working]), Phase::Working);
        assert_eq!(Phase::worst([Phase::Idle, Phase::Idle]), Phase::Idle);
        assert_eq!(Phase::worst([Phase::Reconnecting, Phase::Idle]), Phase::Reconnecting);
        assert_eq!(Phase::worst([]), Phase::Idle);
    }

    #[test]
    fn seq_cursors_dedup_independently_by_session_and_never_drop_status() {
        let mut seqs = SeqCursors::default();
        let main = None;
        let side = Some("side-1".to_string());
        assert!(seqs.accept(&main, &json!({"event": "message.user", "seq": 10})));
        assert!(!seqs.accept(&main, &json!({"event": "message.user", "seq": 10})));
        // An assistant row with a smaller seq than user still passes.
        assert!(seqs.accept(&main, &json!({"event": "message.assistant", "seq": 5})));
        assert!(!seqs.accept(&main, &json!({"event": "message.assistant", "seq": 4})));
        // Live deltas have their own cursor too.
        assert!(seqs.accept(&main, &json!({"event": "delta.text_append", "seq": 50})));
        assert!(!seqs.accept(&main, &json!({"event": "delta.text_append", "seq": 50})));
        // A side chat with smaller seq numbers is never blocked by main chat.
        assert!(seqs.accept(&side, &json!({"event": "delta.text_append", "seq": 1})));
        assert!(seqs.accept(&side, &json!({"event": "message.assistant", "seq": 2})));
        // Status/task transitions are NEVER dropped even with lower or equal seqs.
        assert!(seqs.accept(&main, &json!({"event": "agent.status", "seq": 1})));
        assert!(seqs.accept(&main, &json!({"event": "agent.status", "seq": 1})));
        assert!(seqs.accept(&main, &json!({"event": "task.status", "seq": 1})));
        assert!(seqs.accept(&main, &json!({"event": "agent.status"})));
    }

    #[test]
    fn merge_drafts_with_prefix_matches_full_merge() {
        let prefix = vec![
            super::super::chat::Message { seq: 10, id: "u1".into(), role: "user", done: true, ..Default::default() },
            super::super::chat::Message { seq: 11, id: "msg-done".into(), role: "assistant", text: "done".into(), done: true, ..Default::default() },
        ];
        let drafts = vec![
            // Already landed in prefix: must be skipped, not duplicated.
            LiveDraft { id: "msg-done".into(), norm_id: "msg-done".into(), session: None, text: "done".into(), at_ms: 100, done: false },
            // New streaming draft: must get seq = 12 (prefix_max_seq + 1), not 1.
            LiveDraft { id: "msg-live".into(), norm_id: "msg-live".into(), session: None, text: "hello".into(), at_ms: 200, done: false },
        ];
        let mut full = prefix.clone();
        merge_drafts(&mut full, &drafts, &None, |_| false);
        let mut tail = Vec::new();
        merge_drafts_with_prefix(&prefix, &mut tail, &drafts, &None, |_| false);
        assert_eq!(tail.len(), 1);
        assert_eq!(tail[0].seq, 12);
        assert_eq!(tail[0].id, "msg-live");
        assert_eq!(&full[prefix.len()..], tail.as_slice());
    }

    #[test]
    fn task_status_completed_overrides_responding_and_resolves_side_session() {
        let rec = json!({
            "event": "task.status",
            "payload": {"status": "completed", "activity_code": "responding", "activity_text": "is responding", "session_id": "side-1"}
        });
        let session = resolve_session(&rec, Some("main-1"), |s| s == "side-1");
        assert_eq!(session.as_deref(), Some("side-1"));
        let (mut status, mut log) = (None, Vec::new());
        assert_eq!(apply_in(&rec, session, 1000, &mut status, &mut log), Effect::Read);
        let status = status.unwrap();
        assert!(!status.busy, "completed task must not stay busy");
        assert_eq!(status.session.as_deref(), Some("side-1"));
        assert!(!code_busy("errored"));
    }

    #[test]
    fn empty_draft_expires_quickly_and_prunes_on_finished_reply() {
        let mut drafts = Vec::new();
        apply_delta(&json!({"event": "delta.message_start", "payload": {"message_id": "hidden-1"}}), 1_000, &mut drafts);
        assert!(draft_live(&drafts[0], 5_000));
        assert!(!draft_live(&drafts[0], 1_000 + DRAFT_EMPTY_TTL_MS + 1));
        let done = vec![super::super::chat::Message {
            seq: 10,
            id: "visible-2".into(),
            role: "assistant",
            text: "Done boss".into(),
            at_ms: 1_500,
            done: true,
            ..Default::default()
        }];
        prune_drafts(&mut drafts, &None, &done, 2_000);
        assert!(drafts.is_empty(), "empty hidden draft pruned once a real finished reply lands");
    }

    #[test]
    fn live_tasks_become_visible_when_complete_without_executing_tools() {
        let mut draft = LiveDraft {
            id: "m7".into(), norm_id: "m7".into(), session: None, at_ms: 4, done: false,
            text: "```muse-tasks\n{\"id\":1,\"state\":\"working\",\"title\":\"Rename\"}".into(),
        };
        let mut msgs = Vec::new();
        merge_drafts(&mut msgs, &[draft.clone()], &None, |_| false);
        assert!(msgs.is_empty());
        draft.text.push_str("\n```\n```muse-app\n{\"tool\":\"open\"}\n```");
        merge_drafts(&mut msgs, &[draft.clone()], &None, |_| false);
        assert_eq!(msgs.len(), 1);
        assert!(msgs[0].requests.is_empty() && msgs[0].text.is_empty());
        assert_eq!(msgs[0].task_updates[0].state, "working");
        msgs[0].done = true;
        msgs[0].task_updates[0].state = "done".into();
        merge_drafts(&mut msgs, &[draft], &None, |_| false);
        assert_eq!(msgs[0].task_updates[0].state, "done");
    }

    #[test]
    fn live_deltas_stream_merge_and_prune_on_history_done() {
        let mut drafts = Vec::new();
        assert_eq!(
            apply_delta(&json!({"event": "delta.message_start", "payload": {"message_id": "assistant-msg-42"}}), 100, &mut drafts),
            Some(Effect::Show)
        );
        assert_eq!(
            apply_delta(&json!({"event": "delta.text_append", "payload": {"message_id": "assistant-msg-42", "text": "Hello "}}), 110, &mut drafts),
            Some(Effect::Show)
        );
        assert_eq!(
            apply_delta(&json!({"event": "delta.text_append", "payload": {"message_id": "42", "text": "world!\n```muse-app\n{\"tool\":\"open\"}"}}), 120, &mut drafts),
            Some(Effect::Show)
        );
        // Incomplete muse-app fence is stripped while streaming.
        let mut msgs = Vec::new();
        merge_drafts(&mut msgs, &drafts, &None, |_| false);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].text, "Hello world!");
        assert!(!msgs[0].done);

        // Matches unfinished history row by normalized id (without duplicating).
        let mut history_draft = vec![super::super::chat::Message {
            seq: 5,
            id: "42".into(),
            role: "assistant",
            text: "Hello".into(),
            done: false,
            ..Default::default()
        }];
        merge_drafts(&mut history_draft, &drafts, &None, |_| false);
        assert_eq!(history_draft.len(), 1);
        assert_eq!(history_draft[0].text, "Hello world!");

        // Finalizing triggers a history read, and finished history prunes the draft.
        assert_eq!(
            apply_delta(&json!({"event": "delta.message_done", "payload": {"message_id": "assistant-msg-42", "display_text": "Hello world!"}}), 130, &mut drafts),
            Some(Effect::Read)
        );
        let history_done = vec![super::super::chat::Message {
            seq: 5,
            id: "42".into(),
            role: "assistant",
            text: "Hello world!".into(),
            done: true,
            ..Default::default()
        }];
        prune_drafts(&mut drafts, &None, &history_done, 140);
        assert!(drafts.is_empty());
    }
}
