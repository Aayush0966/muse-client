// Turning gateway events into what the chat page draws. History is the source
// of truth; nothing the server sends with text is dropped: a kind this file
// does not know is shown with its fallback text.
use serde::Serialize;
use serde_json::{Value, json};

#[derive(Serialize, Clone, PartialEq, Debug)]
pub struct File {
    /// sandbox://… or a media URL; fetched through the tunnel.
    pub path: String,
    /// "image", "audio", "video" or "file".
    pub kind: &'static str,
    pub name: String,
    pub mime: Option<String>,
    pub bytes: Option<u64>,
}

#[derive(Serialize, Clone, PartialEq, Debug)]
pub struct Choice {
    pub options: Vec<String>,
    pub selected: Option<String>,
}

#[derive(Serialize, Clone, PartialEq, Debug)]
pub struct Card {
    /// A card that is re-sent as it progresses keeps this id.
    pub id: Option<String>,
    pub kind: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub url: Option<String>,
    pub status: Option<String>,
}

#[derive(Serialize, Clone, PartialEq, Debug, Default)]
pub struct Message {
    pub seq: i64,
    pub id: String,
    /// "user" or "assistant".
    pub role: &'static str,
    pub text: String,
    pub at_ms: i64,
    /// False while the reply is still being written.
    pub done: bool,
    /// Muse wrote on its own, not in answer to anything.
    pub push: bool,
    pub reply_to: Option<String>,
    pub files: Vec<File>,
    pub choices: Vec<Choice>,
    pub card: Option<Card>,
    pub voices: Vec<String>,
    pub html: Option<String>,
}

/// Names arrive wrapped in Unicode isolates.
fn clean(value: &Value) -> Option<String> {
    let text = value.as_str()?.replace(['\u{2068}', '\u{2069}'], "");
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

fn first(values: &[&Value]) -> Option<String> {
    values.iter().find_map(|v| clean(v))
}

/// The media route for a sandbox path or media URL, or None if it is neither.
pub fn media_path(reference: &str) -> Option<String> {
    let relative = if let Some(rest) = reference.strip_prefix("sandbox://") {
        rest.to_string()
    } else if reference.starts_with("https://") || reference.starts_with("http://") {
        let url = url::Url::parse(reference).ok()?;
        url.path().strip_prefix("/media/raw/")?.to_string()
    } else {
        reference.to_string()
    };
    let relative = relative.trim_start_matches('/');
    let relative = relative.strip_prefix("media/raw/").unwrap_or(relative);
    let decoded = percent_encoding::percent_decode_str(relative).decode_utf8().ok()?;
    if decoded.is_empty() || decoded.split('/').any(|p| p == ".." || p == ".") || decoded.contains('\0') {
        return None;
    }
    let encoded: Vec<String> = decoded
        .split('/')
        .map(|p| percent_encoding::utf8_percent_encode(p, super::routes::KEEP).to_string())
        .collect();
    Some(format!("/media/raw/{}", encoded.join("/")))
}

pub fn file_name(path: &str) -> String {
    let bare = path.split(['?', '#']).next().unwrap_or(path).trim_end_matches('/');
    let name = bare.rsplit('/').next().unwrap_or(bare);
    let name = percent_encoding::percent_decode_str(name).decode_utf8_lossy().into_owned();
    if name.is_empty() { "file".into() } else { name }
}

fn kind_of(mime: Option<&str>, name: &str) -> &'static str {
    let family = mime.and_then(|m| m.split('/').next()).unwrap_or("");
    let extension = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match (family, extension.as_str()) {
        ("image", _) | ("", "png" | "jpg" | "jpeg" | "gif" | "webp") => "image",
        ("audio", _) | ("", "mp3" | "wav" | "ogg" | "m4a") => "audio",
        ("video", _) | ("", "mp4" | "webm" | "mov") => "video",
        _ => "file",
    }
}

fn add_file(files: &mut Vec<File>, item: &Value) {
    let path = match item {
        Value::String(s) => Some(s.as_str()),
        other => other["path"].as_str().or_else(|| other["variants"]["original"].as_str()),
    };
    let Some(path) = path else { return };
    let is_media = path.starts_with("sandbox://") || path.contains("/media/raw/");
    if !is_media || item["missing"] == Value::Bool(true) || media_path(path).is_none() {
        return;
    }
    if files.iter().any(|f| f.path == path) {
        return;
    }
    let mime = item["mime"].as_str().or_else(|| item["mime_type"].as_str()).map(String::from);
    let name = file_name(path);
    files.push(File {
        path: path.to_string(),
        kind: kind_of(mime.as_deref(), &name),
        name: first(&[&item["label"], &item["filename"]]).unwrap_or(name),
        mime,
        bytes: item["byte_len"].as_u64().or_else(|| item["bytes_len"].as_u64()),
    });
}

