// Working with two Muse accounts ("agents") at once.
//
// - SHARED NOTES: a small key/value notepad both agents read and write
//   (plans, findings, who does what). Saved to <app_data>/agents.json.
// - INBOX + HANDOFF: one agent hands a task or message to the other. It
//   lands in the other's inbox, the bridge event stream announces it, and
//   it can optionally be typed straight into the other account's chat.
// - CLAIMS (tabs.rs): an agent can claim a tab so the other one's actions
//   on it are refused, which stops the two from fighting over a page.
// - PLUGINS: JSON files in <app_data>/plugins. A plugin is either a fixed
//   sequence of bridge calls (a macro) or one local program with templated
//   arguments. Only programs written into a plugin file by the user can run;
//   the bridge still exposes no free-form shell. Each plugin can be turned
//   set per account to Allow, Ask (approvals.rs) or Off.
// - SKILLS: Markdown files in <app_data>/skills, all on unless turned off for
//   an account. Agents receive theirs from /skills.
// - LIBRARY (library.rs): the bundled tools and skills, copied in once each.
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tauri::{AppHandle, Manager};

const STATE_FILE: &str = "agents.json";
const MAX_NOTES: usize = 500;
const MAX_NOTE_BYTES: usize = 64 * 1024;
const MAX_INBOX: usize = 200;
const MAX_PLUGIN_STEPS: usize = 30;

#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct Note {
    pub(crate) value: String,
    pub(crate) by: Option<String>,
    pub(crate) at: u64,
}

#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct Handoff {
    pub(crate) id: u64,
    pub(crate) from: Option<String>,
    pub(crate) to: String,
    pub(crate) message: String,
    pub(crate) at: u64,
}

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    #[serde(default)]
    notes: BTreeMap<String, Note>,
    #[serde(default)]
    inbox: Vec<Handoff>,
    /// account -> plugin names it may NOT run (old format, moved into
    /// `permissions` on load).
    #[serde(default)]
    plugins_off: HashMap<String, HashSet<String>>,
    /// account -> plugin name -> the user's choice, when not the default.
    #[serde(default)]
    permissions: HashMap<String, HashMap<String, Permission>>,
    /// account -> skills turned off.
    #[serde(default)]
    skills_off: HashMap<String, HashSet<String>>,
    /// account -> opt-in skills turned on.
    #[serde(default)]
    skills_on: HashMap<String, HashSet<String>>,
    /// Library files already copied, so deleted ones stay deleted.
    #[serde(default)]
    seeded: HashSet<String>,
    #[serde(default)]
    settings: Settings,
    #[serde(default)]
    next_id: u64,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Permission {
    Allow,
    Ask,
    Off,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub(crate) struct Settings {
    /// Desktop notification when Muse waits for a yes or no.
    pub(crate) notify_approvals: bool,
    /// Desktop notification when Muse finishes out of sight.
    pub(crate) notify_finished: bool,
    /// Closing the window hides it, so notifications keep coming.
    pub(crate) keep_running: bool,
    /// Muse may ask this app to open sites and run tools from the chat.
    pub(crate) app_tools: bool,
    /// Agents may drive the app over SSH through the bridge (bridge.rs).
    /// Off by default, and only ever for accounts whose open chat is in
    /// Work mode.
    pub(crate) ssh_access: bool,
    /// Folders Muse's computer tools may use (computer.rs). None by default.
    pub(crate) allowed_folders: Vec<String>,
    /// Muse may see and drive the real desktop (desktop.rs): screenshot,
    /// focus windows, click, type. Off by default; every action asks.
    pub(crate) desktop_access: bool,
    /// Muse may run shell commands here through the relay (shell.rs). Off by
    /// default and separate from SSH access; every command asks.
    pub(crate) shell_access: bool,
    /// Appearance theme id (src/theme.ts); "studio" is the original dark.
    #[serde(default = "default_theme")]
    pub(crate) theme: String,
}

fn default_theme() -> String {
    "studio".to_string()
}

impl Default for Settings {
    fn default() -> Self {
        Settings { notify_approvals: true, notify_finished: true, keep_running: false, app_tools: true, ssh_access: false, allowed_folders: Vec::new(), desktop_access: false, shell_access: false, theme: default_theme() }
    }
}

#[derive(Default)]
pub(crate) struct Agents(Mutex<Saved>);

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn data_dir(app: &AppHandle) -> Option<PathBuf> {
    app.path().app_data_dir().ok()
}

fn folder(app: &AppHandle, kind: &str) -> Result<PathBuf, String> {
    let dir = data_dir(app).ok_or("no app data folder")?.join(kind);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

fn with<T>(app: &AppHandle, f: impl FnOnce(&mut Saved) -> T) -> Result<T, String> {
    let state = app.state::<Agents>();
    let mut saved = state.0.lock().map_err(|e| e.to_string())?;
    Ok(f(&mut saved))
}

fn persist(app: &AppHandle) {
    let Ok(text) = with(app, |s| serde_json::to_string(s).unwrap_or_default()) else { return };
    if let Some(dir) = data_dir(app) {
        let _ = std::fs::create_dir_all(&dir);
        let tmp = dir.join(format!("{STATE_FILE}.tmp"));
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(tmp, dir.join(STATE_FILE));
        }
    }
}

/// Read saved notes, inbox and choices, and copy in any library file the
/// user doesn't have yet.
pub(crate) fn load(app: &AppHandle) {
    if let Some(saved) = data_dir(app)
        .and_then(|d| std::fs::read_to_string(d.join(STATE_FILE)).ok())
        .and_then(|t| serde_json::from_str::<Saved>(&t).ok())
    {
        let _ = with(app, |s| *s = saved);
    }
    let _ = with(app, |s| {
        for (account, off) in std::mem::take(&mut s.plugins_off) {
            let choices = s.permissions.entry(account).or_default();
            choices.extend(off.into_iter().map(|name| (name, Permission::Off)));
        }
    });
    seed_library(app);
    persist(app);
}

fn on_path(program: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join(program).is_file()))
}

