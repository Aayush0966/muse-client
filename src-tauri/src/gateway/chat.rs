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

/// Pure display data from Muse. A task update is never an app-tool request.
#[derive(Serialize, serde::Deserialize, Clone, PartialEq, Debug)]
#[serde(deny_unknown_fields)]
pub struct TaskUpdate {
    pub id: u32,
    pub title: String,
    pub state: String,
    #[serde(default)]
    pub note: String,
    pub progress: Option<u8>,
}

impl TaskUpdate {
    fn parse(value: Value) -> Option<Self> {
        let mut update: Self = serde_json::from_value(value).ok()?;
        if update.id == 0 || update.title.trim().is_empty()
            || !matches!(update.state.as_str(), "queued" | "working" | "blocked" | "done" | "failed" | "cancelled")
            || update.progress.is_some_and(|n| n > 100)
        {
            return None;
        }
        update.title = update.title.trim().chars().take(100).collect();
        update.note = update.note.trim().chars().take(320).collect();
        Some(update)
    }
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
    /// Backend widget id for an HTML widget, so its state can be saved
    /// where the agent reads it (widget.state), not only on this computer.
    pub widget_id: Option<String>,
    /// State the backend already holds for that widget.
    pub widget_state: Option<Value>,
    /// Backend state version, the base_version for the next save.
    pub widget_version: Option<i64>,
    /// Skills and tools the user asked for with this message.
    pub uses: Vec<String>,
    /// This message also carried the app's instructions to Muse.
    pub intro: bool,
    /// The app's answer to a tool request; not something the user typed.
    pub tool_result: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub task_updates: Vec<TaskUpdate>,
    /// Things Muse asked this app to do. Never sent to the page.
    #[serde(skip)]
    pub requests: Vec<Value>,
}

/// Wrappers the app adds around what it tells Muse, hidden again on screen.
pub const CONTEXT_OPEN: &str = "<muse-app-context>";
pub const CONTEXT_CLOSE: &str = "</muse-app-context>";
pub const USE_OPEN: &str = "<muse-app-use>";
pub const USE_CLOSE: &str = "</muse-app-use>";
pub const MODE_OPEN: &str = "<muse-app-mode>";
pub const MODE_CLOSE: &str = "</muse-app-mode>";
/// The last line of a message: which mode its chat is in.
pub const WORK_MARK: &str = "[W]";
pub const CHAT_MARK: &str = "[C]";
pub const PILL_MARK: &str = "[P]";
pub const RESULT_MARK: &str = "[muse-app result]";
/// The code block language Muse writes its requests in.
pub const FENCE: &str = "muse-app";
/// More than this in one message are ignored.
const MOST_REQUESTS: usize = 6;

/// Cut every `open…close` block out of `text`, returning their insides.
fn take_blocks(text: &mut String, open: &str, close: &str) -> Vec<String> {
    let mut inside = Vec::new();
    while let Some(start) = text.find(open) {
        let Some(length) = text[start..].find(close) else { break };
        inside.push(text[start + open.len()..start + length].trim().to_string());
        text.replace_range(start..start + length + close.len(), "");
    }
    *text = text.trim().to_string();
    inside
}

/// What the user sees of their own message, with the app's additions taken out.
fn strip_user(message: &mut Message) {
    if let Some(rest) = message.text.strip_prefix(RESULT_MARK) {
        message.tool_result = Some(rest.trim().to_string());
        message.text.clear();
        return;
    }
    message.intro = !take_blocks(&mut message.text, CONTEXT_OPEN, CONTEXT_CLOSE).is_empty();
    // Hide legacy access instructions and mode notes.
    take_blocks(&mut message.text, MODE_OPEN, MODE_CLOSE);
    if let Some(rest) = message
        .text
        .strip_suffix(PILL_MARK)
        .filter(|rest| rest.is_empty() || rest.ends_with('\n'))
    {
        message.text = rest.trim_end().to_string();
    }
    for mark in [WORK_MARK, CHAT_MARK] {
        if let Some(rest) = message.text.strip_suffix(mark).filter(|rest| rest.is_empty() || rest.ends_with('\n')) {
            message.text = rest.trim_end().to_string();
            break;
        }
    }
    for block in take_blocks(&mut message.text, USE_OPEN, USE_CLOSE) {
        // Each line names one thing in quotes.
        message.uses.extend(block.lines().filter_map(|l| l.split('"').nth(1).map(String::from)));
    }
}

