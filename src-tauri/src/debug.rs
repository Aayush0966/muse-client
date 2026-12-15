// The Debugger screen: one plain-text report a friend can paste when the app
// misbehaves, plus persistent rotating logs for login/WebView failures that
// only appear on someone else's compositor/GPU. Every line goes through
// `redact` before it is stored or shown, so tokens, passwords, cookies and
// auth headers never reach the report or the log files.
use std::collections::VecDeque;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;
use tauri::{AppHandle, Manager};

const KEEP: usize = 50;
/// Each log file rotates at 1 MiB and keeps two older generations, so the
/// app log plus a sign-in log per account stay bounded on disk.
const LOG_CAP: u64 = 1024 * 1024;
const LOG_KEEP: u32 = 2;
const REDACTED: &str = "[redacted]";

struct Entry {
    at: u64,
    text: String,
}

static ERRORS: Mutex<VecDeque<Entry>> = Mutex::new(VecDeque::new());
static ACTIONS: Mutex<VecDeque<Entry>> = Mutex::new(VecDeque::new());
static LOG_PATH: Mutex<Option<PathBuf>> = Mutex::new(None);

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

/// Something went wrong: printed to stderr as before, kept for the report,
/// and appended to the persistent log once it is initialised.
pub(crate) fn error(text: &str) {
    eprintln!("{text}");
    push(&ERRORS, text);
    append_main("error", text);
}

/// A diagnostic event worth keeping across restarts (sign-in lifecycle,
/// WebView navigation/focus, renderer environment). Redacted, timestamped,
/// appended to the app log; also kept in the in-memory action list.
pub(crate) fn event(category: &str, text: &str) {
    push(&ACTIONS, &format!("[{category}] {text}"));
    append_main(category, text);
}

/// As `event`, plus the account's own sign-in log under its profile
/// directory, so a friend can send just that account's login trace.
pub(crate) fn account_event(app: &AppHandle, account: &str, category: &str, text: &str) {
    event(category, &format!("account={} {text}", crate::sanitize_id(account)));
    if let Ok(dir) = crate::profile_dir(app, account) {
        append_log(&dir.join("logs").join("signin.log"), category, text);
    }
}

fn append_main(category: &str, text: &str) {
    let path = LOG_PATH.lock().ok().and_then(|p| p.clone());
    if let Some(path) = path {
        append_log(&path, category, text);
    }
}

fn append_log(path: &Path, category: &str, text: &str) {
    let line = format!("{} [{}] {}\n", stamp(now()), category, redact(text).replace('\n', " | "));
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    rotate_if_needed(path, LOG_CAP, LOG_KEEP, line.len() as u64);
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = file.write_all(line.as_bytes());
    }
}

/// Shift `path` to `path.1`, `path.1` to `path.2`, … when the next line
/// would pass `cap`. Best effort: logging must never break the app.
fn rotate_if_needed(path: &Path, cap: u64, keep: u32, incoming: u64) {
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    if size == 0 || size + incoming <= cap {
        return;
    }
    for n in (1..=keep).rev() {
        let from = if n == 1 { path.to_path_buf() } else { rotated(path, n - 1) };
        let to = rotated(path, n);
        let _ = std::fs::remove_file(&to);
        let _ = std::fs::rename(&from, &to);
    }
}

fn rotated(path: &Path, n: u32) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{n}"));
    path.with_file_name(name)
}

/// The persistent app log: `<app data>/logs/muse-client.log`.
pub(crate) fn log_path(app: &AppHandle) -> Option<PathBuf> {
    app.path().app_data_dir().ok().map(|d| d.join("logs").join("muse-client.log"))
}

/// Start persistent logging and record the environment a login/WebView
/// failure depends on. Presence only for session/compositor variables whose
/// values can carry socket paths; renderer switches are plain 0/1/x11.
pub(crate) fn init(app: &AppHandle) {
    let Some(path) = log_path(app) else { return };
    if let Ok(mut slot) = LOG_PATH.lock() {
        *slot = Some(path);
    }
    event("startup", &environment());
}

fn env_presence(names: &[&str]) -> String {
    names
        .iter()
        .map(|n| format!("{n}={}", if std::env::var_os(n).is_some() { "set" } else { "unset" }))
        .collect::<Vec<_>>()
        .join(" ")
}

