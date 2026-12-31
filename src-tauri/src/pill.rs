// Top-of-screen Wayland pill (Linux): bundles and supervises the GTK4
// gtk4-layer-shell helper in `src-tauri/pill/`, speaks newline-delimited JSON
// over stdin/stdout, and bridges voice/text prompts, live Muse status,
// approvals (with voice-turn approval seatbelt), and replies.
//
// On non-Linux targets, commands and hooks compile cleanly as safe no-ops
// reporting `supported: false`.
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter, EventTarget, Manager};

use crate::approvals::{ApprovalMode, Request as ApprovalRequest};
use crate::gateway::login;

const CHANGED_EVENT: &str = "pill://changed";
const OPEN_EVENT: &str = "pill://open";
const CONFIG_FILE: &str = "pill.json";
const BUNDLE_HASH_FILE: &str = ".bundle.sha256";
const MAX_SPEAKABLE_CHARS: usize = 180;
const MAX_PILL_DISPLAY_CHARS: usize = 180;
/// Reuse the same dedicated pill chat across turns until idle for 20 minutes
/// (or deleted / app restart / explicit reset) instead of creating a new chat
/// on every utterance or brief auto-hide.
const PILL_SESSION_IDLE_TTL: Duration = Duration::from_secs(20 * 60);
/// Default timed mic snooze when toggling mic mute from tray (15 minutes).
#[cfg(target_os = "linux")]
const DEFAULT_SNOOZE_SECS: u64 = 15 * 60;
pub(crate) const KWS_MODEL_NAME: &str = "sherpa-onnx-kws-zipformer-gigaspeech-3.3M-2024-01-01";
#[cfg(target_os = "linux")]
const KWS_MODEL_URL: &str = "https://github.com/k2-fsa/sherpa-onnx/releases/download/kws-models/sherpa-onnx-kws-zipformer-gigaspeech-3.3M-2024-01-01.tar.bz2";
#[cfg(target_os = "linux")]
const KWS_MAX_ARCHIVE_BYTES: u64 = 64 * 1024 * 1024;

#[cfg(target_os = "linux")]
const BACKOFF_SECS: &[u64] = &[1, 2, 4, 8, 15, 30];
#[cfg(target_os = "linux")]
const MAX_QUICK_CRASHES: u32 = 6;
#[cfg(target_os = "linux")]
const HEALTHY_UPTIME_SECS: u64 = 20;

/// Exact candidate paths probed for `libgtk4-layer-shell.so` (primary order
/// matches Fedora/Arch, RHEL/Fedora lib64, Debian/Ubuntu, then `.so.0` fallback).
const LAYER_SHELL_CANDIDATES: &[&str] = &[
    "/usr/lib/libgtk4-layer-shell.so",
    "/usr/lib64/libgtk4-layer-shell.so",
    "/usr/lib/x86_64-linux-gnu/libgtk4-layer-shell.so",
    "/usr/lib/libgtk4-layer-shell.so.0",
    "/usr/lib64/libgtk4-layer-shell.so.0",
    "/usr/lib/x86_64-linux-gnu/libgtk4-layer-shell.so.0",
    "/usr/lib/aarch64-linux-gnu/libgtk4-layer-shell.so",
    "/usr/lib/aarch64-linux-gnu/libgtk4-layer-shell.so.0",
];

/// Every runtime Python module in `src-tauri/pill/` (excluding `test_pill.py`),
/// bundled directly into the binary so `muse-client` stays self-contained.
#[cfg(target_os = "linux")]
pub(crate) const BUNDLED_FILES: &[(&str, &str)] = &[
    ("pill.py", include_str!("../pill/pill.py")),
    ("protocol.py", include_str!("../pill/protocol.py")),
    ("dialog.py", include_str!("../pill/dialog.py")),
    ("island.py", include_str!("../pill/island.py")),
    ("kit.py", include_str!("../pill/kit.py")),
    ("theme.py", include_str!("../pill/theme.py")),
    ("voice.py", include_str!("../pill/voice.py")),
    ("speech.py", include_str!("../pill/speech.py")),
    ("echo.py", include_str!("../pill/echo.py")),
];

// --------------------------------------------------------------- Config ----

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct PillConfig {
    pub(crate) enabled: bool,
    pub(crate) voice_enabled: bool,
    pub(crate) auto_hide: bool,
    pub(crate) awake_secs: u32,
    pub(crate) voice: String,
    pub(crate) pace: u8,
    pub(crate) reduced_motion: bool,
}

impl Default for PillConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            voice_enabled: false,
            auto_hide: true,
            awake_secs: 30,
            voice: "Heart".to_string(),
            pace: 1,
            reduced_motion: false,
        }
    }
}

impl PillConfig {
    pub(crate) fn default_for_env(env: &EnvProbe) -> Self {
        let supported = env.supported();
        Self {
            enabled: supported,
            voice_enabled: supported && (env.ears_path.is_some() || env.voice_path.is_some()),
            auto_hide: true,
            awake_secs: 30,
            voice: "Heart".to_string(),
            pace: 1,
            reduced_motion: false,
        }
    }

    pub(crate) fn sanitized(mut self) -> Self {
        self.awake_secs = self.awake_secs.clamp(5, 300);
        self.voice = if self.voice == "Michael" {
            "Michael".to_string()
        } else {
            "Heart".to_string()
        };
        self.pace = self.pace.min(2);
        self
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct KwsDownload {
    pub(crate) status: String,
    pub(crate) progress: Option<f32>,
    pub(crate) error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct PillStatus {
    pub(crate) supported: bool,
    pub(crate) platform: String,
    pub(crate) wayland: bool,
    pub(crate) python3: Option<String>,
    pub(crate) layer_shell: Option<String>,
    pub(crate) ears_path: Option<String>,
    pub(crate) voice_path: Option<String>,
    pub(crate) ears_ready: bool,
    pub(crate) ears_reason: Option<String>,
    pub(crate) voice_ready: bool,
    pub(crate) voice_reason: Option<String>,
    pub(crate) kws_ready: bool,
    pub(crate) kws_path: Option<String>,
    pub(crate) kws_downloading: Option<KwsDownload>,
    pub(crate) echo_cancel_ready: bool,
    pub(crate) running: bool,
    pub(crate) visible: bool,
    pub(crate) muted: bool,
    pub(crate) snooze_until_ms: Option<u64>,
    pub(crate) last_error: Option<String>,
    pub(crate) config: PillConfig,
}

// ------------------------------------------------------ Environment Probe ----

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct EnvProbe {
    pub(crate) platform: String,
    pub(crate) wayland: bool,
    pub(crate) python3: Option<String>,
    pub(crate) layer_shell: Option<String>,
    pub(crate) ears_path: Option<String>,
    pub(crate) voice_path: Option<String>,
    pub(crate) kws_path: Option<String>,
}

impl EnvProbe {
    pub(crate) fn supported(&self) -> bool {
        self.platform == "linux"
            && self.wayland
            && self.python3.is_some()
            && self.layer_shell.is_some()
    }
}

fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_default()
}

fn xdg_data_home() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home_dir().join(".local").join("share"))
}

pub(crate) fn find_layer_shell_in<P: AsRef<Path>>(candidates: &[P]) -> Option<PathBuf> {
    candidates
        .iter()
        .map(|p| p.as_ref())
        .find(|p| p.is_file())
        .map(Path::to_path_buf)
}

pub(crate) fn find_layer_shell() -> Option<PathBuf> {
    find_layer_shell_in(LAYER_SHELL_CANDIDATES)
}

/// Prepend `lib` to `LD_PRELOAD` without duplicating an already-present entry.
pub(crate) fn merge_ld_preload(existing: Option<&str>, lib: &str) -> String {
    let existing = existing.unwrap_or("").trim();
    if existing.is_empty() {
        return lib.to_string();
    }
    let already = existing
        .split([':', ' '])
        .any(|entry| entry == lib);
    if already {
        existing.to_string()
    } else {
        format!("{lib}:{existing}")
    }
}

#[cfg(target_os = "linux")]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.is_file()
        && std::fs::metadata(path)
            .map(|m| m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
}

#[cfg(target_os = "linux")]
fn find_python3() -> Option<PathBuf> {
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            let candidate = dir.join("python3");
            if is_executable(&candidate) {
                return Some(candidate);
            }
        }
    }
    for fallback in ["/usr/bin/python3", "/usr/local/bin/python3"] {
        let p = Path::new(fallback);
        if is_executable(p) {
            return Some(p.to_path_buf());
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn detect_wayland() -> bool {
    if std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty()) {
        return true;
    }
    if std::env::var("XDG_SESSION_TYPE")
        .map(|v| v.eq_ignore_ascii_case("wayland"))
        .unwrap_or(false)
    {
        return true;
    }
    // Also check session_env() in case the app was started from a systemd/tray unit.
    crate::desktop::session_env()
        .iter()
        .any(|kv| kv.starts_with("WAYLAND_DISPLAY="))
}

#[cfg(target_os = "linux")]
fn dir_has_nemotron_model(dir: &Path) -> bool {
    if !dir.is_dir() {
        return false;
    }
    if dir.join("encoder.int8.onnx").is_file()
        || dir.join("encoder.onnx").is_file()
        || dir.join("tokens.txt").is_file()
    {
        return true;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with("sherpa-onnx-nemotron") && entry.path().is_dir() {
            return true;
        }
    }
    false
}

#[cfg(target_os = "linux")]
fn find_ears_path() -> Option<String> {
    for var in ["MUSE_PILL_SPEECH_PYTHON", "MUSE_PILL_SPEECH_DIR", "NOVA_SPEECH_PYTHON", "NOVA_SPEECH_DIR"] {
        if let Ok(val) = std::env::var(var) {
            let val = val.trim();
            if !val.is_empty() && Path::new(val).exists() {
                return Some(val.to_string());
            }
        }
    }
    let data = xdg_data_home();
    let home = home_dir();
    for dir in [
        data.join("com.muse-client.app").join("ears"),
        data.join("nova").join("ears"),
        data.join("nova").join("listening"),
    ] {
        if dir.is_dir() && (dir.join("venv").is_dir() || dir_has_nemotron_model(&dir)) {
            return Some(dir.display().to_string());
        }
    }
    let scribe = home.join("work").join("tools").join("scribe");
    let scribe_venv = scribe.join(".venv");
    let scribe_py = scribe_venv.join("bin").join("python3");
    let scribe_models = scribe.join("models");
    if (is_executable(&scribe_py) || is_executable(&scribe_venv.join("bin").join("python")))
        && dir_has_nemotron_model(&scribe_models)
    {
        return Some(scribe_venv.display().to_string());
    }
    None
}

#[cfg(target_os = "linux")]
fn dir_has_kokoro(dir: &Path) -> bool {
    dir.is_dir()
        && dir.join("kokoro-v1.0.onnx").is_file()
        && dir.join("voices-v1.0.bin").is_file()
}

#[cfg(target_os = "linux")]
fn find_voice_path() -> Option<String> {
    if let Ok(val) = std::env::var("MUSE_PILL_VOICES_DIR") {
        let val = val.trim();
        if !val.is_empty() && dir_has_kokoro(Path::new(val)) {
            return Some(val.to_string());
        }
    }
    let data = xdg_data_home();
    for dir in [
        data.join("com.muse-client.app").join("voices"),
        data.join("nova").join("voices"),
    ] {
        if dir_has_kokoro(&dir) {
            return Some(dir.display().to_string());
        }
    }
    None
}

/// Check whether `dir` contains a complete sherpa-onnx KWS transducer model
/// (`tokens.txt` plus `*encoder*.onnx`, `*decoder*.onnx`, `*joiner*.onnx`).
pub(crate) fn dir_has_kws_model(dir: &Path) -> bool {
    if !dir.is_dir() || !dir.join("tokens.txt").is_file() {
        return false;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    let (mut enc, mut dec, mut joi) = (false, false, false);
    for entry in entries.flatten() {
        if !entry.path().is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if !name.ends_with(".onnx") {
            continue;
        }
        if name.contains("encoder") {
            enc = true;
        } else if name.contains("decoder") {
            dec = true;
        } else if name.contains("joiner") {
            joi = true;
        }
    }
    enc && dec && joi
}

/// Resolve a valid KWS model folder inside `base` (either `base` itself or a
/// `sherpa-onnx-kws-*` child directory).
pub(crate) fn resolve_kws_in_dir(base: &Path) -> Option<PathBuf> {
    if dir_has_kws_model(base) {
        return Some(base.to_path_buf());
    }
    let entries = std::fs::read_dir(base).ok()?;
    let mut subdirs: Vec<PathBuf> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let path = e.path();
            (name.starts_with("sherpa-onnx-kws-") && path.is_dir()).then_some(path)
        })
        .collect();
    subdirs.sort();
    subdirs.into_iter().find(|p| dir_has_kws_model(p))
}

#[cfg(target_os = "linux")]
fn kws_install_root() -> PathBuf {
    xdg_data_home().join("com.muse-client.app").join("kws")
}

#[cfg(target_os = "linux")]
fn find_kws_path() -> Option<String> {
    if let Ok(val) = std::env::var("MUSE_PILL_KWS_DIR") {
        let val = val.trim();
        if !val.is_empty() {
            if let Some(found) = resolve_kws_in_dir(Path::new(val)) {
                return Some(found.display().to_string());
            }
        }
    }
    let data = xdg_data_home();
    let home = home_dir();
    for dir in [
        data.join("com.muse-client.app").join("kws"),
        data.join("nova").join("kws"),
        home.join("work").join("tools").join("scribe").join("models"),
    ] {
        if let Some(found) = resolve_kws_in_dir(&dir) {
            return Some(found.display().to_string());
        }
    }
    None
}

pub(crate) fn probe_env() -> EnvProbe {
    let platform = std::env::consts::OS.to_string();
    #[cfg(target_os = "linux")]
    {
        EnvProbe {
            platform,
            wayland: detect_wayland(),
            python3: find_python3().map(|p| p.display().to_string()),
            layer_shell: find_layer_shell().map(|p| p.display().to_string()),
            ears_path: find_ears_path(),
            voice_path: find_voice_path(),
            kws_path: find_kws_path(),
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        EnvProbe {
            platform,
            wayland: false,
            python3: None,
            layer_shell: None,
            ears_path: None,
            voice_path: None,
            kws_path: None,
        }
    }
}

// --------------------------------------------------- Config Persistence ----

fn config_path() -> PathBuf {
    login::config_dir().join(CONFIG_FILE)
}

pub(crate) fn load_config_from(path: &Path, env: &EnvProbe) -> PillConfig {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str::<PillConfig>(&text)
            .map(PillConfig::sanitized)
            .unwrap_or_else(|_| PillConfig::default_for_env(env)),
        Err(_) => PillConfig::default_for_env(env),
    }
}

pub(crate) fn save_config_to(path: &Path, config: &PillConfig) -> Result<(), String> {
    let clean = config.clone().sanitized();
    let json = serde_json::to_string_pretty(&clean).map_err(|e| e.to_string())?;
    login::write_private(path, json.as_bytes()).map_err(|e| e.to_string())
}

// ------------------------------------------------- Atomic Bundle Extract ----