/// Each library file is copied once. A tool whose program isn't installed
/// waits until it is.
fn seed_library(app: &AppHandle) {
    let mut seeded = with(app, |s| s.seeded.clone()).unwrap_or_default();
    let libraries = [
        ("plugins", super::library::PLUGINS),
        ("skills", super::library::SKILLS),
        ("skills", super::library::AGENT_SKILLS),
        ("skills", super::library::GENUI_SKILL),
    ];
    for (kind, files) in libraries {
        let Ok(dir) = folder(app, kind) else { continue };
        for (file, text) in files {
            let key = format!("{kind}/{file}");
            if seeded.contains(&key) {
                continue;
            }
            let missing_program = kind == "plugins"
                && serde_json::from_str::<Plugin>(text)
                    .ok()
                    .and_then(|p| p.command)
                    .is_some_and(|c| !on_path(&c.program));
            if missing_program {
                continue;
            }
            let path = dir.join(file);
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let keep = path.exists() && !is_old_example(&path);
            if keep || std::fs::write(path, text).is_ok() {
                seeded.insert(key);
            }
        }
    }
    let _ = with(app, |s| s.seeded = seeded);
}

/// The three example files earlier versions wrote, still as written: safe to
/// replace with their library versions.
fn is_old_example(path: &std::path::Path) -> bool {
    let (Some(name), Ok(text)) = (path.file_name().and_then(|n| n.to_str()), std::fs::read_to_string(path))
    else {
        return false;
    };
    let json = || serde_json::from_str::<Value>(&text).ok();
    match name {
        "git-status.json" => {
            json().is_some_and(|v| v["description"] == "Show the git status of a repository on this laptop."
                && v["command"]["args"] == json!(["-C", "{{repo}}", "status", "--short", "--branch"])
                && v["command"]["program"] == "git")
        }
        "research-page.json" => json().is_some_and(|v| {
            v["params"] == json!({"url": "The page to read"})
                && v["steps"] == json!([
                    {"call": "navigate", "args": {"url": "{{url}}"}},
                    {"call": "wait", "args": {"timeout_ms": 15000}},
                    {"call": "read_tab", "args": {"max_chars": 4000, "links": true}}
                ])
        }),
        "pair-work.md" => text.starts_with("# Working as a pair\n\nYou are one of two Muse agents"),
        _ => false,
    }
}

pub(crate) fn settings(app: &AppHandle) -> Settings {
    with(app, |s| s.settings.clone()).unwrap_or_default()
}

#[tauri::command]
pub(crate) fn get_settings(app: AppHandle) -> Settings {
    settings(&app)
}