fn env_values(names: &[&str]) -> String {
    names
        .iter()
        .map(|n| match std::env::var(n) {
            Ok(v) => format!("{n}={}", v.chars().take(32).collect::<String>()),
            Err(_) => format!("{n}=unset"),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) struct DrmCard {
    name: String,
    vendor: String,
    device: String,
    boot_vga: bool,
    connected: bool,
}

/// DRM cards from /sys/class/drm. Vendor ids: 10de NVIDIA, 1002 AMD,
/// 8086 Intel. On hybrid laptops the AMD/Intel card is normally the
/// display renderer even when the NVIDIA module is loaded, so renderer
/// decisions must key off these cards, never module presence alone.
#[cfg(target_os = "linux")]
pub(crate) fn drm_cards() -> Vec<DrmCard> {
    let mut connected: std::collections::HashSet<String> = Default::default();
    let mut cards = Vec::new();
    if let Ok(entries) = std::fs::read_dir("/sys/class/drm") {
        let entries: Vec<_> = entries.flatten().collect();
        for e in &entries {
            let name = e.file_name().to_string_lossy().to_string();
            // Connector entries look like card2-eDP-1 with a status file.
            if let Some((card, _)) = name.split_once('-') {
                if std::fs::read_to_string(e.path().join("status"))
                    .map(|v| v.trim() == "connected")
                    .unwrap_or(false)
                {
                    connected.insert(card.to_string());
                }
            }
        }
        for e in &entries {
            let name = e.file_name().to_string_lossy().to_string();
            if !name.starts_with("card") || name.contains('-') {
                continue;
            }
            let read = |f: &str| {
                std::fs::read_to_string(e.path().join("device").join(f))
                    .map(|v| v.trim().trim_start_matches("0x").to_lowercase())
                    .unwrap_or_default()
            };
            let vendor = read("vendor");
            if vendor.is_empty() {
                continue;
            }
            cards.push(DrmCard {
                connected: connected.contains(&name),
                boot_vga: read("boot_vga") == "1",
                device: read("device"),
                name,
                vendor,
            });
        }
    }
    cards.sort_by(|a, b| a.name.cmp(&b.name));
    cards
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn drm_cards() -> Vec<DrmCard> {
    Vec::new()
}

/// Vendor id of every DRM card, for renderer decisions at startup.
pub(crate) fn drm_vendors() -> Vec<String> {
    drm_cards().into_iter().map(|c| c.vendor).collect()
}

fn vendor_name(vendor: &str) -> &str {
    match vendor {
        "10de" => "nvidia",
        "1002" => "amd",
        "8086" => "intel",
        _ => "unknown",
    }
}

/// The card most likely driving the display: boot VGA first, then a card
/// with a connected connector, then the first card.
fn primary_card(cards: &[DrmCard]) -> Option<&DrmCard> {
    cards
        .iter()
        .find(|c| c.boot_vga)
        .or_else(|| cards.iter().find(|c| c.connected))
        .or_else(|| cards.first())
}

fn gpu_summary() -> String {
    let mut parts = Vec::new();
    if Path::new("/sys/module/nvidia").exists() {
        parts.push("nvidia-module=yes".to_string());
        if let Ok(v) = std::fs::read_to_string("/proc/driver/nvidia/version") {
            if let Some(first) = v.lines().next() {
                parts.push(first.trim().to_string());
            }
        }
    } else {
        parts.push("nvidia-module=no".to_string());
    }
    let cards = drm_cards();
    if let Some(primary) = primary_card(&cards) {
        parts.push(format!(
            "primary={}:{}:{}({}{}{})",
            primary.name,
            primary.vendor,
            primary.device,
            vendor_name(&primary.vendor),
            if primary.boot_vga { ",boot_vga" } else { "" },
            if primary.connected { ",connected" } else { "" },
        ));
    } else {
        parts.push("primary=none".to_string());
    }
    for card in &cards {
        parts.push(format!("{}={}:{}", card.name, card.vendor, card.device));
    }
    parts.join(" ")
}

#[cfg(target_os = "linux")]
fn webview_versions() -> String {
    // SAFETY: plain version getters in the linked WebKitGTK/GTK libraries.
    let webkit = unsafe {
        format!(
            "{}.{}.{}",
            webkit2gtk::ffi::webkit_get_major_version(),
            webkit2gtk::ffi::webkit_get_minor_version(),
            webkit2gtk::ffi::webkit_get_micro_version()
        )
    };
    format!(
        "webkitgtk={webkit} gtk={}.{}.{}",
        gtk::major_version(),
        gtk::minor_version(),
        gtk::micro_version()
    )
}

#[cfg(not(target_os = "linux"))]
fn webview_versions() -> String {
    "webkitgtk=n/a gtk=n/a".to_string()
}

fn environment() -> String {
    let commit = option_env!("MUSE_BUILD_COMMIT").unwrap_or("unknown");
    format!(
        "app={} commit={} tauri={} os={} {} ({}) session={} desktop={} {} gpu[{}] {} renderer[{}]",
        env!("CARGO_PKG_VERSION"),
        &commit[..commit.len().min(12)],
        tauri::VERSION,
        std::env::consts::OS,
        std::env::consts::ARCH,
        os_name(),
        std::env::var("XDG_SESSION_TYPE").unwrap_or_else(|_| "unknown".into()),
        std::env::var("XDG_CURRENT_DESKTOP")
            .or_else(|_| std::env::var("DESKTOP_SESSION"))
            .unwrap_or_else(|_| "unknown".into()),
        env_presence(&["WAYLAND_DISPLAY", "DISPLAY", "HYPRLAND_INSTANCE_SIGNATURE", "NIRI_SOCKET", "SWAYSOCK"]),
        gpu_summary(),
        webview_versions(),
        env_values(&[
            "GDK_BACKEND",
            "WEBKIT_DISABLE_DMABUF_RENDERER",
            "WEBKIT_DISABLE_COMPOSITING_MODE",
            "WEBKIT_DMABUF_RENDERER_FORCE_SHM",
            "__NV_DISABLE_EXPLICIT_SYNC",
            "LIBGL_ALWAYS_SOFTWARE",
        ]),
    )
}

/// Scheme, host and path only: query strings and fragments (where OAuth
/// codes and tokens live) never reach a log line.
pub(crate) fn safe_url(url: &url::Url) -> String {
    format!("{}://{}{}", url.scheme(), url.host_str().unwrap_or(""), url.path())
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
    let _ = writeln!(r, "Environment: {}", environment());
    if let Some(path) = log_path(app) {
        let _ = writeln!(r, "Log file: {} (rotates at {} MiB, {} older kept)", path.display(), LOG_CAP / 1024 / 1024, LOG_KEEP);
    }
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

fn tail(path: &Path, max: usize) -> String {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    if text.len() <= max {
        return text;
    }
    let mut start = text.len() - max;
    while start < text.len() && !text.is_char_boundary(start) {
        start += 1;
    }
    format!("[earlier lines trimmed]\n{}", &text[start..])
}

/// One file a friend can send: the diagnostics report plus the tails of the
/// app log and each account's sign-in log, all redacted again as a whole.
/// Written under `<app data>/logs/`; returns its path for the Debugger.
#[tauri::command]
pub(crate) async fn debug_export_logs(app: AppHandle) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut out = report(&app);
        if let Some(path) = log_path(&app) {
            for candidate in [rotated(&path, 1), path.clone()] {
                if candidate.exists() {
                    let _ = writeln!(out, "\n## Log {} \n{}", candidate.display(), tail(&candidate, 256 * 1024));
                }
            }
        }
        let ids: Vec<String> = app
            .state::<crate::AppState>()
            .known_ids
            .lock()
            .map(|k| k.iter().cloned().collect())
            .unwrap_or_default();
        for id in ids {
            if let Ok(dir) = crate::profile_dir(&app, &id) {
                let path = dir.join("logs").join("signin.log");
                if path.exists() {
                    let _ = writeln!(out, "\n## Sign-in log {} ({})\n{}", crate::account_label(&app, &id), path.display(), tail(&path, 128 * 1024));
                }
            }
        }
        let dir = app.path().app_data_dir().map_err(|e| e.to_string())?.join("logs");
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let name = format!("muse-client-diagnostics-{}.txt", stamp(now()).replace([' ', ':'], "-").trim_end_matches('Z'));
        let path = dir.join(name);
        std::fs::write(&path, redact(&out)).map_err(|e| e.to_string())?;
        event("debugger", &format!("diagnostics exported to {}", path.display()));
        Ok(path.display().to_string())
    })
    .await
    .map_err(|e| e.to_string())?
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
    #[test]
    fn log_rotation_caps_and_keeps_generations() {
        let dir = std::env::temp_dir().join(format!("muse-log-rotate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("muse-client.log");
        std::fs::write(&path, "x".repeat(100)).unwrap();
        rotate_if_needed(&path, 100, 2, 10);
        assert!(!path.exists());
        assert_eq!(std::fs::read_to_string(rotated(&path, 1)).unwrap().len(), 100);
        std::fs::write(&path, "y".repeat(100)).unwrap();
        rotate_if_needed(&path, 100, 2, 10);
        assert_eq!(std::fs::read_to_string(rotated(&path, 2)).unwrap().len(), 100);
        // Under the cap: untouched.
        std::fs::write(&path, "small").unwrap();
        rotate_if_needed(&path, 100, 2, 10);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "small");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn safe_url_drops_query_and_fragment() {
        let url: url::Url = "https://muse.ai/auth/callback?code=secret&state=x#token=abc".parse().unwrap();
        assert_eq!(safe_url(&url), "https://muse.ai/auth/callback");
    }
}