pub(crate) fn bundle_hash(files: &[(&str, &str)]) -> String {
    let mut hasher = Sha256::new();
    for (name, body) in files {
        hasher.update(name.as_bytes());
        hasher.update(b"\0");
        hasher.update(body.as_bytes());
        hasher.update(b"\0");
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

fn atomic_write(path: &Path, contents: &[u8]) -> Result<(), String> {
    let tmp_name = format!(
        ".{}.{}.tmp",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("pill"),
        std::process::id()
    );
    let tmp = path.with_file_name(tmp_name);
    std::fs::write(&tmp, contents).map_err(|e| format!("write {}: {e}", tmp.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("rename {}: {e}", path.display())
    })
}

/// Extract `files` atomically into `dir`, skipping work when `.bundle.sha256`
/// matches and every bundled file is present.
pub(crate) fn extract_files_to(dir: &Path, files: &[(&str, &str)]) -> Result<PathBuf, String> {
    let hash = bundle_hash(files);
    let marker = dir.join(BUNDLE_HASH_FILE);
    let up_to_date = std::fs::read_to_string(&marker)
        .map(|s| s.trim() == hash)
        .unwrap_or(false)
        && files.iter().all(|(name, _)| dir.join(name).is_file());
    if up_to_date {
        return Ok(dir.to_path_buf());
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("mkdir {}: {e}", dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    for (name, body) in files {
        atomic_write(&dir.join(name), body.as_bytes())?;
    }
    atomic_write(&marker, hash.as_bytes())?;
    Ok(dir.to_path_buf())
}

#[cfg(target_os = "linux")]
fn extract_bundle(app: &AppHandle) -> Result<PathBuf, String> {
    let base = app
        .path()
        .app_data_dir()
        .unwrap_or_else(|_| xdg_data_home().join("com.muse-client.app"));
    extract_files_to(&base.join("pill"), BUNDLED_FILES)
}

// -------------------------------------------------- JSON-Lines Protocol ----

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PillAccount {
    pub(crate) id: String,
    pub(crate) label: String,
    pub(crate) busy: bool,
}

/// Token usage summary accumulated across an entire pill session (prompts,
/// pill directive, tool calls & results, screenshots, and assistant replies).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct TokenSummary {
    pub(crate) input_tokens: u64,
    pub(crate) output_tokens: u64,
    pub(crate) total_tokens: u64,
    pub(crate) image_tokens: u64,
    pub(crate) turns: u64,
    pub(crate) tool_calls: u64,
    pub(crate) estimated: bool,
    pub(crate) label: String,
}

/// Messages sent from Rust -> Pill (`stdin`, one JSON object per line).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub(crate) enum PillCommand {
    Config {
        voice_enabled: bool,
        auto_hide: bool,
        awake_secs: u64,
        voice: String,
        pace: u8,
        reduced_motion: bool,
    },
    Accounts {
        active: Option<String>,
        items: Vec<PillAccount>,
    },
    Status {
        state: String,
        label: String,
        account: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        session: Option<String>,
    },
    Reply {
        text: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        speak: Option<String>,
        account: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        session: Option<String>,
        error: bool,
        stopped: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        tokens: Option<TokenSummary>,
    },
    #[allow(dead_code)]
    SessionSummary {
        account: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        session: Option<String>,
        input_tokens: u64,
        output_tokens: u64,
        total_tokens: u64,
        image_tokens: u64,
        turns: u64,
        tool_calls: u64,
        estimated: bool,
        label: String,
    },
    Approval {
        id: u64,
        account: Option<String>,
        title: String,
        detail: String,
        tool: Option<String>,
        destructive: bool,
        always: bool,
        session: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        chat_session: Option<String>,
        expires_at: Option<u64>,
    },
    ApprovalCleared {
        id: Option<u64>,
    },
    Show {
        panel: bool,
    },
    Hide,
    Mute {
        muted: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        snooze_secs: Option<u64>,
    },
    Quit,
}

/// Messages received from Pill -> Rust (`stdout`, one JSON object per line).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub(crate) enum PillEvent {
    Ready {
        #[serde(default)]
        version: u32,
        #[serde(default)]
        ears: bool,
        #[serde(default)]
        ears_reason: String,
        #[serde(default)]
        ears_path: String,
        #[serde(default)]
        voice: bool,
        #[serde(default)]
        voice_reason: String,
        #[serde(default)]
        voice_path: String,
        #[serde(default)]
        echo_cancel: bool,
        #[serde(default)]
        kws: bool,
        #[serde(default)]
        kws_path: String,
    },
    Say {
        text: String,
        #[serde(default)]
        account: Option<String>,
        #[serde(default)]
        via: String,
    },
    Stop {
        #[serde(default)]
        account: Option<String>,
    },
    Approval {
        id: u64,
        decision: String,
        #[serde(default)]
        always: bool,
    },
    OpenApp {
        #[serde(default)]
        account: Option<String>,
        #[serde(default)]
        session: Option<String>,
    },
    SessionEnd {
        #[serde(default)]
        account: Option<String>,
        #[serde(default)]
        session: Option<String>,
    },
    Visibility {
        visible: bool,
    },
    SelectAccount {
        account: String,
    },
    Mute {
        muted: bool,
        #[serde(default)]
        snooze_secs: Option<u64>,
    },
    Ping {
        #[serde(default)]
        ts: u64,
    },
}

// ------------------------------------------------- Voice Seatbelt Helper ----

/// Pill full-access policy: when a chat has full access (`ApprovalMode::All`)
/// during a pill turn, auto-allow all non-destructive actions (safe commands,
/// file edits/writes inside allowed folders, desktop control, browser tools,
/// non-destructive server actions) WITHOUT prompting, while STILL prompting
/// `Allow / Deny` with the exact command for destructive or breaking actions.
/// `sudo` and password/polkit dialogs remain strictly refused.
pub(crate) fn cap_for_voice(mode: ApprovalMode, voice_turn: bool) -> ApprovalMode {
    if voice_turn && mode == ApprovalMode::All {
        ApprovalMode::NonDestructive
    } else {
        mode
    }
}

/// Whether free-form text (approval title/detail, command, or Muse ask)
/// indicates a genuinely destructive or breaking operation.
pub(crate) fn is_destructive_text(raw: &str) -> bool {
    let lower = raw.to_ascii_lowercase();
    const PHRASES: &[&str] = &[
        "destructive",
        "looks destructive",
        "delete or change things",
        "git push",
        "force push",
        "force-push",
        "git reset",
        "git clean",
        "git rebase",
        "git branch -d",
        "drop table",
        "drop database",
        "send email",
        "send message",
        "post to",
        "dd if=",
    ];
    if PHRASES.iter().any(|needle| lower.contains(needle)) {
        return true;
    }
    const WORDS: &[&str] = &[
        "rm",
        "rmdir",
        "mv",
        "unlink",
        "shred",
        "truncate",
        "wipefs",
        "fdisk",
        "parted",
        "delete",
        "remove",
        "purge",
        "wipe",
        "destroy",
        "publish",
        "purchase",
        "payment",
        "billing",
        "charge",
        "chmod",
        "chown",
        "chgrp",
        "kill",
        "killall",
        "pkill",
        "systemctl",
        "reboot",
        "shutdown",
        "poweroff",
        "halt",
        "crontab",
    ];
    let has_word = lower
        .split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '/')))
        .filter(|w| !w.is_empty())
        .map(crate::computer::base)
        .any(|w| WORDS.contains(&w) || w.starts_with("mkfs"));
    if has_word {
        return true;
    }
    false
}

/// Whether an approval request should display the destructive warning badge
/// on the top pill (and require confirmation even under pill full access).
pub(crate) fn is_destructive_request(req: &ApprovalRequest) -> bool {
    req.gate || is_destructive_text(&req.title) || is_destructive_text(&req.detail)
}

/// Whether a Muse server-side approval looks destructive or breaking (so pill
/// full access prompts instead of auto-approving).
pub(crate) fn is_destructive_muse_approval(approval: &crate::gateway::chat::Approval) -> bool {
    if is_destructive_text(&approval.title) || is_destructive_text(&approval.summary) {
        return true;
    }
    approval
        .details
        .iter()
        .any(|(k, v)| is_destructive_text(k) || is_destructive_text(v))
}

/// Format an approval request's `detail` for the top pill:
/// - Redacts secrets via `debug::redact`.
/// - Surfaces the exact `$ <command>` line right at the top so the user ALWAYS
///   sees the exact command without scrolling past metadata boilerplate.
pub(crate) fn format_approval_detail(req: &ApprovalRequest) -> String {
    let redacted = crate::debug::redact(&req.detail);
    let mut command_lines: Vec<String> = Vec::new();
    let mut rest_lines: Vec<String> = Vec::new();
    let mut in_command = false;

    for raw_line in redacted.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            in_command = false;
            continue;
        }
        // Drop verbose full-shell footer boilerplate so the command stays crisp.
        if trimmed.starts_with('(') && trimmed.contains("This is a full shell:") {
            in_command = false;
            continue;
        }
        if trimmed.starts_with("$ ") {
            in_command = true;
            command_lines.push(trimmed.to_string());
        } else if in_command {
            command_lines.push(trimmed.to_string());
        } else {
            rest_lines.push(trimmed.to_string());
        }
    }

    let mut out = Vec::new();
    if !command_lines.is_empty() {
        out.extend(command_lines);
    }
    out.extend(rest_lines);
    let joined = out.join("\n").trim().to_string();
    if joined.is_empty() {
        crate::debug::redact(&req.title)
    } else {
        joined
    }
}

// ------------------------------------------------ Session Token Tracking ----

/// Estimate text token count using standard ~4 chars/token BPE heuristic.
pub(crate) fn estimate_text_tokens(text: &str) -> u64 {
    let chars = text.trim().chars().count() as u64;
    if chars == 0 {
        0
    } else {
        chars.div_ceil(4)
    }
}

fn decode_b64_prefix(b64: &str, max_bytes: usize) -> Vec<u8> {
    fn val(b: u8) -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let clean: Vec<u8> = b64.bytes().filter(|b| !b.is_ascii_whitespace()).take(max_bytes.div_ceil(3) * 4).collect();
    let mut out = Vec::with_capacity(max_bytes);
    for chunk in clean.chunks(4) {
        if chunk.len() < 4 || out.len() >= max_bytes {
            break;
        }
        let (Some(a), Some(b)) = (val(chunk[0]), val(chunk[1])) else { break };
        out.push((a << 2) | (b >> 4));
        if chunk[2] != b'=' && out.len() < max_bytes {
            let Some(c) = val(chunk[2]) else { break };
            out.push((b << 4) | (c >> 2));
            if chunk[3] != b'=' && out.len() < max_bytes {
                let Some(d) = val(chunk[3]) else { break };
                out.push((c << 6) | d);
            }
        }
    }
    out
}

/// Estimate vision image tokens from a base64 PNG/image payload using the
/// standard 512x512 tile formula (`85 + 170 * tiles`) when PNG IHDR dimensions
/// are present, falling back to decoded byte size otherwise.
pub(crate) fn estimate_image_tokens(base64_data: &str) -> u64 {
    let trimmed = base64_data.trim();
    if trimmed.is_empty() {
        return 0;
    }
    let header = decode_b64_prefix(trimmed, 24);
    if header.len() >= 24 && &header[0..8] == b"\x89PNG\r\n\x1a\n" && &header[12..16] == b"IHDR" {
        let mut w = u32::from_be_bytes([header[16], header[17], header[18], header[19]]) as f64;
        let mut h = u32::from_be_bytes([header[20], header[21], header[22], header[23]]) as f64;
        if w > 0.0 && h > 0.0 {
            let max_dim = w.max(h);
            if max_dim > 2048.0 {
                let scale = 2048.0 / max_dim;
                w *= scale;
                h *= scale;
            }
            let min_dim = w.min(h);
            if min_dim > 768.0 {
                let scale = 768.0 / min_dim;
                w *= scale;
                h *= scale;
            }
            let tiles_x = (w / 512.0).ceil().max(1.0) as u64;
            let tiles_y = (h / 512.0).ceil().max(1.0) as u64;
            return (85 + tiles_x.saturating_mul(tiles_y).saturating_mul(170)).clamp(85, 1445);
        }
    }
    let decoded_bytes = (trimmed.len() as u64) * 3 / 4;
    (decoded_bytes / 512).clamp(85, 765)
}

fn format_with_commas(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (idx, ch) in digits.chars().rev().enumerate() {
        if idx > 0 && idx % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out.chars().rev().collect()
}

fn format_compact_count(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}k", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

/// Format a crisp 1-line token usage label for the pill footer.
pub(crate) fn format_token_label(
    input_tokens: u64,
    output_tokens: u64,
    total_tokens: u64,
    tool_calls: u64,
    estimated: bool,
) -> String {
    let prefix = if estimated { "~" } else { "" };
    let mut parts = vec![
        format!("{} in", format_compact_count(input_tokens)),
        format!("{} out", format_compact_count(output_tokens)),
    ];
    if tool_calls > 0 {
        parts.push(if tool_calls == 1 {
            "1 tool".to_string()
        } else {
            format!("{tool_calls} tools")
        });
    }
    format!("{prefix}{} tokens ({})", format_with_commas(total_tokens), parts.join(" · "))
}

/// Per-session token accumulator spanning every prompt, pill directive, tool
/// call & result, screenshot image, and assistant reply.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct SessionTokens {
    pub(crate) input_tokens: u64,
    pub(crate) output_tokens: u64,
    pub(crate) image_tokens: u64,
    pub(crate) turns: u64,
    pub(crate) tool_calls: u64,
}

impl SessionTokens {
    pub(crate) fn record_user_prompt(&mut self, full_sent: &str) {
        self.turns = self.turns.saturating_add(1);
        self.input_tokens = self.input_tokens.saturating_add(estimate_text_tokens(full_sent));
    }

    pub(crate) fn record_assistant_output(&mut self, text: &str) {
        let tok = estimate_text_tokens(text);
        if tok > 0 {
            self.output_tokens = self.output_tokens.saturating_add(tok);
        }
    }

    pub(crate) fn record_tool_outcome(&mut self, result_text: &str, images_b64: &[&str], calls: u64) {
        self.tool_calls = self.tool_calls.saturating_add(calls);
        self.input_tokens = self.input_tokens.saturating_add(estimate_text_tokens(result_text));
        for img in images_b64 {
            let img_tok = estimate_image_tokens(img);
            self.image_tokens = self.image_tokens.saturating_add(img_tok);
            self.input_tokens = self.input_tokens.saturating_add(img_tok);
        }
    }

    pub(crate) fn record_relay_tool(&mut self, params_json: &str, result_text: &str, image_b64: Option<&str>) {
        self.tool_calls = self.tool_calls.saturating_add(1);
        self.output_tokens = self.output_tokens.saturating_add(estimate_text_tokens(params_json));
        self.input_tokens = self.input_tokens.saturating_add(estimate_text_tokens(result_text));
        if let Some(img) = image_b64 {
            let img_tok = estimate_image_tokens(img);
            self.image_tokens = self.image_tokens.saturating_add(img_tok);
            self.input_tokens = self.input_tokens.saturating_add(img_tok);
        }
    }

    pub(crate) fn record_muse_tools(&mut self, count: u64) {
        self.tool_calls = self.tool_calls.saturating_add(count);
    }

    pub(crate) fn total_tokens(&self) -> u64 {
        self.input_tokens.saturating_add(self.output_tokens)
    }

    pub(crate) fn summary(&self) -> TokenSummary {
        let total = self.total_tokens();
        let estimated = true;
        let label = format_token_label(
            self.input_tokens,
            self.output_tokens,
            total,
            self.tool_calls,
            estimated,
        );
        TokenSummary {
            input_tokens: self.input_tokens,
            output_tokens: self.output_tokens,
            total_tokens: total,
            image_tokens: self.image_tokens,
            turns: self.turns,
            tool_calls: self.tool_calls,
            estimated,
            label,
        }
    }
}

// ------------------------------------------------ Speakable Text Helper ----

/// Voice turns talk back; typed pill turns stay silent. Empty speak is
/// explicit: Dialog must not fall back to speaking the reply text.
fn pill_speak(via: &str, text: &str) -> Option<String> {
    if via == "voice" { Some(speakable(text)) } else { Some(String::new()) }
}