#[tauri::command]
pub(crate) fn set_settings(app: AppHandle, mut settings: Settings) -> Result<(), String> {
    // A folder added now must be a real folder; saved ones stay as they are.
    let saved = self::settings(&app).allowed_folders;
    let mut folders: Vec<String> = Vec::new();
    for folder in &settings.allowed_folders {
        let folder = if saved.contains(folder) { folder.clone() } else { crate::computer::check_folder(folder)? };
        if !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    settings.allowed_folders = folders;
    let shell_was_on = self::settings(&app).shell_access;
    let shell_off = shell_was_on && !settings.shell_access;
    with(&app, |s| s.settings = settings)?;
    persist(&app);
    if shell_off {
        // The kill switch: jobs stop and session approvals are forgotten.
        crate::shell::forget_sessions();
        std::thread::spawn(|| crate::shell::stop_all("Full shell turned off"));
    }
    crate::gateway::service::context_changed(&app);
    crate::gateway::service::publish_all(&app);
    use tauri::Emitter;
    let _ = app.emit("settings://changed", ());
    Ok(())
}

// ------------------------------------------------------------- notes ----

pub(crate) fn notes(app: &AppHandle) -> Result<BTreeMap<String, Note>, String> {
    with(app, |s| s.notes.clone())
}

/// The one shared note has had two names: the long title the user sees and
/// the short key the agents are told. Both resolve to whichever exists, so
/// an update can never land in a second, empty note.
fn resolve_note_key(notes: &BTreeMap<String, Note>, key: &str) -> String {
    let shared = |k: &str| k == "shared-context" || k.to_lowercase().starts_with("shared context");
    if shared(key) {
        if let Some(existing) = notes.keys().find(|k| shared(k)) {
            return existing.clone();
        }
    }
    key.to_string()
}

/// One markdown section of a note: from the heading containing `section`
/// (case-insensitive) up to the next heading of the same or higher level.
/// Lets an agent pull just the part it needs instead of the whole note.
pub(crate) fn note_section(value: &str, section: &str) -> Option<String> {
    let want = section.trim().to_lowercase();
    if want.is_empty() {
        return None;
    }
    let mut out: Vec<&str> = Vec::new();
    let mut level: Option<usize> = None;
    for line in value.lines() {
        let hashes = line.chars().take_while(|c| *c == '#').count();
        let heading = hashes > 0 && line[hashes..].starts_with(' ');
        match level {
            None => {
                if heading && line[hashes..].to_lowercase().contains(&want) {
                    level = Some(hashes);
                    out.push(line);
                }
            }
            Some(start) => {
                if heading && hashes <= start {
                    break;
                }
                out.push(line);
            }
        }
    }
    if out.is_empty() { None } else { Some(out.join("\n")) }
}

pub(crate) fn note_get(app: &AppHandle, key: &str) -> Result<Option<(String, Note)>, String> {
    with(app, |s| {
        let key = resolve_note_key(&s.notes, key.trim());
        s.notes.get(&key).cloned().map(|note| (key, note))
    })
}

/// Append to a note instead of replacing it. This is how agents update the
/// shared note: an append can never erase the other Muse's part.
pub(crate) fn note_append(app: &AppHandle, key: &str, text: &str, by: Option<&str>) -> Result<String, String> {
    let key = key.trim();
    if key.is_empty() || key.len() > 100 {
        return Err("note key must be 1-100 characters".into());
    }
    let resolved = with(app, |s| {
        let resolved = resolve_note_key(&s.notes, key);
        if !s.notes.contains_key(&resolved) && s.notes.len() >= MAX_NOTES {
            return Err(format!("at most {MAX_NOTES} notes"));
        }
        let note = s.notes.entry(resolved.clone()).or_insert_with(|| Note {
            value: String::new(),
            by: None,
            at: now(),
        });
        if note.value.len() + text.len() + 8 > MAX_NOTE_BYTES {
            return Err("note is larger than 64 KiB; rewrite it shorter with note_set".into());
        }
        if !note.value.is_empty() {
            note.value.push_str("\n\n---\n");
        }
        note.value.push_str(text.trim());
        note.by = by.map(String::from);
        note.at = now();
        Ok(resolved)
    })??;
    persist(app);
    super::bridge::publish("note", json!({"key": resolved, "by": by}));
    let _ = app.emit_handoff();
    Ok(resolved)
}

/// Replace a whole note. With `if_at`, the replace only lands when the
/// note has not changed since that read, so a stale copy cannot clobber
/// the other Muse's newer update.
pub(crate) fn note_set(
    app: &AppHandle,
    key: &str,
    value: &str,
    by: Option<&str>,
    if_at: Option<u64>,
) -> Result<String, String> {
    let key = key.trim();
    if key.is_empty() || key.len() > 100 {
        return Err("note key must be 1-100 characters".into());
    }
    if value.len() > MAX_NOTE_BYTES {
        return Err("note is larger than 64 KiB".into());
    }
    let resolved = with(app, |s| {
        let resolved = resolve_note_key(&s.notes, key);
        if let (Some(want), Some(current)) = (if_at, s.notes.get(&resolved)) {
            if current.at != want {
                return Err(format!(
                    "note changed since you read it (now at {}); note_get again and merge, or use note_append",
                    current.at
                ));
            }
        }
        if !s.notes.contains_key(&resolved) && s.notes.len() >= MAX_NOTES {
            return Err(format!("at most {MAX_NOTES} notes"));
        }
        s.notes.insert(
            resolved.clone(),
            Note { value: value.to_string(), by: by.map(String::from), at: now() },
        );
        Ok(resolved)
    })??;
    persist(app);
    super::bridge::publish("note", json!({"key": resolved, "by": by}));
    let _ = app.emit_handoff();
    Ok(resolved)
}

pub(crate) fn note_delete(app: &AppHandle, key: &str) -> Result<bool, String> {
    let removed = with(app, |s| {
        let resolved = resolve_note_key(&s.notes, key.trim());
        s.notes.remove(&resolved).is_some()
    })?;
    if removed {
        persist(app);
        super::bridge::publish("note", json!({"key": key, "deleted": true}));
        let _ = app.emit_handoff();
    }
    Ok(removed)
}

#[tauri::command]
pub(crate) fn get_notes(app: AppHandle) -> Result<BTreeMap<String, Note>, String> {
    notes(&app)
}

// ----------------------------------------------------- inbox / handoff ----

pub(crate) fn handoff(app: &AppHandle, from: Option<&str>, to: &str, message: &str) -> Result<Handoff, String> {
    let message: String = message.chars().take(20_000).collect();
    if message.trim().is_empty() {
        return Err("message is empty".into());
    }
    let item = with(app, |s| {
        s.next_id += 1;
        let item = Handoff {
            id: s.next_id,
            from: from.map(String::from),
            to: to.to_string(),
            message,
            at: now(),
        };
        s.inbox.push(item.clone());
        let overflow = s.inbox.len().saturating_sub(MAX_INBOX);
        s.inbox.drain(..overflow);
        item
    })?;
    persist(app);
    super::bridge::publish(
        "handoff",
        json!({"id": item.id, "from": item.from, "to": item.to, "preview": item.message.chars().take(200).collect::<String>()}),
    );
    let _ = app.emit_handoff();
    Ok(item)
}

trait EmitHandoff {
    fn emit_handoff(&self) -> Result<(), String>;
}
impl EmitHandoff for AppHandle {
    fn emit_handoff(&self) -> Result<(), String> {
        use tauri::Emitter;
        self.emit("agents://changed", ()).map_err(|e| e.to_string())
    }
}

/// An account's waiting messages; `take` removes them once read.
pub(crate) fn inbox(app: &AppHandle, account: &str, take: bool) -> Result<Vec<Handoff>, String> {
    let items = with(app, |s| {
        let mine: Vec<Handoff> = s.inbox.iter().filter(|h| h.to == account).cloned().collect();
        if take {
            s.inbox.retain(|h| h.to != account);
        }
        mine
    })?;
    if take && !items.is_empty() {
        persist(app);
        let _ = app.emit_handoff();
    }
    Ok(items)
}

#[tauri::command]
pub(crate) fn get_inbox(app: AppHandle, account_id: String) -> Result<Vec<Handoff>, String> {
    inbox(&app, &super::sanitize_id(&account_id), false)
}

#[tauri::command]
pub(crate) fn clear_inbox(app: AppHandle, account_id: String) -> Result<(), String> {
    inbox(&app, &super::sanitize_id(&account_id), true).map(|_| ())
}

// ------------------------------------------------------------ skills ----

/// A skill is `<name>.md`, or a folder `<name>/` with a SKILL.md and whatever
/// else it refers to (the agent-skills format).
fn skill_file(app: &AppHandle, name: &str) -> Option<PathBuf> {
    let clean: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ' '))
        .collect();
    if clean.is_empty() {
        return None;
    }
    let dir = folder(app, "skills").ok()?;
    let flat = dir.join(format!("{clean}.md"));
    if flat.is_file() {
        return Some(flat);
    }
    let main = dir.join(&clean).join("SKILL.md");
    main.is_file().then_some(main)
}

