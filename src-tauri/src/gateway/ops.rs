// The things the app does over a connection, each one or two gateway calls.
use std::time::Duration;
#[cfg(test)]
use std::time::Instant;

use serde::Deserialize;
use serde_json::{Value, json};

use super::chat::{self, Approval, Message};
use super::conn::Gateway;
use super::error::{Error, Kind, Result};

fn scope(mut params: Value, session: Option<&str>) -> Value {
    if let Some(session) = session {
        params["session_id"] = json!(session);
    }
    params
}

/// Recent messages (oldest first) and the newest sequence number.
pub async fn history(gateway: &Gateway, session: Option<&str>, limit: u32) -> Result<(Vec<Message>, i64)> {
    // Query parameters only; the server rejects extras such as transcript_mode.
    let reply = gateway.call("chat.history", scope(json!({"limit": limit}), session)).await?;
    Ok((chat::messages(&reply), chat::newest_seq(&reply)))
}

/// A file the user attached, as the page read it.
#[derive(Deserialize, Clone)]
pub struct Upload {
    pub name: String,
    pub mime: String,
    /// Base64, without a data: prefix.
    pub data: String,
}

pub const MOST_FILES: usize = 10;
/// The largest file that can be attached.
const MOST_FILE: usize = 50 * 1024 * 1024;
/// Files travel inside the message up to this much together; the rest are
/// written to the Muse computer first and only named in the message.
const INLINE_TOTAL: usize = 10 * 1024 * 1024;
const INLINE_FILE: usize = 8 * 1024 * 1024;
/// 512 KiB per write, as the website does it, in base64 characters.
const WRITE_CHUNK: usize = 699_052;

fn decoded_len(data: &str) -> usize {
    data.len() / 4 * 3 - data.bytes().rev().take_while(|b| *b == b'=').count().min(2)
}

fn check(upload: &Upload) -> Result<()> {
    let bad = |why: String| Error::failed("attach", why);
    let alphabet = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=');
    if upload.data.is_empty() || upload.data.len() % 4 != 0 || !upload.data.bytes().all(alphabet) {
        return Err(bad(format!("{} could not be read", upload.name)));
    }
    if decoded_len(&upload.data) > MOST_FILE {
        return Err(bad(format!("{} is larger than 50 MB", upload.name)));
    }
    Ok(())
}

fn mime_of(upload: &Upload) -> &str {
    let plain = |c: char| c.is_ascii_alphanumeric() || "/+-.".contains(c);
    let mime = upload.mime.as_str();
    if mime.contains('/') && mime.len() < 100 && mime.chars().all(plain) { mime } else { "application/octet-stream" }
}

/// Where a large attachment goes on the Muse computer.
fn upload_path(name: &str, unique: &str) -> String {
    let clean: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '_' }).collect();
    let clean = clean.trim_start_matches('.');
    let count = clean.chars().count();
    let clean: String = clean.chars().skip(count.saturating_sub(80)).collect();
    let (stem, extension) = match clean.rfind('.') {
        Some(dot) if dot > 0 => clean.split_at(dot),
        _ => (clean.as_str(), ""),
    };
    let stem = if stem.is_empty() { "file" } else { stem };
    format!("workspace/user/files/{stem}_{unique}{extension}")
}

async fn write_large(gateway: &Gateway, path: &str, data: &str) -> Result<()> {
    for (i, chunk) in data.as_bytes().chunks(WRITE_CHUNK / 4 * 4).enumerate() {
        // Only ASCII (checked), so any split is on a character.
        let text = std::str::from_utf8(chunk).map_err(|e| Error::failed("fs.write", e))?;
        let params = json!({"path": path, "data_base64": text, "overwrite": i == 0, "append": i != 0, "create_parent": i == 0});
        gateway.call_within("fs.write", params, Duration::from_secs(120)).await?;
    }
    Ok(())
}

/// The message as the server takes it: attachments first, then the text.
pub async fn items(gateway: &Gateway, text: &str, uploads: &[Upload]) -> Result<Vec<Value>> {
    if uploads.len() > MOST_FILES {
        return Err(Error::failed("attach", format!("at most {MOST_FILES} files at once")));
    }
    uploads.iter().try_for_each(check)?;
    let mut items = Vec::new();
    let mut inline = 0;
    for upload in uploads {
        let mime = mime_of(upload);
        let size = decoded_len(&upload.data);
        if size <= INLINE_FILE && inline + size <= INLINE_TOTAL {
            inline += size;
            let kind = if mime.starts_with("image/") { "image" } else { "file" };
            items.push(json!({"type": kind, "mime_type": mime, "data_base64": upload.data, "filename": upload.name}));
        } else {
            let path = upload_path(&upload.name, &super::conn::request_id()[..8]);
            write_large(gateway, &path, &upload.data).await?;
            items.push(json!({"type": "file_ref", "mime_type": mime, "path": path, "filename": upload.name}));
        }
    }
    if !text.is_empty() {
        items.push(json!({"type": "text", "text": text}));
    }
    if items.is_empty() {
        return Err(Error::failed("chat.stream", "nothing to send"));
    }
    Ok(items)
}

