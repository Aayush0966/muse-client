// The things the app does over a connection, each one or two gateway calls.
use std::time::Duration;
#[cfg(test)]
use std::time::Instant;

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

/// Send a message. Returns the sequence number that was newest before it, so
/// only later events count as the answer; without that it does not send.
pub async fn send(
    gateway: &Gateway,
    node_id: &str,
    session: Option<&str>,
    text: &str,
    in_reply_to: Option<&str>,
) -> Result<i64> {
    let (_, baseline) = history(gateway, session, 1).await?;
    let mut body = json!({"items": [{"type": "text", "text": text}], "node_id": node_id, "capabilities": {}});
    if let Some(target) = in_reply_to {
        body["in_reply_to"] = json!(target);
    }
    // The reply stream only echoes the send and ends: wait for it to be
    // accepted, then drop it.
    let mut call = gateway.open("chat.stream", &scope(body, session))?;
    tokio::time::timeout(Duration::from_secs(60), call.record())
        .await
        .map_err(|_| Error::new("chat.stream", Kind::Timeout, "the message was not acknowledged"))??;
    Ok(baseline)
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