/// Stable key for an assistant message across live delta events and stored
/// history rows (strips the `assistant-msg-` wire prefix when present).
pub fn normalize_assistant_id(id: &str) -> &str {
    id.strip_prefix("assistant-msg-").filter(|rest| !rest.is_empty()).unwrap_or(id)
}

/// Only complete, top-level Muse fences are meaningful. Separate display
/// updates from executable requests at the parser, including in live drafts.
pub(super) fn split_requests(text: &str) -> (String, Vec<Value>, Vec<TaskUpdate>) {
    let mut updates = Vec::new();
    let mut rest = String::new();
    let mut requests = Vec::new();
    // (opening marks, language). Leave ordinary code samples intact.
    let mut open: Option<(String, &str)> = None;
    let mut body = String::new();
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim();
        match &open {
            None => {
                let marks: String = trimmed.chars().take_while(|c| *c == '`' || *c == '~').collect();
                if marks.len() >= 3 {
                    let language = trimmed[marks.len()..].trim();
                    open = Some((marks, language));
                    if matches!(language, FENCE | "muse-tasks") {
                        continue;
                    }
                }
                rest.push_str(line);
            }
            Some((marks, language)) => {
                let closes = trimmed.starts_with(marks.as_str()) && trimmed.chars().all(|c| marks.starts_with(c));
                if !matches!(*language, FENCE | "muse-tasks") {
                    // Another language's block, even one showing ours inside.
                    rest.push_str(line);
                } else if !closes {
                    body.push_str(line);
                } else if *language == "muse-tasks" {
                    if body.len() <= 32_768 && updates.len() < 32 {
                        if let Ok(value) = serde_json::from_str::<Value>(body.trim()) {
                            let rows = match value {
                                Value::Array(rows) => rows,
                                row => vec![row],
                            };
                            let remaining = 32 - updates.len();
                            updates.extend(rows.into_iter().take(remaining).filter_map(TaskUpdate::parse));
                        }
                    }
                    body.clear();
                } else {
                    match serde_json::from_str::<Value>(body.trim()) {
                        Ok(Value::Array(items)) => requests.extend(items),
                        Ok(item) => requests.push(item),
                        // Say so back to Muse rather than dropping it.
                        Err(e) => requests.push(json!({"tool": "", "error": format!("not valid JSON: {e}")})),
                    }
                    body.clear();
                }
                if closes {
                    open = None;
                }
            }
        }
    }
    requests.truncate(MOST_REQUESTS);
    (rest.trim().to_string(), requests, updates)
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

/// A list widget as Markdown: its title, then one line per row. Rows are
/// plain strings or objects with a label and an optional detail.
fn list_markdown(data: &Value) -> Option<String> {
    let rows = [&data["items"], &data["rows"], &data["entries"], &data["list"]].into_iter().find_map(Value::as_array)?;
    let lines: Vec<String> = rows
        .iter()
        .filter_map(|row| {
            let label = clean(row).or_else(|| first(&[&row["title"], &row["label"], &row["text"], &row["name"], &row["value"]]))?;
            let detail = first(&[&row["subtitle"], &row["description"], &row["detail"], &row["note"]]);
            let done = row["checked"].as_bool().or(row["done"].as_bool());
            let mark = match done {
                Some(true) => "[x] ",
                Some(false) => "[ ] ",
                None => "",
            };
            Some(match detail {
                Some(d) => format!("- {mark}{label} — {d}"),
                None => format!("- {mark}{label}"),
            })
        })
        .collect();
    if lines.is_empty() {
        return None;
    }
    let title = first(&[&data["title"], &data["heading"]]).map(|t| format!("**{t}**\n\n")).unwrap_or_default();
    Some(format!("{title}{}", lines.join("\n")))
}