/// Send a message. Returns the sequence number that was newest before it, so
/// only later events count as the answer; without that it does not send.
pub async fn send(
    gateway: &Gateway,
    node_id: &str,
    session: Option<&str>,
    items: Vec<Value>,
    in_reply_to: Option<&str>,
) -> Result<i64> {
    let (_, baseline) = history(gateway, session, 1).await?;
    // A large body takes longer to arrive.
    let wait = if items.iter().any(|i| i["data_base64"].is_string()) { 180 } else { 60 };
    let mut body = json!({"items": items, "node_id": node_id, "capabilities": {}});
    if let Some(target) = in_reply_to {
        body["in_reply_to"] = json!(target);
    }
    // The reply stream only echoes the send and ends: wait for it to be
    // accepted, then drop it.
    let mut call = gateway.open("chat.stream", &scope(body, session))?;
    tokio::time::timeout(Duration::from_secs(wait), call.record())
        .await
        .map_err(|_| Error::new("chat.stream", Kind::Timeout, "the message was not acknowledged"))??;
    Ok(baseline)
}

/// Parameters for saving one widget's state where the agent reads it.
/// `base_version` is required by the backend (verified live 2026-12-20:
/// without it, HTTP 400 "missing field `base_version`" — the v0.2.17 bug,
/// every save was rejected and the agent read version 0 forever).
pub fn widget_state_params(widget_id: &str, state: &Value, base_version: i64) -> Value {
    json!({"widget_id": widget_id, "state": state, "base_version": base_version})
}

/// Save a widget's state to the backend durable store (widget.state).
/// Returns the backend reply: {applied, state:{data, version}}.
/// applied=false means base_version was stale; reply carries the
/// current version to retry with.
pub async fn widget_state_set(
    gateway: &Gateway,
    widget_id: &str,
    state: &Value,
    base_version: i64,
) -> Result<Value> {
    gateway.call("widgets.state.set", widget_state_params(widget_id, state, base_version)).await
}

/// Tell the agent a widget was submitted, the proper structured way:
/// a `widget_ref` item in chat.stream (verified live: accepted, creates
/// a message referencing the widget + its saved state). No fake visible
/// user text pretending the user typed the input.
pub async fn send_widget_ref(
    gateway: &Gateway,
    node_id: &str,
    session: Option<&str>,
    widget_id: &str,
    in_reply_to: Option<&str>,
) -> Result<i64> {
    let items = vec![json!({"type": "widget_ref", "widget_id": widget_id})];
    send(gateway, node_id, session, items, in_reply_to).await
}

/// Stop what Muse is doing in this chat.
pub async fn cancel(gateway: &Gateway, session: Option<&str>) -> Result<()> {
    gateway.call("chat.cancel", scope(json!({}), session)).await?;
    Ok(())
}

/// Start a side chat; returns its id.
pub async fn new_session(gateway: &Gateway) -> Result<String> {
    let params = json!({"method": "/api/session/start", "params": {"origin": "fresh", "lifecycle": "persistent"}});
    let reply = gateway.call("session.start", params).await?;
    reply["session_id"]
        .as_str()
        .or_else(|| reply["id"].as_str())
        .map(String::from)
        .ok_or_else(|| Error::failed("session.start", "no session id in the answer"))
}

pub async fn rename_session(gateway: &Gateway, session: &str, title: &str) -> Result<()> {
    gateway.call("session.rename", json!({"session_id": session, "title": title})).await?;
    Ok(())
}

pub async fn delete_session(gateway: &Gateway, session: &str) -> Result<()> {
    gateway.call("session.delete", json!({"method": "/api/session/delete", "session_id": session})).await?;
    Ok(())
}