fn skill_names(app: &AppHandle) -> Vec<String> {
    let mut names: Vec<String> = folder(app, "skills")
        .ok()
        .and_then(|dir| std::fs::read_dir(dir).ok())
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter_map(|p| {
            if p.join("SKILL.md").is_file() {
                p.file_name().and_then(|s| s.to_str()).map(String::from)
            } else if p.extension().is_some_and(|e| e == "md") {
                p.file_stem().and_then(|s| s.to_str()).map(String::from)
            } else {
                None
            }
        })
        .collect();
    names.sort();
    names.dedup();
    names
}

/// The other files of a folder skill, as paths relative to it. Links are not
/// followed, so nothing outside the folder is ever read.
fn extra_files(root: &std::path::Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut folders = vec![PathBuf::new()];
    while let Some(relative) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(root.join(&relative)) else { continue };
        for entry in entries.flatten() {
            let path = relative.join(entry.file_name());
            let Ok(kind) = entry.file_type() else { continue };
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            if kind.is_dir() && path.components().count() < 4 {
                folders.push(path);
            } else if kind.is_file() && path.as_os_str() != "SKILL.md" {
                let parts: Vec<_> = path.iter().map(|p| p.to_string_lossy()).collect();
                found.push(parts.join("/"));
            }
            if found.len() >= 100 {
                return found;
            }
        }
    }
    found.sort();
    found
}

/// The extra files of a skill; none for a single-file one.
pub(crate) fn skill_files(app: &AppHandle, name: &str) -> Vec<String> {
    match skill_file(app, name) {
        Some(main) if main.file_name().is_some_and(|f| f == "SKILL.md") => {
            main.parent().map(extra_files).unwrap_or_default()
        }
        _ => Vec::new(),
    }
}

/// One extra file of a folder skill.
pub(crate) fn skill_extra(app: &AppHandle, name: &str, file: &str) -> Result<String, String> {
    if !skill_files(app, name).iter().any(|f| f == file) {
        return Err(format!("skill {name} has no file {file}"));
    }
    let main = skill_file(app, name).ok_or_else(|| format!("no skill named {name}"))?;
    let root = main.parent().ok_or("no skill folder")?;
    std::fs::read_to_string(root.join(file)).map_err(|e| e.to_string())
}

/// A skill file's heading and first sentence, for the list.
fn heading(name: &str, text: &str) -> (String, String) {
    if let Some(about) = frontmatter_description(text) {
        let mut title = name.replace('-', " ");
        if let Some(first) = title.get(..1) {
            title = format!("{}{}", first.to_uppercase(), &title[1..]);
        }
        return (title, about.chars().take(160).collect());
    }
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    let first = lines.next().unwrap_or_default();
    let (title, about) = match first.strip_prefix('#') {
        Some(t) => (t.trim_start_matches('#').trim().to_string(), lines.next()),
        None => (name.to_string(), Some(first)),
    };
    (title, about.unwrap_or_default().chars().take(160).collect())
}

/// The `description` of a skill written in the agent-skills format.
fn frontmatter_description(text: &str) -> Option<String> {
    let block = text.strip_prefix("---")?.split("\n---").next()?;
    let mut lines = block.lines().skip_while(|l| !l.starts_with("description:"));
    let first = lines.next()?.trim_start_matches("description:").trim();
    // A folded value continues on indented lines.
    let mut out = if matches!(first, ">" | "|" | ">-" | "|-") { String::new() } else { first.to_string() };
    for line in lines.take_while(|l| l.starts_with(' ')) {
        out.push(' ');
        out.push_str(line.trim());
    }
    Some(out.trim().trim_matches(['"', '\'']).to_string())
}