/// sandbox:// links written into text.
fn sandbox_links(text: &str) -> impl Iterator<Item = &str> {
    text.match_indices("sandbox://").map(|(start, _)| {
        let rest = &text[start..];
        let end = rest.find(|c: char| c.is_whitespace() || ")]\"'>".contains(c)).unwrap_or(rest.len());
        &rest[..end]
    })
}

/// Every downloadable file an event refers to.
fn files_of(event: &Value) -> Vec<File> {
    let payload = &event["payload"];
    let mut files = Vec::new();
    if let Some(data) = payload["data"].as_object() {
        for value in data.values() {
            match value {
                Value::Array(items) => items.iter().for_each(|i| add_file(&mut files, i)),
                Value::Object(o) if o.contains_key("path") || o.contains_key("variants") => {
                    add_file(&mut files, value)
                }
                _ => {}
            }
        }
    }
    for list in [&event["resources"], &payload["resources"], &payload["metadata"]["attachments"]] {
        for item in list.as_array().into_iter().flatten() {
            // Uploads from a phone name their file without a scheme.
            match item["path"].as_str() {
                Some(path) if !path.contains("://") && !path.starts_with('/') => {
                    let mut item = item.clone();
                    item["path"] = json!(format!("sandbox://{path}"));
                    add_file(&mut files, &item);
                }
                _ => add_file(&mut files, item),
            }
        }
    }
    for text in [&payload["fallback_text"], &payload["data"]["fallback_text"], &payload["display_text"], &payload["content"]] {
        for link in text.as_str().into_iter().flat_map(sandbox_links) {
            add_file(&mut files, &Value::from(link));
        }
    }
    files
}

/// Remove `[hatch_widget:…]` and `[image:… path]` placeholders.
fn strip_placeholders(text: &str, widgets: bool, uploads: bool) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        out.push_str(&rest[..open]);
        let tail = &rest[open..];
        let widget = tail.trim_start_matches('[');
        if widgets && tail.len() - widget.len() <= 2 && widget.starts_with("hatch_widget:") {
            if let Some(end) = widget.find(']') {
                rest = widget[end..].trim_start_matches(']');
                continue;
            }
        }
        let upload = uploads
            && ["[image:", "[video:", "[audio:", "[file:", "[document:"].iter().any(|p| tail.starts_with(p));
        if let Some(end) = tail.find(']').filter(|end| upload && tail[..*end].contains(' ')) {
            rest = &tail[end + 1..];
            continue;
        }
        out.push('[');
        rest = &tail[1..];
    }
    out.push_str(rest);
    out.trim().to_string()
}

/// The first `[title](https://…)` in a text.
fn markdown_link(text: &str) -> Option<(String, String)> {
    let open = text.find('[')?;
    let middle = open + text[open..].find("](")?;
    let end = middle + text[middle..].find(')')?;
    let url = &text[middle + 2..end];
    web_link(url).map(|url| (text[open + 1..middle].to_string(), url))
}

/// Only web addresses become links; a bare path belongs to muse.ai.
pub fn web_link(url: &str) -> Option<String> {
    let url = url.trim();
    if url.starts_with("https://") || url.starts_with("http://") {
        Some(url.to_string())
    } else if url.starts_with('/') && !url.starts_with("//") {
        Some(format!("https://muse.ai{url}"))
    } else {
        None
    }
}

fn voices(data: &Value) -> Vec<String> {
    data.as_object()
        .into_iter()
        .flat_map(|o| o.values())
        .filter_map(Value::as_array)
        .flatten()
        .filter_map(|v| {
            clean(v).or_else(|| first(&[&v["display_name"], &v["name"], &v["label"], &v["title"]]))
        })
        .collect()
}

