// What Muse is doing right now, from the live subscription: its status line
// and the tools it runs on its own computer. History does not keep these, so
// the app keeps the tool list itself.
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Status codes that mean Muse is busy (from the website).
const BUSY: &[&str] = &["responding", "composing", "making_something", "working", "waiting_for_subagents", "compacting"];
/// Tool entries kept per account.
const MOST: usize = 300;
const MOST_TEXT: usize = 2000;

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
pub struct Activity {
    pub id: String,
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
    pub session: Option<String>,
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
    let text = text.trim();
    match text.char_indices().nth(MOST_TEXT) {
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

fn session_of(payload: &Value) -> Option<String> {
    (payload["is_thread"] == true).then(|| text(&payload["session_id"]).map(String::from)).flatten()
}

pub fn upsert(log: &mut Vec<Activity>, next: Activity) {
    match log.iter_mut().find(|a| a.id == next.id) {
        Some(found) => *found = next,
        None => log.push(next),
    }
    let over = log.len().saturating_sub(MOST);
    log.drain(..over);
}

fn tool(payload: &Value, done: bool, now: i64, log: &mut Vec<Activity>) -> Effect {
    let Some(id) = text(&payload["tool_id"]).or_else(|| text(&payload["message_id"])) else {
        return Effect::Nothing;
    };
    let mut entry = log.iter().find(|a| a.id == id).cloned().unwrap_or_else(|| Activity {
        id: id.to_string(),
        session: session_of(payload),
        at_ms: payload["started_at_ms"].as_i64().unwrap_or(now),
        source: "muse".into(),
        state: "running".into(),
        ..Activity::default()
    });
    let request = object(&payload["request"]);
    let result = object(&payload["result"]);
    if let Some(name) = text(&payload["name"]) {
        if entry.title.is_empty() {
            entry.title = text(&request["label"]).map(String::from).unwrap_or_else(|| pretty(name));
        }
    }
    if let Some(name) = text(&payload["name"]) {
        entry.name = name.to_string();
    }
    let detail = [&payload["summary"], &request["summary"], &request["detail"]]
        .into_iter()
        .find_map(text)
        .map(String::from)
        .or_else(|| {
            // No summary: show the arguments that say what it acted on.
            let parts: Vec<&str> = ["query", "url", "path", "file", "command", "pattern", "text", "title"]
                .into_iter()
                .filter_map(|key| text(&request[key]))
                .take(2)
                .collect();
            (!parts.is_empty()).then(|| parts.join(" · "))
        });
    if let Some(detail) = detail {
        entry.detail = short(&detail);
    }
    if entry.title.is_empty() {
        entry.title = "Tool".into();
    }
    if done {
        let failed = result["success"] == false;
        entry.state = if failed { "failed" } else { "done" }.into();
        entry.done_ms = Some(payload["completed_at_ms"].as_i64().unwrap_or(now));
        let output = [&result["error"], &result["summary"], &result["detail"], &result["output"], &result["text"], &result["message"]]
            .into_iter()
            .find_map(text);
        entry.output = output.map(short).unwrap_or_default();
    }
    upsert(log, entry);
    Effect::Show
}

/// Fold one record of `chat.subscribe` into the status and tool list.
pub fn apply(record: &Value, now: i64, status: &mut Option<Status>, log: &mut Vec<Activity>) -> Effect {
    let Some(event) = record["event"].as_str() else { return Effect::Nothing };
    let payload = &record["payload"];
    match event {
        "agent.status" => {
            let code = text(&payload["activity_code"]).unwrap_or_default();
            let words = text(&payload["activity_text"]).map(String::from);
            let session = session_of(payload);
            // Keep each new thinking line in the timeline, once.
            if BUSY.contains(&code) {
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
            *status = Some(Status {
                busy: BUSY.contains(&code),
                text: words.unwrap_or_else(|| pretty(code)),
                emoji: text(&payload["activity_emoji"]).map(String::from),
                at_ms: now,
                session,
            });
            Effect::Show
        }
        "delta.tool_start" => tool(payload, false, now, log),
        "delta.tool_done" => tool(payload, true, now, log),
        "model_lock.updated" => Effect::Nothing,
        _ => Effect::Read,
    }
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
        let status = status.unwrap();
        assert!(status.busy && status.session.is_none() && status.text == "Researching trails");
        assert_eq!(log.len(), 2);
        assert_eq!((log[0].source.as_str(), log[0].title.as_str()), ("think", "Researching trails"));
        assert_eq!((log[1].title.as_str(), log[1].detail.as_str(), log[1].name.as_str()), ("Web search", "hiking", "web_search"));
        assert_eq!((log[1].state.as_str(), log[1].output.as_str(), log[1].at_ms), ("failed", "offline", 5));
    }
}
