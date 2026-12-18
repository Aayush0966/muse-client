// What widgets keep, on this computer, per account: a small SQLite file in the
// account's own folder. Values only (the page never saves anything that looks
// like a secret); size-bounded; deleted with the account's folder.
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::time::{SystemTime, UNIX_EPOCH};

const MOST_STATE_BYTES: usize = 48_000;
const MOST_WIDGETS_PER_SCOPE: i64 = 400;

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

fn open(account: &str) -> Result<Connection, String> {
    let dir = crate::gateway::service::dir(account);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let db = Connection::open(dir.join("genui.db")).map_err(|e| e.to_string())?;
    db.execute_batch(
        "PRAGMA journal_mode=WAL;
         CREATE TABLE IF NOT EXISTS state (scope TEXT NOT NULL, widget TEXT NOT NULL, schema INTEGER NOT NULL, data TEXT NOT NULL, at INTEGER NOT NULL, PRIMARY KEY (scope, widget));",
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

/// A chat was deleted: its saved widget values go with it.
pub(super) fn forget_scope(account: &str, scope: &str) {
    if name_ok(scope, 80) {
        if let Ok(db) = open(account) {
            let _ = db.execute("DELETE FROM state WHERE scope = ?1", [scope]);
        }
    }
}
