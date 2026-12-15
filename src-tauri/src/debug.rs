// The Debugger screen: one plain-text report a friend can paste when the app
// misbehaves. Errors and actions are kept in memory only (the last 50 of
// each), and every line goes through `redact` before it is stored or shown,
// so tokens, passwords, cookies and auth headers never reach the report.
use std::collections::VecDeque;
use std::fmt::Write as _;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;
use tauri::{AppHandle, Manager};

const KEEP: usize = 50;
const REDACTED: &str = "[redacted]";

struct Entry {
    at: u64,
    text: String,
}

static ERRORS: Mutex<VecDeque<Entry>> = Mutex::new(VecDeque::new());
static ACTIONS: Mutex<VecDeque<Entry>> = Mutex::new(VecDeque::new());

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn push(list: &Mutex<VecDeque<Entry>>, text: &str) {
    if let Ok(mut list) = list.lock() {
        if list.len() >= KEEP {
            list.pop_front();
        }
        list.push_back(Entry { at: now(), text: redact(text) });
    }
}

/// Something went wrong: printed to stderr as before, and kept for the report.
pub(crate) fn error(text: &str) {
    eprintln!("{text}");
    push(&ERRORS, text);
}

/// Something was done on this computer for Muse (computer tools, bridge).
pub(crate) fn action(text: &str) {
    push(&ACTIONS, text);
}

/// Seconds since 1970 as "YYYY-MM-DD HH:MM:SSZ" (UTC), without a date crate.
pub(crate) fn stamp(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rest = secs % 86_400;
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}Z", rest / 3600, rest % 3600 / 60, rest % 60)
}

/// A key whose value is a secret wherever it appears as `key=value`,
/// `key: value` or `"key": "value"`: one of these, or ending in one of the
/// first group (access_token, MUSE_CLIENT_BRIDGE_TOKEN, authToken…).
const SECRET_ENDINGS: &[&str] =
    &["token", "password", "passwd", "secret", "cookie", "apikey", "api_key", "credential", "credentials", "private_key"];
const SECRET_NAMES: &[&str] =
    &["auth", "authorization", "session", "sessionid", "session_id", "sid", "jwt", "bearer", "access_key", "pwd"];

fn is_secret_key(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    SECRET_NAMES.contains(&key.as_str()) || SECRET_ENDINGS.iter().any(|s| key.ends_with(s))
}

/// A long run of characters that only a key or token is made of.
fn looks_like_secret(word: &str) -> bool {
    let w = word.trim_matches(|c: char| !c.is_ascii_alphanumeric());
    let hex = w.len() >= 32 && w.bytes().all(|b| b.is_ascii_hexdigit());
    let jwt = w.starts_with("eyJ") && w.len() >= 20;
    let mixed = w.len() >= 40
        && w.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_+=.".contains(&b))
        && w.bytes().any(|b| b.is_ascii_digit())
        && w.bytes().any(|b| b.is_ascii_alphabetic());
    hex || jwt || mixed
}

/// Remove secrets from text: auth and cookie headers, `Bearer` values,
/// values of secret-sounding keys, URL query strings, and anything shaped
/// like a token. Errs on the side of hiding.
pub(crate) fn redact(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
        }
        out.push_str(&redact_line(line));
    }
    out
}