fn card(payload: &Value) -> Option<Card> {
    let kind = payload["kind"].as_str().unwrap_or("card").to_string();
    let data = &payload["data"];
    let shown = clean(&payload["display_text"]).unwrap_or_default();
    let fallback = first(&[&payload["fallback_text"], &data["fallback_text"]]).unwrap_or_default();
    let link = markdown_link(&shown).or_else(|| markdown_link(&fallback));
    let linked = link.as_ref().map(|l| l.0.clone());
    let mut url = [&data["url"], &data["data"]["url"], &data["href"], &data["link"]]
        .iter()
        .find_map(|v| v.as_str().and_then(web_link))
        .or_else(|| link.map(|l| l.1));
    let (head, tail) = shown.split_once('\n').unwrap_or((shown.as_str(), ""));
    let mut title = linked
        .or_else(|| first(&[&data["title"], &data["display_name"], &data["name"]]))
        .unwrap_or_else(|| head.trim().to_string());
    let mut subtitle = first(&[&data["subtitle"], &data["summary"], &data["description"]])
        .or_else(|| (!tail.trim().is_empty()).then(|| tail.trim().to_string()));
    let mut status = None;
    match kind.as_str() {
        "browser_task" => {
            let site = &data["current_site"];
            // A "state" title is just the status again; the page says more.
            title = if data["activity_title_source"] == "state" {
                clean(&site["page_title"]).unwrap_or_default()
            } else {
                shown.clone()
            };
            if title.is_empty() {
                title = "Browser task".into();
            }
            subtitle = clean(&site["domain"]);
            status = first(&[&data["display_state"], &data["status"]]).map(|s| s.to_lowercase());
        }
        "space_build_completed" => {
            if !shown.is_empty() {
                title = shown.clone();
            }
        }
        _ => {}
    }
    if title.is_empty() {
        title = if !fallback.is_empty() { fallback.clone() } else { url.take()? };
    }
    // Keep the fallback text when it says more than the card does.
    if subtitle.is_none() && url.is_none() && fallback != title && !fallback.is_empty() {
        subtitle = Some(fallback);
    }
    Some(Card { id: clean(&payload["id"]), kind, title, subtitle, url, status })
}

fn message_id(event: &Value) -> String {
    first(&[&event["payload"]["message_id"], &event["message_id"]]).unwrap_or_default()
}

/// The quoted message, and whether the event points at itself (a push).
fn reply_relation(event: &Value) -> (Option<String>, bool) {
    let target = first(&[&event["reply_to_message_id"], &event["payload"]["reply_to_message_id"]]);
    match target {
        Some(t) if t == message_id(event) => (None, true),
        other => (other, false),
    }
}

fn presentation(event: &Value, mut message: Message) -> Option<Message> {
    let payload = &event["payload"];
    let data = &payload["data"];
    message.role = if payload["role"] == "user" { "user" } else { "assistant" };
    message.files = files_of(event);
    match payload["kind"].as_str() {
        Some("html") => message.html = data["html"].as_str().map(String::from),
        Some("voice_options") => message.voices = voices(data),
        _ => {}
    }
    let fallback = first(&[&payload["fallback_text"], &data["fallback_text"], &payload["display_text"]]);
    if message.files.is_empty() && message.html.is_none() {
        if !message.voices.is_empty() || payload["kind"] == "voice_options" {
            message.text = fallback.unwrap_or_else(|| "Muse offered a choice of voices.".into());
        } else {
            message.card = card(payload);
            if message.card.is_none() {
                message.text = fallback?;
            }
        }
    }
    Some(message)
}

pub fn to_message(event: &Value) -> Option<Message> {
    let name = event["event_name"].as_str()?;
    let payload = &event["payload"];
    if payload["visibility"] == "hidden" {
        return None;
    }
    let (reply_to, push) = reply_relation(event);
    let mut message = Message {
        seq: event["seq"].as_i64().unwrap_or(0),
        id: message_id(event),
        at_ms: [&event["occurred_at_ms"], &payload["display_text_updated_at_ms"], &event["display_text_updated_at_ms"]]
            .iter()
            .find_map(|v| v.as_i64())
            .unwrap_or(0),
        done: true,
        reply_to,
        ..Message::default()
    };
    if name == "delta.presentation" {
        return presentation(event, message);
    }
    let assistant = name == "message.assistant";
    message.role = if name == "message.user" || payload["role"] == "user" { "user" } else { "assistant" };
    message.push = assistant && push;
    message.done = !assistant || first(&[&payload["status"]]).is_some();
    let mut text = [&payload["display_text"], &payload["content"], &event["display_text"], &payload["fallback_text"]]
        .iter()
        .find_map(|v| v.as_str().filter(|s| !s.trim().is_empty()))
        .unwrap_or("")
        .replace(['\u{2068}', '\u{2069}'], "");
    message.files = files_of(event);
    let widgets = payload["widgets"].as_array().cloned().unwrap_or_default();
    let mut notes = Vec::new();
    for widget in &widgets {
        let options: Vec<String> = widget["data"]["options"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|o| clean(o).or_else(|| first(&[&o["label"], &o["text"], &o["title"]])))
            .collect();
        if widget["kind"] == "option" && !options.is_empty() {
            message.choices.push(Choice { options, selected: clean(&widget["state"]["data"]["selectedText"]) });
        } else if let Some(note) = clean(&widget["fallback_text"]) {
            notes.push(note);
        }
    }
    text = strip_placeholders(&text, !widgets.is_empty(), !message.files.is_empty());
    for note in notes {
        if !text.contains(&note) {
            text = format!("{text}\n\n{note}").trim().to_string();
        }
    }
    message.text = text;
    let empty = message.text.is_empty() && message.files.is_empty() && message.choices.is_empty();
    (!empty).then_some(message)
}