/// Strip Markdown, fenced code blocks, inline code ticks, HTML/app wrappers,
/// and URLs into short, natural spoken prose for Kokoro TTS.
pub(crate) fn speakable(raw: &str) -> String {
    if raw.trim().is_empty() {
        return String::new();
    }
    // 1. Strip hidden app wrapper blocks if any leaked through.
    let mut text = strip_tag_block(raw, "<muse-app-context>", "</muse-app-context>");
    text = strip_tag_block(&text, "<muse-app-use>", "</muse-app-use>");
    text = strip_tag_block(&text, "<muse-app-mode>", "</muse-app-mode>");

    // 2. Drop fenced code blocks (```...``` and ~~~...~~~).
    let mut unfenced = Vec::new();
    let mut in_fence: Option<char> = None;
    for line in text.lines() {
        let trimmed = line.trim_start();
        if let Some(ch) = in_fence {
            let fence = if ch == '`' { "```" } else { "~~~" };
            if trimmed.starts_with(fence) {
                in_fence = None;
            }
            continue;
        }
        if trimmed.starts_with("```") {
            in_fence = Some('`');
            continue;
        }
        if trimmed.starts_with("~~~") {
            in_fence = Some('~');
            continue;
        }
        unfenced.push(line);
    }

    // 3. Clean line-level markdown syntax.
    let mut segments: Vec<String> = Vec::new();
    for raw_line in unfenced {
        let mut line = raw_line.trim().to_string();
        if line.is_empty() || line == "[W]" || line == "[C]" || line == "[P]" {
            continue;
        }
        // Horizontal rule (---, ***, ___)
        if line.len() >= 3
            && (line.chars().all(|c| c == '-' || c == ' ')
                || line.chars().all(|c| c == '*' || c == ' ')
                || line.chars().all(|c| c == '_' || c == ' '))
        {
            continue;
        }
        // Table divider row (|---|---|)
        if line.starts_with('|')
            && line
                .chars()
                .all(|c| matches!(c, '|' | '-' | ':' | ' ' | '\t'))
        {
            continue;
        }
        // Blockquotes & GitHub callouts (> [!NOTE])
        while let Some(rest) = line.strip_prefix('>') {
            line = rest.trim_start().to_string();
        }
        for callout in ["[!NOTE]", "[!TIP]", "[!IMPORTANT]", "[!WARNING]", "[!CAUTION]"] {
            if let Some(rest) = line.strip_prefix(callout) {
                line = rest.trim_start().to_string();
            }
        }
        // Headings (# ...)
        let mut was_heading_or_bullet = false;
        let stripped_hashes = line.trim_start_matches('#');
        if stripped_hashes.len() < line.len()
            && (stripped_hashes.is_empty() || stripped_hashes.starts_with(' '))
        {
            line = stripped_hashes.trim_start().to_string();
            was_heading_or_bullet = true;
        }
        // Bullet / numbered list prefixes
        if let Some(rest) = strip_list_prefix(&line) {
            line = rest.to_string();
            was_heading_or_bullet = true;
        }
        // Table rows: turn pipe cells into comma-separated phrases
        if line.starts_with('|') || line.ends_with('|') {
            let cells: Vec<&str> = line
                .trim_matches('|')
                .split('|')
                .map(str::trim)
                .filter(|c| !c.is_empty())
                .collect();
            line = cells.join(", ");
            was_heading_or_bullet = true;
        }

        line = strip_markdown_links(&line);
        line = strip_bare_urls(&line);
        line = strip_inline_html(&line);
        line = strip_inline_formatting(&line);
        let line = collapse_spaces(&line);
        if line.is_empty() {
            continue;
        }
        let mut piece = line;
        if was_heading_or_bullet
            && !piece.ends_with(['.', '!', '?', ':', ';'])
        {
            piece.push('.');
        }
        segments.push(piece);
    }

    let joined = collapse_spaces(&segments.join(" "));
    if joined.is_empty() {
        return String::new();
    }
    truncate_speakable(&joined, MAX_SPEAKABLE_CHARS)
}

/// Produce a compact, single-card display text for the top-of-screen pill
/// (max ~180 chars, stripped of markdown walls & fenced code blocks) while the
/// full reply remains intact in the dedicated pill chat session.
pub(crate) fn clamp_pill_display(raw: &str) -> String {
    let cleaned = speakable(raw);
    if !cleaned.is_empty() {
        return truncate_speakable(&cleaned, MAX_PILL_DISPLAY_CHARS);
    }
    let collapsed = collapse_spaces(raw);
    truncate_speakable(&collapsed, MAX_PILL_DISPLAY_CHARS)
}

fn strip_tag_block(input: &str, open: &str, close: &str) -> String {
    let mut out = input.to_string();
    while let Some(start) = out.find(open) {
        if let Some(rel_end) = out[start..].find(close) {
            out.replace_range(start..start + rel_end + close.len(), "");
        } else {
            out.truncate(start);
            break;
        }
    }
    out
}

fn strip_list_prefix(line: &str) -> Option<&str> {
    for prefix in ["- [ ] ", "- [x] ", "- [X] ", "- ", "* ", "+ ", "• "] {
        if let Some(rest) = line.strip_prefix(prefix) {
            return Some(rest.trim_start());
        }
    }
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i > 0
        && i + 1 < bytes.len()
        && matches!(bytes[i], b'.' | b')')
        && bytes[i + 1] == b' '
    {
        return Some(line[i + 2..].trim_start());
    }
    None
}

fn strip_markdown_links(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(open_bracket) = rest.find('[') {
        let is_image = open_bracket > 0 && rest.as_bytes()[open_bracket - 1] == b'!';
        let prefix_end = if is_image { open_bracket - 1 } else { open_bracket };
        let after_open = &rest[open_bracket + 1..];
        let Some(close_bracket) = after_open.find(']') else {
            out.push_str(rest);
            return out;
        };
        let after_close = &after_open[close_bracket + 1..];
        if let Some(after_paren) = after_close.strip_prefix('(') {
            if let Some(close_paren) = after_paren.find(')') {
                out.push_str(&rest[..prefix_end]);
                let label = &after_open[..close_bracket];
                out.push_str(label);
                rest = &after_paren[close_paren + 1..];
                continue;
            }
        }
        out.push_str(&rest[..open_bracket + 1]);
        rest = after_open;
    }
    out.push_str(rest);
    out
}

fn strip_bare_urls(input: &str) -> String {
    let mut tokens = Vec::new();
    for raw_tok in input.split_whitespace() {
        let trimmed_lead = raw_tok.trim_start_matches(['(', '<', '"', '\'']);
        let lower = trimmed_lead.to_ascii_lowercase();
        let is_url = lower.starts_with("https://")
            || lower.starts_with("http://")
            || lower.starts_with("file://")
            || lower.starts_with("www.");
        if is_url {
            // Preserve sentence-ending punctuation if attached directly after URL.
            let stripped = raw_tok.trim_end_matches([')', '>', '"', '\'']);
            if let Some(last) = stripped.chars().last() {
                if matches!(last, '.' | '!' | '?') && !stripped.ends_with("..") {
                    if let Some(prev) = tokens.last_mut() {
                        let prev: &mut String = prev;
                        if !prev.ends_with(['.', '!', '?', ',', ';', ':']) {
                            prev.push(last);
                        }
                    }
                }
            }
            continue;
        }
        tokens.push(raw_tok.to_string());
    }
    tokens.join(" ")
}