/// Past messages matching `query`, newest first, in every chat.
pub async fn search(gateway: &Gateway, query: &str) -> Result<Vec<Value>> {
    let reply = gateway.call("chat.search", json!({"query": query, "limit": 20, "all_sessions": true})).await?;
    Ok(reply["hits"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|hit| {
            let session = &hit["session"];
            let side = session["is_thread"] == true;
            json!({
                "snippet": hit["snippet"],
                "role": hit["chat_event"]["role"],
                "at_ms": hit["chat_event"]["occurred_at_ms"],
                "message_id": hit["chat_event"]["message_id"],
                "session": if side { session["session_id"].clone() } else { Value::Null },
                "title": if side { session["title"].clone() } else { Value::Null },
            })
        })
        .collect())
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub async fn approvals(gateway: &Gateway) -> Result<Vec<Approval>> {
    Ok(chat::approvals(&gateway.call("egress.approvals", json!({})).await?, now_ms()))
}

/// Send the user's answer to an approval.
pub async fn decide(gateway: &Gateway, approval: &Approval, kind: &str, scope: Option<&str>) -> Result<()> {
    let option = approval
        .options
        .iter()
        .find(|o| o.kind == kind && o.scope.as_deref() == scope)
        .ok_or_else(|| Error::failed("egress.approval.decide", "that answer was not offered"))?;
    gateway.call("egress.approval.decide", approval.decision(option)).await?;
    Ok(())
}

fn skill_dir(name: &str) -> Result<String> {
    let safe = !name.is_empty() && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !safe {
        return Err(Error::failed("fs.write", "bad skill name"));
    }
    Ok(format!(".agents/skills/{name}"))
}

/// Put a skill where agent tools keep them on the Muse computer. `files` are
/// paths inside the skill's folder with their text.
pub async fn install_skill(gateway: &Gateway, name: &str, files: &[(String, String)]) -> Result<String> {
    let folder = skill_dir(name)?;
    for (file, text) in files {
        if file.split('/').any(|part| part.is_empty() || part == "..") {
            return Err(Error::failed("fs.write", "bad file name in skill"));
        }
        let path = format!("{folder}/{file}");
        gateway
            .call(
                "fs.write",
                json!({"path": path, "text": text, "overwrite": true, "append": false, "create_parent": true}),
            )
            .await?;
    }
    Ok(folder)
}

/// Which skill folders exist on the Muse computer.
pub async fn installed_skills(gateway: &Gateway) -> Result<Vec<String>> {
    match gateway.call("fs.list", json!({"path": ".agents/skills"})).await {
        Ok(reply) => Ok(reply["entries"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|e| e["name"].as_str().map(String::from))
            .collect()),
        Err(e) if e.kind == Kind::Status(404) => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

pub async fn remove_skill(gateway: &Gateway, name: &str) -> Result<()> {
    gateway.call("fs.delete", json!({"path": skill_dir(name)?, "recursive": true})).await?;
    Ok(())
}

/// Wait for an answer to a send (used by the live check; the app watches
/// history continuously instead).
#[cfg(test)]
pub async fn wait_for_reply(gateway: &Gateway, baseline: i64, wait: Duration) -> Result<Vec<Message>> {
    let end = Instant::now() + wait;
    while Instant::now() < end {
        let (messages, _) = history(gateway, None, 15).await?;
        let fresh: Vec<Message> = messages.into_iter().filter(|m| m.seq > baseline).collect();
        if fresh.iter().any(|m| chat::is_reply(m, baseline)) {
            return Ok(fresh);
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    Err(Error::new("chat.history", Kind::Timeout, "no reply"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widget_state_params_carry_id_state_and_base_version() {
        // Exact payload the backend accepts (live-verified): base_version
        // is required, session_id is not part of it.
        let p = widget_state_params("widget-abc", &json!({"value": "hi", "sent": true}), 3);
        assert_eq!(p, json!({"widget_id": "widget-abc", "state": {"value": "hi", "sent": true}, "base_version": 3}));
    }

    #[test]
    fn uploads_are_checked_and_named_safely() {
        let upload = |data: &str, mime: &str| Upload { name: "a".into(), mime: mime.into(), data: data.into() };
        assert!(check(&upload("aGk=", "text/plain")).is_ok());
        assert!(check(&upload("", "")).is_err());
        assert!(check(&upload("a b=", "")).is_err());
        assert_eq!(decoded_len("aGk="), 2);
        assert_eq!(mime_of(&upload("", "image/png")), "image/png");
        assert_eq!(mime_of(&upload("", "x\ny")), "application/octet-stream");
        assert_eq!(upload_path("../My photo.JPG", "ab"), "workspace/user/files/_My_photo_ab.JPG");
        assert_eq!(upload_path("...", "ab"), "workspace/user/files/file_ab");
        assert_eq!((WRITE_CHUNK / 4 * 4) % 4, 0);
    }
}