/// The messages of a history reply, oldest first.
pub fn messages(history: &Value) -> Vec<Message> {
    let mut out: Vec<Message> = history["chat_events"].as_array().into_iter().flatten().filter_map(to_message).collect();
    out.sort_by_key(|m| m.seq);
    out
}

pub fn newest_seq(history: &Value) -> i64 {
    history["chat_events"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| e["seq"].as_i64())
        .max()
        .unwrap_or(0)
}

/// A finished answer newer than `baseline`, as opposed to a push.
pub fn is_reply(message: &Message, baseline: i64) -> bool {
    message.role == "assistant" && message.seq > baseline && message.done && !message.push && !message.text.is_empty()
}

#[derive(Serialize, Clone, PartialEq, Debug)]
pub struct Decision {
    /// What goes back to the server.
    pub kind: String,
    pub label: String,
    pub scope: Option<String>,
}

#[derive(Serialize, Clone, PartialEq, Debug)]
pub struct Approval {
    pub id: String,
    pub title: String,
    pub summary: String,
    pub details: Vec<(String, String)>,
    pub expires_at_ms: Option<i64>,
    pub revision: Option<i64>,
    pub options: Vec<Decision>,
}

impl Approval {
    /// The parameters of egress.approval.decide for one of the options.
    pub fn decision(&self, option: &Decision) -> Value {
        let mut body = json!({"approval_id": self.id, "decision": option.kind, "notification_channel": "ui"});
        if let Some(revision) = self.revision {
            body["expected_message_revision"] = json!(revision);
        }
        if let Some(scope) = &option.scope {
            body["always_scope"] = json!(scope);
            if option.kind.starts_with("allow_always") {
                body["allow_always_scope"] = json!(scope);
            }
        }
        body
    }

    /// The option behind a plain Allow, "always allow", or Deny.
    pub fn pick(&self, allow: bool, always: bool) -> Option<&Decision> {
        let wanted = |d: &&Decision| {
            let kind = d.kind.as_str();
            if !allow {
                kind.starts_with("deny") || kind.starts_with("reject")
            } else {
                kind.starts_with("allow") && kind.contains("always") == always
            }
        };
        // "allow once" before a wider one, plain "deny" before others.
        self.options
            .iter()
            .find(|d| wanted(d) && (d.kind == "allow_once" || d.kind == "deny"))
            .or_else(|| self.options.iter().find(wanted))
    }
}

fn rows(list: &Value) -> Vec<(String, String)> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| Some((clean(&r["label"])?, clean(&r["value"])?)))
        .collect()
}