/// A skill as the folder and files to put on the Muse computer, SKILL.md
/// first. The folder is prefixed so it never replaces a skill the user already
/// has there.
pub(crate) fn skill_package(app: &AppHandle, name: &str) -> Result<(String, Vec<(String, String)>), String> {
    let (folder, main) = package(name, &skill_text(app, name)?);
    let mut files = vec![("SKILL.md".to_string(), main)];
    for file in skill_files(app, name) {
        // Only text can be written through the gateway.
        if let Ok(text) = skill_extra(app, name, &file) {
            files.push((file, text));
        }
    }
    Ok((folder, files))
}

/// The folder a skill gets on the Muse computer.
pub(crate) fn skill_folder(name: &str) -> String {
    let slug: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    format!("muse-client-{slug}")
}

fn package(name: &str, text: &str) -> (String, String) {
    let folder = skill_folder(name);
    let content = if text.starts_with("---") {
        text.to_string()
    } else {
        let (title, about) = heading(name, text);
        format!("---\nname: {folder}\ndescription: {}\n---\n\n{text}", json!(format!("{title}. {about}")))
    };
    (folder, content)
}

fn opt_in(name: &str) -> bool {
    super::library::OPT_IN.contains(&name)
}

/// What `account` has chosen, as (turned off, opt-ins turned on).
fn skill_choices(app: &AppHandle, account: &str) -> (HashSet<String>, HashSet<String>) {
    with(app, |s| {
        let get = |map: &HashMap<String, HashSet<String>>| map.get(account).cloned().unwrap_or_default();
        (get(&s.skills_off), get(&s.skills_on))
    })
    .unwrap_or_default()
}

fn uses(choices: &(HashSet<String>, HashSet<String>), name: &str) -> bool {
    if opt_in(name) { choices.1.contains(name) } else { !choices.0.contains(name) }
}

/// Every skill, with whether `account` uses it and, for the ones it uses,
/// the text.
pub(crate) fn skills_for(app: &AppHandle, account: Option<&str>) -> Result<Vec<Value>, String> {
    let choices = account.map(|a| skill_choices(app, a)).unwrap_or_default();
    Ok(skill_names(app)
        .into_iter()
        .map(|name| {
            let on = uses(&choices, &name);
            let text = skill_file(app, &name)
                .and_then(|p| std::fs::read_to_string(p).ok())
                .map(|t| t.chars().take(50_000).collect::<String>())
                .unwrap_or_default();
            let (title, description) = heading(&name, &text);
            let source = super::library::SOURCES.iter().find(|(n, _)| *n == name).map(|(_, repo)| *repo);
            json!({
                "name": name,
                "title": title,
                "description": description,
                "source": source,
                "files": skill_files(app, &name),
                "enabled": on,
                "content": on.then_some(text),
            })
        })
        .collect())
}

/// (folder on the Muse computer, name, title, description) of every skill.
pub(crate) fn skill_list(app: &AppHandle) -> Vec<(String, String, String, String)> {
    skill_names(app)
        .into_iter()
        .map(|name| {
            let text = skill_file(app, &name).and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
            let (title, about) = heading(&name, &text);
            (skill_folder(&name), name, title, about)
        })
        .collect()
}

/// Names of the skills an account uses.
pub(crate) fn enabled_skills(app: &AppHandle, account: &str) -> Vec<String> {
    let choices = skill_choices(app, account);
    skill_names(app).into_iter().filter(|n| uses(&choices, n)).collect()
}

#[tauri::command]
pub(crate) fn get_skills(app: AppHandle, account_id: String) -> Result<Vec<Value>, String> {
    skills_for(&app, Some(&super::sanitize_id(&account_id)))
}

#[tauri::command]
pub(crate) fn set_skill_enabled(
    app: AppHandle,
    account_id: String,
    name: String,
    enabled: bool,
) -> Result<(), String> {
    let account = super::sanitize_id(&account_id);
    with(&app, |s| {
        // The set records the choice that differs from the skill's default.
        let (set, differs) = if opt_in(&name) {
            (s.skills_on.entry(account).or_default(), enabled)
        } else {
            (s.skills_off.entry(account).or_default(), !enabled)
        };
        if differs {
            set.insert(name);
        } else {
            set.remove(&name);
        }
    })?;
    persist(&app);
    Ok(())
}

pub(crate) fn skill_text(app: &AppHandle, name: &str) -> Result<String, String> {
    let path = skill_file(app, name).ok_or_else(|| format!("no skill file named {name}"))?;
    std::fs::read_to_string(path).map_err(|e| e.to_string())
}

// ----------------------------------------------------------- plugins ----

#[derive(Deserialize, Serialize, Clone)]
pub(crate) struct Step {
    pub(crate) call: String,
    #[serde(default)]
    pub(crate) args: Value,
}

#[derive(Deserialize, Serialize, Clone, PartialEq)]
pub(crate) struct CommandSpec {
    pub(crate) program: String,
    #[serde(default)]
    pub(crate) args: Vec<String>,
    #[serde(default)]
    pub(crate) timeout_secs: Option<u64>,
    /// Keep only this many lines of output.
    #[serde(default)]
    pub(crate) max_lines: Option<usize>,
    /// Exit codes that count as success (default: 0).
    #[serde(default)]
    pub(crate) ok_codes: Vec<i32>,
}

#[derive(Deserialize, Serialize, Clone)]
pub(crate) struct Choice {
    pub(crate) label: String,
    pub(crate) value: String,
}