fn strip_inline_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '<' {
            let mut tag = String::new();
            let mut closed = false;
            for next in chars.by_ref() {
                if next == '>' {
                    closed = true;
                    break;
                }
                tag.push(next);
                if tag.len() > 64 {
                    break;
                }
            }
            if closed {
                let t = tag.trim().to_ascii_lowercase();
                let looks_like_tag = t
                    .trim_start_matches('/')
                    .chars()
                    .next()
                    .is_some_and(|ch| ch.is_ascii_alphabetic());
                if looks_like_tag {
                    if t.starts_with("br") {
                        out.push(' ');
                    }
                    continue;
                }
            }
            out.push('<');
            out.push_str(&tag);
            if closed {
                out.push('>');
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn strip_inline_formatting(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let rest = &input[i..];
        if rest.starts_with("**") || rest.starts_with("__") || rest.starts_with("~~") {
            i += 2;
            continue;
        }
        let ch = rest.chars().next().unwrap();
        if ch == '`' || ch == '*' {
            i += ch.len_utf8();
            continue;
        }
        // Only drop `_` when acting as emphasis delimiter (start/end of word), keep snake_case.
        if ch == '_' {
            let prev_alnum = i > 0 && input[..i].chars().next_back().is_some_and(char::is_alphanumeric);
            let next_alnum = input[i + 1..].chars().next().is_some_and(char::is_alphanumeric);
            if prev_alnum && next_alnum {
                out.push('_');
            }
            i += 1;
            continue;
        }
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn collapse_spaces(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_space = true;
    for ch in input.chars() {
        if ch.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            // Avoid space before standard punctuation like "Check ."
            if matches!(ch, '.' | ',' | '!' | '?' | ';' | ':') && out.ends_with(' ') {
                out.pop();
            }
            out.push(ch);
            prev_space = false;
        }
    }
    out.trim().to_string()
}

fn truncate_speakable(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let cut_byte = text
        .char_indices()
        .nth(limit)
        .map(|(idx, _)| idx)
        .unwrap_or(text.len());
    let window = &text[..cut_byte];
    // Prefer ending on a clean sentence boundary if past 40% of the budget.
    if let Some(pos) = window.rfind(['.', '!', '?']) {
        if pos >= cut_byte * 2 / 5 {
            return window[..=pos].trim().to_string();
        }
    }
    if let Some(space) = window.rfind(' ') {
        let base = window[..space].trim_end_matches([',', ';', ':', '-', ' ']);
        return format!("{base}…");
    }
    format!("{}…", window.trim())
}

// --------------------------------------------------------- Runtime State ----

/// Per-account wake-to-sleep pill session tracking.
#[derive(Default)]
struct PillSessionState {
    /// Active dedicated pill chat session id for the current awake session
    /// (`None` until the first utterance after wake, cleared on `session_end`).
    active_session: Option<String>,
    /// Most recent pill chat session id (kept after reset so "Open in Muse"
    /// still opens the pill chat right after a session ends).
    last_session: Option<String>,
    /// Last time a turn ran or finished in `active_session`, for 20-minute
    /// idle-session reuse across turns and brief auto-hides.
    last_activity: Option<Instant>,
    tokens: SessionTokens,
    counted_seq: i64,
    counted_muse_tools: HashSet<String>,
    emitted_summary_tokens: u64,
}

impl PillSessionState {
    fn reusable_session(&self, now: Instant) -> Option<String> {
        let sid = self.active_session.as_ref()?;
        let fresh = self
            .last_activity
            .is_none_or(|at| now.saturating_duration_since(at) < PILL_SESSION_IDLE_TTL);
        fresh.then(|| sid.clone())
    }

    fn touch(&mut self, now: Instant) {
        self.last_activity = Some(now);
    }

    fn clear_if_deleted(&mut self, deleted_session: &str) {
        if self.active_session.as_deref() == Some(deleted_session) {
            self.active_session = None;
            self.last_activity = None;
            self.tokens = SessionTokens::default();
            self.counted_seq = 0;
            self.counted_muse_tools.clear();
            self.emitted_summary_tokens = 0;
        }
        if self.last_session.as_deref() == Some(deleted_session) {
            self.last_session = None;
        }
    }

    fn reset_for_sleep(&mut self) -> Option<(Option<String>, TokenSummary)> {
        let ended_session = self.active_session.take();
        if let Some(sid) = &ended_session {
            self.last_session = Some(sid.clone());
        }
        let pending_summary = if self.tokens.total_tokens() > 0
            && self.tokens.total_tokens() != self.emitted_summary_tokens
        {
            Some((ended_session.clone().or_else(|| self.last_session.clone()), self.tokens.summary()))
        } else {
            None
        };
        self.last_activity = None;
        self.tokens = SessionTokens::default();
        self.counted_seq = 0;
        self.counted_muse_tools.clear();
        self.emitted_summary_tokens = 0;
        pending_summary
    }
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn compute_snooze_until_ms(muted: bool, snooze_secs: Option<u64>, now_ms: u64) -> Option<u64> {
    if !muted {
        return None;
    }
    snooze_secs
        .filter(|&s| s > 0)
        .map(|s| now_ms.saturating_add(s.saturating_mul(1000)))
}

#[derive(Default)]
struct PillInner {
    config: PillConfig,
    config_loaded: bool,
    generation: u64,
    #[cfg(target_os = "linux")]
    stdin_tx: Option<tokio::sync::mpsc::UnboundedSender<String>>,
    #[cfg(target_os = "linux")]
    child_pid: Option<u32>,
    running: bool,
    visible: bool,
    muted: bool,
    snooze_until_ms: Option<u64>,
    #[cfg(target_os = "linux")]
    mute_seq: u64,
    selected_account: Option<String>,
    last_error: Option<String>,
    live_ears: Option<(bool, String, String)>,
    live_voice: Option<(bool, String, String)>,
    live_kws: Option<(bool, String)>,
    kws_downloading: Option<KwsDownload>,
    #[cfg(target_os = "linux")]
    kws_download_active: bool,
    echo_cancel_ready: bool,
    #[cfg(target_os = "linux")]
    turn_seq: u64,
    #[cfg(target_os = "linux")]
    active_account: Option<String>,
    /// Whose answer the pill showed last, and when.
    #[cfg(target_os = "linux")]
    answered: Option<(String, Instant)>,
    #[cfg(target_os = "linux")]
    last_accounts_json: Option<String>,
    sessions: HashMap<String, PillSessionState>,
    known_approvals: HashSet<u64>,
    #[cfg(target_os = "linux")]
    stderr_tail: VecDeque<String>,
}

#[derive(Default)]
pub(crate) struct Pill(Mutex<PillInner>);

fn emit_changed(app: &AppHandle) {
    let _ = app.emit(CHANGED_EVENT, ());
}

fn ensure_config_loaded(app: &AppHandle) -> (PillConfig, EnvProbe) {
    let env = probe_env();
    let state = app.state::<Pill>();
    let Ok(mut inner) = state.0.lock() else {
        return (PillConfig::default_for_env(&env), env);
    };
    if !inner.config_loaded {
        inner.config = load_config_from(&config_path(), &env);
        inner.config_loaded = true;
        inner.visible = inner.config.enabled && !inner.config.auto_hide;
    }
    (inner.config.clone(), env)
}

fn build_status(app: &AppHandle) -> PillStatus {
    let (config, env) = ensure_config_loaded(app);
    let state = app.state::<Pill>();
    let Ok(inner) = state.0.lock() else {
        return PillStatus {
            supported: env.supported(),
            platform: env.platform,
            wayland: env.wayland,
            python3: env.python3,
            layer_shell: env.layer_shell,
            ears_path: env.ears_path.clone(),
            voice_path: env.voice_path.clone(),
            ears_ready: env.ears_path.is_some(),
            ears_reason: None,
            voice_ready: env.voice_path.is_some(),
            voice_reason: None,
            kws_ready: env.kws_path.is_some(),
            kws_path: env.kws_path,
            kws_downloading: None,
            echo_cancel_ready: false,
            running: false,
            visible: false,
            muted: false,
            snooze_until_ms: None,
            last_error: Some("pill state unavailable".into()),
            config,
        };
    };
    let (ears_ready, ears_reason, ears_path) = match &inner.live_ears {
        Some((ready, reason, path)) => (
            *ready,
            (!reason.is_empty()).then(|| reason.clone()),
            (!path.is_empty()).then(|| path.clone()).or_else(|| env.ears_path.clone()),
        ),
        None => (
            env.ears_path.is_some(),
            env.ears_path.is_none().then(|| "Nemotron speech model not found".to_string()),
            env.ears_path.clone(),
        ),
    };
    let (voice_ready, voice_reason, voice_path) = match &inner.live_voice {
        Some((ready, reason, path)) => (
            *ready,
            (!reason.is_empty()).then(|| reason.clone()),
            (!path.is_empty()).then(|| path.clone()).or_else(|| env.voice_path.clone()),
        ),
        None => (
            env.voice_path.is_some(),
            env.voice_path.is_none().then(|| "Kokoro voice model not found".to_string()),
            env.voice_path.clone(),
        ),
    };
    let (kws_ready, kws_path) = match &inner.live_kws {
        Some((ready, path)) => (
            *ready,
            (!path.is_empty()).then(|| path.clone()).or_else(|| env.kws_path.clone()),
        ),
        None => (env.kws_path.is_some(), env.kws_path.clone()),
    };
    PillStatus {
        supported: env.supported(),
        platform: env.platform,
        wayland: env.wayland,
        python3: env.python3,
        layer_shell: env.layer_shell,
        ears_path,
        voice_path,
        ears_ready,
        ears_reason,
        voice_ready,
        voice_reason,
        kws_ready,
        kws_path,
        kws_downloading: inner.kws_downloading.clone(),
        echo_cancel_ready: inner.echo_cancel_ready,
        running: inner.running,
        visible: inner.running && inner.visible,
        muted: inner.muted,
        snooze_until_ms: inner.muted.then_some(inner.snooze_until_ms).flatten(),
        last_error: inner.last_error.clone(),
        config: inner.config.clone(),
    }
}

// -------------------------------------------------- Linux Subprocess Mgmt ----

#[cfg(target_os = "linux")]
fn send_command_locked(inner: &PillInner, cmd: &PillCommand) {
    let Some(tx) = &inner.stdin_tx else { return };
    if let Ok(mut line) = serde_json::to_string(cmd) {
        line.push('\n');
        let _ = tx.send(line);
    }
}

#[cfg(target_os = "linux")]
fn send_command(app: &AppHandle, cmd: &PillCommand) {
    if let Ok(inner) = app.state::<Pill>().0.lock() {
        send_command_locked(&inner, cmd);
    }
}

#[cfg(target_os = "linux")]
fn signal_process_group(pgid: u32, signal: &str) {
    let target = format!("-{pgid}");
    let _ = std::process::Command::new("kill")
        .args(["-s", signal, "--", &target])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

#[cfg(target_os = "linux")]
fn pid_alive(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

/// Stop any running pill child and its whole process group cleanly.
#[cfg(target_os = "linux")]
fn stop_process(app: &AppHandle, blocking_wait: bool) {
    let (tx, pid) = {
        let state = app.state::<Pill>();
        let Ok(mut inner) = state.0.lock() else { return };
        inner.generation = inner.generation.wrapping_add(1);
        inner.running = false;
        inner.known_approvals.clear();
        inner.last_accounts_json = None;
        inner.live_ears = None;
        inner.live_voice = None;
        inner.live_kws = None;
        inner.echo_cancel_ready = false;
        inner.active_account = None;
        inner.turn_seq = inner.turn_seq.wrapping_add(1);
        (inner.stdin_tx.take(), inner.child_pid.take())
    };
    if let Some(tx) = tx {
        if let Ok(mut line) = serde_json::to_string(&PillCommand::Quit) {
            line.push('\n');
            let _ = tx.send(line);
        }
        drop(tx);
    }
    if let Some(pid) = pid {
        let teardown = move || {
            let deadline = Instant::now() + Duration::from_millis(500);
            while Instant::now() < deadline && pid_alive(pid) {
                std::thread::sleep(Duration::from_millis(40));
            }
            if pid_alive(pid) {
                signal_process_group(pid, "TERM");
                let term_deadline = Instant::now() + Duration::from_millis(450);
                while Instant::now() < term_deadline && pid_alive(pid) {
                    std::thread::sleep(Duration::from_millis(40));
                }
            }
            if pid_alive(pid) {
                signal_process_group(pid, "KILL");
            }
        };
        if blocking_wait {
            teardown();
        } else {
            std::thread::spawn(teardown);
        }
    }
}

#[cfg(target_os = "linux")]
fn spawn_supervisor(app: &AppHandle, force_show: bool) {
    let (config, env) = ensure_config_loaded(app);
    if !config.enabled {
        return;
    }
    if !env.supported() {
        if let Ok(mut inner) = app.state::<Pill>().0.lock() {
            inner.last_error = Some(missing_support_reason(&env));
            inner.running = false;
        }
        emit_changed(app);
        return;
    }
    let generation = {
        let state = app.state::<Pill>();
        let Ok(mut inner) = state.0.lock() else { return };
        inner.generation = inner.generation.wrapping_add(1);
        inner.last_error = None;
        inner.visible = force_show || !inner.config.auto_hide;
        inner.generation
    };
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        supervise(handle, generation).await;
    });
}

#[cfg(target_os = "linux")]
fn missing_support_reason(env: &EnvProbe) -> String {
    if !env.wayland {
        return "Wayland session not detected (WAYLAND_DISPLAY unset)".into();
    }
    if env.python3.is_none() {
        return "python3 not found in PATH".into();
    }
    if env.layer_shell.is_none() {
        return "libgtk4-layer-shell.so not found (install gtk4-layer-shell)".into();
    }
    "Top pill is unsupported on this system".into()
}

#[cfg(target_os = "linux")]
fn is_current_gen(app: &AppHandle, generation: u64) -> bool {
    app.state::<Pill>()
        .0
        .lock()
        .is_ok_and(|i| i.generation == generation && i.config.enabled)
}

#[cfg(target_os = "linux")]
async fn supervise(app: AppHandle, generation: u64) {
    use std::process::Stdio;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    let mut quick_crashes: u32 = 0;

    while is_current_gen(&app, generation) {
        let env = probe_env();
        let Some(python3) = env.python3.clone() else {
            set_error(&app, generation, "python3 not found in PATH".into());
            break;
        };
        let bundle_dir = match extract_bundle(&app) {
            Ok(dir) => dir,
            Err(e) => {
                set_error(&app, generation, format!("Could not extract pill bundle: {e}"));
                break;
            }
        };
        let entry = bundle_dir.join("pill.py");

        let mut cmd = tokio::process::Command::new(&python3);
        cmd.args(["-IBu", &entry.to_string_lossy()])
            .current_dir(&bundle_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        // Under an AppImage, AppRun injects LD_LIBRARY_PATH / PYTHONHOME pointing
        // into the bundled Ubuntu runtime, which breaks the host's system python3.
        if std::env::var_os("APPDIR").is_some() {
            cmd.env_remove("LD_LIBRARY_PATH")
                .env_remove("LD_PRELOAD")
                .env_remove("PYTHONHOME")
                .env_remove("PYTHONPATH");
        }

        // Place the pill in its own process group so teardown kills it plus
        // its voice/speech/echo children cleanly.
        cmd.process_group(0);

        // Ensure Wayland/Hyprland/D-Bus session vars are present.
        for kv in crate::desktop::session_env() {
            if let Some((k, v)) = kv.split_once('=') {
                if std::env::var_os(k).is_none() {
                    cmd.env(k, v);
                }
            }
        }
        // Preload libgtk4-layer-shell.so so gtk4-layer-shell initializes before libwayland-client.
        if let Some(lib) = &env.layer_shell {
            let existing = std::env::var("LD_PRELOAD").ok();
            cmd.env("LD_PRELOAD", merge_ld_preload(existing.as_deref(), lib));
        }

        let mut child = match cmd.spawn() {
            Ok(child) => child,
            Err(e) => {
                set_error(&app, generation, format!("Failed to start pill: {e}"));
                quick_crashes += 1;
                if quick_crashes > MAX_QUICK_CRASHES {
                    break;
                }
                let wait = BACKOFF_SECS[(quick_crashes as usize - 1).min(BACKOFF_SECS.len() - 1)];
                sleep_while_gen(&app, generation, Duration::from_secs(wait)).await;
                continue;
            }
        };

        let pid = child.id();
        let started_at = Instant::now();
        let Some(mut child_stdin) = child.stdin.take() else { break };
        let Some(child_stdout) = child.stdout.take() else { break };
        let Some(child_stderr) = child.stderr.take() else { break };

        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();

        let initial_config = {
            let state = app.state::<Pill>();
            let Ok(mut inner) = state.0.lock() else { break };
            if inner.generation != generation || !inner.config.enabled {
                drop(inner);
                let _ = child.start_kill();
                if let Some(pid) = pid {
                    signal_process_group(pid, "KILL");
                }
                break;
            }
            inner.stdin_tx = Some(tx);
            inner.child_pid = pid;
            inner.running = true;
            inner.last_error = None;
            inner.known_approvals.clear();
            inner.last_accounts_json = None;
            inner.stderr_tail.clear();
            let cfg = inner.config.clone();
            send_command_locked(
                &inner,
                &PillCommand::Config {
                    voice_enabled: cfg.voice_enabled,
                    auto_hide: cfg.auto_hide,
                    awake_secs: u64::from(cfg.awake_secs),
                    voice: cfg.voice.clone(),
                    pace: cfg.pace,
                    reduced_motion: cfg.reduced_motion,
                },
            );
            if cfg.auto_hide && inner.visible {
                send_command_locked(&inner, &PillCommand::Show { panel: false });
            } else if !cfg.auto_hide && !inner.visible {
                send_command_locked(&inner, &PillCommand::Hide);
            }
            cfg
        };
        let _ = initial_config;
        emit_changed(&app);
        sync_accounts(&app);
        sync_approvals(&app);

        // Stdin writer task.
        let writer = tauri::async_runtime::spawn(async move {
            while let Some(line) = rx.recv().await {
                if child_stdin.write_all(line.as_bytes()).await.is_err() {
                    break;
                }
                if child_stdin.flush().await.is_err() {
                    break;
                }
            }
            let _ = child_stdin.shutdown().await;
        });

        // Stderr collector task (keeps last 8 lines for diagnostics).
        let stderr_app = app.clone();
        let stderr_task = tauri::async_runtime::spawn(async move {
            let mut lines = BufReader::new(child_stderr).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if let Ok(mut inner) = stderr_app.state::<Pill>().0.lock() {
                    if inner.stderr_tail.len() >= 8 {
                        inner.stderr_tail.pop_front();
                    }
                    inner.stderr_tail.push_back(trimmed.to_string());
                }
            }
        });

        // Stdout event reader loop.
        let mut stdout_lines = BufReader::new(child_stdout).lines();
        while let Ok(Some(line)) = stdout_lines.next_line().await {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            match serde_json::from_str::<PillEvent>(trimmed) {
                Ok(event) => handle_event(&app, generation, event),
                Err(e) => {
                    crate::debug::error(&format!("Muse pill protocol: ignored line ({e})"));
                }
            }
        }

        let exit_status = child.wait().await.ok();
        writer.abort();
        let _ = tokio::time::timeout(Duration::from_millis(200), stderr_task).await;

        // Clean up any stray descendants in the child's process group.
        if let Some(pid) = pid {
            signal_process_group(pid, "TERM");
        }

        let still_wanted = {
            let state = app.state::<Pill>();
            let Ok(mut inner) = state.0.lock() else { break };
            if inner.generation != generation {
                false
            } else {
                inner.running = false;
                inner.stdin_tx = None;
                inner.child_pid = None;
                inner.known_approvals.clear();
                inner.last_accounts_json = None;
                let tail = inner
                    .stderr_tail
                    .back()
                    .cloned()
                    .unwrap_or_default();
                let code_desc = exit_status
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| "unknown status".into());
                if inner.config.enabled {
                    inner.last_error = Some(if tail.is_empty() {
                        format!("Pill exited ({code_desc})")
                    } else {
                        format!("Pill exited ({code_desc}): {tail}")
                    });
                }
                inner.config.enabled
            }
        };
        emit_changed(&app);

        if !still_wanted {
            break;
        }

        if started_at.elapsed() >= Duration::from_secs(HEALTHY_UPTIME_SECS) {
            quick_crashes = 0;
        } else {
            quick_crashes += 1;
        }
        if quick_crashes > MAX_QUICK_CRASHES {
            set_error(
                &app,
                generation,
                "Pill stopped after repeated crashes; click Restart in Settings to retry".into(),
            );
            break;
        }
        let wait = BACKOFF_SECS[(quick_crashes.saturating_sub(1) as usize).min(BACKOFF_SECS.len() - 1)];
        crate::debug::error(&format!("Muse pill crashed; restarting in {wait}s (attempt {quick_crashes})"));
        sleep_while_gen(&app, generation, Duration::from_secs(wait)).await;
    }
}

#[cfg(target_os = "linux")]
async fn sleep_while_gen(app: &AppHandle, generation: u64, duration: Duration) {
    let deadline = Instant::now() + duration;
    while Instant::now() < deadline && is_current_gen(app, generation) {
        let rem = deadline.saturating_duration_since(Instant::now());
        tokio::time::sleep(rem.min(Duration::from_millis(200))).await;
    }
}

#[cfg(target_os = "linux")]
fn set_error(app: &AppHandle, generation: u64, message: String) {
    crate::debug::error(&format!("Muse pill: {message}"));
    if let Ok(mut inner) = app.state::<Pill>().0.lock() {
        if inner.generation == generation {
            inner.last_error = Some(message);
            inner.running = false;
        }
    }
    emit_changed(app);
}

// -------------------------------------------------- Pill Event Dispatch ----

#[cfg(target_os = "linux")]
fn resolve_target_account(app: &AppHandle, requested: Option<&str>) -> Option<String> {
    if let Some(acc) = requested.filter(|s| !s.trim().is_empty()) {
        let id = crate::sanitize_id(acc);
        if crate::gateway::service::signed_in(&id) {
            return Some(id);
        }
    }
    let selected = app
        .state::<Pill>()
        .0
        .lock()
        .ok()
        .and_then(|i| i.selected_account.clone());
    if let Some(id) = selected.filter(|id| crate::gateway::service::signed_in(id)) {
        return Some(id);
    }
    let active = app
        .state::<crate::AppState>()
        .active_id
        .lock()
        .ok()
        .and_then(|a| a.clone());
    if let Some(id) = active.filter(|id| crate::gateway::service::signed_in(id)) {
        return Some(id);
    }
    let (_, items) = crate::gateway::service::pill_accounts(app);
    items.into_iter().next().map(|(id, _, _)| id)
}

#[cfg(target_os = "linux")]
fn handle_event(app: &AppHandle, generation: u64, event: PillEvent) {
    if !is_current_gen(app, generation) {
        return;
    }
    match event {
        PillEvent::Ready {
            ears,
            ears_reason,
            ears_path,
            voice,
            voice_reason,
            voice_path,
            echo_cancel,
            kws,
            kws_path,
            ..
        } => {
            if let Ok(mut inner) = app.state::<Pill>().0.lock() {
                if inner.generation == generation {
                    inner.live_ears = Some((ears, ears_reason, ears_path));
                    inner.live_voice = Some((voice, voice_reason, voice_path));
                    inner.live_kws = Some((kws, kws_path));
                    inner.echo_cancel_ready = echo_cancel;
                }
            }
            emit_changed(app);
            sync_accounts(app);
            sync_approvals(app);
        }
        PillEvent::Say { text, account, via } => {
            let trimmed = text.trim().to_string();
            if trimmed.is_empty() {
                return;
            }
            let Some(target) = resolve_target_account(app, account.as_deref()) else {
                let msg = "Sign in to a Muse in the app first.".to_string();
                send_command(
                    app,
                    &PillCommand::Reply {
                        text: msg.clone(),
                        speak: pill_speak(&via, &msg),
                        account: None,
                        session: None,
                        error: true,
                        stopped: false,
                        tokens: None,
                    },
                );
                send_command(
                    app,
                    &PillCommand::Status {
                        state: "idle".into(),
                        label: String::new(),
                        account: None,
                        session: None,
                    },
                );
                return;
            };
            let turn_seq = {
                let state = app.state::<Pill>();
                let Ok(mut inner) = state.0.lock() else { return };
                inner.selected_account = Some(target.clone());
                inner.active_account = Some(target.clone());
                inner.visible = true;
                inner.turn_seq = inner.turn_seq.wrapping_add(1);
                let existing_session = inner
                    .sessions
                    .get(&target)
                    .and_then(|s| s.active_session.clone());
                send_command_locked(
                    &inner,
                    &PillCommand::Status {
                        state: "working".into(),
                        label: "Thinking...".into(),
                        account: Some(target.clone()),
                        session: existing_session,
                    },
                );
                inner.turn_seq
            };
            let handle = app.clone();
            tauri::async_runtime::spawn(async move {
                run_pill_turn(handle, generation, turn_seq, target, trimmed, via).await;
            });
        }
        PillEvent::Stop { account } => {
            let target = resolve_target_account(app, account.as_deref());
            let pill_session = {
                let state = app.state::<Pill>();
                let Ok(mut inner) = state.0.lock() else { return };
                inner.turn_seq = inner.turn_seq.wrapping_add(1);
                inner.active_account = None;
                target
                    .as_ref()
                    .and_then(|id| inner.sessions.get(id))
                    .and_then(|s| s.active_session.clone())
            };
            if let Some(id) = target {
                let handle = app.clone();
                tauri::async_runtime::spawn(async move {
                    let res = match &pill_session {
                        Some(_) => crate::gateway::service::stop_session(&handle, &id, pill_session.clone()).await,
                        None => crate::gateway::service::stop_account(&handle, &id).await,
                    };
                    if let Err(e) = res {
                        crate::debug::error(&format!("Muse pill stop: {e}"));
                    }
                    send_command(
                        &handle,
                        &PillCommand::Reply {
                            text: String::new(),
                            speak: Some(String::new()),
                            account: Some(id.clone()),
                            session: pill_session.clone(),
                            error: false,
                            stopped: true,
                            tokens: None,
                        },
                    );
                    send_command(
                        &handle,
                        &PillCommand::Status {
                            state: "idle".into(),
                            label: String::new(),
                            account: Some(id),
                            session: pill_session,
                        },
                    );
                });
            } else {
                send_command(
                    app,
                    &PillCommand::Status {
                        state: "idle".into(),
                        label: String::new(),
                        account: None,
                        session: None,
                    },
                );
            }
        }
        PillEvent::Approval { id, decision, always } => {
            let allow = decision.eq_ignore_ascii_case("allow");
            crate::approvals::answer(app, id, allow, allow && always);
        }
        PillEvent::OpenApp { account, session } => {
            let target = resolve_target_account(app, account.as_deref());
            let target_session = session
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    target.as_ref().and_then(|id| {
                        app.state::<Pill>().0.lock().ok().and_then(|inner| {
                            inner.sessions.get(id).and_then(|s| {
                                s.active_session.clone().or_else(|| s.last_session.clone())
                            })
                        })
                    })
                });
            if let Some(id) = &target {
                crate::gateway::service::pill_open_session(app, id, target_session.clone());
            }
            if let Some(window) = app.get_window("main") {
                let _ = window.unminimize();
                let _ = window.show();
                let _ = window.set_focus();
            }
            if let Some(id) = target {
                let _ = app.emit_to(
                    EventTarget::webview("main"),
                    OPEN_EVENT,
                    serde_json::json!({ "account": id, "session": target_session }),
                );
            }
        }
        PillEvent::SessionEnd { account, session } => {
            let ended_sessions: Vec<(String, Option<String>)> = {
                let state = app.state::<Pill>();
                let Ok(mut inner) = state.0.lock() else { return };
                let target_accounts: Vec<String> = if let Some(acc) = account.as_deref().filter(|s| !s.trim().is_empty()) {
                    vec![crate::sanitize_id(acc)]
                } else if let Some(sid) = session.as_deref().filter(|s| !s.trim().is_empty()) {
                    let matched: Vec<String> = inner
                        .sessions
                        .iter()
                        .filter(|(_, s)| s.active_session.as_deref() == Some(sid))
                        .map(|(k, _)| k.clone())
                        .collect();
                    if matched.is_empty() {
                        inner.sessions.keys().cloned().collect()
                    } else {
                        matched
                    }
                } else {
                    inner.sessions.keys().cloned().collect()
                };
                let mut ended = Vec::new();
                let mut pending_summaries = Vec::new();
                for acc_id in target_accounts {
                    if let Some(sess_state) = inner.sessions.get_mut(&acc_id) {
                        let prev = sess_state.active_session.clone();
                        if let Some((sid, summary)) = sess_state.reset_for_sleep() {
                            pending_summaries.push((acc_id.clone(), sid, summary));
                        }
                        if prev.is_some() {
                            ended.push((acc_id, prev));
                        }
                    }
                }
                for (acc_id, sid, summary) in pending_summaries {
                    crate::debug::action(&format!(
                        "pill session {} ended ({}): {}",
                        acc_id,
                        sid.as_deref().unwrap_or("none"),
                        summary.label
                    ));
                }
                ended
            };
            for (acc_id, prev_session) in ended_sessions {
                crate::gateway::service::pill_clear_voice_turn(app, &acc_id, &prev_session);
            }
        }
        PillEvent::Visibility { visible } => {
            let changed = {
                let state = app.state::<Pill>();
                let Ok(mut inner) = state.0.lock() else { return };
                if inner.generation == generation && inner.visible != visible {
                    inner.visible = visible;
                    true
                } else {
                    false
                }
            };
            if changed {
                emit_changed(app);
                crate::approvals::moved(app);
            }
        }
        PillEvent::SelectAccount { account } => {
            let id = crate::sanitize_id(&account);
            if let Ok(mut inner) = app.state::<Pill>().0.lock() {
                inner.selected_account = Some(id);
                inner.last_accounts_json = None;
            }
            sync_accounts(app);
        }
        PillEvent::Mute { muted, snooze_secs } => {
            apply_mute_state(app, Some(generation), muted, snooze_secs, false);
        }
        PillEvent::Ping { .. } => {}
    }
}