fn approval(a: &Value, now_ms: i64) -> Option<Approval> {
    if a["status"].as_str().is_some_and(|s| s != "pending") {
        return None;
    }
    let id = clean(&a["approval_id"])?;
    let expires = a["request_expires_at_ms"].as_i64().or_else(|| a["expires_at_ms"].as_i64()).filter(|v| *v > 0);
    if expires.is_some_and(|at| at <= now_ms) {
        return None;
    }
    let display = &a["display"];
    let host = clean(&a["host"]);
    let request = host.map(|h| {
        format!("{} {h}{}", a["method"].as_str().unwrap_or(""), a["path"].as_str().unwrap_or("")).trim().to_string()
    });
    let summary = first(&[
        &display["short_explanation"], &display["purpose_summary"], &display["rich_explanation"],
        &display["scope_summary"], &a["purpose_summary"], &a["short_explanation"], &a["rich_explanation"],
        &display["reason"], &a["reason"],
    ])
    .unwrap_or_default();
    let action = first(&[&display["action_description"], &display["action_label"], &a["action_description"], &a["action_label"]])
        .or_else(|| request.clone())
        .or_else(|| first(&[&display["display_name"], &a["display_name"]]))
        .unwrap_or_else(|| "Approval needed".into());
    let title = clean(&display["permission_question"]["text"])
        .map(|t| t.replace("{assistant}", "Muse"))
        .or_else(|| clean(&display["summary_title"]))
        .unwrap_or_else(|| action.clone());
    let mut details: Vec<(String, String)> = display["request_preview_document"]["blocks"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|b| rows(&b["rows"]))
        .collect();
    if details.is_empty() {
        details = rows(&display["detail_rows"]);
    }
    // Always say exactly what would be done.
    if details.is_empty() {
        details.push(("Action".into(), action.clone()));
        if let Some(request) = request {
            details.push(("Request".into(), request));
        }
    }
    let mut options: Vec<Decision> = a["decision_options"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|o| {
            let kind = clean(o).or_else(|| clean(&o["kind"]))?;
            Some(Decision {
                label: first(&[&o["label_text"], &o["label"]["kind"]]).unwrap_or_else(|| kind.replace('_', " ")),
                scope: first(&[&o["scope"], &o["label"]["scope"]]),
                kind,
            })
        })
        .collect();
    options.dedup_by(|a, b| a.kind == b.kind && a.scope == b.scope);
    if a.get("decision_options").is_none() {
        options = vec![
            Decision { kind: "allow_once".into(), label: "Allow".into(), scope: None },
            Decision { kind: "deny".into(), label: "Deny".into(), scope: None },
        ];
    }
    Some(Approval {
        id,
        title,
        summary,
        details,
        expires_at_ms: expires,
        revision: a["message_revision"].as_i64().filter(|v| *v >= 0),
        options,
    })
}