/// A parameter: just a description, or a description with the kind of
/// picker the app should show for it.
#[derive(Deserialize, Serialize, Clone)]
#[serde(untagged)]
pub(crate) enum Param {
    Described(String),
    Typed {
        label: String,
        #[serde(rename = "type")]
        kind: String,
        #[serde(default)]
        options: Vec<Choice>,
    },
}

impl Param {
    pub(crate) fn label(&self) -> &str {
        match self {
            Param::Described(label) | Param::Typed { label, .. } => label,
        }
    }

    /// "repo", "folder", "url", "choice" or "text". A bare description is
    /// guessed from the parameter's name.
    fn kind<'a>(&'a self, name: &str) -> &'a str {
        match self {
            Param::Typed { kind, .. } => kind,
            Param::Described(_) => match name {
                "repo" => "repo",
                "url" => "url",
                "dir" | "folder" | "path" => "folder",
                _ => "text",
            },
        }
    }

    fn options(&self) -> &[Choice] {
        match self {
            Param::Typed { options, .. } => options,
            Param::Described(_) => &[],
        }
    }
}

#[derive(Deserialize, Serialize, Clone)]
pub(crate) struct Plugin {
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) title: String,
    #[serde(default)]
    pub(crate) group: String,
    #[serde(default)]
    pub(crate) description: String,
    /// What agents get before the user chooses; see `default_permission`.
    #[serde(default)]
    pub(crate) permission: Option<Permission>,
    #[serde(default)]
    pub(crate) params: BTreeMap<String, Param>,
    #[serde(default)]
    pub(crate) steps: Vec<Step>,
    #[serde(default)]
    pub(crate) command: Option<CommandSpec>,
}

impl Plugin {
    /// Browser steps are allowed; a program on the laptop asks first, unless
    /// its file says otherwise.
    fn default_permission(&self) -> Permission {
        self.permission.unwrap_or(if self.command.is_some() { Permission::Ask } else { Permission::Allow })
    }

    pub(crate) fn is_routine(&self, params: &serde_json::Map<String, Value>) -> bool {
        if !matches!(self.name.as_str(),
            "busy-processes" | "containers" | "disk-space" | "failed-services" | "find-file" |
            "folder-size" | "list-folder" | "memory" | "mute" | "network" | "next-track" |
            "now-playing" | "play-pause" | "set-volume" | "uptime"
        ) {
            return false;
        }
        let filename = format!("{}.json", self.name);
        let Some(built_in) = crate::library::PLUGINS.iter()
            .find(|(name, _)| *name == filename)
            .and_then(|(_, source)| serde_json::from_str::<Plugin>(source).ok()) else { return false };
        // A user-editable plugin name alone says nothing about what will run.
        self.command.is_some() && self.command == built_in.command && check_params(&built_in, params).is_ok()
    }

    /// What the app shows and what /plugins returns.
    pub(crate) fn describe(&self) -> Value {
        let params: serde_json::Map<String, Value> =
            self.params.iter().map(|(k, p)| (k.clone(), json!(p.label()))).collect();
        let inputs: Vec<Value> = self
            .params
            .iter()
            .map(|(name, p)| json!({"name": name, "label": p.label(), "type": p.kind(name), "options": p.options()}))
            .collect();
        json!({
            "name": self.name,
            "title": if self.title.is_empty() { &self.name } else { &self.title },
            "group": if self.group.is_empty() { "Yours" } else { &self.group },
            "description": self.description,
            "kind": if self.command.is_some() { "command" } else { "steps" },
            "params": params,
            "inputs": inputs,
        })
    }
}

/// Every valid plugin file, by name. Broken files are reported, not fatal.
pub(crate) fn plugins(app: &AppHandle) -> (Vec<Plugin>, Vec<String>) {
    let mut found = Vec::new();
    let mut errors = Vec::new();
    let Ok(dir) = folder(app, "plugins") else { return (found, errors) };
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    paths.sort();
    for path in paths {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("?").to_string();
        match std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|t| serde_json::from_str::<Plugin>(&t).map_err(|e| e.to_string()))
        {
            Ok(p) if p.steps.is_empty() != p.command.is_none() => found.push(p),
            Ok(_) => errors.push(format!("{name}: give either \"steps\" or \"command\"")),
            Err(e) => errors.push(format!("{name}: {e}")),
        }
    }
    (found, errors)
}

/// What `account` may do with a plugin. A caller that names no account gets
/// the default, and Off if any account turned it off.
fn resolve_permission(
    choices: &HashMap<String, HashMap<String, Permission>>,
    account: Option<&str>,
    plugin: &Plugin,
) -> Permission {
    match account {
        Some(a) => choices
            .get(a)
            .and_then(|c| c.get(&plugin.name))
            .copied()
            .unwrap_or_else(|| plugin.default_permission()),
        None if choices.values().any(|c| c.get(&plugin.name) == Some(&Permission::Off)) => Permission::Off,
        None => plugin.default_permission(),
    }
}

pub(crate) fn permission(app: &AppHandle, account: Option<&str>, plugin: &Plugin) -> Permission {
    with(app, |s| resolve_permission(&s.permissions, account, plugin)).unwrap_or(Permission::Off)
}

pub(crate) fn store_permission(app: &AppHandle, account: &str, name: &str, choice: Permission) {
    let stored = with(app, |s| {
        s.permissions
            .entry(account.to_string())
            .or_default()
            .insert(name.to_string(), choice);
    });
    if stored.is_ok() {
        persist(app);
        let _ = app.emit_handoff();
    }
}

