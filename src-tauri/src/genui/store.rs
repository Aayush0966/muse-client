// What widgets keep, on this computer, per account: a small SQLite file in the
// account's own folder. Values only (the page never saves anything that looks
// like a secret); size-bounded; deleted with the account's folder.
use super::Pin;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use std::time::{SystemTime, UNIX_EPOCH};

const MOST_STATE_BYTES: usize = 48_000;
const MOST_WIDGETS_PER_SCOPE: i64 = 400;
const MOST_PINS: i64 = 60;
const MOST_SOURCE_BYTES: usize = 64_000;

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

fn open(account: &str) -> Result<Connection, String> {
    let dir = crate::gateway::service::dir(account);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let db = Connection::open(dir.join("genui.db")).map_err(|e| e.to_string())?;
    db.execute_batch(
        "PRAGMA journal_mode=WAL;
         CREATE TABLE IF NOT EXISTS state (scope TEXT NOT NULL, widget TEXT NOT NULL, schema INTEGER NOT NULL, data TEXT NOT NULL, at INTEGER NOT NULL, PRIMARY KEY (scope, widget));
         CREATE TABLE IF NOT EXISTS pins (id TEXT PRIMARY KEY, title TEXT NOT NULL, source TEXT NOT NULL, state TEXT NOT NULL, session TEXT, message TEXT NOT NULL, idx INTEGER NOT NULL, pos INTEGER NOT NULL, at INTEGER NOT NULL);",
    )
    .map_err(|e| e.to_string())?;
    Ok(db)
}

fn name_ok(text: &str, most: usize) -> bool {
    !text.is_empty() && text.len() <= most && text.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':' | '|' | '#'))
}

pub(super) fn load(account: &str, scope: &str) -> Result<Value, String> {
    if !name_ok(scope, 80) {
        return Err("bad scope".into());
    }
    let db = open(account)?;
    let mut query = db.prepare("SELECT widget, schema, data, at FROM state WHERE scope = ?1").map_err(|e| e.to_string())?;
    let rows = query
        .query_map([scope], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?, r.get::<_, i64>(3)?)))
        .map_err(|e| e.to_string())?;
    let mut out = serde_json::Map::new();
    for row in rows.flatten() {
        if let Ok(data) = serde_json::from_str::<Value>(&row.2) {
            out.insert(row.0, json!({ "s": row.1, "data": data, "at": row.3 }));
        }
    }
    Ok(Value::Object(out))
}