#[cfg(target_os = "linux")]
fn apply_mute_state(
    app: &AppHandle,
    expected_gen: Option<u64>,
    muted: bool,
    snooze_secs: Option<u64>,
    notify_pill: bool,
) {
    let clean_snooze = if muted { snooze_secs.filter(|&s| s > 0) } else { None };
    let snooze_until_ms = compute_snooze_until_ms(muted, clean_snooze, now_epoch_ms());
    let timer_seq = {
        let state = app.state::<Pill>();
        let Ok(mut inner) = state.0.lock() else { return };
        if let Some(gen_id) = expected_gen {
            if inner.generation != gen_id {
                return;
            }
        }
        inner.muted = muted;
        inner.snooze_until_ms = snooze_until_ms;
        inner.mute_seq = inner.mute_seq.wrapping_add(1);
        if notify_pill && inner.running {
            send_command_locked(
                &inner,
                &PillCommand::Mute {
                    muted,
                    snooze_secs: clean_snooze,
                },
            );
        }
        clean_snooze.map(|secs| (inner.mute_seq, secs))
    };
    emit_changed(app);

    if let Some((seq, secs)) = timer_seq {
        let handle = app.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_secs(secs)).await;
            let should_unmute = {
                let state = handle.state::<Pill>();
                if let Ok(mut inner) = state.0.lock() {
                    if inner.mute_seq == seq && inner.muted {
                        inner.muted = false;
                        inner.snooze_until_ms = None;
                        if inner.running {
                            send_command_locked(
                                &inner,
                                &PillCommand::Mute {
                                    muted: false,
                                    snooze_secs: None,
                                },
                            );
                        }
                        true
                    } else {
                        false
                    }
                } else {
                    false
                }
            };
            if should_unmute {
                emit_changed(&handle);
            }
        });
    }
}

#[cfg(target_os = "linux")]
fn is_turn_current(app: &AppHandle, generation: u64, turn_seq: u64) -> bool {
    app.state::<Pill>()
        .0
        .lock()
        .is_ok_and(|i| i.generation == generation && i.turn_seq == turn_seq)
}

#[cfg(target_os = "linux")]
async fn run_pill_turn(
    app: AppHandle,
    generation: u64,
    turn_seq: u64,
    account: String,
    text: String,
    via: String,
) {
    if !is_turn_current(&app, generation, turn_seq) {
        return;
    }

    let existing_session = app
        .state::<Pill>()
        .0
        .lock()
        .ok()
        .and_then(|mut inner| {
            let s = inner.sessions.get_mut(&account)?;
            if let Some(sid) = s.reusable_session(Instant::now()) {
                Some(sid)
            } else {
                // Idle TTL elapsed: start a fresh pill chat cleanly.
                let _ = s.reset_for_sleep();
                None
            }
        });

    let sent = crate::gateway::service::pill_send(&app, &account, &text, existing_session.as_deref()).await;
    let (session_id, baseline, started_ms, full_sent) = match sent {
        Ok(quad) => quad,
        Err(err) => {
            if is_turn_current(&app, generation, turn_seq) {
                send_command(
                    &app,
                    &PillCommand::Reply {
                        text: clamp_pill_display(&err),
                        speak: pill_speak(&via, &err),
                        account: Some(account.clone()),
                        session: existing_session.clone(),
                        error: true,
                        stopped: false,
                        tokens: None,
                    },
                );
                send_command(
                    &app,
                    &PillCommand::Status {
                        state: "idle".into(),
                        label: String::new(),
                        account: Some(account),
                        session: existing_session,
                    },
                );
            }
            return;
        }
    };

    let session = Some(session_id.clone());
    if let Ok(mut inner) = app.state::<Pill>().0.lock() {
        let state = inner.sessions.entry(account.clone()).or_default();
        if state.active_session.as_deref() != Some(session_id.as_str()) {
            state.active_session = Some(session_id.clone());
            state.last_session = Some(session_id.clone());
            state.counted_seq = baseline;
            state.counted_muse_tools.clear();
            state.emitted_summary_tokens = 0;
        } else if state.counted_seq < baseline {
            state.counted_seq = baseline;
        }
        state.touch(Instant::now());
        state.tokens.record_user_prompt(&full_sent);
        send_command_locked(
            &inner,
            &PillCommand::Status {
                state: "working".into(),
                label: "Thinking…".into(),
                account: Some(account.clone()),
                session: Some(session_id.clone()),
            },
        );
    }

    let deadline = Instant::now() + Duration::from_secs(300);
    let mut quiet_since: Option<Instant> = None;
    let mut last_label = "Thinking…".to_string();
    let mut last_working_emit = Instant::now();

    while Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(500)).await;
        if !is_turn_current(&app, generation, turn_seq) {
            return;
        }
        let counted_seq = app
            .state::<Pill>()
            .0
            .lock()
            .ok()
            .and_then(|i| i.sessions.get(&account).map(|s| s.counted_seq))
            .unwrap_or(baseline);
        let Some(poll) = crate::gateway::service::pill_poll_turn(
            &app,
            &account,
            &session,
            baseline,
            started_ms,
            counted_seq,
        ) else {
            break;
        };

        // Accumulate any newly completed assistant outputs and Muse-side tool calls.
        if !poll.new_assistant_outputs.is_empty() || !poll.muse_tool_ids.is_empty() {
            if let Ok(mut inner) = app.state::<Pill>().0.lock() {
                if let Some(state) = inner.sessions.get_mut(&account) {
                    for (seq, combined) in &poll.new_assistant_outputs {
                        if *seq > state.counted_seq {
                            state.tokens.record_assistant_output(combined);
                            state.counted_seq = *seq;
                        }
                    }
                    let mut new_tools = 0u64;
                    for id in &poll.muse_tool_ids {
                        if state.counted_muse_tools.insert(id.clone()) {
                            new_tools += 1;
                        }
                    }
                    if new_tools > 0 {
                        state.tokens.record_muse_tools(new_tools);
                    }
                }
            }
        }

        if poll.stopped {
            crate::gateway::service::pill_clear_voice_turn(&app, &account, &session);
            if let Ok(mut inner) = app.state::<Pill>().0.lock() {
                if let Some(s) = inner.sessions.get_mut(&account) {
                    let sum = s.tokens.summary();
                    s.emitted_summary_tokens = sum.total_tokens;
                    if sum.total_tokens > 0 {
                        crate::debug::action(&format!(
                            "pill turn {} stopped ({}): {}",
                            account, session_id, sum.label
                        ));
                    }
                }
            }
            send_command(
                &app,
                &PillCommand::Reply {
                    text: String::new(),
                    speak: Some(String::new()),
                    account: Some(account.clone()),
                    session: Some(session_id.clone()),
                    error: false,
                    stopped: true,
                    tokens: None,
                },
            );
            send_command(
                &app,
                &PillCommand::Status {
                    state: "idle".into(),
                    label: String::new(),
                    account: Some(account),
                    session: Some(session_id),
                },
            );
            return;
        }
        if poll.working || poll.acting || poll.has_pending_requests {
            let label = poll
                .status_label
                .filter(|l| !l.trim().is_empty())
                .unwrap_or_else(|| "Thinking…".to_string());
            if label != last_label || last_working_emit.elapsed() >= Duration::from_secs(4) {
                last_label = label.clone();
                last_working_emit = Instant::now();
                send_command(
                    &app,
                    &PillCommand::Status {
                        state: "working".into(),
                        label,
                        account: Some(account.clone()),
                        session: Some(session_id.clone()),
                    },
                );
            }
        }
        let has_final = !poll.final_replies.is_empty();
        if has_final && !poll.working && !poll.acting && !poll.has_pending_requests {
            let since = *quiet_since.get_or_insert_with(Instant::now);
            if since.elapsed() >= Duration::from_millis(900) {
                let raw_reply = poll.final_replies.join("\n\n");
                let display = clamp_pill_display(&raw_reply);
                crate::gateway::service::pill_clear_voice_turn(&app, &account, &session);
                let summary = {
                    let state = app.state::<Pill>();
                    let Ok(mut inner) = state.0.lock() else { return };
                    if inner.turn_seq == turn_seq {
                        inner.active_account = None;
                        inner.answered = Some((account.clone(), Instant::now()));
                    }
                    let sess_state = inner.sessions.entry(account.clone()).or_default();
                    sess_state.touch(Instant::now());
                    let sum = sess_state.tokens.summary();
                    sess_state.emitted_summary_tokens = sum.total_tokens;
                    sum
                };
                crate::debug::action(&format!(
                    "pill turn {} ({}): {}",
                    account, session_id, summary.label
                ));
                send_command(
                    &app,
                    &PillCommand::Reply {
                        text: display,
                        speak: pill_speak(&via, &raw_reply),
                        account: Some(account.clone()),
                        session: Some(session_id.clone()),
                        error: false,
                        stopped: false,
                        tokens: None,
                    },
                );
                send_command(
                    &app,
                    &PillCommand::Status {
                        state: "idle".into(),
                        label: String::new(),
                        account: Some(account),
                        session: Some(session_id),
                    },
                );
                return;
            }
        } else {
            quiet_since = None;
        }
    }

    // Timeout: say so visibly (and aloud for voice turns), never go silent.
    crate::gateway::service::pill_clear_voice_turn(&app, &account, &session);
    if is_turn_current(&app, generation, turn_seq) {
        if let Ok(mut inner) = app.state::<Pill>().0.lock() {
            inner.active_account = None;
        }
        let msg = "That took too long, so I stopped waiting. Ask again or open the chat.";
        send_command(
            &app,
            &PillCommand::Reply {
                text: msg.into(),
                speak: pill_speak(&via, msg),
                account: Some(account.clone()),
                session: Some(session_id.clone()),
                error: true,
                stopped: false,
                tokens: None,
            },
        );
        send_command(
            &app,
            &PillCommand::Status {
                state: "idle".into(),
                label: String::new(),
                account: Some(account),
                session: Some(session_id),
            },
        );
    }
}

// ------------------------------------------------- Public Backend Hooks ----

/// Clear active/last pill session tracking when the user deletes that chat
/// from the chat list so the next pill turn starts a fresh conversation.
pub(crate) fn on_session_deleted(app: &AppHandle, account: &str, session: &str) {
    if let Ok(mut inner) = app.state::<Pill>().0.lock() {
        if let Some(state) = inner.sessions.get_mut(account) {
            state.clear_if_deleted(session);
        }
    }
}

/// Start the pill on app launch if enabled in config and supported on this host.
pub(crate) fn start(app: &AppHandle) {
    let _ = ensure_config_loaded(app);
    #[cfg(target_os = "linux")]
    spawn_supervisor(app, false);
}

/// Record tokens from an app-tool result (`[muse-app result]` + screenshots)
/// sent back to Muse during a dedicated pill session.
pub(crate) fn record_tool_outcome(
    app: &AppHandle,
    account: &str,
    session: Option<&str>,
    result_text: &str,
    images_b64: &[&str],
    calls: u64,
) {
    if let Ok(mut inner) = app.state::<Pill>().0.lock() {
        let Some(state) = inner.sessions.get_mut(account) else { return };
        if let Some(active) = state.active_session.as_deref() {
            if session.is_none() || session == Some(active) {
                state.tokens.record_tool_outcome(result_text, images_b64, calls);
            }
        }
    }
}