/// Fill `{{param}}` placeholders in every string of a JSON value.
pub(crate) fn fill(value: &Value, params: &serde_json::Map<String, Value>) -> Value {
    match value {
        Value::String(s) => {
            let mut out = s.clone();
            for (k, v) in params {
                let text = v.as_str().map(String::from).unwrap_or_else(|| v.to_string());
                out = out.replace(&format!("{{{{{k}}}}}"), &text);
                // {{name|url}}: safe to put inside a URL's query.
                let encoded: String = url::form_urlencoded::byte_serialize(text.as_bytes()).collect();
                out = out.replace(&format!("{{{{{k}|url}}}}"), &encoded);
            }
            Value::String(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(|v| fill(v, params)).collect()),
        Value::Object(map) => Value::Object(map.iter().map(|(k, v)| (k.clone(), fill(v, params))).collect()),
        other => other.clone(),
    }
}

pub(crate) fn find_plugin(app: &AppHandle, name: &str) -> Result<Plugin, String> {
    plugins(app)
        .0
        .into_iter()
        .find(|p| p.name == name)
        .ok_or_else(|| format!("no plugin named {name}"))
}

pub(crate) fn check_params(plugin: &Plugin, params: &serde_json::Map<String, Value>) -> Result<(), String> {
    if let Some(missing) = plugin.params.keys().find(|k| !params.contains_key(*k)) {
        return Err(format!("plugin {} needs param \"{missing}\"", plugin.name));
    }
    for (name, spec) in &plugin.params {
        let options = spec.options();
        let value = params.get(name).and_then(Value::as_str).unwrap_or_default();
        if !options.is_empty() && !options.iter().any(|o| o.value == value) {
            return Err(format!("plugin {}: \"{name}\" must be one of its listed options", plugin.name));
        }
    }
    if plugin.steps.len() > MAX_PLUGIN_STEPS {
        return Err(format!("plugin {} has more than {MAX_PLUGIN_STEPS} steps", plugin.name));
    }
    Ok(())
}

pub(crate) fn expand_home(value: &str) -> String {
    match (value.strip_prefix("~"), std::env::var("HOME")) {
        (Some(rest), Ok(home)) if rest.is_empty() || rest.starts_with('/') => format!("{home}{rest}"),
        _ => value.to_string(),
    }
}

/// The exact program and arguments a command plugin would run.
pub(crate) fn command_line(
    spec: &CommandSpec,
    params: &serde_json::Map<String, Value>,
) -> Result<Vec<String>, String> {
    let params: serde_json::Map<String, Value> = params
        .iter()
        .map(|(k, v)| {
            let v = v.as_str().map(|s| json!(expand_home(s))).unwrap_or_else(|| v.clone());
            (k.clone(), v)
        })
        .collect();
    let mut line = vec![spec.program.clone()];
    for template in &spec.args {
        let filled = fill(&Value::String(template.clone()), &params)
            .as_str()
            .unwrap_or_default()
            .to_string();
        // A value must never turn into an option ("-delete", "--output=").
        if filled.starts_with('-') && !template.starts_with('-') {
            return Err("a value may not start with \"-\"".into());
        }
        line.push(filled);
    }
    Ok(line)
}

/// Run a command plugin's program with its arguments filled in.
pub(crate) fn run_command_plugin(
    spec: &CommandSpec,
    params: &serde_json::Map<String, Value>,
) -> Result<String, String> {
    let mut line = command_line(spec, params)?;
    let program = line.remove(0);
    let ok_codes = if spec.ok_codes.is_empty() { vec![0] } else { spec.ok_codes.clone() };
    let output = tauri::async_runtime::block_on(super::run_program_codes(
        program,
        line,
        spec.timeout_secs,
        &ok_codes,
    ))?;
    Ok(match spec.max_lines {
        Some(max) => output.lines().take(max).collect::<Vec<_>>().join("\n"),
        None => output,
    })
}

#[tauri::command]
pub(crate) fn get_agent_config(app: AppHandle, accounts: Vec<String>) -> Result<Value, String> {
    let (list, errors) = plugins(&app);
    let choices = with(&app, |s| s.permissions.clone())?;
    let inbox_counts: HashMap<String, usize> = with(&app, |s| {
        let mut counts = HashMap::new();
        for h in &s.inbox {
            *counts.entry(h.to.clone()).or_insert(0) += 1;
        }
        counts
    })?;
    let plugins: Vec<Value> = list
        .iter()
        .map(|p| {
            let mut v = p.describe();
            v["permissions"] = accounts
                .iter()
                .map(|a| (a.clone(), json!(resolve_permission(&choices, Some(a), p))))
                .collect::<serde_json::Map<_, _>>()
                .into();
            v
        })
        .collect();
    Ok(json!({"plugins": plugins, "plugin_errors": errors, "inbox": inbox_counts}))
}

/// Forget every "Always allow", so tools ask again. A tool turned off stays off.
#[tauri::command]
pub(crate) fn reset_permissions(app: AppHandle) -> Result<(), String> {
    with(&app, |s| {
        for choices in s.permissions.values_mut() {
            choices.retain(|_, choice| *choice == Permission::Off);
        }
    })?;
    persist(&app);
    crate::gateway::service::context_changed(&app);
    Ok(())
}

/// Open the plugins or skills folder in the file manager.
#[tauri::command]
pub(crate) fn open_agent_folder(app: AppHandle, kind: String) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    let kind = if kind == "skills" { "skills" } else { "plugins" };
    let dir = folder(&app, kind)?;
    app.opener()
        .open_path(dir.display().to_string(), None::<&str>)
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    #[test]
    fn note_section_pulls_one_heading_only() {
        let note = "# Shared\nintro\n## Wave\nwave stuff\n### Detail\ndeep\n## CafeOS\ncafe stuff\n";
        assert_eq!(super::note_section(note, "wave").unwrap(), "## Wave\nwave stuff\n### Detail\ndeep");
        assert_eq!(super::note_section(note, "CafeOS").unwrap(), "## CafeOS\ncafe stuff");
        assert!(super::note_section(note, "missing").is_none());
    }

    #[test]
    fn bundled_agent_skills_are_complete() {
        use crate::library::{AGENT_SKILLS, SOURCES};
        for (name, _) in SOURCES {
            let file = |f: &str| AGENT_SKILLS.iter().find(|(path, _)| *path == format!("{name}/{f}"));
            let (_, main) = file("SKILL.md").unwrap_or_else(|| panic!("{name} has no SKILL.md"));
            assert!(super::frontmatter_description(main).is_some_and(|d| d.len() > 20), "{name}");
            assert!(file("LICENSE.txt").is_some(), "{name} has no licence");
        }
        let folders: std::collections::HashSet<_> =
            AGENT_SKILLS.iter().filter_map(|(path, _)| path.split('/').next()).collect();
        assert_eq!(folders.len(), SOURCES.len());
    }

    #[test]
    fn skills_are_read_and_packaged() {
        let github = "---\nname: x\ndescription: >\n  Do the thing\n  well.\n---\n\n# X\n";
        assert_eq!(super::heading("test-driven", github), ("Test driven".into(), "Do the thing well.".into()));
        assert_eq!(super::package("test-driven", github), ("muse-client-test-driven".into(), github.into()));
        let (folder, content) = super::package("Web research", "# Web research\nCheck sources.\n");
        assert_eq!(folder, "muse-client-web-research");
        assert!(content.starts_with("---\nname: muse-client-web-research\ndescription: \"Web research. Check sources.\""));
    }

    use super::*;

    #[test]
    fn fills_placeholders_everywhere() {
        let params = json!({"url": "example.com", "n": 3}).as_object().cloned().unwrap();
        let filled = fill(&json!({"a": "go {{url}}", "b": ["{{n}}x"], "c": 1}), &params);
        assert_eq!(filled, json!({"a": "go example.com", "b": ["3x"], "c": 1}));
        let query = json!({"q": "a b&c"}).as_object().cloned().unwrap();
        assert_eq!(fill(&json!("?q={{q|url}}"), &query), json!("?q=a+b%26c"));
    }

    fn parse(text: &str) -> Plugin {
        serde_json::from_str(text).unwrap()
    }

    #[test]
    fn bundled_tools_parse_and_keep_laptop_access_gated() {
        let mut names = HashSet::new();
        for (file, text) in super::super::library::PLUGINS {
            let p = parse(text);
            assert_eq!(format!("{}.json", p.name), *file);
            assert!(names.insert(p.name.clone()));
            assert!(p.steps.is_empty() != p.command.is_none(), "{file}");
        }
        for name in ["clipboard", "list-folder", "find-file", "git-pull", "lock-screen"] {
            let (_, text) = super::super::library::PLUGINS
                .iter()
                .find(|(f, _)| *f == format!("{name}.json"))
                .unwrap();
            assert_eq!(parse(text).default_permission(), Permission::Ask, "{name}");
        }
    }

    #[test]
    fn routine_approval_checks_the_built_in_command_and_its_inputs() {
        let (_, source) = crate::library::PLUGINS.iter().find(|(name, _)| *name == "set-volume.json").unwrap();
        let mut tool = parse(source);
        let params = |level| json!({"level": level}).as_object().cloned().unwrap();
        assert!(tool.is_routine(&params("60%")));
        assert!(!tool.is_routine(&params("150%")));
        tool.command.as_mut().unwrap().program = "other-program".into();
        assert!(!tool.is_routine(&params("60%")));
        let (_, source) = crate::library::PLUGINS.iter().find(|(name, _)| *name == "git-pull.json").unwrap();
        assert!(!parse(source).is_routine(&params("60%")));
    }

    #[test]
    fn values_cannot_become_options() {
        let p = parse(r#"{"name":"f","command":{"program":"find","args":["{{dir}}","-name","{{n}}"]}}"#);
        let params = json!({"dir": "-delete", "n": "x"}).as_object().cloned().unwrap();
        assert!(command_line(p.command.as_ref().unwrap(), &params).is_err());
    }

    #[test]
    fn permissions_default_by_kind_and_off_applies_to_anonymous() {
        let cmd = parse(r#"{"name":"c","command":{"program":"true"}}"#);
        let mut choices = HashMap::new();
        assert_eq!(resolve_permission(&choices, Some("a"), &cmd), Permission::Ask);
        choices.insert("a".to_string(), HashMap::from([("c".to_string(), Permission::Allow)]));
        assert_eq!(resolve_permission(&choices, Some("a"), &cmd), Permission::Allow);
        assert_eq!(resolve_permission(&choices, None, &cmd), Permission::Ask);
        choices.insert("b".to_string(), HashMap::from([("c".to_string(), Permission::Off)]));
        assert_eq!(resolve_permission(&choices, None, &cmd), Permission::Off);
    }
}