fn redact_line(line: &str) -> String {
    let lower = line.to_ascii_lowercase();
    // Whole header lines.
    for header in ["authorization:", "cookie:", "set-cookie:", "proxy-authorization:", "x-api-key:"] {
        if let Some(at) = lower.find(header) {
            return format!("{}{} {REDACTED}", &line[..at], &line[at..at + header.len()]);
        }
    }
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::with_capacity(line.len());
    let mut i = 0;
    // Set after a secret key or "Bearer": the next value is hidden.
    let mut hide_next = false;
    while i < chars.len() {
        let c = chars[i];
        if c.is_ascii_alphanumeric() || "_-.~+/=%".contains(c) {
            let start = i;
            // A URL stays one word through "://" and stops at its query.
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || "_-.~+/=%:@".contains(chars[i])) {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            // A URL: keep scheme, host and path; drop query and fragment.
            if (word.starts_with("http://") || word.starts_with("https://")) && i < chars.len() && (chars[i] == '?' || chars[i] == '#') {
                out.push_str(&word);
                out.push_str("?[redacted]");
                while i < chars.len() && !chars[i].is_whitespace() && !"\"'<>)".contains(chars[i]) {
                    i += 1;
                }
                hide_next = false;
                continue;
            }
            // key=value inside one word.
            if let Some(eq) = word.find('=').filter(|eq| *eq > 0 && is_secret_key(&word[..*eq])) {
                out.push_str(&word[..=eq]);
                out.push_str(REDACTED);
                hide_next = false;
                continue;
            }
            if hide_next || looks_like_secret(&word) {
                out.push_str(REDACTED);
                hide_next = false;
                continue;
            }
            let bare = word.trim_end_matches(':');
            hide_next = is_secret_key(bare) || bare.eq_ignore_ascii_case("bearer");
            out.push_str(&word);
            continue;
        }
        // Between a secret key and its value: quotes, colons, equals, spaces.
        if hide_next && !"\"' :=".contains(c) {
            hide_next = false;
        }
        out.push(c);
        i += 1;
    }
    out
}

/// The report the Debugger screen shows and copies. Built from live state
/// and redacted once more as a whole.
pub(crate) fn report(app: &AppHandle) -> String {
    let mut r = String::new();
    let _ = writeln!(r, "Muse client diagnostics ({})", stamp(now()));
    let commit = option_env!("MUSE_BUILD_COMMIT").unwrap_or("");
    let _ = writeln!(
        r,
        "Version: {} (commit {}{})",
        env!("CARGO_PKG_VERSION"),
        if commit.is_empty() { "unknown" } else { &commit[..commit.len().min(12)] },
        if option_env!("MUSE_BUILD_DIRTY").unwrap_or("").is_empty() { "" } else { ", uncommitted changes" },
    );
    let _ = writeln!(r, "OS: {} {} ({})", std::env::consts::OS, std::env::consts::ARCH, os_name());
    let _ = writeln!(r, "Bridge: {}", crate::bridge::bridge_status());
    let settings = crate::agents::settings(app);
    let _ = writeln!(r, "SSH access: {} (setting; Work chats only)", if settings.ssh_access { "on" } else { "off" });
    let _ = writeln!(r, "Computer access: {} allowed folder(s)", settings.allowed_folders.len());
    let _ = writeln!(r, "Full shell: {} (setting; relay, Work chats only, every command asks)", if settings.shell_access { "on" } else { "off" });

    let state = app.state::<crate::AppState>();
    let active = state.active_id.lock().ok().and_then(|a| a.clone());
    let mut ids: Vec<String> = state.known_ids.lock().map(|k| k.iter().cloned().collect()).unwrap_or_default();
    ids.sort();
    let _ = writeln!(r, "\n## Accounts ({})", ids.len());
    let chats = crate::gateway::service::debug_state(app);
    for id in &ids {
        let label = crate::account_label(app, id);
        let mark = if active.as_deref() == Some(id) { " (active)" } else { "" };
        let _ = writeln!(r, "- {label}{mark}: signed in {}", crate::gateway::service::signed_in(id));
        if let Some(relay) = crate::relay::debug_line(id) {
            let _ = writeln!(r, "  {relay}");
        }
        if let Some(chat) = chats.iter().find(|c| c["account"] == id.as_str()) {
            let _ = writeln!(
                r,
                "  connection {}, open chat {}, mode {}{}",
                chat["connection"].as_str().unwrap_or("?"),
                chat["session"].as_str().unwrap_or("main"),
                if chat["work_mode"] == true { "work" } else { "chat" },
                chat["error"].as_str().map(|e| format!(", error: {e}")).unwrap_or_default(),
            );
            if let Some(modes) = chat["modes"].as_object().filter(|m| !m.is_empty()) {
                let list: Vec<String> = modes.iter().map(|(k, v)| format!("{k}={}", v.as_str().unwrap_or("?"))).collect();
                let _ = writeln!(r, "  modes: {}", list.join(", "));
            }
            for (key, usage) in chat["usage"].as_object().into_iter().flatten() {
                let t = &usage["total"];
                let n = |k: &str| t[k].as_u64().unwrap_or(0);
                let _ = writeln!(
                    r,
                    "  usage {key}: {} sent, in {} chars, out {} chars, tool results {} chars, {} tool rounds, intro/footer {} chars (≈{} tokens est.)",
                    usage["messages"].as_u64().unwrap_or(0),
                    n("input_chars"),
                    n("output_chars"),
                    n("tool_result_chars"),
                    n("tool_rounds"),
                    n("overhead_chars"),
                    (n("input_chars") + n("output_chars")).div_ceil(4),
                );
            }
        }
    }

    let tabs = tauri::async_runtime::block_on(crate::tabs::get_tabs_status(app.clone())).unwrap_or_default();
    let _ = writeln!(r, "\n## Tabs ({})", tabs.len());
    for tab in tabs.iter().filter_map(|t| serde_json::to_value(t).ok()) {
        let s = |k: &str| tab[k].as_str().unwrap_or("").to_string();
        let _ = writeln!(
            r,
            "- [{}] {} | {} | {}{}",
            s("kind"),
            crate::account_label(app, &s("account_id")),
            if s("title").is_empty() { "(no title)".into() } else { s("title") },
            s("url"),
            if tab["takeover"] == Value::Bool(true) { " | takeover" } else { "" },
        );
    }

    for (title, list) in [("Errors", &ERRORS), ("Actions on this computer", &ACTIONS)] {
        let entries: Vec<String> = list
            .lock()
            .map(|l| l.iter().map(|e| format!("- {} {}", stamp(e.at), e.text)).collect())
            .unwrap_or_default();
        let _ = writeln!(r, "\n## {title} (last {KEEP}: {})", entries.len());
        for line in entries {
            let _ = writeln!(r, "{line}");
        }
    }
    redact(&r)
}