pub(super) fn save(account: &str, scope: &str, widget: &str, schema: i64, data: &str) -> Result<(), String> {
    if !name_ok(scope, 80) || !name_ok(widget, 200) {
        return Err("bad name".into());
    }
    if data.len() > MOST_STATE_BYTES {
        return Err("that state is too large to keep".into());
    }
    // Must be an object, never anything executable-looking: it is only ever parsed as JSON.
    if !serde_json::from_str::<Value>(data).is_ok_and(|v| v.is_object()) {
        return Err("state must be a JSON object".into());
    }
    let db = open(account)?;
    let count: i64 = db.query_row("SELECT COUNT(*) FROM state WHERE scope = ?1", [scope], |r| r.get(0)).map_err(|e| e.to_string())?;
    if count >= MOST_WIDGETS_PER_SCOPE {
        // Forget the least recently saved ones.
        db.execute("DELETE FROM state WHERE scope = ?1 AND widget IN (SELECT widget FROM state WHERE scope = ?1 ORDER BY at ASC LIMIT 50)", [scope]).map_err(|e| e.to_string())?;
    }
    db.execute(
        "INSERT INTO state (scope, widget, schema, data, at) VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT(scope, widget) DO UPDATE SET schema = ?3, data = ?4, at = ?5",
        params![scope, widget, schema, data, now()],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub(super) fn delete(account: &str, scope: &str, widget: &str) -> Result<(), String> {
    if !name_ok(scope, 80) || !name_ok(widget, 200) {
        return Err("bad name".into());
    }
    open(account)?.execute("DELETE FROM state WHERE scope = ?1 AND widget = ?2", params![scope, widget]).map_err(|e| e.to_string())?;
    Ok(())
}

/// A chat was deleted: its saved widget values go with it.
pub(super) fn forget_scope(account: &str, scope: &str) {
    if name_ok(scope, 80) {
        if let Ok(db) = open(account) {
            let _ = db.execute("DELETE FROM state WHERE scope = ?1", [scope]);
        }
    }
}

pub(super) fn pin(account: &str, session: Option<String>, message: &str, index: i64, title: &str, source: &str, state: &Value) -> Result<bool, String> {
    if source.len() > MOST_SOURCE_BYTES || !source.trim_start().starts_with(['{', '[']) {
        return Err("that widget cannot be pinned".into());
    }
    let state = serde_json::to_string(state).map_err(|e| e.to_string())?;
    if state.len() > MOST_STATE_BYTES {
        return Err("that widget's state is too large to pin".into());
    }
    if session.as_deref().is_some_and(|s| !name_ok(s, 120)) || !name_ok(message, 120) {
        return Err("bad name".into());
    }
    let db = open(account)?;
    let count: i64 = db.query_row("SELECT COUNT(*) FROM pins", [], |r| r.get(0)).map_err(|e| e.to_string())?;
    if count >= MOST_PINS {
        return Err(format!("the workspace holds {MOST_PINS} widgets; remove one first"));
    }
    // Pinning the same block twice keeps one.
    let same: Option<String> = db
        .query_row("SELECT id FROM pins WHERE message = ?1 AND idx = ?2 AND IFNULL(session, '') = ?3", params![message, index, session.clone().unwrap_or_default()], |r| r.get(0))
        .optional()
        .map_err(|e| e.to_string())?;
    if let Some(id) = same {
        db.execute("UPDATE pins SET source = ?2, state = ?3, title = ?4 WHERE id = ?1", params![id, source, state, title.chars().take(120).collect::<String>()]).map_err(|e| e.to_string())?;
        return Ok(true);
    }
    let mut bytes = [0u8; 6];
    getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
    let id: String = std::iter::once('p').chain(bytes.iter().flat_map(|b| format!("{b:02x}").chars().collect::<Vec<_>>())).collect();
    let pos: i64 = db.query_row("SELECT IFNULL(MAX(pos), 0) + 1 FROM pins", [], |r| r.get(0)).map_err(|e| e.to_string())?;
    db.execute(
        "INSERT INTO pins (id, title, source, state, session, message, idx, pos, at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![id, title.chars().take(120).collect::<String>(), source, state, session, message, index, pos, now()],
    )
    .map_err(|e| e.to_string())?;
    Ok(true)
}

pub(super) fn pins(account: &str) -> Result<Vec<Pin>, String> {
    let db = open(account)?;
    let mut query = db.prepare("SELECT id, title, source, state, session, message, idx, at FROM pins ORDER BY pos ASC").map_err(|e| e.to_string())?;
    let rows = query
        .query_map([], |r| {
            Ok(Pin {
                id: r.get(0)?,
                title: r.get(1)?,
                source: r.get(2)?,
                state: serde_json::from_str(&r.get::<_, String>(3)?).unwrap_or(Value::Null),
                session: r.get(4)?,
                message: r.get(5)?,
                index: r.get(6)?,
                at: r.get(7)?,
            })
        })
        .map_err(|e| e.to_string())?;
    Ok(rows.flatten().collect())
}

pub(super) fn edit(account: &str, pin: &str, title: Option<String>, state: Option<Value>) -> Result<(), String> {
    if !name_ok(pin, 40) {
        return Err("bad pin".into());
    }
    let db = open(account)?;
    if let Some(title) = title {
        db.execute("UPDATE pins SET title = ?2 WHERE id = ?1", params![pin, title.chars().take(120).collect::<String>()]).map_err(|e| e.to_string())?;
    }
    if let Some(state) = state {
        let text = serde_json::to_string(&state).map_err(|e| e.to_string())?;
        if text.len() > MOST_STATE_BYTES {
            return Err("that state is too large to keep".into());
        }
        db.execute("UPDATE pins SET state = ?2 WHERE id = ?1", params![pin, text]).map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub(super) fn remove(account: &str, pin: &str) -> Result<(), String> {
    if !name_ok(pin, 40) {
        return Err("bad pin".into());
    }
    open(account)?.execute("DELETE FROM pins WHERE id = ?1", [pin]).map_err(|e| e.to_string())?;
    Ok(())
}

pub(super) fn order(account: &str, ids: &[String]) -> Result<(), String> {
    let mut db = open(account)?;
    let tx = db.transaction().map_err(|e| e.to_string())?;
    for (i, id) in ids.iter().take(MOST_PINS as usize).enumerate() {
        if name_ok(id, 40) {
            tx.execute("UPDATE pins SET pos = ?2 WHERE id = ?1", params![id, i as i64]).map_err(|e| e.to_string())?;
        }
    }
    tx.commit().map_err(|e| e.to_string())
}