/// The media route for a sandbox path or media URL, or None if it is neither.
pub fn media_path(reference: &str) -> Option<String> {
    let reference = reference.trim();
    let relative = if let Some(rest) = reference.strip_prefix("sandbox://") {
        rest.to_string()
    } else if reference.starts_with("https://") || reference.starts_with("http://") {
        let url = url::Url::parse(reference).ok()?;
        url.path().strip_prefix("/media/raw/")?.to_string()
    } else if reference.contains("://") || reference.starts_with("data:") || reference.starts_with("javascript:") {
        return None;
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
        ("image", _) | ("", "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "avif" | "ico" | "jfif") => "image",
        ("audio", _) | ("", "mp3" | "wav" | "ogg" | "m4a" | "flac" | "opus" | "aac") => "audio",
        ("video", _) | ("", "mp4" | "webm" | "mov" | "mkv") => "video",
        _ => "file",
    }
}

/// Muse labels files like "Quarterly report"; the extension says how to
/// open them, so take it from the path when the label lacks it.
fn keep_extension(label: String, name: &str) -> String {
    match name.rsplit_once('.') {
        Some((_, ext)) if !ext.is_empty() && ext.len() <= 8 => {
            let ends = label.to_ascii_lowercase().ends_with(&format!(".{}", ext.to_ascii_lowercase()));
            if ends { label } else { format!("{label}.{ext}") }
        }
        _ => label,
    }
}

fn extract_item_path(item: &Value) -> Option<&str> {
    match item {
        Value::String(s) => Some(s.as_str()),
        other => [
            &other["path"],
            &other["file_path"],
            &other["image_path"],
            &other["media_path"],
            &other["variants"]["original"],
            &other["variants"]["large"],
            &other["variants"]["medium"],
            &other["variants"]["default"],
            &other["variants"]["preview"],
            &other["image_url"],
            &other["media_url"],
            &other["src"],
            &other["url"],
            &other["uri"],
        ]
        .into_iter()
        .find_map(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty())),
    }
}

fn add_file(files: &mut Vec<File>, item: &Value) {
    add_file_with_hint(files, item, false);
}

fn add_file_with_hint(files: &mut Vec<File>, item: &Value, hint_image: bool) {
    let Some(raw_path) = extract_item_path(item) else { return };
    if item["missing"] == Value::Bool(true) {
        return;
    }
    let mime = item["mime"]
        .as_str()
        .or_else(|| item["mime_type"].as_str())
        .or_else(|| item["content_type"].as_str())
        .map(String::from);
    let raw_name = file_name(raw_path);
    let mut detected_kind = kind_of(mime.as_deref(), &raw_name);
    if detected_kind == "file" && hint_image {
        detected_kind = "image";
    }

    let normalized_path = if raw_path.starts_with("sandbox://") || raw_path.contains("/media/raw/") {
        if media_path(raw_path).is_none() {
            return;
        }
        raw_path.to_string()
    } else if raw_path.starts_with("workspace/") || raw_path.starts_with("/workspace/") {
        let candidate = format!("sandbox://{}", raw_path.trim_start_matches('/'));
        if media_path(&candidate).is_none() {
            return;
        }
        candidate
    } else if raw_path.starts_with("local://") {
        if detected_kind != "image" {
            return;
        }
        raw_path.to_string()
    } else if (raw_path.starts_with("https://") || raw_path.starts_with("http://")) && detected_kind == "image" {
        if url::Url::parse(raw_path).is_err() {
            return;
        }
        raw_path.to_string()
    } else {
        return;
    };

    if files.iter().any(|f| f.path == normalized_path) {
        return;
    }
    let name = file_name(&normalized_path);
    files.push(File {
        path: normalized_path,
        kind: detected_kind,
        name: first(&[&item["label"], &item["filename"], &item["alt"], &item["caption"]])
            .map(|label| keep_extension(label, &name))
            .unwrap_or(name),
        mime,
        bytes: item["byte_len"]
            .as_u64()
            .or_else(|| item["bytes_len"].as_u64())
            .or_else(|| item["size"].as_u64()),
    });
}

/// sandbox:// or local:// links written into text.
fn media_links_in_text<'a>(text: &'a str, scheme: &'static str) -> impl Iterator<Item = &'a str> {
    text.match_indices(scheme).map(|(start, _)| {
        let rest = &text[start..];
        let end = rest.find(|c: char| c.is_whitespace() || ")]\"'>".contains(c)).unwrap_or(rest.len());
        &rest[..end]
    })
}

