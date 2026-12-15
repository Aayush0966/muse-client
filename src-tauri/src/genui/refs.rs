// Results of tools the app ran for a chat, kept so a widget can show them by
// an id instead of Muse copying the text into the widget. Held in memory only,
// per account and chat, a few at a time, for a few hours. A widget asking for
// an id from another account or chat gets the same answer as for an unknown id.
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

const MOST_PER_CHAT: usize = 30;
const MOST_CHATS: usize = 40;
const LIFETIME: Duration = Duration::from_secs(6 * 3600);
/// A result is cut to this many characters (the tool result sent to Muse is cut too).
const MOST_CHARS: usize = 4000;

struct Ref {
    id: String,
    kind: String,
    text: String,
    at: Instant,
    at_ms: i64,
}

static REFS: LazyLock<Mutex<HashMap<String, VecDeque<Ref>>>> = LazyLock::new(Default::default);

fn bucket(account: &str, session: Option<&str>) -> String {
    format!("{account}|{}", session.unwrap_or("main"))
}

fn fresh_id() -> String {
    let mut bytes = [0u8; 5];
    if getrandom::fill(&mut bytes).is_err() {
        bytes = [7; 5];
    }
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!("r{hex}")
}

/// Keep one result; the id goes back to Muse beside it.
pub(crate) fn keep(account: &str, session: Option<&str>, kind: &str, text: &str) -> Option<String> {
    // A line or two is not worth a reference.
    if text.len() < 60 {
        return None;
    }
    let mut all = REFS.lock().ok()?;
    let key = bucket(account, session);
    if !all.contains_key(&key) && all.len() >= MOST_CHATS {
        // Drop the chat that was written to longest ago.
        let oldest = all.iter().min_by_key(|(_, q)| q.back().map(|r| r.at)).map(|(k, _)| k.clone());
        if let Some(k) = oldest {
            all.remove(&k);
        }
    }
    let queue = all.entry(key).or_default();
    queue.retain(|r| r.at.elapsed() < LIFETIME);
    while queue.len() >= MOST_PER_CHAT {
        queue.pop_front();
    }
    let id = fresh_id();
    let cut: String = text.chars().take(MOST_CHARS).collect();
    let at_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
    queue.push_back(Ref { id: id.clone(), kind: kind.chars().take(40).collect(), text: cut, at: Instant::now(), at_ms });
    Some(id)
}

/// A chat was deleted: its kept tool results go too.
pub(crate) fn forget(account: &str, session: Option<&str>) {
    if let Ok(mut all) = REFS.lock() {
        all.remove(&bucket(account, session));
    }
}

pub(crate) fn get(account: &str, session: Option<&str>, id: &str) -> Result<Value, String> {
    let all = REFS.lock().map_err(|_| "unavailable".to_string())?;
    let found = all.get(&bucket(account, session)).and_then(|q| q.iter().find(|r| r.id == id && r.at.elapsed() < LIFETIME));
    let Some(r) = found else {
        return Err("that data is unavailable: it expired or is not from this chat".into());
    };
    // Text that is JSON is handed over as data; anything else as the text it is.
    let value = serde_json::from_str::<Value>(&r.text).unwrap_or_else(|_| Value::String(r.text.clone()));
    Ok(json!({ "kind": r.kind, "value": value, "at": r.at_ms }))
}