/// Record tokens from a relay tool call (`shell_run`, `computer`, `desktop`)
/// executed while a pill turn is active for `account`.
pub(crate) fn record_relay_tool(
    app: &AppHandle,
    account: &str,
    params_json: &str,
    result_text: &str,
    image_b64: Option<&str>,
) {
    if let Ok(mut inner) = app.state::<Pill>().0.lock() {
        if let Some(state) = inner.sessions.get_mut(account) {
            if state.active_session.is_some() {
                state.tokens.record_relay_tool(params_json, result_text, image_b64);
            }
        }
    }
}

/// Tear down the pill subprocess and its entire process group cleanly on exit.
pub(crate) fn shut(app: &AppHandle) {
    #[cfg(target_os = "linux")]
    stop_process(app, true);
    #[cfg(not(target_os = "linux"))]
    let _ = app;
}

/// Sync the signed-in account list & busy states to the running pill.
pub(crate) fn sync_accounts(app: &AppHandle) {
    #[cfg(target_os = "linux")]
    {
        let (app_active, raw_items) = crate::gateway::service::pill_accounts(app);
        let state = app.state::<Pill>();
        let Ok(mut inner) = state.0.lock() else { return };
        if !inner.running {
            return;
        }
        let items: Vec<PillAccount> = raw_items
            .into_iter()
            .map(|(id, label, busy)| PillAccount { id, label, busy })
            .collect();
        let active = inner
            .selected_account
            .clone()
            .filter(|id| items.iter().any(|a| &a.id == id))
            .or_else(|| app_active.filter(|id| items.iter().any(|a| &a.id == id)))
            .or_else(|| items.first().map(|a| a.id.clone()));
        if active != inner.selected_account {
            inner.selected_account = active.clone();
        }
        let cmd = PillCommand::Accounts { active, items };
        if let Ok(serialized) = serde_json::to_string(&cmd) {
            if inner.last_accounts_json.as_deref() == Some(serialized.as_str()) {
                return;
            }
            inner.last_accounts_json = Some(serialized.clone());
            if let Some(tx) = &inner.stdin_tx {
                let _ = tx.send(format!("{serialized}\n"));
            }
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = app;
}

/// The pill is on screen and can ask.
pub(crate) fn shows(app: &AppHandle) -> bool {
    app.state::<Pill>().0.lock().is_ok_and(|i| i.running && i.visible)
}

/// `account` is working on something asked in the pill.
pub(crate) fn in_turn(app: &AppHandle, account: &str) -> bool {
    #[cfg(target_os = "linux")]
    return app.state::<Pill>().0.lock().is_ok_and(|i| i.active_account.as_deref() == Some(account));
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (app, account);
        false
    }
}

/// The pill shows what `account` just finished, or is about to.
pub(crate) fn tells(app: &AppHandle, account: &str) -> bool {
    #[cfg(target_os = "linux")]
    return app.state::<Pill>().0.lock().is_ok_and(|i| {
        i.running
            && i.visible
            && (i.active_account.as_deref() == Some(account)
                || i.answered.as_ref().is_some_and(|(who, at)| who == account && at.elapsed() < Duration::from_secs(10)))
    });
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (app, account);
        false
    }
}

/// The questions the pill is asking now.
pub(crate) fn asking(app: &AppHandle) -> Vec<u64> {
    app.state::<Pill>().0.lock().map(|i| i.known_approvals.iter().copied().collect()).unwrap_or_default()
}

