// Settings, the user's "Always allow" choices, and skills.
//
// - SETTINGS: switches for what Muse may do here (settings.json-like, saved
//   to <app_data>/agents.json with the rest).
// - ALWAYS ALLOW: per account, the tools the user said to stop asking about
//   (approvals.rs stores them, desktop.rs reads them).
// - SKILLS: Markdown files in <app_data>/skills, all on unless turned off for
//   an account. Muse is told their names and reads one when it fits.
// - LIBRARY (library.rs): the bundled skills, copied in once each.
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tauri::{AppHandle, Manager};

const STATE_FILE: &str = "agents.json";

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    /// account -> tool name -> the user's choice ("Always allow").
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
    /// Folders Muse's computer tools may use (computer.rs). None by default.
    pub(crate) allowed_folders: Vec<String>,
    /// Muse may see and drive the real desktop (desktop.rs): screenshot,
    /// focus windows, click, type. Off by default; every action asks.
    pub(crate) desktop_access: bool,
    /// Muse may run shell commands here through the relay (shell.rs). Off by
    /// default; every command asks.
    pub(crate) shell_access: bool,
    /// Appearance theme id (src/theme.ts); "studio" is the original dark.
    #[serde(default = "default_theme")]
    pub(crate) theme: String,
    /// Interface and chat zoom, in percent. Websites keep their own size.
    pub(crate) text_size: u32,
    /// Tighter spacing (data-density in tokens.css).
    pub(crate) compact: bool,
    /// The sidebar's width at 100% text size.
    pub(crate) sidebar_width: u32,
}

pub(crate) const SIDEBAR_WIDTH: u32 = 256;

impl Settings {
    /// Keep the window usable whatever was saved or sent.
    fn bounded(mut self) -> Self {
        self.text_size = self.text_size.clamp(80, 150);
        self.sidebar_width = self.sidebar_width.clamp(200, 420);
        self
    }

    pub(crate) fn zoom(&self) -> f64 {
        f64::from(self.text_size) / 100.0
    }
}

fn default_theme() -> String {
    "studio".to_string()
}

impl Default for Settings {
    fn default() -> Self {
        Settings { notify_approvals: true, notify_finished: true, keep_running: false, app_tools: true, allowed_folders: Vec::new(), desktop_access: false, shell_access: false, theme: default_theme(), text_size: 100, compact: false, sidebar_width: SIDEBAR_WIDTH }
    }
}

#[derive(Default)]
pub(crate) struct Agents(Mutex<Saved>);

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

/// Read saved choices, and copy in any library file the user doesn't have yet.
pub(crate) fn load(app: &AppHandle) {
    if let Some(saved) = data_dir(app)
        .and_then(|d| std::fs::read_to_string(d.join(STATE_FILE)).ok())
        .and_then(|t| serde_json::from_str::<Saved>(&t).ok())
    {
        let _ = with(app, |s| {
            *s = saved;
            s.settings = s.settings.clone().bounded();
        });
    }
    seed_library(app);
    persist(app);
}

/// Each library file is copied once, so one the user deleted stays deleted.
fn seed_library(app: &AppHandle) {
    let mut seeded = with(app, |s| s.seeded.clone()).unwrap_or_default();
    let libraries = [
        ("skills", super::library::SKILLS),
        ("skills", super::library::AGENT_SKILLS),
    ];
    for (kind, files) in libraries {
        let Ok(dir) = folder(app, kind) else { continue };
        for (file, text) in files {
            let key = format!("{kind}/{file}");
            if seeded.contains(&key) {
                continue;
            }
            let path = dir.join(file);
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let keep = path.exists();
            if keep || std::fs::write(path, text).is_ok() {
                seeded.insert(key);
            }
        }
    }
    let _ = with(app, |s| s.seeded = seeded);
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
    with(&app, |s| s.settings = settings.bounded())?;
    persist(&app);
    super::apply_zoom(&app);
    super::layout_visible(&app)?;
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

/// The sidebar's edge is being dragged: move the pane with it. Saved once,
/// when the drag is `done`.
#[tauri::command]
pub(crate) fn set_sidebar_width(app: AppHandle, width: u32, done: bool) -> Result<(), String> {
    with(&app, |s| {
        s.settings.sidebar_width = width;
        s.settings = s.settings.clone().bounded();
    })?;
    super::layout_visible(&app)?;
    if done {
        persist(&app);
        use tauri::Emitter;
        let _ = app.emit("settings://changed", ());
    }
    Ok(())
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

// ------------------------------------------------------- always allow ----

/// The user chose "Always allow" for `tool` in `account`.
pub(crate) fn store_permission(app: &AppHandle, account: &str, tool: &str, choice: Permission) {
    let _ = with(app, |s| s.permissions.entry(account.to_string()).or_default().insert(tool.to_string(), choice));
    persist(app);
}

/// Whether `tool` may run in `account` without asking.
pub(crate) fn always_allowed(app: &AppHandle, account: &str, tool: &str) -> bool {
    with(app, |s| s.permissions.get(account).and_then(|c| c.get(tool)) == Some(&Permission::Allow)).unwrap_or(false)
}

/// `~/x` as a path in the home folder.
pub(crate) fn expand_home(value: &str) -> String {
    match (value.strip_prefix("~"), std::env::var("HOME")) {
        (Some(rest), Ok(home)) if rest.is_empty() || rest.starts_with('/') => format!("{home}{rest}"),
        _ => value.to_string(),
    }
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

/// Open the skills folder in the file manager.
#[tauri::command]
pub(crate) fn open_agent_folder(app: AppHandle) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    let dir = folder(&app, "skills")?;
    app.opener()
        .open_path(dir.display().to_string(), None::<&str>)
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    #[test]
    fn older_settings_load_and_sizes_stay_usable() {
        // Saved before these settings existed: the rest is kept.
        let old: super::Settings = serde_json::from_str(r#"{"keep_running":true,"theme":"paper"}"#).unwrap();
        assert!(old.keep_running && !old.compact);
        assert_eq!((old.text_size, old.sidebar_width, old.zoom()), (100, super::SIDEBAR_WIDTH, 1.0));
        let wild = super::Settings { text_size: 9000, sidebar_width: 0, ..old }.bounded();
        assert_eq!((wild.text_size, wild.sidebar_width), (150, 200));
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
}