/// Every downloadable file an event refers to.
fn files_of(event: &Value) -> Vec<File> {
    let payload = &event["payload"];
    let image_event = payload["kind"] == "image";
    let mut files = Vec::new();
    if let Some(data) = payload["data"].as_object() {
        add_file_with_hint(&mut files, &payload["data"], image_event);
        for (key, value) in data {
            let key_is_image = image_event || matches!(key.as_str(), "image" | "images" | "photo" | "photos" | "media");
            match value {
                Value::Array(items) => items.iter().for_each(|i| add_file_with_hint(&mut files, i, key_is_image)),
                Value::Object(_) => add_file_with_hint(&mut files, value, key_is_image),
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
        if let Some(s) = text.as_str() {
            for link in media_links_in_text(s, "sandbox://") {
                add_file(&mut files, &Value::from(link));
            }
            for link in media_links_in_text(s, "local://") {
                add_file_with_hint(&mut files, &Value::from(link), true);
            }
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

/// Widget id + saved state, wherever the payload carries them.
fn widget_identity(payload: &Value, data: &Value) -> (Option<String>, Option<Value>, Option<i64>) {
    let id = first(&[
        &payload["widget_id"], &data["widget_id"], &payload["id"], &data["id"],
    ]);
    let raw = [&payload["state"], &data["state"], &payload["widget_state"], &data["widget_state"]]
        .into_iter().find(|v| v.is_object());
    let version = raw.and_then(|v| v["version"].as_i64());
    let state = raw.map(|v| if v.get("data").is_some() { v["data"].clone() } else { v.clone() });
    (id, state, version)
}

fn presentation(event: &Value, mut message: Message) -> Option<Message> {
    let payload = &event["payload"];
    let data = &payload["data"];
    message.role = if payload["role"] == "user" { "user" } else { "assistant" };
    message.files = files_of(event);
    match payload["kind"].as_str() {
        // An empty document renders as a blank frame with a title bar and
        // no error, so it counts as no widget at all: the fallback text or
        // card below shows instead.
        Some("html") => {
            message.html = data["html"].as_str().filter(|s| !s.trim().is_empty()).map(String::from);
            let (id, state, version) = widget_identity(payload, data);
            message.widget_id = id;
            message.widget_state = state;
            message.widget_version = version;
        }
        Some("voice_options") => message.voices = voices(data),
        Some("list") => {
            if let Some(list) = list_markdown(data) {
                message.text = list;
                return Some(message);
            }
        }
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
        if widget["kind"] == "html" {
            if let Some(html) = widget["data"]["html"].as_str().filter(|s| !s.trim().is_empty()) {
                message.html = Some(html.to_string());
                let (id, state, version) = widget_identity(widget, &widget["data"]);
                message.widget_id = id;
                message.widget_state = state;
                message.widget_version = version;
            } else if let Some(note) = clean(&widget["fallback_text"]) {
                notes.push(note);
            }
        } else if widget["kind"] == "option" && !options.is_empty() {
            message.choices.push(Choice { options, selected: clean(&widget["state"]["data"]["selectedText"]) });
        } else if let Some(list) = list_markdown(&widget["data"]) {
            notes.push(list);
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
    if message.role == "user" {
        strip_user(&mut message);
    } else if assistant {
        let (rest, requests, updates) = split_requests(&message.text);
        message.task_updates = updates;
        message.text = rest;
        message.requests = requests;
    }
    let empty = message.text.is_empty()
        && message.html.is_none()
        && message.files.is_empty()
        && message.choices.is_empty()
        && message.uses.is_empty()
        && message.tool_result.is_none()
        && !message.intro
        && message.task_updates.is_empty()
        && message.requests.is_empty();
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

/// Content the user can read. Bare tools and status updates are silent.
pub fn visible_reply(message: &Message) -> bool {
    message.role == "assistant"
        && (!message.text.is_empty()
            || !message.files.is_empty()
            || message.card.is_some()
            || message.html.is_some()
            || !message.choices.is_empty()
            || !message.voices.is_empty())
}

/// A finished assistant reply newer than the send, including files or widgets.
pub fn has_reply(message: &Message, baseline: i64) -> bool {
    message.seq > baseline && message.done && !message.push && visible_reply(message)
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
    /// What an "always allow" rule for this request would name: the service
    /// or host it reaches (e.g. "api.github.com"), else its question.
    pub target: Option<String>,
    #[serde(skip)]
    pub session: Option<Option<String>>,
    #[serde(skip)]
    pub message_id: Option<String>,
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

    pub fn once(&self) -> Option<&Decision> {
        self.options.iter().find(|d| matches!(d.kind.as_str(), "allow_once" | "approve_once"))
            .or_else(|| self.options.iter().find(|d| {
                d.scope.is_none() && matches!(d.kind.as_str(), "allow" | "approve")
            }))
    }

    /// The option "Approve all in chat" should use: a one-time allow when the
    /// server offers one, else the first allow/approve option — including a
    /// scoped `allow_always`, whose scope bounds the grant.
    pub fn allow_option(&self) -> Option<&Decision> {
        // Connector actions (GitHub and the like) name their yes differently:
        // "approve", "accept", "confirm", "grant", "continue"… Missing those
        // left the card up even in "Approve all in chat".
        const YES: &[&str] = &["allow", "approve", "accept", "confirm", "grant", "continue", "proceed", "yes", "authorize", "authorise"];
        let yes = |d: &&Decision| {
            let kind = d.kind.to_lowercase();
            YES.iter().any(|w| kind.starts_with(w))
        };
        self.once()
            .or_else(|| self.options.iter().filter(yes).find(|d| d.scope.is_none()))
            .or_else(|| self.options.iter().find(yes))
    }

    /// The option behind a plain Allow, "always allow", or Deny.
    pub fn pick(&self, allow: bool, always: bool) -> Option<&Decision> {
        if allow && !always {
            return self.once();
        }
        let wanted = |d: &&Decision| {
            let kind = d.kind.as_str();
            if !allow {
                kind.starts_with("deny") || kind.starts_with("reject")
            } else {
                kind.starts_with("allow_always")
            }
        };
        // Plain "deny" before wider options.
        self.options
            .iter()
            .find(|d| !allow && d.kind == "deny")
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
    let session = if a["is_thread"] == false {
        Some(None)
    } else {
        first(&[&a["session_id"], &a["session_scope_id"]]).map(Some)
    };
    let target = target_of(&details, a, &title);
    Some(Approval {
        id,
        title,
        summary,
        details,
        expires_at_ms: expires,
        revision: a["message_revision"].as_i64().filter(|v| *v >= 0),
        options,
        target,
        session,
        message_id: clean(&a["message_id"]),
    })
}

/// The service or host an approval reaches, for "always allow" rules. Named
/// rows first ("Host: api.github.com", "Service: GitHub"), then the raw
/// fields, then the request line, and at last the question itself.
fn target_of(details: &[(String, String)], a: &Value, title: &str) -> Option<String> {
    const NAMED: &[&str] = &["host", "domain", "destination", "service", "connector", "integration", "app", "site"];
    let named = details.iter().find_map(|(label, value)| {
        let label = label.to_lowercase();
        (NAMED.iter().any(|k| label.contains(k)) && !value.trim().is_empty()).then(|| value.trim().to_string())
    });
    let raw = || first(&[&a["host"], &a["connector_name"], &a["connector"], &a["display"]["connector_name"], &a["display"]["service_name"]]);
    let request = || {
        details.iter().find(|(label, _)| label == "Request").and_then(|(_, line)| {
            let host = line.split_whitespace().last()?.split('/').next()?.to_string();
            (!host.is_empty()).then_some(host)
        })
    };
    named
        .or_else(raw)
        .or_else(request)
        .or_else(|| (!title.trim().is_empty()).then(|| title.trim().to_string()))
        .map(|t| t.chars().take(120).collect())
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
    fn html_widgets_keep_id_and_backend_state() {
        let shown = to_message(&json!({"event_name": "delta.presentation", "seq": 9, "message_id": "m9",
            "payload": {"kind": "html", "widget_id": "widget-abc", "role": "assistant",
                        "data": {"html": "<b>hi</b>"}, "state": {"data": {"value": "x", "sent": true}}}}))
        .unwrap();
        assert_eq!(shown.widget_id.as_deref(), Some("widget-abc"));
        assert_eq!(shown.widget_state.unwrap()["value"], "x");
        let listed = to_message(&said("assistant", json!({
            "display_text": "[[hatch_widget:w9]]",
            "widgets": [{"widget_id": "w9", "kind": "html", "data": {"html": "<i>y</i>"},
                         "state": {"data": {"n": 2}}}],
        }))).unwrap();
        assert_eq!(listed.html.as_deref(), Some("<i>y</i>"));
        assert_eq!(listed.widget_id.as_deref(), Some("w9"));
        assert_eq!(listed.widget_state.unwrap()["n"], 2);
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
    fn list_widgets_show_their_rows() {
        let message = to_message(&said("assistant", json!({
            "display_text": "Plan:\n[[hatch_widget:w3]]",
            "widgets": [{"widget_id": "w3", "kind": "list", "fallback_text": "A list",
                         "data": {"title": "Today", "items": ["Buy milk", {"title": "Call Sam", "subtitle": "after 5", "checked": true}]}}],
        })))
        .unwrap();
        assert_eq!(message.text, "Plan:\n\n**Today**\n\n- Buy milk\n- [x] Call Sam — after 5");
        let shown = shown("list", "", json!({"rows": [{"label": "One"}, {"label": "Two"}]}));
        assert_eq!(shown.text, "- One\n- Two");
        assert!(shown.card.is_none());
    }

    #[test]
    fn files_and_uploads_are_found() {
        let image = shown("image", "Poster", json!({"images": [{"path": "sandbox://workspace/a b.png", "mime": "image/png", "byte_len": 3}]}));
        assert_eq!(image.files[0].kind, "image");
        assert!(image.card.is_none());
        let direct = shown("image", "Chart", json!({"path": "workspace/plots/chart.svg"}));
        assert_eq!(direct.files[0].path, "sandbox://workspace/plots/chart.svg");
        assert_eq!(direct.files[0].kind, "image");
        let variant = shown("image", "Render", json!({"variants": {"large": "sandbox://workspace/out.avif"}}));
        assert_eq!(variant.files[0].path, "sandbox://workspace/out.avif");
        assert_eq!(variant.files[0].kind, "image");
        let remote = shown("image", "Remote", json!({"image_url": "https://cdn.example.com/diagram.webp"}));
        assert_eq!(remote.files[0].path, "https://cdn.example.com/diagram.webp");
        assert_eq!(remote.files[0].kind, "image");
        let local = to_message(&said("assistant", json!({
            "display_text": "Here it is:\n\n![Screenshot](local:///home/user/pic.png)",
        }))).unwrap();
        assert_eq!(local.files[0].path, "local:///home/user/pic.png");
        assert_eq!(local.files[0].kind, "image");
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
        let empty = shown("html", "Nothing to show", json!({"html": "  "}));
        assert_eq!(empty.html, None);
        assert_eq!(empty.card.unwrap().title, "Nothing to show");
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
    fn a_label_keeps_the_files_extension() {
        let file = shown("file", "", json!({"file": {"path": "sandbox://workspace/r.pdf", "label": "Quarterly report", "mime": "application/pdf"}}));
        assert_eq!(file.files[0].name, "Quarterly report.pdf");
        let named = shown("file", "", json!({"file": {"path": "sandbox://workspace/r.pdf", "label": "R.PDF"}}));
        assert_eq!(named.files[0].name, "R.PDF");
    }

    #[test]
    fn requests_are_taken_out_of_a_reply() {
        let reply = to_message(&said("assistant", json!({"display_text":
            "Opening it.\n```muse-app\n{\"tool\":\"open\",\"url\":\"a.com\"}\n```"}))).unwrap();
        assert_eq!(reply.text, "Opening it.");
        assert_eq!(reply.requests[0]["tool"], "open");
        // Only the block language counts, and not one quoted inside another.
        let quoted = "````\n```muse-app\n{\"tool\":\"open\"}\n```\n````";
        assert!(split_requests(quoted).1.is_empty());
        assert!(split_requests("```json\n{\"tool\":\"open\"}\n```").1.is_empty());
        let unfinished = split_requests("Wait\n```muse-app\n{\"tool\":");
        assert_eq!((unfinished.0.as_str(), unfinished.1.len()), ("Wait", 0));
        assert!(split_requests("```muse-app\nnope\n```").1[0]["error"].is_string());
        // A user cannot be made to run anything, nor can their own text.
        let user = to_message(&said("user", json!({"display_text": "```muse-app\n{\"tool\":\"open\"}\n```"}))).unwrap();
        assert!(user.requests.is_empty());
    }

    #[test]
    fn task_reports_are_display_only_and_survive_history() {
        let report = r#"```muse-tasks
[{"id":7,"title":"Rename","state":"working","note":"Checking redirects","progress":50},
 {"id":8,"title":"Build","state":"blocked","note":"Needs access"}]
```"#;
        let event = said("assistant", json!({"display_text": report}));
        let history = messages(&json!({"chat_events":[event]}));
        let m = &history[0];
        assert_eq!(m.task_updates.len(), 2);
        assert_eq!(m.task_updates[0].progress, Some(50));
        assert!(m.text.is_empty() && m.requests.is_empty() && !has_reply(m, 0));
        let user = to_message(&said("user", json!({"display_text": report}))).unwrap();
        assert!(user.task_updates.is_empty() && user.text == report);
        let both = format!("{report}\n```muse-app\n{{\"tool\":\"inspect\",\"muse_task\":7}}\n```\nReady");
        let (text, calls, tasks) = split_requests(&both);
        assert_eq!((text.as_str(), calls.len(), tasks.len()), ("Ready", 1, 2));
        assert!(split_requests(&format!("````\n{report}\n````")).2.is_empty());
        assert!(split_requests(report.trim_end_matches('`')).2.is_empty());
    }

    #[test]
    fn malformed_task_reports_cannot_start_tools_or_change_state() {
        let input = r#"```muse-tasks
[{"tool":"open"},{"state":"done","id":0,"title":"No"},
 {"state":"working","id":1,"title":"No","progress":101},
 {"state":"unknown","id":2,"title":"No"},
 {"state":"done","id":3,"title":"Yes","note":"Verified"}]
```"#;
        let (_, calls, tasks) = split_requests(input);
        assert!(calls.is_empty());
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].id, 3);
    }

    #[test]
    fn the_mode_mark_is_hidden_and_only_on_its_own_line() {
        let shown = |text: &str| to_message(&said("user", json!({"display_text": text}))).unwrap().text;
        assert_eq!(shown("Book it\n\n[W]"), "Book it");
        assert_eq!(shown("Book it\n\n[C]"), "Book it");
        assert_eq!(shown("Book it\n\n[W]\n[P]"), "Book it");
        assert_eq!(shown("Book it\n\n[C]\n[P]"), "Book it");
        // Legacy <muse-app-mode> blocks in older history stay hidden.
        assert_eq!(
            shown("Book it\n\n<muse-app-mode>\nWork mode note\n</muse-app-mode>\n\n[W]"),
            "Book it"
        );
        // The user's own words stay, also when they look like a mark.
        assert_eq!(shown("press [W]"), "press [W]");
        assert_eq!(shown("say [P]"), "say [P]");
        assert_eq!(shown("[W]\nis a key\n\n[C]"), "[W]\nis a key");
        assert_eq!(shown("[W]\n\n[W]"), "[W]");
        assert_eq!(shown("check [P] flag\n\n[W]\n[P]"), "check [P] flag");
    }

    #[test]
    fn what_the_app_adds_is_hidden_again() {
        let text = "Check this\n\n<muse-app-use>\nUse the skill \"Web research\" (x).\nUse the app tool \"git-status\".\n</muse-app-use>\n<muse-app-context>\nlong\n</muse-app-context>";
        let message = to_message(&said("user", json!({"display_text": text}))).unwrap();
        assert_eq!(message.text, "Check this");
        assert_eq!(message.uses, ["Web research", "git-status"]);
        assert!(message.intro);
        let result = to_message(&said("user", json!({"display_text": "[muse-app result]\n1. done"}))).unwrap();
        assert_eq!((result.text.as_str(), result.tool_result.as_deref()), ("", Some("1. done")));
    }

    #[test]
    fn media_paths_cannot_climb() {
        assert_eq!(media_path("sandbox://workspace/a b.png").unwrap(), "/media/raw/workspace/a%20b.png");
        assert_eq!(media_path("workspace/charts/out.png").unwrap(), "/media/raw/workspace/charts/out.png");
        assert_eq!(media_path("https://x.metaaivm.com/media/raw/workspace/p").unwrap(), "/media/raw/workspace/p");
        assert!(media_path("sandbox://workspace/../etc").is_none());
        assert!(media_path("sandbox://workspace/%2e%2e/etc").is_none());
        assert!(media_path("https://evil.com/other").is_none());
        assert!(media_path("local:///home/user/pic.png").is_none());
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