/// The approvals still waiting for an answer, from egress.approvals.
pub fn approvals(reply: &Value, now_ms: i64) -> Vec<Approval> {
    let list = reply["pending_approvals"].as_array().or_else(|| reply["pending"].as_array());
    let mut out: Vec<Approval> = Vec::new();
    for item in list.into_iter().flatten() {
        if let Some(next) = approval(item, now_ms) {
            out.retain(|a| a.id != next.id);
            out.push(next);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(role: &str, payload: Value) -> Value {
        let mut event = json!({"event_name": format!("message.{role}"), "seq": 5, "message_id": "m5", "payload": payload});
        event["payload"]["status"] = json!("completed");
        event
    }

    fn shown(kind: &str, text: &str, data: Value) -> Message {
        to_message(&json!({"event_name": "delta.presentation", "seq": 9, "message_id": "w9",
            "payload": {"kind": kind, "id": "w", "role": "assistant", "display_text": text, "data": data}}))
        .unwrap()
    }

    #[test]
    fn option_buttons_replace_their_placeholder() {
        let message = to_message(&said("assistant", json!({
            "display_text": "Which one?\n[[hatch_widget:w1]]",
            "widgets": [{"widget_id": "w1", "kind": "option", "data": {"options": ["Red", "Blue"]},
                         "state": {"data": {"selectedText": "Blue"}}}],
        })))
        .unwrap();
        assert_eq!(message.text, "Which one?");
        assert_eq!(message.choices[0].options, ["Red", "Blue"]);
        assert_eq!(message.choices[0].selected.as_deref(), Some("Blue"));
    }

    #[test]
    fn unknown_widgets_keep_their_fallback_text() {
        let message = to_message(&said("assistant", json!({
            "display_text": "[hatch_widget:w2]",
            "widgets": [{"widget_id": "w2", "kind": "slider", "fallback_text": "Pick a number from 1 to 5"}],
        })))
        .unwrap();
        assert_eq!(message.text, "Pick a number from 1 to 5");
        let unknown = shown("hologram", "", json!({"fallback_text": "A hologram"}));
        assert_eq!(unknown.card.unwrap().title, "A hologram");
    }

    #[test]
    fn files_and_uploads_are_found() {
        let image = shown("image", "Poster", json!({"images": [{"path": "sandbox://workspace/a b.png", "mime": "image/png", "byte_len": 3}]}));
        assert_eq!(image.files[0].kind, "image");
        assert!(image.card.is_none());
        let upload = to_message(&said("user", json!({
            "display_text": "[image:image/jpeg workspace/up.jpg] look",
            "metadata": {"attachments": [{"path": "workspace/up.jpg", "mime_type": "image/jpeg", "filename": "up.jpg"}]},
        })))
        .unwrap();
        assert_eq!(upload.text, "look");
        assert_eq!(upload.files[0].path, "sandbox://workspace/up.jpg");
    }

    #[test]
    fn every_presentation_kind_draws_something() {
        let link = shown("external_link", "[A book](https://example.com/b)", json!({"url": "https://example.com/b"}));
        assert_eq!(link.card.unwrap().title, "A book");
        let action = shown("internal_link_action_card", "x", json!({"title": "Connect Gmail", "subtitle": "Read mail", "data": {"url": "/connectors/gmail"}}));
        assert_eq!(action.card.unwrap().url.as_deref(), Some("https://muse.ai/connectors/gmail"));
        let task = shown("browser_task", "Task completed", json!({"activity_title_source": "state", "display_state": "completed", "current_site": {"domain": "a.com", "page_title": "Rooms"}}));
        let card = task.card.unwrap();
        assert_eq!((card.title.as_str(), card.status.as_deref()), ("Rooms", Some("completed")));
        let space = shown("space_build_completed", "Tracker", json!({"display_name": "Tracker", "summary": "Built"}));
        assert_eq!(space.card.unwrap().subtitle.as_deref(), Some("Built"));
        assert_eq!(shown("html", "", json!({"html": "<b>hi</b>"})).html.as_deref(), Some("<b>hi</b>"));
        let voice = shown("voice_options", "", json!({"voices": [{"name": "Ada"}, {"name": "Sol"}]}));
        assert_eq!(voice.voices, ["Ada", "Sol"]);
        let unsafe_link = shown("external_link", "Click", json!({"url": "javascript:alert(1)"}));
        assert!(unsafe_link.card.unwrap().url.is_none());
    }

    #[test]
    fn replies_are_told_apart_from_pushes_and_drafts() {
        let answer = to_message(&said("assistant", json!({"display_text": "done"}))).unwrap();
        assert!(is_reply(&answer, 4) && !is_reply(&answer, 5));
        let push = to_message(&said("assistant", json!({"display_text": "hey", "reply_to_message_id": "m5"}))).unwrap();
        assert!(push.push && !is_reply(&push, 0));
        let draft = to_message(&json!({"event_name": "message.assistant", "seq": 6, "payload": {"display_text": "wri"}})).unwrap();
        assert!(!draft.done && !is_reply(&draft, 0));
    }

    #[test]
    fn media_paths_cannot_climb() {
        assert_eq!(media_path("sandbox://workspace/a b.png").unwrap(), "/media/raw/workspace/a%20b.png");
        assert_eq!(media_path("https://x.metaaivm.com/media/raw/workspace/p").unwrap(), "/media/raw/workspace/p");
        assert!(media_path("sandbox://workspace/../etc").is_none());
        assert!(media_path("sandbox://workspace/%2e%2e/etc").is_none());
        assert!(media_path("https://evil.com/other").is_none());
    }

    #[test]
    fn approvals_list_only_what_waits() {
        let reply = json!({"pending_approvals": [
            {"approval_id": "a1", "status": "pending", "message_revision": 7,
             "display": {"permission_question": {"text": "Let {assistant} post?"},
                         "detail_rows": [{"label": "Host", "value": "api.github.com"}]},
             "decision_options": [{"kind": "allow_once", "label_text": "Allow once"},
                                  {"kind": "allow_always_scoped", "label_text": "Always", "label": {"scope": "destination_domain"}},
                                  {"kind": "deny", "label_text": "Deny"}]},
            {"approval_id": "old", "status": "pending", "request_expires_at_ms": 10},
            {"approval_id": "done", "status": "approved"},
        ]});
        let waiting = approvals(&reply, 1000);
        assert_eq!(waiting.len(), 1);
        let a = &waiting[0];
        assert_eq!(a.title, "Let Muse post?");
        assert_eq!(a.pick(true, false).unwrap().kind, "allow_once");
        assert_eq!(a.pick(false, false).unwrap().kind, "deny");
        let always = a.decision(a.pick(true, true).unwrap());
        assert_eq!(always["allow_always_scope"], "destination_domain");
        assert_eq!(always["expected_message_revision"], 7);
    }
}