fn os_name() -> String {
    std::fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|t| t.lines().find_map(|l| l.strip_prefix("PRETTY_NAME=").map(|v| v.trim_matches('"').to_string())))
        .unwrap_or_else(|| "unknown".into())
}

#[tauri::command]
pub(crate) async fn debug_report(app: AppHandle) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || report(&app)).await.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_never_survive_redaction() {
        let token = "a".repeat(32) + &"0123456789abcdef".repeat(2);
        let cases = [
            format!("Authorization: Bearer {token}"),
            format!("curl -H 'Authorization: Bearer {token}' http://127.0.0.1:8899/list_tabs"),
            format!("MUSE_CLIENT_BRIDGE_TOKEN={token}"),
            format!("bearer {token}"),
            "Cookie: session=abc123; muse_auth=zzz".to_string(),
            "set-cookie: sid=s3cr3tvalue; HttpOnly".to_string(),
            r#"{"password": "hunter2", "user": "me"}"#.to_string(),
            "password=hunter2 next".to_string(),
            "api_key: sk-live-shortish".to_string(),
            "open https://muse.ai/callback?code=s3cr3tvalue&state=x failed".to_string(),
            "jwt eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.sig".to_string(),
            format!("{{\"access_token\":\"{token}\"}}"),
            "x-api-key: hunter2".to_string(),
        ];
        for case in &cases {
            let out = redact(case);
            for secret in [token.as_str(), "hunter2", "abc123", "s3cr3tvalue", "sk-live-shortish", "eyJhbGciOiJIUzI1NiJ9", "zzz"] {
                assert!(!out.contains(secret), "{secret:?} leaked from {case:?} as {out:?}");
            }
            assert!(out.contains(REDACTED), "nothing redacted in {out:?}");
        }
    }

    #[test]
    fn ordinary_text_is_kept() {
        for text in [
            "chat.history failed (HTTP 400): bad request",
            "listening on 127.0.0.1:8899",
            "- [page] Work | Hacker News | https://news.ycombinator.com/",
            "failed to read /home/me/project/src/main.rs: No such file",
            "user: me",
        ] {
            assert_eq!(redact(text), text);
        }
    }

    #[test]
    fn ring_keeps_only_the_last_fifty_and_stamps_utc() {
        let list = Mutex::new(VecDeque::new());
        for i in 0..60 {
            push(&list, &format!("e{i}"));
        }
        let list = list.lock().unwrap();
        assert_eq!((list.len(), list[0].text.as_str()), (KEEP, "e10"));
        assert_eq!(stamp(0), "1970-01-01 00:00:00Z");
        assert_eq!(stamp(1_765_700_000), "2025-12-14 08:13:20Z");
    }
}