/// Give the pill the questions that are its to ask (`notify::place`), and take
/// back the ones that were answered or are now in front of the user in the app.
pub(crate) fn sync_approvals(app: &AppHandle) {
    #[cfg(target_os = "linux")]
    {
        // Asked before taking the lock: the answer comes from the main thread.
        let front = crate::notify::in_front(app);
        let mut pending = crate::approvals::pending(app);
        let state = app.state::<Pill>();
        let Ok(mut inner) = state.0.lock() else { return };
        if !inner.running {
            inner.known_approvals.clear();
            return;
        }
        let (visible, turn) = (inner.visible, inner.active_account.clone());
        pending.retain(|r| {
            let asked_here = turn.is_some() && r.account == turn;
            let pill_ready = visible || asked_here;
            crate::notify::place(front, pill_ready, asked_here, || false) == crate::notify::Place::Pill
        });
        let current_ids: HashSet<u64> = pending.iter().map(|r| r.id).collect();
        let removed: Vec<u64> = inner
            .known_approvals
            .iter()
            .copied()
            .filter(|id| !current_ids.contains(id))
            .collect();
        for id in removed {
            inner.known_approvals.remove(&id);
            send_command_locked(&inner, &PillCommand::ApprovalCleared { id: Some(id) });
        }
        for req in pending {
            if inner.known_approvals.insert(req.id) {
                let asked_here = turn.is_some() && req.account == turn;
                if asked_here {
                    inner.visible = true;
                }
                let chat_session = req
                    .account
                    .as_deref()
                    .and_then(|acc| inner.sessions.get(acc))
                    .and_then(|s| s.active_session.clone());
                send_command_locked(
                    &inner,
                    &PillCommand::Approval {
                        id: req.id,
                        account: req.account.clone(),
                        title: req.title.clone(),
                        detail: format_approval_detail(&req),
                        tool: req.tool.clone(),
                        destructive: is_destructive_request(&req),
                        always: req.always,
                        session: req.session,
                        chat_session,
                        expires_at: req.expires_at,
                    },
                );
            }
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = app;
}

/// Push a live Muse working status line to the pill (when active for this account
/// and matching its dedicated pill session).
pub(crate) fn on_live_status(app: &AppHandle, account: &str, session: Option<&str>, label: &str) {
    #[cfg(target_os = "linux")]
    {
        let clean = label.trim();
        if clean.is_empty() {
            return;
        }
        let state = app.state::<Pill>();
        let Ok(inner) = state.0.lock() else { return };
        if !inner.running || inner.active_account.as_deref() != Some(account) {
            return;
        }
        let pill_session = inner
            .sessions
            .get(account)
            .and_then(|s| s.active_session.clone());
        if let (Some(active_sid), Some(event_sid)) = (pill_session.as_deref(), session) {
            if active_sid != event_sid {
                return;
            }
        }
        send_command_locked(
            &inner,
            &PillCommand::Status {
                state: "working".into(),
                label: clean.to_string(),
                account: Some(account.to_string()),
                session: pill_session,
            },
        );
    }
    #[cfg(not(target_os = "linux"))]
    let _ = (app, account, session, label);
}

/// Push an exact redacted tool step (e.g. "Running: cargo test --lib") to the pill.
pub(crate) fn on_tool_step(app: &AppHandle, account: &str, step: &str) {
    on_live_status(app, account, None, step);
}

/// Toggle pill visibility (used by both the tray menu and `pill_toggle` command).
pub(crate) fn toggle(app: &AppHandle) -> Result<PillStatus, String> {
    let (mut config, env) = ensure_config_loaded(app);
    if !env.supported() {
        #[cfg(target_os = "linux")]
        return Err(missing_support_reason(&env));
        #[cfg(not(target_os = "linux"))]
        return Err("Top pill is only supported on Linux Wayland".into());
    }
    #[cfg(target_os = "linux")]
    {
        let (running, visible) = {
            let state = app.state::<Pill>();
            let inner = state.0.lock().map_err(|e| e.to_string())?;
            (inner.running, inner.visible)
        };
        if !config.enabled {
            config.enabled = true;
            save_config_to(&config_path(), &config)?;
            if let Ok(mut inner) = app.state::<Pill>().0.lock() {
                inner.config = config;
                inner.visible = true;
            }
            spawn_supervisor(app, true);
        } else if !running {
            if let Ok(mut inner) = app.state::<Pill>().0.lock() {
                inner.visible = true;
            }
            spawn_supervisor(app, true);
        } else if visible {
            if let Ok(mut inner) = app.state::<Pill>().0.lock() {
                inner.visible = false;
                send_command_locked(&inner, &PillCommand::Hide);
            }
        } else {
            let was_muted = app.state::<Pill>().0.lock().is_ok_and(|i| i.muted);
            if was_muted {
                apply_mute_state(app, None, false, None, true);
            }
            if let Ok(mut inner) = app.state::<Pill>().0.lock() {
                inner.visible = true;
                send_command_locked(&inner, &PillCommand::Show { panel: false });
            }
        }
        emit_changed(app);
        // What it was asking goes elsewhere, or comes to it.
        crate::approvals::moved(app);
        Ok(build_status(app))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = config;
        Err("Top pill is only supported on Linux Wayland".into())
    }
}

/// Toggle pill mic mute/snooze (used by the system tray menu).
#[cfg(target_os = "linux")]
pub(crate) fn toggle_mute(app: &AppHandle) -> Result<PillStatus, String> {
    let muted_now = app.state::<Pill>().0.lock().is_ok_and(|i| i.muted);
    if muted_now {
        pill_set_mute(app.clone(), false, None)
    } else {
        pill_set_mute(app.clone(), true, Some(DEFAULT_SNOOZE_SECS))
    }
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn toggle_mute(_app: &AppHandle) -> Result<PillStatus, String> {
    Err("Top pill is only supported on Linux Wayland".into())
}

#[tauri::command]
pub(crate) fn pill_set_mute(
    app: AppHandle,
    muted: bool,
    snooze_secs: Option<u64>,
) -> Result<PillStatus, String> {
    let (_, env) = ensure_config_loaded(&app);
    if !env.supported() {
        #[cfg(target_os = "linux")]
        return Err(missing_support_reason(&env));
        #[cfg(not(target_os = "linux"))]
        return Err("Top pill is only supported on Linux Wayland".into());
    }
    #[cfg(target_os = "linux")]
    {
        apply_mute_state(&app, None, muted, snooze_secs, true);
        Ok(build_status(&app))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (muted, snooze_secs);
        Err("Top pill is only supported on Linux Wayland".into())
    }
}

// -------------------------------------------------------- Tauri Commands ----

#[tauri::command]
pub(crate) fn pill_status(app: AppHandle) -> PillStatus {
    build_status(&app)
}

#[tauri::command]
pub(crate) fn pill_config_get(app: AppHandle) -> PillConfig {
    ensure_config_loaded(&app).0
}

#[tauri::command]
pub(crate) fn pill_config_set(app: AppHandle, config: PillConfig) -> Result<PillStatus, String> {
    let (_, env) = ensure_config_loaded(&app);
    let clean = config.sanitized();
    save_config_to(&config_path(), &clean)?;

    #[cfg(target_os = "linux")]
    {
        let (was_enabled, was_running) = {
            let state = app.state::<Pill>();
            let mut inner = state.0.lock().map_err(|e| e.to_string())?;
            let was_enabled = inner.config.enabled;
            let was_running = inner.running;
            inner.config = clean.clone();
            inner.config_loaded = true;
            if clean.enabled && was_running {
                send_command_locked(
                    &inner,
                    &PillCommand::Config {
                        voice_enabled: clean.voice_enabled,
                        auto_hide: clean.auto_hide,
                        awake_secs: u64::from(clean.awake_secs),
                        voice: clean.voice.clone(),
                        pace: clean.pace,
                        reduced_motion: clean.reduced_motion,
                    },
                );
                if !clean.auto_hide && !inner.visible {
                    inner.visible = true;
                    send_command_locked(&inner, &PillCommand::Show { panel: false });
                }
            }
            (was_enabled, was_running)
        };
        if !clean.enabled && (was_enabled || was_running) {
            stop_process(&app, false);
        } else if clean.enabled && !was_running && env.supported() {
            spawn_supervisor(&app, false);
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = env;
        let state = app.state::<Pill>();
        let mut inner = state.0.lock().map_err(|e| e.to_string())?;
        inner.config = clean;
        inner.config_loaded = true;
    }

    emit_changed(&app);
    Ok(build_status(&app))
}

#[tauri::command]
pub(crate) fn pill_toggle(app: AppHandle) -> Result<PillStatus, String> {
    toggle(&app)
}

#[tauri::command]
pub(crate) fn pill_restart(app: AppHandle) -> Result<PillStatus, String> {
    let (config, env) = ensure_config_loaded(&app);
    if !env.supported() {
        #[cfg(target_os = "linux")]
        return Err(missing_support_reason(&env));
        #[cfg(not(target_os = "linux"))]
        return Err("Top pill is only supported on Linux Wayland".into());
    }
    if !config.enabled {
        return Err("Top pill is turned off".into());
    }
    #[cfg(target_os = "linux")]
    {
        stop_process(&app, true);
        spawn_supervisor(&app, false);
        emit_changed(&app);
        Ok(build_status(&app))
    }
    #[cfg(not(target_os = "linux"))]
    Err("Top pill is only supported on Linux Wayland".into())
}

// -------------------------------------------------- Tiny KWS Model Download ----

/// Validate verbose `tar -tvjf` output before extraction: rejects absolute
/// paths, `..` traversal (tar-slip), symlinks/hardlinks, and device nodes.
pub(crate) fn validate_tar_listing(listing: &str) -> Result<(), String> {
    let mut count = 0usize;
    for raw_line in listing.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        count += 1;
        let kind = line.chars().next().unwrap_or('?');
        if !matches!(kind, '-' | 'd') {
            return Err(format!("refused unsafe tar entry type '{kind}'"));
        }
        // GNU/BSD tar -tv format: perms owner/group size date time path
        let entry_path = line
            .split_whitespace()
            .skip(5)
            .collect::<Vec<_>>()
            .join(" ");
        if entry_path.is_empty() {
            return Err("unparseable tar entry".into());
        }
        if entry_path.starts_with('/') || entry_path.contains(" -> ") {
            return Err(format!("refused unsafe tar path: {entry_path}"));
        }
        for comp in Path::new(&entry_path).components() {
            match comp {
                std::path::Component::Normal(_) | std::path::Component::CurDir => {}
                _ => return Err(format!("refused unsafe tar path traversal: {entry_path}")),
            }
        }
    }
    if count == 0 {
        return Err("downloaded archive is empty".into());
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn set_kws_download_state(app: &AppHandle, next: Option<KwsDownload>, active: bool) {
    if let Ok(mut inner) = app.state::<Pill>().0.lock() {
        inner.kws_downloading = next;
        inner.kws_download_active = active;
    }
    emit_changed(app);
}

#[cfg(target_os = "linux")]
async fn download_and_extract_kws(app: &AppHandle) -> Result<PathBuf, String> {
    let root = kws_install_root();
    std::fs::create_dir_all(&root).map_err(|e| format!("create {}: {e}", root.display()))?;
    let pid = std::process::id();
    let archive_path = root.join(format!(".kws-download-{pid}.tar.bz2"));
    let extract_dir = root.join(format!(".kws-extract-{pid}"));
    let _ = std::fs::remove_file(&archive_path);
    let _ = std::fs::remove_dir_all(&extract_dir);

    let cleanup = |archive: &Path, extract: &Path| {
        let _ = std::fs::remove_file(archive);
        let _ = std::fs::remove_dir_all(extract);
    };

    set_kws_download_state(
        app,
        Some(KwsDownload {
            status: "Downloading tiny wake model (~15 MB)…".into(),
            progress: None,
            error: None,
        }),
        true,
    );

    let client = wreq::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(180))
        .build()
        .map_err(|e| format!("HTTP client error: {e}"))?;

    let resp = client
        .get(KWS_MODEL_URL)
        .send()
        .await
        .map_err(|e| format!("Download failed: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Download failed: HTTP {}", resp.status().as_u16()));
    }
    if resp.content_length().is_some_and(|n| n > KWS_MAX_ARCHIVE_BYTES) {
        return Err("Remote archive exceeded 64 MB safety limit".into());
    }

    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("Download interrupted: {e}"))?;
    if bytes.len() as u64 > KWS_MAX_ARCHIVE_BYTES {
        return Err("Downloaded archive exceeded 64 MB safety limit".into());
    }
    std::fs::write(&archive_path, &bytes)
        .map_err(|e| format!("write {}: {e}", archive_path.display()))?;

    set_kws_download_state(
        app,
        Some(KwsDownload {
            status: "Verifying & extracting wake model…".into(),
            progress: Some(0.9),
            error: None,
        }),
        true,
    );

    let archive_for_tar = archive_path.clone();
    let extract_for_tar = extract_dir.clone();
    let root_for_tar = root.clone();
    let installed = tokio::task::spawn_blocking(move || -> Result<PathBuf, String> {
        let list_out = std::process::Command::new("tar")
            .args(["-tvjf"])
            .arg(&archive_for_tar)
            .output()
            .map_err(|e| format!("tar check failed: {e}"))?;
        if !list_out.status.success() {
            let err = String::from_utf8_lossy(&list_out.stderr).trim().to_string();
            return Err(format!("Invalid archive: {err}"));
        }
        validate_tar_listing(&String::from_utf8_lossy(&list_out.stdout))?;

        std::fs::create_dir_all(&extract_for_tar)
            .map_err(|e| format!("mkdir {}: {e}", extract_for_tar.display()))?;
        let ext_out = std::process::Command::new("tar")
            .args(["-xjf"])
            .arg(&archive_for_tar)
            .arg("-C")
            .arg(&extract_for_tar)
            .args(["--no-same-owner", "--no-same-permissions"])
            .output()
            .map_err(|e| format!("tar extract failed: {e}"))?;
        if !ext_out.status.success() {
            let err = String::from_utf8_lossy(&ext_out.stderr).trim().to_string();
            return Err(format!("Extract failed: {err}"));
        }

        let extracted_model = resolve_kws_in_dir(&extract_for_tar)
            .ok_or_else(|| "Extracted archive missing KWS ONNX/tokens files".to_string())?;
        let final_dir = root_for_tar.join(KWS_MODEL_NAME);
        let backup_dir = root_for_tar.join(format!(".kws-old-{pid}"));
        let _ = std::fs::remove_dir_all(&backup_dir);
        if final_dir.exists() {
            std::fs::rename(&final_dir, &backup_dir)
                .map_err(|e| format!("move old model: {e}"))?;
        }
        if let Err(e) = std::fs::rename(&extracted_model, &final_dir) {
            if backup_dir.exists() {
                let _ = std::fs::rename(&backup_dir, &final_dir);
            }
            return Err(format!("install model: {e}"));
        }
        let _ = std::fs::remove_dir_all(&backup_dir);
        Ok(final_dir)
    })
    .await
    .map_err(|e| format!("Extract task failed: {e}"))?;

    cleanup(&archive_path, &extract_dir);
    installed
}

#[tauri::command]
pub(crate) fn pill_download_kws(app: AppHandle) -> Result<PillStatus, String> {
    let (_, env) = ensure_config_loaded(&app);
    if !env.supported() {
        #[cfg(target_os = "linux")]
        return Err(missing_support_reason(&env));
        #[cfg(not(target_os = "linux"))]
        return Err("Top pill is only supported on Linux Wayland".into());
    }
    #[cfg(target_os = "linux")]
    {
        {
            let state = app.state::<Pill>();
            let mut inner = state.0.lock().map_err(|e| e.to_string())?;
            if inner.kws_download_active {
                return Ok(build_status(&app));
            }
            inner.kws_download_active = true;
            inner.kws_downloading = Some(KwsDownload {
                status: "Downloading tiny wake model…".into(),
                progress: Some(0.0),
                error: None,
            });
        }
        emit_changed(&app);
        let handle = app.clone();
        tauri::async_runtime::spawn(async move {
            match download_and_extract_kws(&handle).await {
                Ok(installed) => {
                    crate::debug::action(&format!(
                        "pill KWS wake model installed at {}",
                        installed.display()
                    ));
                    let should_restart = {
                        let state = handle.state::<Pill>();
                        if let Ok(mut inner) = state.0.lock() {
                            inner.kws_download_active = false;
                            inner.kws_downloading = None;
                            inner.live_kws = None;
                            inner.config.enabled && inner.running
                        } else {
                            false
                        }
                    };
                    if should_restart {
                        stop_process(&handle, true);
                        spawn_supervisor(&handle, false);
                    }
                    emit_changed(&handle);
                }
                Err(err) => {
                    crate::debug::error(&format!("pill KWS download: {err}"));
                    set_kws_download_state(
                        &handle,
                        Some(KwsDownload {
                            status: "Download failed".into(),
                            progress: None,
                            error: Some(err),
                        }),
                        false,
                    );
                }
            }
        });
        Ok(build_status(&app))
    }
    #[cfg(not(target_os = "linux"))]
    Err("Top pill is only supported on Linux Wayland".into())
}

// ------------------------------------------------------------ Unit Tests ----

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "muse-pill-test-{tag}-{}-{}",
            std::process::id(),
            crate::gateway::conn::request_id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn config_defaults_and_roundtrip_sanitization() {
        let supported_env = EnvProbe {
            platform: "linux".into(),
            wayland: true,
            python3: Some("/usr/bin/python3".into()),
            layer_shell: Some("/usr/lib/libgtk4-layer-shell.so".into()),
            ears_path: Some("/home/u/.local/share/nova/ears".into()),
            voice_path: None,
            kws_path: None,
        };
        let def = PillConfig::default_for_env(&supported_env);
        assert!(def.enabled);
        assert!(def.voice_enabled);
        assert!(def.auto_hide);
        assert_eq!(def.awake_secs, 30);
        assert_eq!(def.voice, "Heart");
        assert_eq!(def.pace, 1);
        assert!(!def.reduced_motion);

        let unsupported_env = EnvProbe {
            platform: "macos".into(),
            ..EnvProbe::default()
        };
        let mac_def = PillConfig::default_for_env(&unsupported_env);
        assert!(!mac_def.enabled);
        assert!(!mac_def.voice_enabled);
        assert!(mac_def.auto_hide);

        let dir = temp_dir("cfg");
        let path = dir.join("pill.json");
        // Missing file falls back to env defaults.
        assert_eq!(load_config_from(&path, &supported_env), def);

        // Legacy pill.json without `auto_hide` defaults to `auto_hide: true`.
        std::fs::write(
            &path,
            r#"{"enabled":true,"voice_enabled":true,"awake_secs":45,"voice":"Heart","pace":1,"reduced_motion":false}"#,
        )
        .unwrap();
        let legacy = load_config_from(&path, &supported_env);
        assert!(legacy.auto_hide);
        assert_eq!(legacy.awake_secs, 45);

        // Save out-of-range values and confirm clamping + private save roundtrip.
        let messy = PillConfig {
            enabled: true,
            voice_enabled: false,
            auto_hide: false,
            awake_secs: 999,
            voice: "UnknownVoice".into(),
            pace: 9,
            reduced_motion: true,
        };
        save_config_to(&path, &messy).unwrap();
        let loaded = load_config_from(&path, &supported_env);
        assert_eq!(loaded.awake_secs, 300);
        assert_eq!(loaded.voice, "Heart");
        assert_eq!(loaded.pace, 2);
        assert!(loaded.reduced_motion);
        assert!(!loaded.voice_enabled);
        assert!(!loaded.auto_hide);

        let michael = PillConfig { voice: "Michael".into(), awake_secs: 1, pace: 0, auto_hide: true, ..loaded };
        save_config_to(&path, &michael).unwrap();
        let loaded2 = load_config_from(&path, &supported_env);
        assert_eq!(loaded2.voice, "Michael");
        assert_eq!(loaded2.awake_secs, 5);
        assert_eq!(loaded2.pace, 0);
        assert!(loaded2.auto_hide);

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn speakable_strips_markdown_code_urls_and_truncates() {
        assert_eq!(speakable("   \n\t "), "");
        assert_eq!(speakable("```rust\nfn main() { println!(\"hi\"); }\n```"), "");

        let reply = "## Done\n\nOpened **Firefox** at [Mozilla](https://mozilla.org) and checked https://example.com/status?ok=1.\n\n```bash\necho secret\n```\n\n- Ran `cargo test`\n- All 20 tests pass";
        let out = speakable(reply);
        assert!(!out.contains("```"));
        assert!(!out.contains("echo secret"));
        assert!(!out.contains("https://"));
        assert!(!out.contains("**"));
        assert!(!out.contains('`'));
        assert!(out.contains("Done."));
        assert!(out.contains("Opened Firefox at Mozilla"));
        assert!(out.contains("Ran cargo test."));
        assert!(out.contains("All 20 tests pass."));

        // Keeps snake_case intact while stripping emphasis underscores.
        assert_eq!(speakable("Updated _pill_status_ and _quiet_ text."), "Updated pill_status and quiet text.");

        // Strips app wrappers and GitHub callouts.
        let callout = "<muse-app-context>hidden</muse-app-context>\n> [!WARNING] Check disk space\n[W]";
        assert_eq!(speakable(callout), "Check disk space");

        // Long prose truncates cleanly at a sentence boundary within tight budget.
        let long = "First sentence is short and clear. Second sentence explains what happened on the desktop. Third sentence gives extra detail about the window layout. Fourth sentence adds even more context that should not be spoken aloud because it exceeds the spoken budget easily and would take too long to read out loud in a voice assistant.";
        let short = speakable(long);
        assert!(short.chars().count() <= MAX_SPEAKABLE_CHARS + 1, "len={}", short.chars().count());
        assert!(short.ends_with('.') || short.ends_with('…'));

        // Display clamping also enforces tight single-card budget.
        let clamped = clamp_pill_display(long);
        assert!(clamped.chars().count() <= MAX_PILL_DISPLAY_CHARS + 1, "len={}", clamped.chars().count());
        assert!(!clamped.contains("Fourth sentence"));
    }

    #[test]
    fn only_voice_turns_talk_back() {
        assert_eq!(pill_speak("voice", "Done."), Some("Done.".into()));
        // Typed pill/main-chat turns: explicit empty speak, no fallback speech.
        assert_eq!(pill_speak("text", "Done."), Some(String::new()));
        assert_eq!(pill_speak("", "Done."), Some(String::new()));
    }

    #[test]
    fn json_protocol_roundtrip_matches_pill_ui_contract() {
        // Rust -> Pill commands
        let cfg = serde_json::to_value(&PillCommand::Config {
            voice_enabled: true,
            auto_hide: true,
            awake_secs: 30,
            voice: "Heart".into(),
            pace: 1,
            reduced_motion: false,
        })
        .unwrap();
        assert_eq!(cfg["t"], "config");
        assert_eq!(cfg["voice_enabled"], true);
        assert_eq!(cfg["auto_hide"], true);
        assert_eq!(cfg["awake_secs"], 30);
        assert_eq!(cfg["voice"], "Heart");
        assert_eq!(cfg["pace"], 1);
        assert_eq!(cfg["reduced_motion"], false);

        let status = serde_json::to_value(&PillCommand::Status {
            state: "working".into(),
            label: "Running: cargo test --lib".into(),
            account: Some("main".into()),
            session: Some("pill-123".into()),
        })
        .unwrap();
        assert_eq!(status["t"], "status");
        assert_eq!(status["label"], "Running: cargo test --lib");
        assert_eq!(status["session"], "pill-123");

        let tokens = TokenSummary {
            input_tokens: 1420,
            output_tokens: 420,
            total_tokens: 1840,
            image_tokens: 255,
            turns: 1,
            tool_calls: 3,
            estimated: true,
            label: "~1,840 tokens (1.4k in · 420 out · 3 tools)".into(),
        };
        let reply = serde_json::to_value(&PillCommand::Reply {
            text: "Done. All tests passed.".into(),
            speak: Some("Done. All tests passed.".into()),
            account: Some("main".into()),
            session: Some("pill-123".into()),
            error: false,
            stopped: false,
            tokens: Some(tokens.clone()),
        })
        .unwrap();
        assert_eq!(reply["t"], "reply");
        assert_eq!(reply["speak"], "Done. All tests passed.");
        assert_eq!(reply["session"], "pill-123");
        assert_eq!(reply["tokens"]["total_tokens"], 1840);
        assert_eq!(reply["tokens"]["tool_calls"], 3);

        let summary = serde_json::to_value(&PillCommand::SessionSummary {
            account: Some("main".into()),
            session: Some("pill-123".into()),
            input_tokens: tokens.input_tokens,
            output_tokens: tokens.output_tokens,
            total_tokens: tokens.total_tokens,
            image_tokens: tokens.image_tokens,
            turns: tokens.turns,
            tool_calls: tokens.tool_calls,
            estimated: tokens.estimated,
            label: tokens.label.clone(),
        })
        .unwrap();
        assert_eq!(summary["t"], "session_summary");
        assert_eq!(summary["session"], "pill-123");
        assert_eq!(summary["total_tokens"], 1840);

        let approval_cmd = serde_json::to_value(&PillCommand::Approval {
            id: 9,
            account: Some("main".into()),
            title: "Muse wants to run a destructive command".into(),
            detail: "$ rm -rf ./dist".into(),
            tool: None,
            destructive: true,
            always: false,
            session: false,
            chat_session: Some("pill-123".into()),
            expires_at: None,
        })
        .unwrap();
        assert_eq!(approval_cmd["t"], "approval");
        assert_eq!(approval_cmd["session"], false);
        assert_eq!(approval_cmd["chat_session"], "pill-123");
        assert_eq!(approval_cmd["detail"], "$ rm -rf ./dist");

        let cleared = serde_json::to_value(&PillCommand::ApprovalCleared { id: Some(42) }).unwrap();
        assert_eq!(cleared["t"], "approval_cleared");
        assert_eq!(cleared["id"], 42);

        let show = serde_json::to_value(&PillCommand::Show { panel: true }).unwrap();
        assert_eq!(show["t"], "show");
        assert_eq!(show["panel"], true);

        assert_eq!(serde_json::to_value(&PillCommand::Hide).unwrap()["t"], "hide");
        assert_eq!(serde_json::to_value(&PillCommand::Quit).unwrap()["t"], "quit");

        // Pill -> Rust events
        let ready: PillEvent = serde_json::from_str(
            r#"{"t":"ready","version":1,"ears":true,"ears_reason":"","ears_path":"/ears","voice":true,"voice_reason":"","voice_path":"/voices","echo_cancel":true,"kws":true,"kws_path":"/kws/model"}"#,
        )
        .unwrap();
        assert!(matches!(
            ready,
            PillEvent::Ready { version: 1, ears: true, voice: true, echo_cancel: true, kws: true, .. }
        ));
        // Backwards-compatible Ready without kws fields defaults to kws=false.
        let ready_legacy: PillEvent = serde_json::from_str(
            r#"{"t":"ready","version":1,"ears":true,"voice":true}"#,
        )
        .unwrap();
        assert!(matches!(ready_legacy, PillEvent::Ready { kws: false, .. }));

        let say: PillEvent = serde_json::from_str(
            r#"{"t":"say","text":"open firefox","account":"muse-1","via":"voice"}"#,
        )
        .unwrap();
        assert_eq!(
            say,
            PillEvent::Say {
                text: "open firefox".into(),
                account: Some("muse-1".into()),
                via: "voice".into(),
            }
        );

        let approval: PillEvent = serde_json::from_str(
            r#"{"t":"approval","id":7,"decision":"allow","always":false}"#,
        )
        .unwrap();
        assert_eq!(
            approval,
            PillEvent::Approval { id: 7, decision: "allow".into(), always: false }
        );

        let open: PillEvent = serde_json::from_str(r#"{"t":"open_app","account":"muse-1","session":"pill-123"}"#).unwrap();
        assert_eq!(open, PillEvent::OpenApp { account: Some("muse-1".into()), session: Some("pill-123".into()) });

        let open_legacy: PillEvent = serde_json::from_str(r#"{"t":"open_app","account":null}"#).unwrap();
        assert_eq!(open_legacy, PillEvent::OpenApp { account: None, session: None });

        let session_end: PillEvent = serde_json::from_str(r#"{"t":"session_end","account":"muse-1","session":"pill-123"}"#).unwrap();
        assert_eq!(session_end, PillEvent::SessionEnd { account: Some("muse-1".into()), session: Some("pill-123".into()) });

        let vis: PillEvent = serde_json::from_str(r#"{"t":"visibility","visible":false}"#).unwrap();
        assert_eq!(vis, PillEvent::Visibility { visible: false });

        let stop: PillEvent = serde_json::from_str(r#"{"t":"stop","account":"a1"}"#).unwrap();
        assert_eq!(stop, PillEvent::Stop { account: Some("a1".into()) });

        let select: PillEvent = serde_json::from_str(r#"{"t":"select_account","account":"a2"}"#).unwrap();
        assert_eq!(select, PillEvent::SelectAccount { account: "a2".into() });

        let mute: PillEvent = serde_json::from_str(r#"{"t":"mute","muted":true,"snooze_secs":900}"#).unwrap();
        assert_eq!(mute, PillEvent::Mute { muted: true, snooze_secs: Some(900) });

        let mute_legacy: PillEvent = serde_json::from_str(r#"{"t":"mute","muted":false}"#).unwrap();
        assert_eq!(mute_legacy, PillEvent::Mute { muted: false, snooze_secs: None });

        let mute_cmd = serde_json::to_value(&PillCommand::Mute { muted: true, snooze_secs: Some(900) }).unwrap();
        assert_eq!(mute_cmd["t"], "mute");
        assert_eq!(mute_cmd["muted"], true);
        assert_eq!(mute_cmd["snooze_secs"], 900);

        let ping: PillEvent = serde_json::from_str(r#"{"t":"ping","ts":123456}"#).unwrap();
        assert_eq!(ping, PillEvent::Ping { ts: 123456 });
    }

    #[test]
    fn voice_seatbelt_caps_approve_all_to_non_destructive() {
        // Pill turns under full access auto-allow non-destructive actions while
        // still prompting on destructive/breaking actions.
        assert_eq!(cap_for_voice(ApprovalMode::All, true), ApprovalMode::NonDestructive);
        assert_eq!(cap_for_voice(ApprovalMode::Routine, true), ApprovalMode::Routine);
        assert_eq!(cap_for_voice(ApprovalMode::Ask, true), ApprovalMode::Ask);
        // Non-voice turns keep their chosen preset intact.
        assert_eq!(cap_for_voice(ApprovalMode::All, false), ApprovalMode::All);
        assert_eq!(cap_for_voice(ApprovalMode::Routine, false), ApprovalMode::Routine);
        assert_eq!(cap_for_voice(ApprovalMode::Ask, false), ApprovalMode::Ask);
    }

    #[test]
    fn approval_detail_surfaces_exact_redacted_command_first() {
        let req = ApprovalRequest {
            id: 5,
            account: Some("a".into()),
            title: "Muse wants to run a destructive shell command".into(),
            detail: "Shell: bash\nFolder: /home/u/repo\nLimit: 120 s\n\nLOOKS DESTRUCTIVE (rm). It can delete or change things.\n\n$ rm -rf ./dist --token=ghp_supersecret12345678901234567890\n\n(62 bytes. This is a full shell: it can do anything you can.)".into(),
            tool: None,
            always: false,
            session: false,
            gate: false,
            at: 0,
            expires_at: None,
        };
        let formatted = format_approval_detail(&req);
        let first_line = formatted.lines().next().unwrap_or("");
        assert!(first_line.starts_with("$ rm -rf ./dist"), "command must be first: {formatted}");
        assert!(!formatted.contains("ghp_supersecret12345678901234567890"), "secret must be redacted");
        assert!(!formatted.contains("This is a full shell"), "boilerplate stripped");
    }

    #[test]
    fn session_reset_on_sleep_preserves_last_session_and_resets_tokens() {
        let mut st = PillSessionState::default();
        st.active_session = Some("pill-sess-1".into());
        st.last_session = Some("pill-sess-1".into());
        st.tokens.record_user_prompt("check git status");
        st.tokens.record_assistant_output("Clean working tree.");
        let pending = st.reset_for_sleep();
        assert!(pending.is_some());
        let (ended_sid, summary) = pending.unwrap();
        assert_eq!(ended_sid.as_deref(), Some("pill-sess-1"));
        assert!(summary.total_tokens > 0);
        // Active session cleared so next wake opens a fresh chat, while last_session
        // stays available for "Open in Muse".
        assert_eq!(st.active_session, None);
        assert_eq!(st.last_session.as_deref(), Some("pill-sess-1"));
        assert_eq!(st.tokens.total_tokens(), 0);
    }

    #[test]
    fn session_token_accumulator_tracks_prompts_tools_and_images() {
        let mut acc = SessionTokens::default();
        acc.record_user_prompt("run cargo test in muse-client\n\n<muse-app-mode>\ndirective\n</muse-app-mode>\n\n[W]");
        acc.record_assistant_output("Running tests now.");
        // Synthetic 1920x1080 PNG IHDR header (24 bytes -> 32 base64 chars).
        let mut png_hdr = Vec::new();
        png_hdr.extend_from_slice(b"\x89PNG\r\n\x1a\n");
        png_hdr.extend_from_slice(&13u32.to_be_bytes());
        png_hdr.extend_from_slice(b"IHDR");
        png_hdr.extend_from_slice(&1920u32.to_be_bytes());
        png_hdr.extend_from_slice(&1080u32.to_be_bytes());
        // Base64 encode our 24-byte PNG header.
        const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut png_b64 = String::new();
        for c in png_hdr.chunks(3) {
            let n = (u32::from(c[0]) << 16) | (u32::from(c[1]) << 8) | u32::from(c[2]);
            png_b64.push(T[(n >> 18) as usize & 63] as char);
            png_b64.push(T[(n >> 12) as usize & 63] as char);
            png_b64.push(T[(n >> 6) as usize & 63] as char);
            png_b64.push(T[n as usize & 63] as char);
        }
        // 1920x1080 scales to 1365x768 -> 3x2 = 6 tiles -> 85 + 6*170 = 1105 tokens.
        assert_eq!(estimate_image_tokens(&png_b64), 1105);

        acc.record_tool_outcome("[muse-app result]\n1. Screenshot: done", &[png_b64.as_str()], 1);
        acc.record_relay_tool(r#"{"command":"cargo test --lib"}"#, "test result: ok. 50 passed", None);

        let summary = acc.summary();
        assert_eq!(summary.turns, 1);
        assert_eq!(summary.tool_calls, 2);
        assert_eq!(summary.image_tokens, 1105);
        assert_eq!(summary.total_tokens, summary.input_tokens + summary.output_tokens);
        assert!(summary.input_tokens > 1105);
        assert!(summary.output_tokens > 0);
        assert!(summary.estimated);
        assert!(summary.label.starts_with('~'));
        assert!(summary.label.contains("2 tools"));
    }

    #[test]
    fn kws_model_discovery_and_tar_slip_validation() {
        let dir = temp_dir("kws");
        assert_eq!(resolve_kws_in_dir(&dir), None);
        let model_dir = dir.join(KWS_MODEL_NAME);
        std::fs::create_dir_all(&model_dir).unwrap();
        std::fs::write(model_dir.join("tokens.txt"), "▁H 1\n").unwrap();
        std::fs::write(model_dir.join("encoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx"), b"e").unwrap();
        std::fs::write(model_dir.join("decoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx"), b"d").unwrap();
        // Missing joiner -> not ready yet.
        assert_eq!(resolve_kws_in_dir(&dir), None);
        std::fs::write(model_dir.join("joiner-epoch-12-avg-2-chunk-16-left-64.int8.onnx"), b"j").unwrap();
        assert_eq!(resolve_kws_in_dir(&dir).as_deref(), Some(model_dir.as_path()));
        assert_eq!(resolve_kws_in_dir(&model_dir).as_deref(), Some(model_dir.as_path()));
        let _ = std::fs::remove_dir_all(dir);

        let good_tar = "\
drwxr-xr-x user/user 0 2024-01-01 00:00 sherpa-onnx-kws-zipformer-gigaspeech-3.3M-2024-01-01/
-rw-r--r-- user/user 123 2024-01-01 00:00 sherpa-onnx-kws-zipformer-gigaspeech-3.3M-2024-01-01/tokens.txt
-rw-r--r-- user/user 456 2024-01-01 00:00 sherpa-onnx-kws-zipformer-gigaspeech-3.3M-2024-01-01/encoder.int8.onnx";
        assert!(validate_tar_listing(good_tar).is_ok());

        for bad in [
            "",
            "-rw-r--r-- u/u 1 2024-01-01 00:00 ../escape.txt",
            "-rw-r--r-- u/u 1 2024-01-01 00:00 /etc/passwd",
            "lrwxrwxrwx u/u 0 2024-01-01 00:00 model/link -> /etc/passwd",
            "hrw-r--r-- u/u 0 2024-01-01 00:00 model/hard link to /etc/passwd",
            "crw-r--r-- u/u 0 2024-01-01 00:00 dev/null",
        ] {
            assert!(validate_tar_listing(bad).is_err(), "should reject: {bad}");
        }
    }

    #[test]
    fn pill_download_kws_capability_is_main_only() {
        let caps = Path::new(env!("CARGO_MANIFEST_DIR")).join("capabilities");
        let default_json = std::fs::read_to_string(caps.join("default.json")).unwrap();
        let chat_json = std::fs::read_to_string(caps.join("light-chat.json")).unwrap();
        let quick_json = std::fs::read_to_string(caps.join("quick.json")).unwrap();
        assert!(default_json.contains("allow-pill-download-kws"));
        assert!(default_json.contains("allow-pill-set-mute"));
        assert!(!chat_json.contains("allow-pill-download-kws"));
        assert!(!chat_json.contains("allow-pill-set-mute"));
        assert!(!quick_json.contains("allow-pill-download-kws"));
        assert!(!quick_json.contains("allow-pill-set-mute"));
        // Voice fix commands must be completely gone from every capability file.
        for text in [&default_json, &chat_json, &quick_json] {
            assert!(!text.contains("allow-voice-fix"));
            assert!(!text.contains("allow-fix-dictation"));
        }
    }

    #[test]
    fn pill_session_reuses_within_idle_ttl_and_resets_after_expiry_or_delete() {
        let mut st = PillSessionState::default();
        let t0 = Instant::now();
        st.active_session = Some("pill-chat-1".into());
        st.last_session = Some("pill-chat-1".into());
        st.touch(t0);

        // Follow-up within 20 minutes reuses the exact same pill chat.
        assert_eq!(st.reusable_session(t0 + Duration::from_secs(60)).as_deref(), Some("pill-chat-1"));
        assert_eq!(
            st.reusable_session(t0 + PILL_SESSION_IDLE_TTL - Duration::from_secs(1)).as_deref(),
            Some("pill-chat-1")
        );
        // After 20 minutes idle, session expires so next turn starts fresh.
        assert_eq!(st.reusable_session(t0 + PILL_SESSION_IDLE_TTL), None);

        // Deleting the pill chat clears active & last session immediately.
        st.clear_if_deleted("other-chat");
        assert_eq!(st.active_session.as_deref(), Some("pill-chat-1"));
        st.clear_if_deleted("pill-chat-1");
        assert_eq!(st.active_session, None);
        assert_eq!(st.last_session, None);

        // Timed snooze deadline math.
        assert_eq!(compute_snooze_until_ms(true, Some(900), 1_000_000), Some(1_900_000));
        assert_eq!(compute_snooze_until_ms(true, Some(0), 1_000_000), None);
        assert_eq!(compute_snooze_until_ms(true, None, 1_000_000), None);
        assert_eq!(compute_snooze_until_ms(false, Some(900), 1_000_000), None);
    }

    #[test]
    fn layer_shell_probing_and_ld_preload_merging() {
        let dir = temp_dir("layershell");
        let missing = dir.join("missing.so");
        let second = dir.join("libgtk4-layer-shell.so");
        let third = dir.join("lib64-gtk4-layer-shell.so");
        std::fs::write(&second, b"fake").unwrap();
        std::fs::write(&third, b"fake").unwrap();

        let found = find_layer_shell_in(&[missing.as_path(), second.as_path(), third.as_path()]);
        assert_eq!(found.as_deref(), Some(second.as_path()));
        assert_eq!(find_layer_shell_in(&[missing.as_path()]), None);

        assert_eq!(merge_ld_preload(None, "/usr/lib/libgtk4-layer-shell.so"), "/usr/lib/libgtk4-layer-shell.so");
        assert_eq!(
            merge_ld_preload(Some("/usr/lib/other.so"), "/usr/lib/libgtk4-layer-shell.so"),
            "/usr/lib/libgtk4-layer-shell.so:/usr/lib/other.so"
        );
        assert_eq!(
            merge_ld_preload(Some("/usr/lib/libgtk4-layer-shell.so:/usr/lib/other.so"), "/usr/lib/libgtk4-layer-shell.so"),
            "/usr/lib/libgtk4-layer-shell.so:/usr/lib/other.so"
        );

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn atomic_bundle_extract_writes_and_skips_when_hash_matches() {
        let dir = temp_dir("bundle");
        let files = [("a.py", "print('a')\n"), ("b.py", "print('b')\n")];
        extract_files_to(&dir, &files).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("a.py")).unwrap(), "print('a')\n");
        assert_eq!(std::fs::read_to_string(dir.join("b.py")).unwrap(), "print('b')\n");
        let marker = std::fs::read_to_string(dir.join(BUNDLE_HASH_FILE)).unwrap();
        assert_eq!(marker, bundle_hash(&files));

        // Second call with unchanged files is a fast no-op.
        extract_files_to(&dir, &files).unwrap();

        // Updated file replaces atomically and updates hash.
        let files2 = [("a.py", "print('a2')\n"), ("b.py", "print('b')\n")];
        extract_files_to(&dir, &files2).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("a.py")).unwrap(), "print('a2')\n");
        assert_eq!(std::fs::read_to_string(dir.join(BUNDLE_HASH_FILE)).unwrap(), bundle_hash(&files2));

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn destructive_request_detection() {
        let base = ApprovalRequest {
            id: 1,
            account: Some("a".into()),
            title: "Muse wants to run a command".into(),
            detail: "cargo test".into(),
            tool: None,
            always: false,
            session: false,
            gate: false,
            at: 0,
            expires_at: None,
        };
        assert!(!is_destructive_request(&base));
        assert!(is_destructive_request(&ApprovalRequest {
            title: "Muse wants to run a destructive shell command".into(),
            ..base.clone()
        }));
        assert!(is_destructive_request(&ApprovalRequest {
            detail: "LOOKS DESTRUCTIVE (rm)".into(),
            ..base.clone()
        }));
        assert!(is_destructive_request(&ApprovalRequest {
            detail: "$ git push origin main".into(),
            ..base.clone()
        }));
        assert!(is_destructive_text("Send email to team"));
        assert!(is_destructive_text("$ /bin/rm -rf ./dist"));
        assert!(is_destructive_text("$ mv old.txt new.txt"));
        assert!(is_destructive_text("Request: DELETE https://api.example.com/item/1"));
        assert!(!is_destructive_text("Run cargo test --lib"));
        assert!(!is_destructive_text("Check skill list and confirm platform status"));
        // A workflow's stop always gets the warning.
        assert!(is_destructive_request(&ApprovalRequest { gate: true, ..base }));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn bundled_files_cover_every_runtime_python_module() {
        let pill_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("pill");
        let mut on_disk: Vec<String> = std::fs::read_dir(&pill_dir)
            .unwrap()
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                (name.ends_with(".py") && name != "test_pill.py").then_some(name)
            })
            .collect();
        on_disk.sort();
        let mut bundled: Vec<String> = BUNDLED_FILES.iter().map(|(n, _)| (*n).to_string()).collect();
        bundled.sort();
        assert_eq!(bundled, on_disk);
        for (name, body) in BUNDLED_FILES {
            assert!(!body.trim().is_empty(), "empty bundled file: {name}");
        }
    }
}
